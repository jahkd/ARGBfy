//! ARGBfy CLI & local Unix socket daemon.

mod animator;
mod daemon;
mod lighting;
mod takeover;
#[cfg(test)]
mod testing;
mod unit;
#[cfg(windows)]
mod windows_lighting;

use argbfy_core::color::{LuminosityCurve, Rgb};
use argbfy_core::config::AppConfig;
use argbfy_core::controller::DeviceSnapshot;
use argbfy_core::drivers::DriverRegistry;
use argbfy_core::dynamic_lighting::DynamicLighting;
use argbfy_core::ipc::{daemon_present_at, try_request, DaemonRequest, DaemonResponse};
use argbfy_core::profile::{
    find_profile, group_profiles, init_profiles, list_profiles, save_profile_to,
    set_gradient_animation_in, ProfileCategory,
};
use argbfy_core::transport::HidApiTransport;
use argbfy_core::updater::{check_for_updates, install_update, UpdateCheckOutcome};
use clap::{Parser, Subcommand};
use daemon::detect_direct;
use lighting::{apply_lighting, resize_and_persist, Lighting};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use takeover::Takeover;

#[derive(Parser)]
#[command(
    name = "argbfy",
    version,
    about = "Multi-vendor RGB/ARGB controller for Linux and Windows"
)]
struct Cli {
    /// Do not use the argbfy daemon. Open the HID devices directly.
    #[arg(long, global = true)]
    direct: bool,

    /// Use this Unix domain socket path to connect to the daemon.
    #[arg(long, global = true)]
    socket: Option<PathBuf>,

