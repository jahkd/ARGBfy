//! ARGBfy CLI & local Unix socket daemon.

use argbfy_core::color::{scale_colors, LuminosityCurve, Rgb};
use argbfy_core::config::AppConfig;
use argbfy_core::controller::{DeviceSnapshot, RgbController};
use argbfy_core::drivers::DriverRegistry;
use argbfy_core::ipc::{send_request, DaemonRequest, DaemonResponse};
use argbfy_core::profile::{
    find_profile, group_profiles, init_profiles, list_profiles, save_profile_to, ProfileCategory,
    ProfileEffect,
};
use argbfy_core::transport::HidApiTransport;
use argbfy_core::updater::{check_for_updates, install_update, UpdateCheckOutcome};
use clap::{Parser, Subcommand};
use std::io::{BufRead, BufReader, Write};
#[cfg(not(unix))]
use std::net::TcpListener;
#[cfg(unix)]
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(
    name = "argbfy",
    version,
    about = "Multi-vendor RGB/ARGB controller for Linux and Windows"
)]
struct Cli {
    /// Bypass a running argbfy daemon and open HID devices directly.
    #[arg(long, global = true)]
    direct: bool,

    /// Custom Unix domain socket path for daemon communication.
    #[arg(long, global = true)]
    socket: Option<PathBuf>,

