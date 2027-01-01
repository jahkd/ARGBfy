//! `argbfy dynamic-lighting`: who controls the LEDs, Windows or ARGBfy.

use crate::Client;
use argbfy_core::config::AppConfig;
use argbfy_core::dynamic_lighting::DynamicLighting;
use argbfy_core::ipc::{try_request, DaemonRequest, DaemonResponse};

#[derive(clap::Subcommand)]
pub enum Action {
    /// Show the devices of Windows Dynamic Lighting and the setting of ARGBfy.
    Status,
    /// Let ARGBfy turn Dynamic Lighting off for the controllers that it uses (default).
    Take,
    /// Give the controllers back to Dynamic Lighting. ARGBfy does not take them again.
    Release {
        /// Do not save the setting. ARGBfy takes the controllers again with the next command.
        #[arg(long)]
        once: bool,
    },
}

pub fn run(client: &Client, action: &Action) -> Result<(), String> {
    let lighting = DynamicLighting::system().ok_or("This system has no Dynamic Lighting.")?;
    match action {
        Action::Status => status(&lighting),
        Action::Take => {
            save_setting(true)?;
            reload(client)?;
            println!("ARGBfy controls its devices. Dynamic Lighting is off for them when ARGBfy sends lighting.");
            Ok(())
        }
        Action::Release { once } => {
            if !once {
                // The daemon must know the setting first. If not, it takes the devices again.
                save_setting(false)?;
                if let Err(e) = reload(client) {
                    eprintln!("warning: the daemon did not read the new setting: {e}");
                }
            }
            let count = lighting.release().map_err(|e| e.to_string())?;
            println!("Dynamic Lighting controls {count} device(s) again.");
            Ok(())
        }
    }
}

fn status(lighting: &DynamicLighting) -> Result<(), String> {
    let allowed = AppConfig::load().take_dynamic_lighting;
    println!(
        "ARGBfy takes its controllers from Dynamic Lighting: {}",
        if allowed { "yes" } else { "no" }
    );
    for d in lighting.switches().map_err(|e| e.to_string())? {
        println!(
            "{}: {}{}",
            d.device,
            if d.on { "on" } else { "off" },
            if d.taken { " (changed by ARGBfy)" } else { "" }
        );
    }
    Ok(())
}

fn save_setting(take: bool) -> Result<(), String> {
    let mut config = AppConfig::load();
    if config.take_dynamic_lighting == take {
        return Ok(());
    }
    config.take_dynamic_lighting = take;
    config.save().map_err(|e| e.to_string())
}

/// Tell the daemon to read the setting. Without a daemon there is nothing to do.
/// `--direct` has no effect here, because a daemon with the old setting takes the
/// devices again.
fn reload(client: &Client) -> Result<(), String> {
    let response = try_request(&client.socket, &DaemonRequest::ReloadDevices);
    match response.map_err(|e| format!("The daemon does not answer: {e}"))? {
        Some(DaemonResponse::Error { message }) => Err(message),
        Some(DaemonResponse::Ok { warnings, .. }) => {
            for w in warnings {
                eprintln!("warning: {w}");
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