    /// Add a WLED HTTP endpoint (for example 192.168.1.50 or http://wled.local).
    /// When a daemon runs, add the endpoint to config.toml or use --direct.
    #[arg(long = "wled", global = true)]
    wled_hosts: Vec<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Detect and list all connected RGB/ARGB controllers.
    List {
        /// Print the output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show the zones, modes, and firmware data of one controller.
    Info {
        /// Controller index from 'argbfy list'.
        device: usize,
    },
    /// Apply a saved or built-in profile with optional luminosity scaling.
    Apply {
        /// Profile name (for example "Dark Zero", cyberpunk, motherboard-default).
        profile: String,
        /// Luminosity percentage (0-100).
        #[arg(short, long, value_parser = clap::value_parser!(u8).range(0..=100))]
        luminosity: Option<u8>,
        /// Use linear RGB scaling instead of perceptual gamma 2.2.
        #[arg(long)]
        linear: bool,
        /// Change only the controller with this index (default: all controllers).
        #[arg(short, long)]
        device: Option<usize>,
    },
    /// Scale a profile to a luminosity (0-100%). You can save the result as a new profile.
    Lum {
        /// Source profile name.
        profile: String,
        /// Target luminosity percentage (0-100).
        #[arg(value_parser = clap::value_parser!(u8).range(0..=100))]
        percent: u8,
        /// Use linear RGB scaling instead of perceptual gamma 2.2.
        #[arg(long)]
        linear: bool,
        /// Save the scaled profile with this new name.
        #[arg(long)]
        save: Option<String>,
        /// Change only the controller with this index (default: all controllers).
        #[arg(short, long)]
        device: Option<usize>,
    },
    /// Set a solid hex color (#RRGGBB) with optional luminosity scaling.
    Color {
        /// Hex color, for example "#FF00AA" or "00D4FF".
        hex: String,
        /// Luminosity percentage (0-100).
        #[arg(short, long, default_value_t = 100, value_parser = clap::value_parser!(u8).range(0..=100))]
        luminosity: u8,
        /// Use linear RGB scaling instead of perceptual gamma 2.2.
        #[arg(long)]
        linear: bool,
        /// Change only the controller with this index (default: all controllers).
        #[arg(short, long)]
        device: Option<usize>,
        /// Change only the zone with this index on the controller.
        #[arg(short, long)]
        zone: Option<usize>,
    },
    /// Set a native hardware effect mode on the controller(s) (for example Rainbow, Breathing, Spectrum Cycle).
    Mode {
        /// Hardware mode name (case-insensitive).
        mode: String,
        /// Hex color for modes that accept a color (for example Breathing). Optional.
        #[arg(short, long)]
        color: Option<String>,
        /// Luminosity percentage (0-100).
        #[arg(short, long, value_parser = clap::value_parser!(u8).range(0..=100))]
        luminosity: Option<u8>,
        /// Change only the controller with this index (default: all controllers).
        #[arg(short, long)]
        device: Option<usize>,
    },
    /// Manage controller zones (for example, resize ARGB headers).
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
        /// Show only one category (for example essentials, solids, ambient, neon, nature, hardware, custom).
        #[arg(short, long)]
        category: Option<String>,
    },
    /// Run the local daemon that holds HID handles for CLI, GUI, and tray clients.
    Daemon {
        /// Apply this profile when the daemon starts.
        #[arg(short, long)]
        profile: Option<String>,
    },
    /// Stop the local daemon. The Windows installer also uses this command.
    Stop,
    /// List all supported vendors, protocols, and USB VID:PIDs.
    Drivers,
    /// Print Linux udev rules (/etc/udev/rules.d/60-argbfy.rules) for all supported controllers.
    Udev {
        /// Add access to the SMBus and I2C adapters for DRAM, mainboard, and GPU controllers.
        #[arg(long)]
        smbus: bool,
        /// Add rules for connected LampArray and QMK devices that are not in the device list.
        #[arg(long)]
        connected: bool,
    },
    /// Print a systemd user service unit for 'argbfy daemon'.
    Systemd,
    /// Select who controls the LEDs: ARGBfy or Windows Dynamic Lighting.
    #[cfg(windows)]
    DynamicLighting {
        #[command(subcommand)]
        action: windows_lighting::Action,
    },
    /// Show ARGBfy version, git commit hash, and build date.
    Version,
    /// Check GitHub Releases. Upgrade the ARGBfy binaries after you confirm.
    Upgrade {
        /// Only check for a newer release. Do not download it.
        #[arg(long)]
        check: bool,
        /// Do not ask for confirmation. Install the update immediately.
        #[arg(short = 'y', long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum ZoneAction {
    /// Resize a configurable zone (for example an ARGB header). Save the size to config.toml.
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
        /// Show only one category (for example essentials, solids, ambient, neon, nature, hardware, custom).
        #[arg(short, long)]
        category: Option<String>,
    },
    /// Install missing built-in profiles into ~/.config/argbfy/profiles/. Add missing categories to existing profiles.
    Init {
        /// Write this luminosity percentage (0-100) into the generated profiles.
        #[arg(short, long, default_value_t = 100, value_parser = clap::value_parser!(u8).range(0..=100))]
        luminosity: u8,
        /// Use linear scaling when luminosity < 100.
        #[arg(long)]
        linear: bool,
        /// Overwrite existing profile JSON files.
        #[arg(short, long)]
        force: bool,
    },
    /// Turn the animation of a gradient profile on or off. The daemon must run to move the colors.
    Animate {
        /// Profile name (for example sunset).
        name: String,
        /// Animation state.
        state: Switch,
    },
    /// Show the JSON definition of a profile.
    Show {
        /// Profile name.
        name: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Switch {
    On,
    Off,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    // `argbfy drivers | head` must stop quietly, not panic on EPIPE. The daemon
    // keeps Rust's default (ignore SIGPIPE): a client that disconnects during a
    // reply must not stop the daemon.
    #[cfg(unix)]
    if !matches!(cli.command, Command::Daemon { .. }) {
        // SAFETY: called once at startup before any other thread exists.
        unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_DFL);
        }
    }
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
    let client = Client {
        socket: socket_path,
        direct: cli.direct,
        has_wled_hosts: !cli.wled_hosts.is_empty(),
    };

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
        #[cfg(windows)]
        Command::DynamicLighting { action } => windows_lighting::run(&client, &action),
        Command::Upgrade { check, yes } => run_upgrade(check, yes),
        Command::Udev { smbus, connected } => {
            let registry = DriverRegistry::new();
            let mut rules = registry.generate_udev_rules();
            if connected {
                let hid = HidApiTransport::new().map_err(|e| e.to_string())?;
                rules.push_str(&registry.generate_connected_udev_rules(&hid));
            }
            if smbus {
                rules.push_str(&registry.generate_smbus_udev_rule());
            }
            print!("{rules}");
            Ok(())
        }
        Command::Systemd => {
            print!("{}", unit::current_unit());
            Ok(())
        }
        Command::Profile { action } => handle_profile_cmd(&client, action),
        Command::Profiles { category } => list_profiles_grouped(category.as_deref()),
        Command::Daemon { profile } => daemon::run(&client.socket, config, profile.as_deref()),
        Command::Stop => stop_daemon(&client.socket).map(|message| println!("{message}")),
        Command::List { json } => {
            let snaps = list_devices(&client, &config)?;
            print_device_list(&snaps, json);
            Ok(())
        }
        Command::Info { device } => {
            let snaps = list_devices(&client, &config)?;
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
            let req = DaemonRequest::ApplyProfile {
                profile: profile.clone(),
                luminosity,
                curve,
                device,
                zone: None,
            };
            let lighting = Lighting::Profile(profile);
            client.light(&config, &req, &lighting, luminosity, curve, device, None)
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
            let req = DaemonRequest::ApplyProfile {
                profile: profile.clone(),
                luminosity: Some(percent),
                curve,
                device,
                zone: None,
            };
            let lighting = Lighting::Profile(profile);
            client.light(&config, &req, &lighting, Some(percent), curve, device, None)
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
            let req = DaemonRequest::SetColor {
                color,
                luminosity,
                curve,
                device,
                zone,
            };
            let lighting = Lighting::Color(color);
            client.light(
                &config,
                &req,
                &lighting,
                Some(luminosity),
                curve,
                device,
                zone,
            )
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
            let req = DaemonRequest::SetMode {
                mode: mode.clone(),
                color: parsed_color,
                luminosity,
                device,
            };
            let lighting = Lighting::Mode {
                mode,
                color: parsed_color,
            };
            let curve = config.luminosity_curve;
            client.light(&config, &req, &lighting, luminosity, curve, device, None)
        }
        Command::Zone { action } => match action {
            ZoneAction::Resize {
                device,
                zone,
                count,
            } => {
                let req = DaemonRequest::ResizeZone {
                    device,
                    zone,
                    size: count,
                };
                if let Some(resp) = client.request(&req)? {
                    return print_daemon_result(resp);
                }
                let mut ctrls = detect_direct(&config)?;
                let path = AppConfig::config_path();
                let msg = resize_and_persist(&mut ctrls, &mut config, &path, device, zone, count)?;
                println!("{msg}");
                Ok(())
            }
        },
    }
}

