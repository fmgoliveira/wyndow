//! The WebSocket server, on a port of its own. Opens no window.

use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;
use std::time::Duration;

use tungstenite::client::IntoClientRequest;
use tungstenite::{Message, WebSocket};
use wyndow_platform::pipe::{self, Incoming};
use wyndow_platform::{process, socket, wait};

const PATIENCE: Duration = Duration::from_secs(5);

struct Server {
    address: SocketAddr,
    thread: u32,
    join: JoinHandle<()>,
    closed: Receiver<u64>,
}

impl Server {
    /// Echoes each message.
    fn start(address: SocketAddr) -> Server {
        let (outbox, setup) = pipe::channel().unwrap();
        let (ready, started) = mpsc::channel();
        let (closed_sender, closed) = mpsc::channel();
        let join = std::thread::spawn(move || {
            let mut registry = wait::Registry::default();
            let address = socket::serve(
                &mut registry,
                setup,
                address,
                Box::new(move |incoming| match incoming {
                    Incoming::Line(client, text) => outbox.send(client, text.into_bytes()),
                    Incoming::Closed(client) => {
                        let _ = closed_sender.send(client);
                    }
                }),
            )
            .unwrap();
            wait::ensure_queue();
            ready.send((address, process::current_thread_id())).unwrap();
            wait::run(registry).unwrap();
        });
        let (address, thread) = started.recv_timeout(PATIENCE).unwrap();
        Server {
            address,
            thread,
            join,
            closed,
        }
    }

    fn stop(self) {
        assert!(process::post_quit(self.thread));
        self.join.join().unwrap();
    }

    fn connect(&self) -> WebSocket<TcpStream> {
        let stream = TcpStream::connect(self.address).unwrap();
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        tungstenite::client(format!("ws://{}", self.address), stream)
            .unwrap()
            .0
    }
}

fn echo(client: &mut WebSocket<TcpStream>, text: &str) {
    client.send(Message::text(text)).unwrap();
    assert_eq!(client.read().unwrap(), Message::text(text));
}

#[test]
fn serves_many_clients_and_notices_them_go() {
    let server = Server::start("127.0.0.1:0".parse().unwrap());
    // More than a wait could take if each had a handle of its own.
    let mut clients: Vec<_> = (0..80).map(|_| server.connect()).collect();
    for (index, client) in clients.iter_mut().enumerate() {
        echo(client, &format!("sub -e focus_changed {index}"));
    }
    // Several messages sent before any reply is read, and one over the read
    // buffer.
    let long = "x".repeat(40_000);
    let client = &mut clients[0];
    client.send(Message::text("first")).unwrap();
    client.send(Message::text(long.as_str())).unwrap();
    assert_eq!(client.read().unwrap(), Message::text("first"));
    assert_eq!(client.read().unwrap(), Message::text(long.as_str()));

    // One closes properly, one just goes.
    let mut polite = clients.pop().unwrap();
    polite.close(None).unwrap();
    while polite.read().is_ok() {}
    drop(clients.pop().unwrap());
    server.closed.recv_timeout(PATIENCE).unwrap();
    server.closed.recv_timeout(PATIENCE).unwrap();
    echo(&mut clients[1], "still here");

    // A restarted server takes the port again, with clients still on it.
    let address = server.address;
    server.stop();
    assert!(clients[1].read().is_err());
    let again = Server::start(address);
    echo(&mut again.connect(), "back");
    again.stop();
}

#[test]
fn refuses_web_pages_and_what_is_not_a_websocket() {
    let server = Server::start("127.0.0.1:0".parse().unwrap());
    let mut request = format!("ws://{}", server.address)
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("Origin", "https://example.com".parse().unwrap());
    let stream = TcpStream::connect(server.address).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    let refused = tungstenite::client(request, stream);
    assert!(refused.is_err());

    // Garbage is dropped, and a request in two pieces still opens.
    use std::io::{Read, Write};
    let mut junk = TcpStream::connect(server.address).unwrap();
    junk.set_read_timeout(Some(PATIENCE)).unwrap();
    junk.write_all(b"not http\r\n\r\n").unwrap();
    assert!(matches!(junk.read(&mut [0; 64]), Ok(0) | Err(_)));

    let mut slow = TcpStream::connect(server.address).unwrap();
    slow.set_read_timeout(Some(PATIENCE)).unwrap();
    slow.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n")
        .unwrap();
    // Another client is served meanwhile.
    echo(&mut server.connect(), "not blocked");
    slow.write_all(
        b"Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
          Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
    )
    .unwrap();
    let mut reply = [0; 12];
    slow.read_exact(&mut reply).unwrap();
    assert_eq!(&reply, b"HTTP/1.1 101");

    // The port is taken: an error, not a second listener.
    let (_, setup) = pipe::channel().unwrap();
    let mut registry = wait::Registry::default();
    assert!(socket::serve(&mut registry, setup, server.address, Box::new(|_| {})).is_err());
    server.stop();
}
