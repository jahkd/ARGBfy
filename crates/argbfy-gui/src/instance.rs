//! Single-instance helpers for the tray and window processes.
//!
//! On Unix, each role owns a Unix domain socket in $XDG_RUNTIME_DIR.
//! On Windows, the window owns a loopback TCP port. The port is the lock and the
//! channel for commands from a second launch.

use std::sync::mpsc::{channel, Receiver};

/// Commands sent from the tray or a secondary launch to the running GUI window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCommand {
    Raise,
    CheckUpdates,
}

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
        argbfy_core::config::AppConfig::runtime_dir()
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
        start_gui(&["--minimized"], true);
    }

    /// Start this program again with the given arguments.
    fn start_gui(args: &[&str], quiet: bool) {
        let result = crate::system::gui_exe_path().and_then(|exe| {
            let mut cmd = std::process::Command::new(&exe);
            cmd.args(args);
            if quiet {
                cmd.stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
            }
            spawn_reaped(&mut cmd)
                .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", exe.display())))
        });
        if let Err(e) = result {
            eprintln!("argbfy-gui: cannot start {}: {e}", args.join(" "));
        }
    }

    pub fn open_or_focus_window() {
        if !send(&window_socket(), WindowCommand::Raise.as_wire()) {
            start_gui(&["--window"], false);
        }
    }

    pub fn open_check_updates() {
        if !send(&window_socket(), WindowCommand::CheckUpdates.as_wire()) {
            start_gui(&["--window", "--check-updates"], false);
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

/// Single-instance lock on a loopback TCP port. Only one process can bind it.
#[cfg(any(not(unix), test))]
mod tcp_lock {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::time::Duration;

    const TIMEOUT: Duration = Duration::from_secs(2);
    const MAX_LINE: u64 = 1024;
    const ACK: &str = "argbfy-window-ok";

    fn read_line(stream: &TcpStream) -> String {
        let _ = stream.set_read_timeout(Some(TIMEOUT));
        let _ = stream.set_write_timeout(Some(TIMEOUT));
        let mut line = String::new();
        let _ = BufReader::new(stream.take(MAX_LINE)).read_line(&mut line);
        line.trim_end().to_string()
    }

    /// Ask the window of the same user to run `command`. All users share the
    /// loopback ports, so the request contains the user name.
    fn ask(addr: SocketAddr, user: &str, command: WindowCommand) -> bool {
        let Ok(mut stream) = TcpStream::connect_timeout(&addr, TIMEOUT) else {
            return false;
        };
        let _ = stream.set_write_timeout(Some(TIMEOUT));
        writeln!(stream, "{} {user}", command.as_wire()).is_ok() && read_line(&stream) == ACK
    }

    /// Returns None when a window of this user runs and accepted the command.
    pub fn claim(
        addr: SocketAddr,
        user: &str,
        initial: WindowCommand,
    ) -> Option<Receiver<WindowCommand>> {
        claim_with(TcpListener::bind(addr), addr, user, initial)
    }

    /// `listener` is the result of the attempt to get the port.
    pub fn claim_with(
        listener: std::io::Result<TcpListener>,
        addr: SocketAddr,
        user: &str,
        initial: WindowCommand,
    ) -> Option<Receiver<WindowCommand>> {
        let (tx, rx) = channel();
        let Ok(listener) = listener else {
            if ask(addr, user, initial) {
                return None;
            }
            // A different program or user has the port. Open a window.
            return Some(rx);
        };
        let user = user.to_string();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let line = read_line(&stream);
                let Some((command, sender)) = line.split_once(' ') else {
                    continue;
                };
                if sender != user {
                    continue;
                }
                if let Some(command) = WindowCommand::parse(command) {
                    if tx.send(command).is_err() {
                        break;
                    }
                    let _ = writeln!(stream, "{ACK}");
                }
            }
        });
        Some(rx)
    }
}

/// Loopback port of the window. The daemon uses 47391.
#[cfg(not(unix))]
const WINDOW_TCP_PORT: u16 = 47392;

#[cfg(not(unix))]
pub fn claim_window(initial: WindowCommand) -> Option<Receiver<WindowCommand>> {
    let user = std::env::var("USERNAME").unwrap_or_default();
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], WINDOW_TCP_PORT));
    tcp_lock::claim(addr, &user, initial)
}

#[cfg(not(unix))]
pub fn cleanup_window_socket() {}

#[cfg(windows)]
mod windows_impl {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    /// Keeps the tray lock of this login session until the process ends.
    pub struct TrayLock(HANDLE);

    impl Drop for TrayLock {
        fn drop(&mut self) {
            // SAFETY: this structure owns the handle.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// Returns None when a tray icon runs in this login session.
    pub fn claim_tray() -> Option<TrayLock> {
        claim(r"Local\ARGBfyTray")
    }

    pub(super) fn claim(name: &str) -> Option<TrayLock> {
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: `name` ends with a zero and stays valid during the call.
        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            let exists = GetLastError() == ERROR_ALREADY_EXISTS;
            if handle.is_null() {
                return None;
            }
            let lock = TrayLock(handle);
            (!exists).then_some(lock)
        }
    }

    /// Start this program again with the given arguments.
    fn start_gui(args: &[&str]) {
        let started = crate::system::gui_exe_path().and_then(|exe| {
            std::process::Command::new(exe)
                .args(args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
        });
        if let Err(e) = started {
            eprintln!("argbfy-gui: cannot start {}: {e}", args.join(" "));
        }
    }

    pub fn ensure_tray_running() {
        // Release the lock before the start, so the new process can get it.
        let absent = claim_tray().is_some();
        if absent {
            start_gui(&["--minimized"]);
        }
    }

    /// The new process moves an open window to the front and then stops.
    pub fn open_or_focus_window() {
        start_gui(&["--window"]);
    }

    pub fn open_check_updates() {
        start_gui(&["--window", "--check-updates"]);
    }
}

#[cfg(windows)]
pub use windows_impl::*;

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
    fn tcp_lock_permits_one_window_for_each_user() {
        use std::time::Duration;
        // Keep the port open. Another process could get it after a release.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let first =
            tcp_lock::claim_with(Ok(listener), addr, "ann lee", WindowCommand::Raise).unwrap();
        assert!(first.try_recv().is_err(), "the first launch sends nothing");
        assert!(tcp_lock::claim(addr, "ann lee", WindowCommand::CheckUpdates).is_none());
        assert_eq!(
            first.recv_timeout(Duration::from_secs(5)),
            Ok(WindowCommand::CheckUpdates)
        );
        assert!(tcp_lock::claim(addr, "bob", WindowCommand::Raise).is_some());
        assert!(first.try_recv().is_err());
    }

    #[cfg(windows)]
    #[test]
    fn tray_lock_permits_one_icon() {
        let name = format!(r"Local\ARGBfyTest{}", std::process::id());
        let first = windows_impl::claim(&name);
        assert!(first.is_some());
        assert!(windows_impl::claim(&name).is_none());
        drop(first);
        assert!(windows_impl::claim(&name).is_some());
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