/// Connection data for the commands that use the controllers.
struct Client {
    socket: PathBuf,
    direct: bool,
    has_wled_hosts: bool,
}

impl Client {
    /// Send a request to the daemon. `None` permits direct access, because no
    /// daemon runs or because the user selected `--direct`.
    fn request(&self, req: &DaemonRequest) -> Result<Option<DaemonResponse>, String> {
        if self.direct {
            return Ok(None);
        }
        if self.has_wled_hosts && daemon_present_at(&self.socket) {
            return Err(
                "The daemon does not use --wled. Add the endpoint to config.toml, or use --direct."
                    .to_string(),
            );
        }
        try_request(&self.socket, req).map_err(|e| {
            format!("The daemon does not answer. Use --direct to bypass it. Cause: {e}")
        })
    }

    /// Change the lighting through the daemon, or directly if no daemon runs.
    #[allow(clippy::too_many_arguments)]
    fn light(
        &self,
        config: &AppConfig,
        req: &DaemonRequest,
        lighting: &Lighting,
        luminosity: Option<u8>,
        curve: LuminosityCurve,
        device: Option<usize>,
        zone: Option<usize>,
    ) -> Result<(), String> {
        if let Some(resp) = self.request(req)? {
            return print_daemon_result(resp);
        }
        let mut ctrls = detect_direct(config)?;
        let applied = apply_lighting(&mut ctrls, lighting, luminosity, curve, device, zone)?;
        let mut warnings = applied.warnings;
        if let Some(system) = DynamicLighting::system() {
            let mut takeover = Takeover::new(system);
            let ids = daemon::usb_ids(&ctrls, &applied.succeeded);
            warnings.extend(takeover.claim(&ids, config.take_dynamic_lighting, Instant::now()));
            if takeover.next_due().is_some() {
                // Windows needs some time to release the device.
                std::thread::sleep(Duration::from_secs(2));
                for &i in &applied.succeeded {
                    ctrls[i].reacquire().map_err(|e| e.to_string())?;
                }
                apply_lighting(&mut ctrls, lighting, luminosity, curve, device, zone)?;
            }
        }
        for w in warnings {
            eprintln!("warning: {w}");
        }
        println!("{}", applied.message);
        Ok(())
    }
}

