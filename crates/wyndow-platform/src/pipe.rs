//! `\\.\pipe\wyndow`: newline-delimited messages, served with overlapped I/O on
//! the Events thread's wait. No thread of its own.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::rc::Rc;
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, LocalFree,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenProcessToken, ResetEvent, SetEvent,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::wait::{Keep, Registry};

pub const NAME: &str = r"\\.\pipe\wyndow";

/// Each uses two of the wait's handles.
const INSTANCES: usize = 16;
/// A request longer than this closes the client.
const MAX_LINE: usize = 64 * 1024;
/// A subscriber this far behind is dropped.
const MAX_BACKLOG: usize = 1024 * 1024;

/// A connection. The upper bits tell reuses of an instance apart.
pub type ClientId = u64;

#[derive(Debug)]
pub enum Incoming {
    Line(ClientId, String),
    Closed(ClientId),
}

pub(crate) enum Outgoing {
    Send(ClientId, Vec<u8>),
}

pub(crate) struct Event(pub(crate) HANDLE);

// SAFETY: an event handle may be used from any thread.
unsafe impl Send for Event {}
// SAFETY: `SetEvent` is thread safe.
unsafe impl Sync for Event {}

impl Event {
    pub(crate) fn new(manual_reset: bool) -> windows::core::Result<Event> {
        // SAFETY: an unnamed event.
        unsafe { CreateEventW(None, manual_reset, false, PCWSTR::null()) }.map(Event)
    }

    fn set(&self) {
        // SAFETY: our handle.
        let _ = unsafe { SetEvent(self.0) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: our handle, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Core's side: queue a message for a client and wake the Events thread.
#[derive(Clone)]
pub struct Outbox {
    queue: Sender<Outgoing>,
    wake: Arc<Event>,
}

impl Outbox {
    pub fn send(&self, client: ClientId, line: Vec<u8>) {
        if self.queue.send(Outgoing::Send(client, line)).is_ok() {
            self.wake.set();
        }
    }
}

/// What the server needs to start, made on any thread.
pub struct Setup {
    pub(crate) queue: Receiver<Outgoing>,
    pub(crate) wake: Arc<Event>,
}

/// An outbox and what its server needs, for the pipe or the socket.
pub fn channel() -> io::Result<(Outbox, Setup)> {
    let (sender, receiver) = crossbeam_channel::unbounded();
    // Auto reset: one wake drains the queue.
    let wake = Arc::new(Event::new(false)?);
    Ok((
        Outbox {
            queue: sender,
            wake: wake.clone(),
        },
        Setup {
            queue: receiver,
            wake,
        },
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Waiting for a client.
    Listening,
    Connected,
}

struct Instance {
    pipe: HANDLE,
    generation: u64,
    state: State,
    read_event: Event,
    write_event: Event,
    // Boxed: the kernel holds these addresses while I/O is pending.
    read_overlapped: Box<OVERLAPPED>,
    write_overlapped: Box<OVERLAPPED>,
    read_buffer: Box<[u8; 4096]>,
    reading: bool,
    line: Vec<u8>,
    outgoing: VecDeque<Vec<u8>>,
    backlog: usize,
    writing: Option<Vec<u8>>,
}

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: cancel this thread's I/O before the buffers are freed, and
        // wait for it to finish.
        unsafe {
            let _ = CancelIo(self.pipe);
            let mut done = 0;
            if self.reading {
                let _ = GetOverlappedResult(self.pipe, &*self.read_overlapped, &mut done, true);
            }
            if self.writing.is_some() {
                let _ = GetOverlappedResult(self.pipe, &*self.write_overlapped, &mut done, true);
            }
            let _ = CloseHandle(self.pipe);
        }
    }
}

struct Server {
    instances: Vec<Instance>,
    security: SECURITY_ATTRIBUTES,
    descriptor: PSECURITY_DESCRIPTOR,
    name: HSTRING,
    sink: Box<dyn Fn(Incoming)>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.instances.clear();
        // SAFETY: allocated by the SDDL conversion.
        unsafe { LocalFree(Some(HLOCAL(self.descriptor.0))) };
    }
}

fn pending(result: windows::core::Result<()>) -> bool {
    match result {
        Ok(()) => true,
        Err(error) => error.code() == ERROR_IO_PENDING.to_hresult(),
    }
}

/// A DACL that lets only the current user open the pipe.
fn current_user_only() -> windows::core::Result<PSECURITY_DESCRIPTOR> {
    // SAFETY: buffers are sized by the first call; strings from the API are
    // freed with `LocalFree`.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let mut length = 0;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut length);
        // u64s so the TOKEN_USER inside is aligned.
        let mut buffer = vec![0u64; (length as usize).div_ceil(8)];
        let read = GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            length,
            &mut length,
        );
        let _ = CloseHandle(token);
        read?;
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut sid = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut sid)?;
        let text = sid.to_string().unwrap_or_default();
        LocalFree(Some(HLOCAL(sid.0.cast())));
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{text})"));
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &sddl,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?;
        Ok(descriptor)
    }
}

