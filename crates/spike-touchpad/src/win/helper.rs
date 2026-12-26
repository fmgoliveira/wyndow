//! Helper processes that do nothing but receive the touchpad's reports. One
//! shows what a receiver costs; several multiply it, so that it stands out of
//! the noise of the whole machine.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::Ordering;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PostMessageW, WM_QUIT,
};

use super::{Result, input};

/// The helper's side: `on`, `off` and `count` lines on stdin, one line back
/// for each. Ends when stdin closes.
pub fn serve() -> Result<()> {
    let window = input::create(None)?;
    let target = window.0 as isize;
    std::thread::spawn(move || {
        let window = HWND(target as *mut _);
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let reply = match line.as_str() {
                "on" => u64::from(input::send(window, input::REGISTER, 0)),
                "off" => u64::from(input::send(window, input::UNREGISTER, 0)),
                _ => input::REPORTS.load(Ordering::Relaxed),
            };
            let mut out = std::io::stdout().lock();
            if writeln!(out, "{reply}").and_then(|()| out.flush()).is_err() {
                break;
            }
        }
        // SAFETY: a message with no pointers.
        let _ = unsafe { PostMessageW(Some(window), WM_QUIT, WPARAM(0), LPARAM(0)) };
    });
    let mut message = MSG::default();
    // SAFETY: standard message loop over a local MSG.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        // SAFETY: dispatching the message just received.
        unsafe { DispatchMessageW(&message) };
    }
    Ok(())
}

pub struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Helper {
    pub fn spawn() -> Result<Helper> {
        let mut child = Command::new(std::env::current_exe()?)
            .arg("--receiver")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().ok_or("no pipe")?);
        Ok(Helper {
            child,
            stdin,
            stdout,
        })
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    fn ask(&mut self, command: &str) -> Result<u64> {
        let stdin = self.stdin.as_mut().ok_or("the helper is closed")?;
        writeln!(stdin, "{command}")?;
        stdin.flush()?;
        let mut line = String::new();
        self.stdout.read_line(&mut line)?;
        Ok(line.trim().parse()?)
    }

    pub fn register(&mut self, on: bool) -> Result<()> {
        match self.ask(if on { "on" } else { "off" })? {
            0 => Err("a helper could not change its Raw Input registration".into()),
            _ => Ok(()),
        }
    }

    pub fn reports(&mut self) -> Result<u64> {
        self.ask("count")
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // Closing its stdin ends it.
        self.stdin = None;
        let _ = self.child.wait();
    }
}
