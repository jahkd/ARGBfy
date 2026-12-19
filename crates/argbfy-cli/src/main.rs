//! ARGBfy CLI & local Unix socket daemon.

use argbfy_core::color::{LuminosityCurve, Rgb};
use argbfy_core::config::AppConfig;
use argbfy_core::controller::{DeviceSnapshot, RgbController};
use argbfy_core::drivers::DriverRegistry;
use argbfy_core::ipc::{send_request, DaemonRequest, DaemonResponse};
use argbfy_core::profile::{
    find_profile, init_profiles, list_profiles, save_profile_to, ProfileEffect,
};
use argbfy_core::transport::HidApiTransport;
use clap::{Parser, Subcommand};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "argbfy",
    version,
    about = "Standalone multi-vendor RGB/ARGB hardware controller with luminosity control and profiles"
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
    /// Run the local Unix socket daemon to hold HID handles cleanly across CLI calls.
    Daemon {
        /// Apply this profile automatically on daemon startup.
        #[arg(short, long)]
        profile: Option<String>,
    },
    /// List all supported vendors, protocols, and USB VID:PIDs.
    Drivers,
    /// Print Linux udev rules (/etc/udev/rules.d/60-argbfy.rules) for all supported controllers.
    Udev,
    /// Print a ready-to-use systemd user service unit for 'argbfy daemon'.
    Systemd,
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
    /// List all available profiles (saved + built-in).
    List,
    /// Write all 19 built-in profiles into ~/.config/argbfy/profiles/.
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
                println!("{} [{}] — {}", desc.vendor, desc.id, desc.protocol);
                if desc.devices.is_empty() {
                    println!("  (network/configured endpoints)");
                } else {
                    for d in &desc.devices {
                        println!("  {:04x}:{:04x}  {}", d.vendor_id, d.product_id, d.model);
                    }
                }
            }
            Ok(())
        }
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
            let msg =
                apply_mode_to_controllers(&mut ctrls, &mode, parsed_color, luminosity, device)?;
            println!("{msg}");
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

fn handle_profile_cmd(action: ProfileAction) -> Result<(), String> {
    match action {
        ProfileAction::List => {
            let profiles = list_profiles();
            println!(
                "{:<22} {:<10} {:<10} DESCRIPTION",
                "NAME", "CATEGORY", "LUM-ABLE"
            );
            for p in profiles {
                let cat = format!("{:?}", p.category).to_lowercase();
                let lum = if p.supports_software_luminosity() {
                    "yes"
                } else {
                    "hw-only"
                };
                println!("{:<22} {:<10} {:<10} {}", p.name, cat, lum, p.description);
            }
            Ok(())
        }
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
    device: Option<usize>,
) -> Result<String, String> {
    let indices = target_indices(ctrls.len(), device)?;
    let scaled_color = match (color, luminosity) {
        (Some(c), Some(l)) => Some(c.scale_luminosity(l, LuminosityCurve::Perceptual)),
        (c, _) => c,
    };
    for idx in &indices {
        let ctrl = ctrls[*idx].as_mut();
        let mode_idx = ctrl.find_mode(mode_name).ok_or_else(|| {
            format!(
                "mode '{}' not supported by '{}'",
                mode_name,
                ctrl.info().name
            )
        })?;
        ctrl.set_mode(mode_idx, scaled_color, luminosity)
            .map_err(|e| e.to_string())?;
    }
    Ok(format!(
        "Set mode '{mode_name}' on {} device(s)",
        indices.len()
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

fn run_daemon(
    socket_path: &Path,
    initial_config: &AppConfig,
    startup_profile: Option<&str>,
) -> Result<(), String> {
    if socket_path.exists() {
        let _ = std::fs::remove_file(socket_path);
    }
    let mut config = initial_config.clone();
    let mut ctrls = detect_direct(&config)?;
    println!(
        "argbfy daemon starting on {} ({} controller(s) detected)",
        socket_path.display(),
        ctrls.len()
    );

    if let Some(prof_name) = startup_profile {
        match apply_profile_to_controllers(
            &mut ctrls,
            prof_name,
            None,
            config.luminosity_curve,
            None,
        ) {
            Ok((msg, _)) => println!("[daemon] {msg}"),
            Err(e) => eprintln!("[daemon] startup profile '{prof_name}' failed: {e}"),
        }
    }

    let listener = UnixListener::bind(socket_path).map_err(|e| e.to_string())?;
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
        let resp = match req {
            DaemonRequest::Ping => DaemonResponse::Pong {
                version: env!("CARGO_PKG_VERSION").to_string(),
                devices: ctrls.len(),
            },
            DaemonRequest::List => DaemonResponse::Devices {
                devices: ctrls
                    .iter()
                    .enumerate()
                    .map(|(i, c)| c.snapshot(i))
                    .collect(),
            },
            DaemonRequest::ApplyProfile {
                profile,
                luminosity,
                curve,
                device,
            } => {
                match apply_profile_to_controllers(&mut ctrls, &profile, luminosity, curve, device)
                {
                    Ok((message, warnings)) => DaemonResponse::Ok { message, warnings },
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
                match apply_color_to_controllers(&mut ctrls, color, luminosity, curve, device, zone)
                {
                    Ok(message) => DaemonResponse::Ok {
                        message,
                        warnings: Vec::new(),
                    },
                    Err(message) => DaemonResponse::Error { message },
                }
            }
            DaemonRequest::SetMode {
                mode,
                color,
                luminosity,
                device,
            } => match apply_mode_to_controllers(&mut ctrls, &mode, color, luminosity, device) {
                Ok(message) => DaemonResponse::Ok {
                    message,
                    warnings: Vec::new(),
                },
                Err(message) => DaemonResponse::Error { message },
            },
            DaemonRequest::ResizeZone { device, zone, size } => {
                match resize_and_persist(&mut ctrls, &mut config, device, zone, size) {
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
        let _ = write_resp(&mut stream, &resp);
        if should_exit {
            break;
        }
    }

    let _ = std::fs::remove_file(socket_path);
    Ok(())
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