impl Server {
    fn create_instance(&self, first: bool) -> windows::core::Result<Instance> {
        let mut mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
        if first {
            // Fail rather than share a name someone else created.
            mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        // SAFETY: the security attributes live as long as the server.
        let pipe = unsafe {
            CreateNamedPipeW(
                &self.name,
                mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                INSTANCES as u32,
                64 * 1024,
                4096,
                0,
                Some(&self.security),
            )
        };
        if pipe.is_invalid() {
            return Err(windows::core::Error::from_thread());
        }
        Ok(Instance {
            pipe,
            generation: 0,
            state: State::Listening,
            read_event: Event::new(true)?,
            write_event: Event::new(true)?,
            read_overlapped: Box::default(),
            write_overlapped: Box::default(),
            read_buffer: Box::new([0; 4096]),
            reading: false,
            line: Vec::new(),
            outgoing: VecDeque::new(),
            backlog: 0,
            writing: None,
        })
    }

    fn id(&self, index: usize) -> ClientId {
        (self.instances[index].generation << 8) | index as u64
    }

    fn listen(&mut self, index: usize) {
        let instance = &mut self.instances[index];
        instance.state = State::Listening;
        *instance.read_overlapped = OVERLAPPED {
            hEvent: instance.read_event.0,
            ..Default::default()
        };
        // SAFETY: the overlapped struct is boxed and outlives the operation.
        let result = unsafe {
            let _ = ResetEvent(instance.read_event.0);
            let result = ConnectNamedPipe(instance.pipe, Some(&mut *instance.read_overlapped));
            match result {
                // A client came and left before we listened: start over.
                Err(error) if error.code() == ERROR_NO_DATA.to_hresult() => {
                    let _ = DisconnectNamedPipe(instance.pipe);
                    ConnectNamedPipe(instance.pipe, Some(&mut *instance.read_overlapped))
                }
                result => result,
            }
        };
        match result {
            Err(error) if error.code() == ERROR_PIPE_CONNECTED.to_hresult() => {
                // Already there: signal so the wait picks it up.
                instance.read_event.set();
            }
            result if pending(result.clone()) => instance.reading = true,
            result => log::error!("pipe listen: {result:?}"),
        }
    }

    fn read(&mut self, index: usize) {
        let instance = &mut self.instances[index];
        *instance.read_overlapped = OVERLAPPED {
            hEvent: instance.read_event.0,
            ..Default::default()
        };
        // SAFETY: buffer and overlapped struct are boxed and not touched until
        // the event fires.
        let result = unsafe {
            let _ = ResetEvent(instance.read_event.0);
            ReadFile(
                instance.pipe,
                Some(&mut instance.read_buffer[..]),
                None,
                Some(&mut *instance.read_overlapped),
            )
        };
        if pending(result) {
            instance.reading = true;
        } else {
            self.close(index);
        }
    }

    fn close(&mut self, index: usize) {
        let id = self.id(index);
        let instance = &mut self.instances[index];
        let was_connected = instance.state == State::Connected;
        // SAFETY: cancelling and waiting leaves no I/O using the buffers.
        unsafe {
            let _ = CancelIo(instance.pipe);
            let mut done = 0;
            if instance.reading {
                let _ =
                    GetOverlappedResult(instance.pipe, &*instance.read_overlapped, &mut done, true);
            }
            if instance.writing.take().is_some() {
                let _ = GetOverlappedResult(
                    instance.pipe,
                    &*instance.write_overlapped,
                    &mut done,
                    true,
                );
            }
            let _ = ResetEvent(instance.write_event.0);
            let _ = DisconnectNamedPipe(instance.pipe);
        }
        instance.reading = false;
        instance.generation += 1;
        instance.line.clear();
        instance.outgoing.clear();
        instance.backlog = 0;
        self.listen(index);
        if was_connected {
            (self.sink)(Incoming::Closed(id));
        }
    }

    /// The connect or read event of an instance fired.
    fn readable(&mut self, index: usize) {
        let instance = &mut self.instances[index];
        let mut done = 0;
        let result = if instance.reading {
            // SAFETY: the operation this struct belongs to has completed.
            unsafe {
                GetOverlappedResult(instance.pipe, &*instance.read_overlapped, &mut done, false)
            }
        } else {
            Ok(())
        };
        instance.reading = false;
        if instance.state == State::Listening {
            match result {
                Ok(()) => {
                    instance.state = State::Connected;
                    self.read(index);
                }
                Err(_) => self.close(index),
            }
            return;
        }
        if result.is_err() || done == 0 {
            return self.close(index);
        }
        let id = self.id(index);
        let instance = &mut self.instances[index];
        let mut lines = Vec::new();
        for byte in &instance.read_buffer[..done as usize] {
            match byte {
                b'\n' => {
                    let line = std::mem::take(&mut instance.line);
                    lines.push(String::from_utf8_lossy(&line).trim().to_owned());
                }
                byte => instance.line.push(*byte),
            }
        }
        let too_long = instance.line.len() > MAX_LINE;
        for line in lines {
            if !line.is_empty() {
                (self.sink)(Incoming::Line(id, line));
            }
        }
        if too_long {
            self.close(index);
        } else {
            self.read(index);
        }
    }

    /// Starts the next write if none is pending.
    fn write(&mut self, index: usize) {
        let instance = &mut self.instances[index];
        if instance.writing.is_some() || instance.state != State::Connected {
            return;
        }
        let Some(message) = instance.outgoing.pop_front() else {
            return;
        };
        instance.backlog -= message.len();
        *instance.write_overlapped = OVERLAPPED {
            hEvent: instance.write_event.0,
            ..Default::default()
        };
        // SAFETY: the message is kept in `writing` until the write completes.
        let result = unsafe {
            let _ = ResetEvent(instance.write_event.0);
            WriteFile(
                instance.pipe,
                Some(&message),
                None,
                Some(&mut *instance.write_overlapped),
            )
        };
        instance.writing = Some(message);
        if !pending(result) {
            instance.writing = None;
            self.close(index);
        }
    }

    fn written(&mut self, index: usize) {
        let instance = &mut self.instances[index];
        let mut done = 0;
        // SAFETY: the write this struct belongs to has completed.
        let result = unsafe {
            let _ = ResetEvent(instance.write_event.0);
            GetOverlappedResult(instance.pipe, &*instance.write_overlapped, &mut done, false)
        };
        if instance.writing.take().is_none() {
            return;
        }
        match result {
            Ok(()) => self.write(index),
            Err(_) => self.close(index),
        }
    }

    /// `message` gets its newline here.
    fn queue(&mut self, client: ClientId, mut message: Vec<u8>) {
        message.push(b'\n');
        let index = (client & 0xff) as usize;
        if index >= self.instances.len() || self.id(index) != client {
            return;
        }
        let instance = &mut self.instances[index];
        instance.backlog += message.len();
        instance.outgoing.push_back(message);
        if instance.backlog > MAX_BACKLOG {
            log::warn!("an IPC client is not reading; disconnecting it");
            return self.close(index);
        }
        self.write(index);
    }
}

/// Starts serving on the calling thread's wait. All instances are created up
/// front and wait for clients.
pub fn serve(
    registry: &mut Registry,
    setup: Setup,
    name: &str,
    sink: Box<dyn Fn(Incoming)>,
) -> io::Result<()> {
    let descriptor = current_user_only()?;
    let server = Rc::new(RefCell::new(Server {
        instances: Vec::with_capacity(INSTANCES),
        security: SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        },
        descriptor,
        name: HSTRING::from(name),
        sink,
    }));
    for index in 0..INSTANCES {
        let instance = server.borrow().create_instance(index == 0)?;
        let (read, write) = (instance.read_event.0, instance.write_event.0);
        server.borrow_mut().instances.push(instance);
        server.borrow_mut().listen(index);
        let for_read = server.clone();
        registry.add(
            read,
            Box::new(move |_| {
                for_read.borrow_mut().readable(index);
                Keep::Yes
            }),
        );
        let for_write = server.clone();
        registry.add(
            write,
            Box::new(move |_| {
                for_write.borrow_mut().written(index);
                Keep::Yes
            }),
        );
    }
    let wake = setup.wake.0;
    registry.add(
        wake,
        Box::new(move |_| {
            for Outgoing::Send(client, message) in setup.queue.try_iter() {
                server.borrow_mut().queue(client, message);
            }
            // Keeps the event alive as long as it is waited on.
            let _ = &setup.wake;
            Keep::Yes
        }),
    );
    Ok(())
}

/// For clients: blocks until an instance of a busy pipe is free.
pub fn wait_for_instance(name: &str, milliseconds: u32) -> bool {
    // SAFETY: the string outlives the call.
    unsafe { WaitNamedPipeW(&HSTRING::from(name), milliseconds) }.as_bool()
}