fn list_devices(client: &Client, config: &AppConfig) -> Result<Vec<DeviceSnapshot>, String> {
    match client.request(&DaemonRequest::List)? {
        Some(DaemonResponse::Devices { devices }) => Ok(devices),
        Some(DaemonResponse::Error { message }) => Err(message),
        Some(_) => Err("The daemon sent an answer that is not a device list.".to_string()),
        None => detect_snapshots(config),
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

fn handle_profile_cmd(client: &Client, action: ProfileAction) -> Result<(), String> {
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
        ProfileAction::Animate { name, state } => {
            let on = state == Switch::On;
            let saved = set_gradient_animation_in(&AppConfig::profiles_dir(), &name, on)?;
            println!(
                "The animation of profile '{}' is {}.",
                saved.name,
                if on { "on" } else { "off" }
            );
            let req = DaemonRequest::ProfileChanged {
                profile: saved.name,
            };
            client.request(&req)?.map_or(Ok(()), print_daemon_result)
        }
        ProfileAction::Show { name } => {
            let prof = find_profile(&name).ok_or_else(|| format!("profile '{name}' not found"))?;
            let json = serde_json::to_string_pretty(&prof).map_err(|e| e.to_string())?;
            println!("{json}");
            Ok(())
        }
    }
}

fn detect_snapshots(config: &AppConfig) -> Result<Vec<DeviceSnapshot>, String> {
    let ctrls = detect_direct(config)?;
    Ok(ctrls
        .iter()
        .enumerate()
        .map(|(i, c)| c.snapshot(i))
        .collect())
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
        println!("Tip: To install Linux HID permissions, run 'argbfy udev'. To see the supported hardware, run 'argbfy drivers'.");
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

/// Ask the daemon to stop, then wait until it is absent.
fn stop_daemon(socket: &Path) -> Result<&'static str, String> {
    match try_request(socket, &DaemonRequest::Shutdown) {
        Ok(None) => return Ok("No daemon runs."),
        Ok(Some(DaemonResponse::Error { message })) => return Err(message),
        Ok(Some(_)) => {}
        Err(e) => return Err(format!("The daemon did not accept the stop request: {e}")),
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if !daemon_present_at(socket) {
            return Ok("The daemon stopped.");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("The daemon did not stop in 5 seconds.".to_string())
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
            println!("ARGBfy has the latest version (current v{current}, latest v{latest}).");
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
                    .take(40)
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn direct_access_needs_an_absent_daemon() {
        let socket = std::env::temp_dir().join(format!("argbfy-cli-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&socket);
        let client = |direct, has_wled_hosts| Client {
            socket: socket.clone(),
            direct,
            has_wled_hosts,
        };
        let list = DaemonRequest::List;
        assert!(client(false, true).request(&list).unwrap().is_none());

        // This daemon accepts a connection and closes it without an answer.
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        std::thread::spawn(move || while listener.accept().is_ok() {});
        let err = client(false, false).request(&list).unwrap_err();
        assert!(err.starts_with("The daemon does not answer. Use --direct"));
        let err = client(false, true).request(&list).unwrap_err();
        assert!(err.contains("--wled"));
        assert!(client(true, true).request(&list).unwrap().is_none());
        let _ = std::fs::remove_file(&socket);
    }

    #[test]
    fn stop_sends_shutdown_and_waits_for_the_daemon() {
        use std::io::{BufRead, BufReader};
        let socket = std::env::temp_dir().join(format!("argbfy-stop-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&socket);
        assert_eq!(stop_daemon(&socket).unwrap(), "No daemon runs.");

        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let daemon = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            writeln!(
                &stream,
                r#"{{"status":"ok","message":"The daemon stops now."}}"#
            )
            .unwrap();
            line
        });
        assert_eq!(stop_daemon(&socket).unwrap(), "The daemon stopped.");
        assert_eq!(daemon.join().unwrap(), "{\"op\":\"shutdown\"}\n");
        let _ = std::fs::remove_file(&socket);
    }
}
