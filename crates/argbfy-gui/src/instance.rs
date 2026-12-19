//! Single-instance helpers for the tray and window processes.
//!
//! On Unix, each role owns a Unix domain socket in $XDG_RUNTIME_DIR.
//! On non-Unix (Windows), the window runs directly without Unix socket locking.

use std::sync::mpsc::{channel, Receiver};

#[cfg(unix)]
mod unix_impl {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::time::Duration;

    fn runtime_dir() -> PathBuf {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"))
    }

    pub fn tray_socket() -> PathBuf {
        runtime_dir().join("argbfy-gui-tray.sock")
    }

    pub fn window_socket() -> PathBuf {
        runtime_dir().join("argbfy-gui-window.sock")
    }

    fn send(path: &PathBuf, msg: &str) -> bool {
        match UnixStream::connect(path) {
            Ok(mut s) => {
                let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
                s.write_all(msg.as_bytes()).is_ok() && s.write_all(b"\n").is_ok()
            }
            Err(_) => false,
        }
    }

    fn bind(path: &PathBuf) -> Option<UnixListener> {
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
        UnixListener::bind(path).ok()
    }

    pub fn ensure_tray_running() {
        let sock = tray_socket();
        if send(&sock, "ping") {
            return;
        }
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe)
                .arg("--minimized")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
    }

    pub fn open_or_focus_window() {
        let sock = window_socket();
        if send(&sock, "raise") {
            return;
        }
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).arg("--window").spawn();
        }
    }

    pub fn claim_tray() -> Option<UnixListener> {
        let sock = tray_socket();
        if send(&sock, "ping") {
            return None;
        }
        bind(&sock)
    }

    pub fn claim_window() -> Option<Receiver<()>> {
        let sock = window_socket();
        if send(&sock, "raise") {
            return None;
        }
        let listener = bind(&sock)?;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut line = String::new();
                let mut reader = BufReader::new(&stream);
                let _ = reader.read_line(&mut line);
                if line.trim() == "raise" && tx.send(()).is_err() {
                    break;
                }
            }
        });
        Some(rx)
    }

    pub fn serve_tray(listener: UnixListener) {
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut line = String::new();
                let mut reader = BufReader::new(&stream);
                let _ = reader.read_line(&mut line);
            }
        });
    }

    pub fn cleanup_tray_socket() {
        let _ = std::fs::remove_file(tray_socket());
    }

    pub fn cleanup_window_socket() {
        let _ = std::fs::remove_file(window_socket());
    }
}

#[cfg(unix)]
pub use unix_impl::*;

#[cfg(not(unix))]
pub fn claim_window() -> Option<Receiver<()>> {
    let (_tx, rx) = channel();
    Some(rx)
}

#[cfg(not(unix))]
pub fn cleanup_window_socket() {}
