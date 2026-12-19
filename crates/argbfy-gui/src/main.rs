//! ARGBfy desktop utility and GNOME top-bar status icon.
//!
//! - argbfy-gui --minimized : lightweight tray loop (no window / GPU)
//! - argbfy-gui [--window]  : open or focus the desktop window (single instance)
//!   and make sure the tray icon is running.

mod backend;
mod icons;
mod instance;
mod tray;
mod ui;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "ARGBfy desktop utility\n\nUsage: argbfy-gui [--minimized | --window]\n\n  --minimized   run only the top-bar status icon\n  --window      open the desktop window (default) and keep the tray icon running"
        );
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("argbfy-gui {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let minimized = args.iter().any(|a| a == "--minimized" || a == "--tray");
    if minimized {
        if let Err(e) = tray::run_tray() {
            eprintln!("argbfy-gui: {e}");
            std::process::exit(1);
        }
        return;
    }

    instance::ensure_tray_running();
    let Some(raise_rx) = instance::claim_window() else {
        // Another window is running and has been asked to raise itself.
        return;
    };
    let result = ui::run_window(raise_rx);
    instance::cleanup_window_socket();
    if let Err(e) = result {
        eprintln!("argbfy-gui: {e}");
        std::process::exit(1);
    }
}
