//! Unix domain socket IPC for `akuru` (Hyprland keybinds + Waybar JSON stream).
//!
//! Protocol (line-based UTF-8 over `$XDG_RUNTIME_DIR/akuru.sock`):
//! - `toggle`        -> cycle layout, reply with Waybar JSON line
//! - `set <layout>`  -> switch to layout, reply with Waybar JSON line
//! - `status`        -> reply with current Waybar JSON line
//! - `watch`         -> stay connected and push Waybar JSON on every layout change

use std::env;
use std::fs::{self, Permissions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use crate::Layout;

/// Maximum bytes read from a single IPC command line (prevents local memory DoS).
const MAX_IPC_LINE_BYTES: u64 = 256;
/// Maximum concurrent `watch` subscribers (prevents local FD exhaustion).
const MAX_SUBSCRIBERS: usize = 32;

/// Resolve the runtime Unix socket path (`$XDG_RUNTIME_DIR/akuru.sock`).
///
/// If `$XDG_RUNTIME_DIR` is unset, falls back to a private per-user directory
/// `/tmp/akuru-<uid>/akuru.sock` instead of placing a socket directly in `/tmp`.
pub fn socket_path() -> PathBuf {
    if let Ok(dir) = env::var("XDG_RUNTIME_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir).join("akuru.sock");
    }
    let uid = unsafe { libc::geteuid() };
    PathBuf::from(format!("/tmp/akuru-{uid}/akuru.sock"))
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
    /// Bind the IPC listener at `path` with strict `0600` socket permissions.
    pub fn bind(path: PathBuf) -> io::Result<Self> {
        let uid = unsafe { libc::geteuid() };

        if let Some(parent) = path.parent() {
            if !parent.exists() {
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(parent)?;
            } else {
                // Reject parent directories owned by another user (unless it's a sticky shared
                // dir like /tmp during unit tests).
                let meta = fs::symlink_metadata(parent)?;
                let mode = meta.permissions().mode();
                let is_sticky_dir = meta.is_dir() && (mode & 0o1000) != 0;
                if !meta.is_dir() || (meta.uid() != uid && !is_sticky_dir) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!("unsafe IPC parent directory: {}", parent.display()),
                    ));
                }
            }
        }

        // Only inspect/remove an existing entry if it is actually a Unix socket (never follow symlinks).
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                if !meta.file_type().is_socket() {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!(
                            "refusing to overwrite non-socket file at {}",
                            path.display()
                        ),
                    ));
                }
                if UnixStream::connect(&path).is_ok() {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        format!("akuru daemon is already running on {}", path.display()),
                    ));
                }
                fs::remove_file(&path)?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }

        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, Permissions::from_mode(0o600))?;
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
            let mut limited = BufReader::new(&stream).take(MAX_IPC_LINE_BYTES);
            if limited.read_line(&mut line).is_err() {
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
                if self.subscribers.len() >= MAX_SUBSCRIBERS {
                    // Prune any dead subscribers before rejecting.
                    self.subscribers.retain(|s| s.peer_addr().is_ok());
                }
                if self.subscribers.len() >= MAX_SUBSCRIBERS {
                    let _ = stream.write_all(b"error: too many watch subscribers\n");
                    return;
                }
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
        if let Ok(meta) = fs::symlink_metadata(&self.path)
            && meta.file_type().is_socket()
        {
            let _ = fs::remove_file(&self.path);
        }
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
    let mut reader = BufReader::new(stream).take(4096);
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
    fn ipc_socket_has_0600_permissions_and_rejects_regular_files() {
        let path = temp_sock();
        {
            let _server = IpcServer::bind(path.clone()).expect("bind test socket");
            let mode = fs::symlink_metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert!(!path.exists(), "socket should be cleaned up on drop");

        // Regular file at target path must NOT be overwritten
        fs::write(&path, b"do not delete").unwrap();
        let err = IpcServer::bind(path.clone()).err().expect("must fail on regular file");
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"do not delete");
        let _ = fs::remove_file(&path);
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
