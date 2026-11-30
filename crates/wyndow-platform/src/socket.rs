//! A WebSocket server for text messages, on non-blocking sockets that signal
//! one event of the Events thread's wait. No thread and no timer of its own.
//! It shares the pipe's client types: an [`Outbox`](crate::pipe::Outbox) from
//! [`pipe::channel`](crate::pipe::channel) sends to it.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::windows::io::AsRawSocket;
use std::rc::Rc;

use tungstenite::handshake::MidHandshake;
use tungstenite::handshake::server::{Callback, ErrorResponse, Request, Response, ServerHandshake};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Error, HandshakeError, Message, WebSocket};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Networking::WinSock::{
    FD_ACCEPT, FD_CLOSE, FD_READ, FD_WRITE, SOCKET, WSAEVENT, WSAEventSelect,
};

use crate::pipe::{ClientId, Event, Incoming, Outgoing, Setup};
use crate::wait::{Keep, Registry};

/// A longer message closes the client.
const MAX_MESSAGE: usize = 64 * 1024;
/// A subscriber this far behind is dropped.
const MAX_BACKLOG: usize = 1024 * 1024;

/// Browsers send `Origin` with every WebSocket, so any web page could
/// otherwise reach this server. Native clients do not send it.
struct NoBrowsers;

impl Callback for NoBrowsers {
    // The error type is tungstenite's.
    #[allow(clippy::result_large_err)]
    fn on_request(self, request: &Request, response: Response) -> Result<Response, ErrorResponse> {
        match request.headers().get("origin") {
            None => Ok(response),
            Some(origin) => {
                log::warn!("refused a WebSocket from a web page ({origin:?})");
                let mut refused = ErrorResponse::new(None);
                *refused.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
                Err(refused)
            }
        }
    }
}

enum Link {
    Opening(MidHandshake<ServerHandshake<TcpStream, NoBrowsers>>),
    Open(WebSocket<TcpStream>),
}

struct Client {
    id: ClientId,
    /// `None` once it is gone.
    link: Option<Link>,
}

struct Server {
    listener: TcpListener,
    clients: Vec<Client>,
    next: ClientId,
    /// Signalled by every socket here.
    ready: Event,
    sink: Box<dyn Fn(Incoming)>,
}

fn select(socket: &impl AsRawSocket, event: HANDLE, interest: u32) -> io::Result<()> {
    let socket = SOCKET(socket.as_raw_socket() as usize);
    // SAFETY: the socket and the event belong to the server, which outlives
    // the association: closing a socket ends it.
    match unsafe { WSAEventSelect(socket, Some(WSAEVENT(event.0 as isize)), interest as i32) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn would_block(error: &Error) -> bool {
    matches!(error, Error::Io(error) if error.kind() == io::ErrorKind::WouldBlock)
}

fn config() -> WebSocketConfig {
    // The default read and write buffers are 128 KiB each.
    WebSocketConfig::default()
        .read_buffer_size(4096)
        .write_buffer_size(0)
        .max_write_buffer_size(MAX_BACKLOG)
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE))
}

fn opened(
    result: Result<WebSocket<TcpStream>, HandshakeError<ServerHandshake<TcpStream, NoBrowsers>>>,
) -> Option<Link> {
    match result {
        Ok(socket) => Some(Link::Open(socket)),
        Err(HandshakeError::Interrupted(mid)) => Some(Link::Opening(mid)),
        Err(HandshakeError::Failure(error)) => {
            log::debug!("WebSocket handshake: {error}");
            None
        }
    }
}

