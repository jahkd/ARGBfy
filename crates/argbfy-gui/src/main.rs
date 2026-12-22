#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
//! ARGBfy desktop utility and Linux GNOME top-bar status icon.
//!
//! - argbfy-gui --minimized : tray loop on Linux (no window / GPU). On Windows
//!   it starts the daemon in the background and exits.
//! - argbfy-gui [--window]  : open or focus the desktop window (single instance)
//!   and make sure the tray icon is running on Linux.

mod backend;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod compat;
mod icons;
mod instance;
mod system;
#[cfg(target_os = "linux")]
mod tray;
mod ui;
#[cfg(target_os = "windows")]
mod win_daemon;
mod worker;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "ARGBfy desktop utility\n\nUsage: argbfy-gui [--minimized | --window]\n\n  --minimized   run only the top-bar status icon (Linux)\n  --window      open the desktop window (default)"
        );
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("argbfy-gui {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    #[cfg(target_os = "linux")]
    {
        let minimized = args.iter().any(|a| a == "--minimized" || a == "--tray");
        if minimized {
            if let Err(e) = tray::run_tray() {
                eprintln!("argbfy-gui: {e}");
                std::process::exit(1);
            }
            return;
        }
        instance::ensure_tray_running();
    }

    #[cfg(target_os = "windows")]
    {
        // Windows has no tray: --minimized (the login entry) only starts the
        // daemon, which applies the startup profile.
        let started = win_daemon::ensure_daemon_running();
        if args.iter().any(|a| a == "--minimized" || a == "--tray") {
            if let Err(e) = started {
                eprintln!("argbfy-gui: {e}");
                std::process::exit(1);
            }
            return;
        }
    }

    let check_updates = args.iter().any(|a| a == "--check-updates");
    let initial_cmd = if check_updates {
        instance::WindowCommand::CheckUpdates
    } else {
        instance::WindowCommand::Raise
    };
    let Some(cmd_rx) = instance::claim_window(initial_cmd) else {
        // Another window is running and has been asked to raise/check updates.
        return;
    };
    let result = ui::run_window(cmd_rx, check_updates);
    instance::cleanup_window_socket();
    if let Err(e) = result {
        eprintln!("argbfy-gui: {e}");
        std::process::exit(1);
    }
}
