//! Unix domain socket IPC for `akuru` (Hyprland keybinds + Waybar JSON stream).
//!
//! Protocol (line-based UTF-8 over `$XDG_RUNTIME_DIR/akuru.sock`):
//! - `toggle`        -> cycle layout, reply with Waybar JSON line
//! - `set <layout>`  -> switch to layout, reply with Waybar JSON line
//! - `status`        -> reply with current Waybar JSON line
//! - `watch`         -> stay connected and push Waybar JSON on every layout change

use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use crate::Layout;

/// Resolve the runtime Unix socket path (`$XDG_RUNTIME_DIR/akuru.sock`).
pub fn socket_path() -> PathBuf {
    if let Ok(dir) = env::var("XDG_RUNTIME_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir).join("akuru.sock");
    }
    let uid = unsafe { libc::geteuid() };
    PathBuf::from(format!("/tmp/akuru-{uid}.sock"))
}

/// Command received from an IPC client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcRequest {
    Toggle,
    Set(Layout),
    Status,
    Watch,
}

/// Non-blocking Unix socket server embedded in the Wayland daemon event loop.
pub struct IpcServer {
    path: PathBuf,
    listener: UnixListener,
    subscribers: Vec<UnixStream>,
}

impl IpcServer {
    /// Bind the IPC listener at `path`, removing any stale socket file first.
    pub fn bind(path: PathBuf) -> io::Result<Self> {
        if path.exists() {
            // Check whether another akuru daemon is already actively listening.
            if UnixStream::connect(&path).is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!(
                        "akuru daemon is already running on {}",
                        path.display()
                    ),
                ));
            }
            let _ = fs::remove_file(&path);
        }

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            path,
            listener,
            subscribers: Vec::new(),
        })
    }

    pub fn raw_fd(&self) -> RawFd {
        self.listener.as_raw_fd()
    }

    /// Accept all currently queued connections and invoke `on_request` for each.
    ///
    /// `on_request` receives `(request)` and returns `(current_layout, Option<error>)`.
    pub fn accept_pending<F>(&mut self, mut on_request: F)
    where
        F: FnMut(IpcRequest) -> Result<Layout, String>,
    {
        loop {
            match self.listener.accept() {
                Ok((stream, _addr)) => {
                    self.handle_client(stream, &mut on_request);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    eprintln!("akuru ipc accept error: {e}");
                    break;
                }
            }
        }
    }

    fn handle_client<F>(&mut self, mut stream: UnixStream, on_request: &mut F)
    where
        F: FnMut(IpcRequest) -> Result<Layout, String>,
    {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));

        let mut line = String::new();
        {
            let mut reader = BufReader::new(&stream);
            if reader.read_line(&mut line).is_err() {
                return;
            }
        }

        let trimmed = line.trim();
        let req = if trimmed == "toggle" {
            Ok(IpcRequest::Toggle)
        } else if trimmed == "status" {
            Ok(IpcRequest::Status)
        } else if trimmed == "watch" {
            Ok(IpcRequest::Watch)
        } else if let Some(rest) = trimmed.strip_prefix("set ") {
            rest.parse::<Layout>().map(IpcRequest::Set)
        } else {
            Err(format!("unknown ipc command '{trimmed}'"))
        };

        match req {
            Ok(IpcRequest::Watch) => {
                if let Ok(layout) = on_request(IpcRequest::Watch) {
                    let payload = format!("{}\n", layout.waybar_json());
                    if stream.write_all(payload.as_bytes()).is_ok() {
                        let _ = stream.set_nonblocking(true);
                        self.subscribers.push(stream);
                    }
                }
            }
            Ok(other) => {
                let reply = match on_request(other) {
                    Ok(layout) => format!("{}\n", layout.waybar_json()),
                    Err(msg) => format!("error: {msg}\n"),
                };
                let _ = stream.write_all(reply.as_bytes());
            }
            Err(msg) => {
                let _ = stream.write_all(format!("error: {msg}\n").as_bytes());
            }
        }
    }

    /// Push the updated Waybar JSON line to every active `watch` subscriber.
    pub fn broadcast(&mut self, layout: Layout) {
        let payload = format!("{}\n", layout.waybar_json());
        let bytes = payload.as_bytes();
        self.subscribers.retain_mut(|stream| {
            match stream.write_all(bytes) {
                Ok(()) => true,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => true,
                Err(_) => false,
            }
        });
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Send a single request (`toggle`, `set si`, `status`) to a running daemon.
pub fn send_command(path: &Path, command: &str) -> io::Result<String> {
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    writeln!(stream, "{command}")?;
    stream.flush()?;

    let mut response = String::new();
    let mut reader = BufReader::new(stream);
    reader.read_line(&mut response)?;
    Ok(response.trim_end().to_string())
}

/// Persistent Waybar JSON stream (`akuru waybar`).
///
/// Automatically reconnects if the daemon starts after Waybar or restarts.
pub fn run_waybar_watcher(path: &Path) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    let mut printed_offline = false;

    loop {
        match UnixStream::connect(path) {
            Ok(mut stream) => {
                printed_offline = false;
                if writeln!(stream, "watch").is_err() || stream.flush().is_err() {
                    thread::sleep(Duration::from_millis(500));
                    continue;
                }

                let reader = BufReader::new(stream);
                for line in reader.lines() {
                    match line {
                        Ok(json) if !json.is_empty() => {
                            writeln!(stdout, "{json}")?;
                            stdout.flush()?;
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            }
            Err(_) => {
                if !printed_offline {
                    writeln!(
                        stdout,
                        r#"{{"text":"EN","alt":"offline","tooltip":"akuru daemon not running (start with: akuru daemon)","class":"offline"}}"#
                    )?;
                    stdout.flush()?;
                    printed_offline = true;
                }
                thread::sleep(Duration::from_millis(500));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_sock() -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        PathBuf::from(format!("/tmp/akuru-test-{}-{id}.sock", std::process::id()))
    }

    #[test]
    fn ipc_toggle_set_status_and_watch_broadcast() {
        let path = temp_sock();
        let mut server = IpcServer::bind(path.clone()).expect("bind test socket");
        let mut active = Layout::English;

        // Connect a Waybar watch subscriber in a client thread
        let watch_path = path.clone();
        let watcher = thread::spawn(move || {
            let mut s = UnixStream::connect(&watch_path).expect("connect watcher");
            writeln!(s, "watch").unwrap();
            s.flush().unwrap();
            let mut reader = BufReader::new(s);
            let mut lines = Vec::new();
            for _ in 0..2 {
                let mut buf = String::new();
                reader.read_line(&mut buf).unwrap();
                lines.push(buf.trim().to_string());
            }
            lines
        });

        // Give client a moment to connect, then accept on server
        for _ in 0..20 {
            server.accept_pending(|req| {
                match req {
                    IpcRequest::Toggle => active = active.next(),
                    IpcRequest::Set(l) => active = l,
                    IpcRequest::Status | IpcRequest::Watch => {}
                }
                Ok(active)
            });
            if !server.subscribers.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(server.subscribers.len(), 1);

        // Send a toggle command from another thread
        let toggle_path = path.clone();
        let toggler = thread::spawn(move || send_command(&toggle_path, "toggle").unwrap());

        for _ in 0..20 {
            let mut changed = false;
            server.accept_pending(|req| {
                match req {
                    IpcRequest::Toggle => {
                        active = active.next();
                        changed = true;
                    }
                    IpcRequest::Set(l) => {
                        active = l;
                        changed = true;
                    }
                    IpcRequest::Status | IpcRequest::Watch => {}
                }
                Ok(active)
            });
            if changed {
                server.broadcast(active);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }

        let toggle_reply = toggler.join().unwrap();
        assert_eq!(toggle_reply, Layout::Sinhala.waybar_json());

        let watched = watcher.join().unwrap();
        assert_eq!(
            watched,
            vec![Layout::English.waybar_json(), Layout::Sinhala.waybar_json()]
        );
    }
}
