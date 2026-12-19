//! Single-instance helpers for the tray and window processes.
//!
//! On Unix, each role owns a Unix domain socket in $XDG_RUNTIME_DIR.
//! On non-Unix (Windows), the window runs directly without Unix socket locking.

use std::sync::mpsc::{channel, Receiver};

/// Commands sent from the tray or a secondary launch to the running GUI window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCommand {
    Raise,
    CheckUpdates,
}

#[cfg(any(unix, test))]
impl WindowCommand {
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Raise => "raise",
            Self::CheckUpdates => "check-updates",
        }
    }

    pub fn parse(line: &str) -> Option<Self> {
        match line.trim() {
            "raise" => Some(Self::Raise),
            "check-updates" => Some(Self::CheckUpdates),
            _ => None,
        }
    }
}

/// Spawns a child process and reaps it on a detached background thread once it
/// exits so long-lived parent processes (such as the tray) never leave zombies.
#[cfg(any(unix, test))]
fn spawn_reaped(cmd: &mut std::process::Command) -> std::io::Result<u32> {
    let mut child = cmd.spawn()?;
    let pid = child.id();
    let _ = std::thread::Builder::new()
        .name("argbfy-reaper".into())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(pid)
}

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
            let mut cmd = std::process::Command::new(exe);
            cmd.arg("--minimized")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            let _ = spawn_reaped(&mut cmd);
        }
    }

    pub fn open_or_focus_window() {
        let sock = window_socket();
        if send(&sock, WindowCommand::Raise.as_wire()) {
            return;
        }
        if let Ok(exe) = std::env::current_exe() {
            let mut cmd = std::process::Command::new(exe);
            cmd.arg("--window");
            let _ = spawn_reaped(&mut cmd);
        }
    }

    pub fn open_check_updates() {
        let sock = window_socket();
        if send(&sock, WindowCommand::CheckUpdates.as_wire()) {
            return;
        }
        if let Ok(exe) = std::env::current_exe() {
            let mut cmd = std::process::Command::new(exe);
            cmd.args(["--window", "--check-updates"]);
            let _ = spawn_reaped(&mut cmd);
        }
    }

    pub fn claim_tray() -> Option<UnixListener> {
        let sock = tray_socket();
        if send(&sock, "ping") {
            return None;
        }
        bind(&sock)
    }

    pub fn claim_window(initial: WindowCommand) -> Option<Receiver<WindowCommand>> {
        let sock = window_socket();
        if send(&sock, initial.as_wire()) {
            return None;
        }
        let listener = bind(&sock)?;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut line = String::new();
                let mut reader = BufReader::new(&stream);
                let _ = reader.read_line(&mut line);
                if let Some(cmd) = WindowCommand::parse(&line) {
                    if tx.send(cmd).is_err() {
                        break;
                    }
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
pub fn claim_window(_initial: WindowCommand) -> Option<Receiver<WindowCommand>> {
    let (_tx, rx) = channel();
    Some(rx)
}

#[cfg(not(unix))]
pub fn cleanup_window_socket() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_command_wire_roundtrip() {
        assert_eq!(WindowCommand::parse("raise"), Some(WindowCommand::Raise));
        assert_eq!(
            WindowCommand::parse("check-updates\n"),
            Some(WindowCommand::CheckUpdates)
        );
        assert_eq!(
            WindowCommand::parse(WindowCommand::Raise.as_wire()),
            Some(WindowCommand::Raise)
        );
        assert_eq!(
            WindowCommand::parse(WindowCommand::CheckUpdates.as_wire()),
            Some(WindowCommand::CheckUpdates)
        );
        assert_eq!(WindowCommand::parse("unknown"), None);
    }

    #[test]
    fn spawn_reaped_reaps_short_lived_child() {
        #[cfg(unix)]
        let mut cmd = std::process::Command::new("true");
        #[cfg(windows)]
        let mut cmd = {
            let mut c = std::process::Command::new("cmd");
            c.args(["/C", "exit", "0"]);
            c
        };
        let pid = spawn_reaped(&mut cmd).expect("spawn short-lived process");
        assert!(pid > 0);

        #[cfg(target_os = "linux")]
        {
            let proc_path = std::path::PathBuf::from(format!("/proc/{pid}"));
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while proc_path.exists() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(
                !proc_path.exists(),
                "child pid {pid} was not reaped (zombie left in /proc)"
            );
        }
    }
}