impl Server {
    fn accept(&mut self) {
        loop {
            let stream = match self.listener.accept() {
                Ok((stream, _)) => stream,
                Err(error) => {
                    if error.kind() != io::ErrorKind::WouldBlock {
                        log::debug!("socket accept: {error}");
                    }
                    return;
                }
            };
            // An accepted socket starts with the listener's selection.
            if let Err(error) = select(&stream, self.ready.0, FD_READ | FD_WRITE | FD_CLOSE) {
                log::warn!("socket client: {error}");
                continue;
            }
            let _ = stream.set_nodelay(true);
            let handshake = tungstenite::accept_hdr_with_config(stream, NoBrowsers, Some(config()));
            if let Some(link) = opened(handshake) {
                self.next += 1;
                self.clients.push(Client {
                    id: self.next,
                    link: Some(link),
                });
            }
        }
    }

    /// Does whatever each socket is ready for. The event does not say which
    /// one signalled it, and every call here returns at once.
    fn pump(&mut self) {
        self.accept();
        for client in &mut self.clients {
            let link = match client.link.take() {
                Some(Link::Opening(mid)) => opened(mid.handshake()),
                link => link,
            };
            client.link = match link {
                Some(Link::Open(mut socket)) => {
                    receive(client.id, &mut socket, &*self.sink).then_some(Link::Open(socket))
                }
                link => link,
            };
        }
        self.drop_gone();
    }

    fn send(&mut self, id: ClientId, text: Vec<u8>) {
        let Some(client) = self.clients.iter_mut().find(|client| client.id == id) else {
            return;
        };
        let Some(Link::Open(socket)) = &mut client.link else {
            return;
        };
        let text = String::from_utf8_lossy(&text).into_owned();
        match socket.send(Message::text(text)) {
            Ok(()) => {}
            // Queued: the rest goes when the socket is writable again.
            Err(error) if would_block(&error) => {}
            Err(error) => {
                log::warn!("dropping a WebSocket client: {error}");
                client.link = None;
                self.drop_gone();
            }
        }
    }

    fn drop_gone(&mut self) {
        let sink = &self.sink;
        self.clients.retain(|client| {
            if client.link.is_none() {
                sink(Incoming::Closed(client.id));
            }
            client.link.is_some()
        });
    }
}

/// Reads all there is and flushes what is queued. False when the client is
/// gone.
fn receive(id: ClientId, socket: &mut WebSocket<TcpStream>, sink: &dyn Fn(Incoming)) -> bool {
    loop {
        match socket.read() {
            Ok(Message::Text(text)) => sink(Incoming::Line(id, text.as_str().to_owned())),
            // Pings are answered and closes acknowledged by the reading.
            Ok(_) => {}
            Err(error) if would_block(&error) => break,
            Err(error) => {
                log::debug!("WebSocket client: {error}");
                return false;
            }
        }
    }
    match socket.flush() {
        Ok(()) => true,
        Err(error) => would_block(&error),
    }
}

/// Starts listening on the calling thread's wait. Returns the address, which
/// matters when the port asked for is 0.
pub fn serve(
    registry: &mut Registry,
    setup: Setup,
    address: SocketAddr,
    sink: Box<dyn Fn(Incoming)>,
) -> io::Result<SocketAddr> {
    let listener = TcpListener::bind(address)?;
    let address = listener.local_addr()?;
    // Auto reset: a socket that is ready again signals it again.
    let ready = Event::new(false)?;
    let handle = ready.0;
    select(&listener, handle, FD_ACCEPT)?;
    let server = Rc::new(RefCell::new(Server {
        listener,
        clients: Vec::new(),
        next: 0,
        ready,
        sink,
    }));
    let pumped = server.clone();
    registry.add(
        handle,
        Box::new(move |_| {
            pumped.borrow_mut().pump();
            Keep::Yes
        }),
    );
    let wake = setup.wake.0;
    registry.add(
        wake,
        Box::new(move |_| {
            for Outgoing::Send(client, text) in setup.queue.try_iter() {
                server.borrow_mut().send(client, text);
            }
            // Keeps the event alive as long as it is waited on.
            let _ = &setup.wake;
            Keep::Yes
        }),
    );
    Ok(address)
}
