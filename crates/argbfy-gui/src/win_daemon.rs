//! Windows: start the ARGBfy daemon at login.
//!
//! Windows has no systemd. The startup entry of the installer runs
//! `argbfy-gui --minimized`. That call starts `argbfy.exe daemon` in the
//! background and shows the tray icon. The daemon applies the startup profile at
//! login. Its hotplug watcher applies it again after a resume or a USB reconnect.

use argbfy_core::ipc::daemon_present;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Longest wait for the socket of a new daemon.
const START_TIMEOUT: Duration = Duration::from_secs(5);

/// Process creation flag: no console window for a console program.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn cli_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let cli = exe.parent()?.join("argbfy.exe");
    cli.exists().then_some(cli)
}

/// Start the daemon if no daemon runs, and wait until it owns the port. Without
/// the wait, the window opens the hardware at the same time as the daemon.
/// Returns an error message for the log.
pub fn ensure_daemon_running() -> Result<(), String> {
    if daemon_present() {
        return Ok(());
    }
    let cli = cli_path().ok_or("argbfy.exe is not in the same folder as argbfy-gui.exe")?;
    std::process::Command::new(cli)
        .arg("daemon")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start argbfy.exe daemon: {e}"))?;
    let start = Instant::now();
    while !daemon_present() {
        if start.elapsed() >= START_TIMEOUT {
            return Err("argbfy.exe daemon does not accept connections".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Run `argbfy.exe` without a console window. An error contains its message.
pub fn run_cli(args: &[&str]) -> Result<(), String> {
    let cli = cli_path().ok_or("argbfy.exe is not in the same folder as argbfy-gui.exe")?;
    let output = std::process::Command::new(cli)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("cannot start argbfy.exe: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
}