    /// Additional WLED HTTP endpoint (e.g. 192.168.1.50 or http://wled.local).
    #[arg(long = "wled", global = true)]
    wled_hosts: Vec<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Detect and list all connected RGB/ARGB controllers.
    List {
        /// Output machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show detailed zones, modes, and firmware info for one controller.
    Info {
        /// Controller index from 'argbfy list'.
        device: usize,
    },
    /// Apply a saved or built-in profile with optional luminosity scaling.
    Apply {
        /// Profile name (e.g. "Dark Zero", cyberpunk, motherboard-default).
        profile: String,
        /// Luminosity percentage (0-100).
        #[arg(short, long, value_parser = clap::value_parser!(u8).range(0..=100))]
        luminosity: Option<u8>,
        /// Use linear RGB scaling instead of perceptual gamma 2.2.
        #[arg(long)]
        linear: bool,
        /// Target a single controller index (default: all controllers).
        #[arg(short, long)]
        device: Option<usize>,
    },
    /// Scale a profile to a specific luminosity (0-100%) and optionally save it as a new profile.
    Lum {
        /// Source profile name.
        profile: String,
        /// Target luminosity percentage (0-100).
        #[arg(value_parser = clap::value_parser!(u8).range(0..=100))]
        percent: u8,
        /// Use linear RGB scaling instead of perceptual gamma 2.2.
        #[arg(long)]
        linear: bool,
        /// Save the luminosity-scaled profile under a new name.
        #[arg(long)]
        save: Option<String>,
        /// Target a single controller index (default: all controllers).
        #[arg(short, long)]
        device: Option<usize>,
    },
    /// Set a solid hex color (#RRGGBB) with optional luminosity scaling.
    Color {
        /// Hex color, e.g. "#FF00AA" or "00D4FF".
        hex: String,
        /// Luminosity percentage (0-100).
        #[arg(short, long, default_value_t = 100, value_parser = clap::value_parser!(u8).range(0..=100))]
        luminosity: u8,
        /// Use linear RGB scaling instead of perceptual gamma 2.2.
        #[arg(long)]
        linear: bool,
        /// Target a single controller index (default: all controllers).
        #[arg(short, long)]
        device: Option<usize>,
        /// Target a single zone index on the device.
        #[arg(short, long)]
        zone: Option<usize>,
    },
    /// Switch controller(s) to a native hardware effect mode (e.g. Rainbow, Breathing, Spectrum Cycle).
    Mode {
        /// Hardware mode name (case-insensitive).
        mode: String,
        /// Optional hex color for color-capable modes (e.g. Breathing).
        #[arg(short, long)]
        color: Option<String>,
        /// Luminosity percentage (0-100).
        #[arg(short, long, value_parser = clap::value_parser!(u8).range(0..=100))]
        luminosity: Option<u8>,
        /// Target a single controller index (default: all controllers).
        #[arg(short, long)]
        device: Option<usize>,
    },
    /// Manage controller zones (e.g. resize ARGB headers).
    Zone {
        #[command(subcommand)]
        action: ZoneAction,
    },
    /// Manage lighting profiles.
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
    /// List profiles grouped by category (same as 'argbfy profile list').
    Profiles {
        /// Show only one category (e.g. essentials, solids, ambient, neon, nature, hardware, custom).
        #[arg(short, long)]
        category: Option<String>,
    },
    /// Run the local daemon that holds HID handles for CLI, GUI, and tray clients.
    Daemon {
        /// Apply this profile automatically on daemon startup.
        #[arg(short, long)]
        profile: Option<String>,
    },
    /// List all supported vendors, protocols, and USB VID:PIDs.
    Drivers,
    /// Print Linux udev rules (/etc/udev/rules.d/60-argbfy.rules) for all supported controllers.
    Udev,
    /// Print a systemd user service unit for 'argbfy daemon'.
    Systemd,
    /// Show ARGBfy version, git commit hash, and build date.
    Version,
    /// Check GitHub Releases and interactively upgrade ARGBfy binaries.
    Upgrade {
        /// Only check whether a newer release is available without downloading.
        #[arg(long)]
        check: bool,
        /// Skip the interactive confirmation prompt and install immediately.
        #[arg(short = 'y', long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum ZoneAction {
    /// Resize a configurable zone (e.g. ARGB header) and persist it to config.toml.
    Resize {
        /// Controller index.
        device: usize,
        /// Zone index.
        zone: usize,
        /// LED count.
        count: usize,
    },
}

#[derive(Subcommand)]
enum ProfileAction {
    /// List all available profiles (saved + built-in), grouped by category.
    List {
        /// Show only one category (e.g. essentials, solids, ambient, neon, nature, hardware, custom).
        #[arg(short, long)]
        category: Option<String>,
    },
    /// Install missing built-in profiles into ~/.config/argbfy/profiles/ and backfill categories.
    Init {
        /// Bake a default luminosity percentage (0-100) into generated profiles.
        #[arg(short, long, default_value_t = 100, value_parser = clap::value_parser!(u8).range(0..=100))]
        luminosity: u8,
        /// Use linear scaling when luminosity < 100.
        #[arg(long)]
        linear: bool,
        /// Overwrite existing profile JSON files.
        #[arg(short, long)]
        force: bool,
    },
    /// Show JSON definition for a profile.
    Show {
        /// Profile name.
        name: String,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("argbfy: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), String> {
    let socket_path = cli
        .socket
        .clone()
        .unwrap_or_else(AppConfig::default_socket_path);
    let mut config = AppConfig::load();
    for host in &cli.wled_hosts {
        if !config.wled_endpoints.contains(host) {
            config.wled_endpoints.push(host.clone());
        }
    }

    match cli.command {
        Command::Drivers => {
            let registry = DriverRegistry::new();
            for desc in registry.descriptors() {
                println!("{} [{}]: {}", desc.vendor, desc.id, desc.protocol);
                if desc.devices.is_empty() {
                    println!("  (dynamic / configured / opt-in transport)");
                } else {
                    for d in &desc.devices {
                        println!("  {:04x}:{:04x}  {}", d.vendor_id, d.product_id, d.model);
                    }
                }
            }
            Ok(())
        }
        Command::Version => {
            println!(
                "argbfy {} (commit {}, built {})",
                env!("CARGO_PKG_VERSION"),
                env!("ARGBFY_GIT_SHORT"),
                env!("ARGBFY_BUILD_DATE")
            );
            println!("Full commit: {}", env!("ARGBFY_GIT_HASH"));
            println!("Repository:  https://github.com/jahkd/ARGBfy");
            Ok(())
        }
        Command::Upgrade { check, yes } => run_upgrade(check, yes),
        Command::Udev => {
            let registry = DriverRegistry::new();
            print!("{}", registry.generate_udev_rules());
            Ok(())
        }
        Command::Systemd => {
            let bin = std::env::current_exe()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "%h/.local/bin/argbfy".to_string());
            println!(
                "[Unit]\n\
                 Description=ARGBfy local RGB/ARGB controller daemon\n\
                 After=graphical-session.target\n\n\
                 [Service]\n\
                 Type=simple\n\
                 ExecStart={bin} daemon --profile \"Dark Zero\"\n\
                 Restart=on-failure\n\
                 RestartSec=2\n\n\
                 [Install]\n\
                 WantedBy=default.target"
            );
            Ok(())
        }
        Command::Profile { action } => handle_profile_cmd(action),
        Command::Profiles { category } => list_profiles_grouped(category.as_deref()),
        Command::Daemon { profile } => run_daemon(&socket_path, &config, profile.as_deref()),
        Command::List { json } => {
            if !cli.direct {
                if let Ok(DaemonResponse::Devices { devices }) =
                    send_request(&socket_path, &DaemonRequest::List)
                {
                    print_device_list(&devices, json);
                    return Ok(());
                }
            }
            let ctrls = detect_direct(&config)?;
            let snaps: Vec<DeviceSnapshot> = ctrls
                .iter()
                .enumerate()
                .map(|(i, c)| c.snapshot(i))
                .collect();
            print_device_list(&snaps, json);
            Ok(())
        }
        Command::Info { device } => {
            let snaps = if !cli.direct {
                if let Ok(DaemonResponse::Devices { devices }) =
                    send_request(&socket_path, &DaemonRequest::List)
                {
                    devices
                } else {
                    detect_snapshots(&config)?
                }
            } else {
                detect_snapshots(&config)?
            };
            let snap = snaps.get(device).ok_or_else(|| {
                format!("device index {device} not found ({} detected)", snaps.len())
            })?;
            print_device_detail(snap);
            Ok(())
        }
        Command::Apply {
            profile,
            luminosity,
            linear,
            device,
        } => {
            let curve = if linear {
                LuminosityCurve::Linear
            } else {
                config.luminosity_curve
            };
            if !cli.direct {
                let req = DaemonRequest::ApplyProfile {
                    profile: profile.clone(),
                    luminosity,
                    curve,
                    device,
                    zone: None,
                };
                if let Ok(resp) = send_request(&socket_path, &req) {
                    return print_daemon_result(resp);
                }
            }
            let mut ctrls = detect_direct(&config)?;
            let (msg, warnings) =
                apply_profile_to_controllers(&mut ctrls, &profile, luminosity, curve, device)?;
            for w in warnings {
                eprintln!("warning: {w}");
            }
            println!("{msg}");
            Ok(())
        }
        Command::Lum {
            profile,
            percent,
            linear,
            save,
            device,
        } => {
            let curve = if linear {
                LuminosityCurve::Linear
            } else {
                config.luminosity_curve
            };
            let prof =
                find_profile(&profile).ok_or_else(|| format!("profile '{profile}' not found"))?;
            if let Some(new_name) = save {
                let scaled = prof.scaled(percent, curve, Some(new_name.clone()));
                let path = save_profile_to(&AppConfig::profiles_dir(), &scaled)
                    .map_err(|e| e.to_string())?;
                println!(
                    "Saved scaled profile '{new_name}' ({percent}%) to {}",
                    path.display()
                );
            }
            if !cli.direct {
                let req = DaemonRequest::ApplyProfile {
                    profile: profile.clone(),
                    luminosity: Some(percent),
                    curve,
                    device,
                    zone: None,
                };
                if let Ok(resp) = send_request(&socket_path, &req) {
                    return print_daemon_result(resp);
                }
            }
            let mut ctrls = detect_direct(&config)?;
            let (msg, warnings) =
                apply_profile_to_controllers(&mut ctrls, &profile, Some(percent), curve, device)?;
            for w in warnings {
                eprintln!("warning: {w}");
            }
            println!("{msg}");
            Ok(())
        }
        Command::Color {
            hex,
            luminosity,
            linear,
            device,
            zone,
        } => {
            let color: Rgb = hex.parse().map_err(|e| format!("{e}"))?;
            let curve = if linear {
                LuminosityCurve::Linear
            } else {
                config.luminosity_curve
            };
            if !cli.direct {
                let req = DaemonRequest::SetColor {
                    color,
                    luminosity,
                    curve,
                    device,
                    zone,
                };
                if let Ok(resp) = send_request(&socket_path, &req) {
                    return print_daemon_result(resp);
                }
            }
            let mut ctrls = detect_direct(&config)?;
            let msg =
                apply_color_to_controllers(&mut ctrls, color, luminosity, curve, device, zone)?;
            println!("{msg}");
            Ok(())
        }
        Command::Mode {
            mode,
            color,
            luminosity,
            device,
        } => {
            let parsed_color = match color {
                Some(h) => Some(h.parse::<Rgb>().map_err(|e| format!("{e}"))?),
                None => None,
            };
            if !cli.direct {
                let req = DaemonRequest::SetMode {
                    mode: mode.clone(),
                    color: parsed_color,
                    luminosity,
                    device,
                };
                if let Ok(resp) = send_request(&socket_path, &req) {
                    return print_daemon_result(resp);
                }
            }
            let mut ctrls = detect_direct(&config)?;
            let (msg, warnings) = apply_mode_to_controllers(
                &mut ctrls,
                &mode,
                parsed_color,
                luminosity,
                config.luminosity_curve,
                device,
            )?;
            println!("{msg}");
            for w in warnings {
                eprintln!("warning: {w}");
            }
            Ok(())
        }
        Command::Zone { action } => match action {
            ZoneAction::Resize {
                device,
                zone,
                count,
            } => {
                if !cli.direct {
                    let req = DaemonRequest::ResizeZone {
                        device,
                        zone,
                        size: count,
                    };
                    if let Ok(resp) = send_request(&socket_path, &req) {
                        return print_daemon_result(resp);
                    }
                }
                let mut ctrls = detect_direct(&config)?;
                let msg = resize_and_persist(&mut ctrls, &mut config, device, zone, count)?;
                println!("{msg}");
                Ok(())
            }
        },
    }
}

fn list_profiles_grouped(category: Option<&str>) -> Result<(), String> {
    let filter = match category {
        Some(c) => Some(ProfileCategory::parse(c).ok_or_else(|| {
            let names: Vec<&str> = ProfileCategory::ALL.iter().map(|c| c.id()).collect();
            format!(
                "unknown category '{c}' (expected one of: {})",
                names.join(", ")
            )
        })?),
        None => None,
    };
    let profiles = list_profiles();
    let mut shown = 0usize;
    for (cat, items) in group_profiles(&profiles) {
        if filter.is_some_and(|f| f != cat) {
            continue;
        }
        if shown > 0 {
            println!();
        }
        println!("{} ({})", cat.label(), items.len());
        println!("  {:<22} {:<10} DESCRIPTION", "NAME", "LUM-ABLE");
        for p in items {
            let lum = if p.supports_software_luminosity() {
                "yes"
            } else {
                "hw-only"
            };
            println!("  {:<22} {:<10} {}", p.name, lum, p.description);
            shown += 1;
        }
    }
    if shown == 0 {
        println!("No profiles in this category.");
    }
    Ok(())
}

fn handle_profile_cmd(action: ProfileAction) -> Result<(), String> {
    match action {
        ProfileAction::List { category } => list_profiles_grouped(category.as_deref()),
        ProfileAction::Init {
            luminosity,
            linear,
            force,
        } => {
            let curve = if linear {
                LuminosityCurve::Linear
            } else {
                LuminosityCurve::Perceptual
            };
            let n = init_profiles(luminosity, curve, force).map_err(|e| e.to_string())?;
            println!(
                "Initialized {n} profile(s) in {} (luminosity={luminosity}%)",
                AppConfig::profiles_dir().display()
            );
            Ok(())
        }
        ProfileAction::Show { name } => {
            let prof = find_profile(&name).ok_or_else(|| format!("profile '{name}' not found"))?;
            let json = serde_json::to_string_pretty(&prof).map_err(|e| e.to_string())?;
            println!("{json}");
            Ok(())
        }
    }
}

fn detect_direct(config: &AppConfig) -> Result<Vec<Box<dyn RgbController>>, String> {
    let transport = HidApiTransport::new().map_err(|e| e.to_string())?;
    let registry = DriverRegistry::new();
    Ok(registry.detect_all(&transport, config))
}

fn detect_snapshots(config: &AppConfig) -> Result<Vec<DeviceSnapshot>, String> {
    let ctrls = detect_direct(config)?;
    Ok(ctrls
        .iter()
        .enumerate()
        .map(|(i, c)| c.snapshot(i))
        .collect())
}

fn target_indices(len: usize, device: Option<usize>) -> Result<Vec<usize>, String> {
    if len == 0 {
        return Err("no supported RGB/ARGB controllers detected".to_string());
    }
    match device {
        Some(idx) if idx < len => Ok(vec![idx]),
        Some(idx) => Err(format!("device index {idx} out of range (0..{len})")),
        None => Ok((0..len).collect()),
    }
}

fn apply_profile_to_controllers(
    ctrls: &mut [Box<dyn RgbController>],
    profile_name: &str,
    luminosity: Option<u8>,
    curve: LuminosityCurve,
    device: Option<usize>,
) -> Result<(String, Vec<String>), String> {
    let prof =
        find_profile(profile_name).ok_or_else(|| format!("profile '{profile_name}' not found"))?;
    let indices = target_indices(ctrls.len(), device)?;
    let mut warnings = Vec::new();
    for idx in &indices {
        if let Some(w) = prof
            .apply(ctrls[*idx].as_mut(), luminosity, curve)
            .map_err(|e| e.to_string())?
        {
            warnings.push(w);
        }
    }
    let lum_label = luminosity
        .map(|l| format!(" at {l}% luminosity"))
        .unwrap_or_default();
    let kind = match prof.effect {
        ProfileEffect::Solid { .. } => "solid",
        ProfileEffect::Gradient { .. } => "gradient",
        ProfileEffect::HardwareMode { .. } => "hardware mode",
    };
    Ok((
        format!(
            "Applied profile '{}' ({kind}){lum_label} to {} device(s)",
            prof.name,
            indices.len()
        ),
        warnings,
    ))
}

fn apply_color_to_controllers(
    ctrls: &mut [Box<dyn RgbController>],
    color: Rgb,
    luminosity: u8,
    curve: LuminosityCurve,
    device: Option<usize>,
    zone: Option<usize>,
) -> Result<String, String> {
    let scaled = color.scale_luminosity(luminosity, curve);
    let indices = target_indices(ctrls.len(), device)?;
    for idx in &indices {
        let ctrl = ctrls[*idx].as_mut();
        if let Some(zi) = zone {
            let count = ctrl
                .zones()
                .get(zi)
                .ok_or_else(|| format!("invalid zone index {zi}"))?
                .leds_count;
            ctrl.set_zone_leds(zi, &vec![scaled; count])
                .map_err(|e| e.to_string())?;
        } else {
            let total = ctrl.total_leds();
            ctrl.set_all_leds(&vec![scaled; total])
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(format!(
        "Set color {color} (effective {scaled} at {luminosity}%) on {} device(s)",
        indices.len()
    ))
}

fn apply_mode_to_controllers(
    ctrls: &mut [Box<dyn RgbController>],
    mode_name: &str,
    color: Option<Rgb>,
    luminosity: Option<u8>,
    curve: LuminosityCurve,
    device: Option<usize>,
) -> Result<(String, Vec<String>), String> {
    let indices = target_indices(ctrls.len(), device)?;
    let scaled_color = match (color, luminosity) {
        (Some(c), Some(l)) => Some(c.scale_luminosity(l, curve)),
        (c, _) => c,
    };
    let mut warnings = Vec::new();
    for idx in &indices {
        let ctrl = ctrls[*idx].as_mut();
        if luminosity == Some(0) {
            let total = ctrl.total_leds();
            ctrl.set_all_leds(&vec![Rgb::BLACK; total])
                .map_err(|e| e.to_string())?;
            continue;
        }
        let mode_idx = ctrl.find_mode(mode_name).ok_or_else(|| {
            format!(
                "mode '{}' not supported by '{}'",
                mode_name,
                ctrl.info().name
            )
        })?;
        let caps = ctrl.modes()[mode_idx].capabilities;
        if let Some(lum) = luminosity {
            if lum < 100
                && !caps.hardware_brightness
                && !(caps.mode_specific_color && scaled_color.is_some())
            {
                warnings.push(format!(
                    "'{}' hardware mode '{}' does not support luminosity scaling; use Direct Solid/Gradient for {}% dimming",
                    ctrl.info().name,
                    ctrl.modes()[mode_idx].name,
                    lum
                ));
            }
        }
        ctrl.set_mode(mode_idx, scaled_color, luminosity)
            .map_err(|e| e.to_string())?;
    }
    Ok((
        format!("Set mode '{mode_name}' on {} device(s)", indices.len()),
        warnings,
    ))
}

fn resize_and_persist(
    ctrls: &mut [Box<dyn RgbController>],
    config: &mut AppConfig,
    device: usize,
    zone: usize,
    count: usize,
) -> Result<String, String> {
    let ctrl = ctrls
        .get_mut(device)
        .ok_or_else(|| format!("device index {device} not found"))?;
    ctrl.resize_zone(zone, count).map_err(|e| e.to_string())?;
    let key = ctrl.info().config_key();
    let zcount = ctrl.zones().len();
    let zname = ctrl.zones()[zone].name.clone();
    config.set_zone_size(&key, zone, zcount, count);
    config.save().map_err(|e| e.to_string())?;
    Ok(format!(
        "Resized [{device}] {} zone {zone} ('{zname}') to {count} LEDs (saved to {})",
        ctrl.info().name,
        AppConfig::config_path().display()
    ))
}

fn apply_profile_to_zone(
    ctrls: &mut [Box<dyn RgbController>],
    profile_name: &str,
    luminosity: Option<u8>,
    curve: LuminosityCurve,
    device: usize,
    zone: usize,
) -> Result<(String, Vec<String>), String> {
    let prof =
        find_profile(profile_name).ok_or_else(|| format!("profile '{profile_name}' not found"))?;
    let ctrl = ctrls
        .get_mut(device)
        .ok_or_else(|| format!("device index {device} not found"))?;
    if zone >= ctrl.zones().len() {
        return Err(format!(
            "zone index {zone} out of range (device has {} zones)",
            ctrl.zones().len()
        ));
    }
    let mut warnings = Vec::new();
    if let Some(w) = prof
        .apply_to_zone(ctrl.as_mut(), zone, luminosity, curve)
        .map_err(|e| e.to_string())?
    {
        warnings.push(w);
    }
    Ok((
        format!(
            "Applied profile '{}' to [{}] {} zone {zone} ('{}')",
            prof.name,
            device,
            ctrl.info().name,
            ctrl.zones()[zone].name
        ),
        warnings,
    ))
}

#[allow(clippy::too_many_arguments)]
fn apply_gradient_to_controllers(
    ctrls: &mut [Box<dyn RgbController>],
    palette: &[Rgb],
    cycle_leds: usize,
    luminosity: u8,
    curve: LuminosityCurve,
    device: Option<usize>,
    zone: Option<usize>,
) -> Result<String, String> {
    use argbfy_core::color::scale_colors;
    use argbfy_core::profile::{apply_zone_gradient, Profile, ProfileCategory, ProfileEffect};
    if palette.is_empty() {
        return Err("gradient needs at least one color stop".to_string());
    }
    if let (Some(d), Some(z)) = (device, zone) {
        let ctrl = ctrls
            .get_mut(d)
            .ok_or_else(|| format!("device index {d} not found"))?;
        let scaled = scale_colors(palette, luminosity, curve);
        apply_zone_gradient(ctrl.as_mut(), z, &scaled, cycle_leds).map_err(|e| e.to_string())?;
        return Ok(format!(
            "Applied custom gradient ({} stops) at {luminosity}% luminosity to [{d}] zone {z}",
            palette.len()
        ));
    }
    let prof = Profile {
        name: "Custom gradient".to_string(),
        category: ProfileCategory::Custom,
        description: String::new(),
        effect: ProfileEffect::Gradient {
            palette: palette.to_vec(),
            cycle_leds,
        },
        luminosity: 100,
    };
    let indices = target_indices(ctrls.len(), device)?;
    for idx in &indices {
        prof.apply(ctrls[*idx].as_mut(), Some(luminosity), curve)
            .map_err(|e| e.to_string())?;
    }
    Ok(format!(
        "Applied custom gradient ({} stops) at {luminosity}% luminosity to {} device(s)",
        palette.len(),
        indices.len()
    ))
}

type SharedControllers = Arc<Mutex<Vec<Box<dyn RgbController>>>>;

/// Background software animation that renders a hardware effect in Direct mode
/// with luminosity scaling, for controllers whose hardware modes cannot dim.
struct SoftwareAnimator {
    generation: Arc<AtomicU64>,
    luminosity: Arc<AtomicU8>,
    linear_curve: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl SoftwareAnimator {
    fn new() -> Self {
        Self {
            generation: Arc::new(AtomicU64::new(0)),
            luminosity: Arc::new(AtomicU8::new(100)),
            linear_curve: Arc::new(AtomicBool::new(false)),
            handle: None,
        }
    }

    /// Update brightness of a running animation without restarting it.
    fn set_level(&self, luminosity: u8, curve: LuminosityCurve) {
        self.luminosity
            .store(luminosity.min(100), Ordering::Relaxed);
        self.linear_curve
            .store(curve == LuminosityCurve::Linear, Ordering::Relaxed);
    }

    /// Stop the animation thread and wait for its current frame to finish.
    fn stop(&mut self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }

    fn start(
        &mut self,
        ctrls: SharedControllers,
        targets: Vec<AnimTarget>,
        luminosity: u8,
        curve: LuminosityCurve,
    ) {
        self.stop();
        if targets.is_empty() {
            return;
        }
        self.set_level(luminosity, curve);
        let generation = self.generation.load(Ordering::SeqCst);
        let gen_flag = Arc::clone(&self.generation);
        let lum = Arc::clone(&self.luminosity);
        let linear = Arc::clone(&self.linear_curve);
        self.handle = std::thread::Builder::new()
            .name("argbfy-animator".into())
            .spawn(move || {
                let started = Instant::now();
                let mut cache = argbfy_core::animation::FrameCache::new();
                while gen_flag.load(Ordering::SeqCst) == generation {
                    let pct = lum.load(Ordering::Relaxed);
                    let curve = if linear.load(Ordering::Relaxed) {
                        LuminosityCurve::Linear
                    } else {
                        LuminosityCurve::Perceptual
                    };
                    let t = started.elapsed().as_secs_f64();
                    {
                        let mut guard = match ctrls.lock() {
                            Ok(g) => g,
                            Err(p) => p.into_inner(),
                        };
                        for target in &targets {
                            if gen_flag.load(Ordering::SeqCst) != generation {
                                break;
                            }
                            let Some(ctrl) = guard.get_mut(target.device) else {
                                continue;
                            };
                            let counts: Vec<usize> =
                                ctrl.zones().iter().map(|z| z.leds_count).collect();
                            for (zi, count) in counts.into_iter().enumerate() {
                                if target.zone.is_some_and(|z| z != zi) || count == 0 {
                                    continue;
                                }
                                let frame = argbfy_core::animation::render_frame(
                                    &target.mode,
                                    count,
                                    t,
                                    target.color,
                                );
                                let scaled = scale_colors(&frame, pct, curve);
                                if cache.has_changed(target.device, zi, &scaled) {
                                    match ctrl.set_zone_leds(zi, &scaled) {
                                        Ok(()) => cache.record(target.device, zi, scaled),
                                        Err(e) => {
                                            eprintln!("[daemon] animation frame failed: {e}");
                                        }
                                    }
                                }
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(
                        argbfy_core::animation::FRAME_INTERVAL_MS,
                    ));
                }
            })
            .ok();
    }
}

#[derive(Debug, Clone)]
struct AnimTarget {
    device: usize,
    zone: Option<usize>,
    mode: String,
    color: Option<Rgb>,
}

/// (mode, color, device, zone) of a hardware-effect lighting action.
type HardwareModeAction = (String, Option<Rgb>, Option<usize>, Option<usize>);

/// Hardware mode a lighting action leaves active, if it is a hardware effect.
fn hardware_mode_of(action: &LastAction) -> Option<HardwareModeAction> {
    match action {
        LastAction::Mode {
            mode,
            color,
            device,
        } => Some((mode.clone(), *color, *device, None)),
        LastAction::Profile {
            profile,
            device,
            zone,
        } => match find_profile(profile).map(|p| p.effect) {
            Some(ProfileEffect::HardwareMode { mode, color }) => {
                Some((mode, color, *device, *zone))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Controllers among the targets whose active hardware mode cannot be dimmed
/// by hardware and can be rendered in software.
fn software_dim_targets(
    ctrls: &[Box<dyn RgbController>],
    mode: &str,
    color: Option<Rgb>,
    device: Option<usize>,
    zone: Option<usize>,
) -> Vec<AnimTarget> {
    let mut out = Vec::new();
    for (i, ctrl) in ctrls.iter().enumerate() {
        if device.is_some_and(|d| d != i) {
            continue;
        }
        let Some(mi) = ctrl.find_mode(mode) else {
            continue;
        };
        let m = &ctrl.modes()[mi];
        if m.name.eq_ignore_ascii_case("off") || m.name.eq_ignore_ascii_case("direct") {
            continue;
        }
        let caps = m.capabilities;
        let color_dimmable = caps.mode_specific_color && color.is_some();
        if !caps.hardware_brightness
            && !color_dimmable
            && argbfy_core::animation::is_renderable(&m.name)
        {
            out.push(AnimTarget {
                device: i,
                zone,
                mode: m.name.clone(),
                color,
            });
        }
    }
    out
}

fn lock_ctrls(
    shared: &SharedControllers,
) -> std::sync::MutexGuard<'_, Vec<Box<dyn RgbController>>> {
    match shared.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

/// Last lighting command applied through the daemon, replayed by SetLuminosity.
#[derive(Debug, Clone)]
enum LastAction {
    Profile {
        profile: String,
        device: Option<usize>,
        zone: Option<usize>,
    },
    Color {
        color: Rgb,
        device: Option<usize>,
        zone: Option<usize>,
    },
    Gradient {
        palette: Vec<Rgb>,
        cycle_leds: usize,
        device: Option<usize>,
        zone: Option<usize>,
    },
    Mode {
        mode: String,
        color: Option<Rgb>,
        device: Option<usize>,
    },
}

fn run_daemon(
    socket_path: &Path,
    initial_config: &AppConfig,
    startup_profile: Option<&str>,
) -> Result<(), String> {
    #[cfg(unix)]
    if socket_path.exists() {
        #[cfg(unix)]
        let _ = std::fs::remove_file(socket_path);
    }
    let mut config = initial_config.clone();
    // Install newly added built-in profiles and backfill legacy categories.
    if let Err(e) = argbfy_core::profile::sync_builtin_profiles() {
        eprintln!("warning: could not sync built-in profiles: {e}");
    }
    let shared_ctrls: SharedControllers = Arc::new(Mutex::new(detect_direct(&config)?));
    let mut animator = SoftwareAnimator::new();
    if config.openrgb_sdk_server {
        match argbfy_core::openrgb_sdk::spawn_sdk_server(
            config.openrgb_sdk_port,
            shared_ctrls.clone(),
        ) {
            Ok(_) => println!(
                "[daemon] OpenRGB SDK server listening on 127.0.0.1:{}",
                config.openrgb_sdk_port
            ),
            Err(e) => eprintln!(
                "[daemon] OpenRGB SDK server failed on port {}: {e}",
                config.openrgb_sdk_port
            ),
        }
    }
    println!(
        "argbfy daemon starting on {} ({} controller(s) detected)",
        socket_path.display(),
        lock_ctrls(&shared_ctrls).len()
    );

    let startup_owned: Option<String> = startup_profile
        .map(|s| s.to_string())
        .or_else(|| config.startup_profile.clone());
    let startup_profile = startup_owned.as_deref();
    let mut active_profile: Option<String> = None;
    let mut active_luminosity: u8 = config.default_luminosity.min(100);
    let mut last_action: Option<LastAction> = startup_profile.map(|p| LastAction::Profile {
        profile: p.to_string(),
        device: None,
        zone: None,
    });

    if let Some(prof_name) = startup_profile {
        let mut ctrls_guard = lock_ctrls(&shared_ctrls);
        match apply_profile_to_controllers(
            &mut ctrls_guard[..],
            prof_name,
            Some(active_luminosity),
            config.luminosity_curve,
            None,
        ) {
            Ok((msg, _)) => {
                println!("[daemon] {msg}");
                active_profile = Some(prof_name.to_string());
            }
            Err(e) => eprintln!("[daemon] startup profile '{prof_name}' failed: {e}"),
        }
    }

    #[cfg(unix)]
    let listener = UnixListener::bind(socket_path).map_err(|e| e.to_string())?;
    #[cfg(not(unix))]
    let listener = TcpListener::bind(("127.0.0.1", argbfy_core::ipc::DEFAULT_TCP_PORT))
        .map_err(|e| e.to_string())?;
    if active_profile.is_some() {
        if let Some(action) = last_action.clone() {
            reconcile_animator(
                &mut animator,
                &shared_ctrls,
                Some(&action),
                active_luminosity,
                config.luminosity_curve,
            );
        }
    }

    for stream in listener.incoming() {
        let mut stream = match stream {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[daemon] accept error: {e}");
                continue;
            }
        };
        let mut line = String::new();
        {
            let mut reader = BufReader::new(&stream);
            if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                continue;
            }
        }
        let req: DaemonRequest = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                let _ = write_resp(
                    &mut stream,
                    &DaemonResponse::Error {
                        message: format!("invalid request: {e}"),
                    },
                );
                continue;
            }
        };

        let mut should_exit = false;
        let changes_lighting = !matches!(
            req,
            DaemonRequest::Ping | DaemonRequest::List | DaemonRequest::Status
        );
        // Brightness-only changes while software dimming runs are applied atomically
        // so the animation keeps running without a restart.
        let live_level_update = matches!(
            req,
            DaemonRequest::SetLuminosity { luminosity, .. }
                if animator.handle.is_some() && luminosity > 0 && luminosity < 100
        );
        if changes_lighting && !live_level_update {
            animator.stop();
        }
        let mut ctrls_guard = lock_ctrls(&shared_ctrls);
        let resp = match req {
            DaemonRequest::Ping => DaemonResponse::Pong {
                version: env!("CARGO_PKG_VERSION").to_string(),
                devices: ctrls_guard.len(),
            },
            DaemonRequest::List => DaemonResponse::Devices {
                devices: ctrls_guard
                    .iter()
                    .enumerate()
                    .map(|(i, c)| c.snapshot(i))
                    .collect(),
            },
            DaemonRequest::Status => DaemonResponse::State {
                version: env!("CARGO_PKG_VERSION").to_string(),
                devices: ctrls_guard
                    .iter()
                    .enumerate()
                    .map(|(i, c)| c.snapshot(i))
                    .collect(),
                active_profile: active_profile.clone(),
                luminosity: active_luminosity,
                curve: config.luminosity_curve,
            },
            DaemonRequest::ApplyProfile {
                profile,
                luminosity,
                curve,
                device,
                zone,
            } => {
                let is_dark_zero = profile.trim().eq_ignore_ascii_case("Dark Zero");
                // Stacked profiles inherit active_luminosity when caller omits luminosity,
                // while Dark Zero turns LEDs off without resetting the user's luminosity setting.
                let effective_lum = match luminosity {
                    Some(l) => Some(l.min(100)),
                    None if is_dark_zero => None,
                    None => Some(active_luminosity),
                };
                config.luminosity_curve = curve;
                let result = match (device, zone) {
                    (Some(d), Some(z)) => apply_profile_to_zone(
                        &mut ctrls_guard[..],
                        &profile,
                        effective_lum,
                        curve,
                        d,
                        z,
                    ),
                    _ => apply_profile_to_controllers(
                        &mut ctrls_guard[..],
                        &profile,
                        effective_lum,
                        curve,
                        device,
                    ),
                };
                match result {
                    Ok((message, warnings)) => {
                        active_profile = Some(profile.clone());
                        last_action = Some(LastAction::Profile {
                            profile: profile.clone(),
                            device,
                            zone,
                        });
                        if let Some(l) = luminosity {
                            if !is_dark_zero {
                                active_luminosity = l.min(100);
                            }
                        }
                        DaemonResponse::Ok { message, warnings }
                    }
                    Err(message) => DaemonResponse::Error { message },
                }
            }
            DaemonRequest::ApplyGradient {
                palette,
                cycle_leds,
                luminosity,
                curve,
                device,
                zone,
            } => match apply_gradient_to_controllers(
                &mut ctrls_guard[..],
                &palette,
                cycle_leds,
                luminosity,
                curve,
                device,
                zone,
            ) {
                Ok(message) => {
                    active_profile = Some("Custom gradient".to_string());
                    last_action = Some(LastAction::Gradient {
                        palette: palette.clone(),
                        cycle_leds,
                        device,
                        zone,
                    });
                    active_luminosity = luminosity.min(100);
                    DaemonResponse::Ok {
                        message,
                        warnings: Vec::new(),
                    }
                }
                Err(message) => DaemonResponse::Error { message },
            },
            DaemonRequest::SetLuminosity { luminosity, curve } if live_level_update => {
                let lum = luminosity.min(100);
                config.luminosity_curve = curve;
                animator.set_level(lum, curve);
                active_luminosity = lum;
                DaemonResponse::Ok {
                    message: format!("Luminosity set to {lum}% (software dimming)"),
                    warnings: Vec::new(),
                }
            }
            DaemonRequest::SetLuminosity { luminosity, curve } => {
                let lum = luminosity.min(100);
                config.luminosity_curve = curve;
                let result: Result<(String, Vec<String>), String> = match last_action.clone() {
                    Some(LastAction::Profile {
                        profile,
                        device,
                        zone,
                        ..
                    }) => match (device, zone) {
                        (Some(d), Some(z)) => apply_profile_to_zone(
                            &mut ctrls_guard[..],
                            &profile,
                            Some(lum),
                            curve,
                            d,
                            z,
                        ),
                        _ => apply_profile_to_controllers(
                            &mut ctrls_guard[..],
                            &profile,
                            Some(lum),
                            curve,
                            device,
                        ),
                    },
                    Some(LastAction::Color {
                        color,
                        device,
                        zone,
                        ..
                    }) => apply_color_to_controllers(
                        &mut ctrls_guard[..],
                        color,
                        lum,
                        curve,
                        device,
                        zone,
                    )
                    .map(|m| (m, Vec::new())),
                    Some(LastAction::Gradient {
                        palette,
                        cycle_leds,
                        device,
                        zone,
                        ..
                    }) => apply_gradient_to_controllers(
                        &mut ctrls_guard[..],
                        &palette,
                        cycle_leds,
                        lum,
                        curve,
                        device,
                        zone,
                    )
                    .map(|m| (m, Vec::new())),
                    Some(LastAction::Mode {
                        mode,
                        color,
                        device,
                    }) => apply_mode_to_controllers(
                        &mut ctrls_guard[..],
                        &mode,
                        color,
                        Some(lum),
                        curve,
                        device,
                    ),
                    None => {
                        let name = config
                            .startup_profile
                            .clone()
                            .unwrap_or_else(|| "Dark Zero".to_string());
                        apply_profile_to_controllers(
                            &mut ctrls_guard[..],
                            &name,
                            Some(lum),
                            curve,
                            None,
                        )
                    }
                };
                match result {
                    Ok((message, warnings)) => {
                        active_luminosity = lum;
                        DaemonResponse::Ok {
                            message: format!("Luminosity {lum}%: {message}"),
                            warnings,
                        }
                    }
                    Err(message) => DaemonResponse::Error { message },
                }
            }
            DaemonRequest::ReloadDevices => {
                config = AppConfig::load();
                drop(std::mem::take(&mut *ctrls_guard));
                match detect_direct(&config) {
                    Ok(fresh) => {
                        *ctrls_guard = fresh;
                        DaemonResponse::Ok {
                            message: format!("Reloaded {} controller(s)", ctrls_guard.len()),
                            warnings: Vec::new(),
                        }
                    }
                    Err(message) => DaemonResponse::Error { message },
                }
            }
            DaemonRequest::SetColor {
                color,
                luminosity,
                curve,
                device,
                zone,
            } => {
                match apply_color_to_controllers(
                    &mut ctrls_guard[..],
                    color,
                    luminosity,
                    curve,
                    device,
                    zone,
                ) {
                    Ok(message) => {
                        active_profile = Some(format!("Color {color}"));
                        last_action = Some(LastAction::Color {
                            color,
                            device,
                            zone,
                        });
                        active_luminosity = luminosity.min(100);
                        DaemonResponse::Ok {
                            message,
                            warnings: Vec::new(),
                        }
                    }
                    Err(message) => DaemonResponse::Error { message },
                }
            }
            DaemonRequest::SetMode {
                mode,
                color,
                luminosity,
                device,
            } => {
                let eff_lum = luminosity.or(Some(active_luminosity));
                match apply_mode_to_controllers(
                    &mut ctrls_guard[..],
                    &mode,
                    color,
                    eff_lum,
                    config.luminosity_curve,
                    device,
                ) {
                    Ok((message, warnings)) => {
                        active_profile = Some(format!("Mode {mode}"));
                        last_action = Some(LastAction::Mode {
                            mode: mode.clone(),
                            color,
                            device,
                        });
                        if let Some(l) = luminosity {
                            active_luminosity = l.min(100);
                        }
                        DaemonResponse::Ok { message, warnings }
                    }
                    Err(message) => DaemonResponse::Error { message },
                }
            }
            DaemonRequest::ResizeZone { device, zone, size } => {
                match resize_and_persist(&mut ctrls_guard[..], &mut config, device, zone, size) {
                    Ok(message) => DaemonResponse::Ok {
                        message,
                        warnings: Vec::new(),
                    },
                    Err(message) => DaemonResponse::Error { message },
                }
            }
            DaemonRequest::Shutdown => {
                should_exit = true;
                DaemonResponse::Ok {
                    message: "daemon shutting down".to_string(),
                    warnings: Vec::new(),
                }
            }
        };
        drop(ctrls_guard);
        if changes_lighting && !should_exit && !live_level_update {
            reconcile_animator(
                &mut animator,
                &shared_ctrls,
                last_action.as_ref(),
                active_luminosity,
                config.luminosity_curve,
            );
        }
        // Software dimming applies luminosity to hardware modes, so drop the
        // "cannot be applied" warnings in that case.
        let mut resp = resp;
        if animator.handle.is_some() {
            if let DaemonResponse::Ok { warnings, .. } = &mut resp {
                warnings.retain(|w| {
                    !w.contains("cannot be applied")
                        && !w.contains("does not support luminosity scaling")
                });
            }
        }
        let _ = write_resp(&mut stream, &resp);
        if should_exit {
            break;
        }
    }

    animator.stop();
    let _ = std::fs::remove_file(socket_path);
    Ok(())
}

/// Start, keep, or stop software dimming for the current lighting action.
fn reconcile_animator(
    animator: &mut SoftwareAnimator,
    shared: &SharedControllers,
    action: Option<&LastAction>,
    luminosity: u8,
    curve: LuminosityCurve,
) {
    let targets = match action.and_then(hardware_mode_of) {
        Some((mode, color, device, zone)) if luminosity > 0 && luminosity < 100 => {
            let guard = lock_ctrls(shared);
            software_dim_targets(&guard, &mode, color, device, zone)
        }
        _ => Vec::new(),
    };
    if targets.is_empty() {
        animator.stop();
    } else {
        animator.start(Arc::clone(shared), targets, luminosity, curve);
    }
}

fn write_resp(stream: &mut impl Write, resp: &DaemonResponse) -> std::io::Result<()> {
    let encoded = serde_json::to_string(resp)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    stream.write_all(encoded.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()
}

fn print_daemon_result(resp: DaemonResponse) -> Result<(), String> {
    match resp {
        DaemonResponse::Ok { message, warnings } => {
            for w in warnings {
                eprintln!("warning: {w}");
            }
            println!("{message}");
            Ok(())
        }
        DaemonResponse::Error { message } => Err(message),
        other => {
            println!("{other:?}");
            Ok(())
        }
    }
}

fn print_device_list(devices: &[DeviceSnapshot], json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(devices).unwrap_or_else(|_| "[]".into())
        );
        return;
    }
    if devices.is_empty() {
        println!("No supported RGB/ARGB controllers detected.");
        println!("Tip: run 'argbfy udev' to install Linux HID permissions or 'argbfy drivers' to view supported hardware.");
        return;
    }
    for d in devices {
        let fw = if d.info.firmware.is_empty() {
            "-".to_string()
        } else {
            d.info.firmware.clone()
        };
        println!(
            "[{}] {} ({:04x}:{:04x}) | driver={} | fw={} | zones={} | leds={} | {}",
            d.index,
            d.info.name,
            d.info.vendor_id,
            d.info.product_id,
            d.info.driver,
            fw,
            d.zones.len(),
            d.total_leds,
            d.info.location
        );
    }
}

fn print_device_detail(d: &DeviceSnapshot) {
    println!("[{}] {}", d.index, d.info.name);
    println!("  Vendor:      {}", d.info.vendor);
    println!("  Driver:      {}", d.info.driver);
    println!(
        "  VID:PID:     {:04x}:{:04x}",
        d.info.vendor_id, d.info.product_id
    );
    println!("  Firmware:    {}", d.info.firmware);
    println!("  Serial:      {}", d.info.serial);
    println!("  Location:    {}", d.info.location);
    println!("  Config key:  {}", d.info.config_key());
    println!("  Zones ({}):", d.zones.len());
    for (i, z) in d.zones.iter().enumerate() {
        println!(
            "    [{i}] {:<28} {:>3} LEDs (range {}..={})",
            z.name, z.leds_count, z.leds_min, z.leds_max
        );
    }
    println!("  Modes ({}):", d.modes.len());
    for (i, m) in d.modes.iter().enumerate() {
        let active = if i == d.active_mode { "*" } else { " " };
        println!("    {active} [{i}] {}", m.name);
    }
}

fn run_upgrade(check_only: bool, assume_yes: bool) -> Result<(), String> {
    println!(
        "Checking GitHub Releases for ARGBfy (current v{}, commit {})...",
        env!("CARGO_PKG_VERSION"),
        env!("ARGBFY_GIT_SHORT")
    );
    let outcome = check_for_updates().map_err(|e| e.to_string())?;
    match outcome {
        UpdateCheckOutcome::UpToDate { current, latest } => {
            println!("ARGBfy is already up to date (current v{current}, latest v{latest}).");
            Ok(())
        }
        UpdateCheckOutcome::UpdateAvailable(info) => {
            println!(
                "Update available: v{} -> v{} ({})",
                info.current_version, info.latest_version, info.release_url
            );
            if !info.release_notes.trim().is_empty() {
                let preview: String = info
                    .release_notes
                    .lines()
                    .take(12)
                    .collect::<Vec<_>>()
                    .join("\n");
                println!("\nRelease notes:\n{preview}\n");
            }
            if check_only {
                println!("Run 'argbfy upgrade' to download and install this release.");
                return Ok(());
            }
            if !assume_yes {
                print!("Download and install v{} now? [y/N]: ", info.latest_version);
                let _ = std::io::stdout().flush();
                let mut answer = String::new();
                std::io::stdin()
                    .read_line(&mut answer)
                    .map_err(|e| e.to_string())?;
                let ans = answer.trim().to_ascii_lowercase();
                if ans != "y" && ans != "yes" {
                    println!("Upgrade cancelled.");
                    return Ok(());
                }
            }
            println!("Downloading and installing v{}...", info.latest_version);
            let report = install_update(&info).map_err(|e| e.to_string())?;
            println!("Installed ARGBfy v{}:", report.installed_version);
            for bin in &report.installed_binaries {
                println!("  - {}", bin.display());
            }
            for note in &report.notes {
                println!("  * {note}");
            }
            Ok(())
        }
    }
}
