//! Backend access layer shared by the desktop window and the tray icon.
//!
//! Prefers the local ARGBfy daemon (so HID handles are never contended). It
//! opens controllers directly only when no daemon owns the socket. A daemon that
//! accepts a connection but does not answer in time is busy, not absent.

use argbfy_core::animation::is_renderable;
use argbfy_core::color::{scale_colors, LuminosityCurve, Rgb};
use argbfy_core::config::AppConfig;
use argbfy_core::controller::{
    ControllerError, DeviceInfo, DeviceSnapshot, ModeKeeper, RgbController,
};
use argbfy_core::drivers::DriverRegistry;
use argbfy_core::hotplug::{ResourceWatcher, WatchTransports};
use argbfy_core::ipc::{daemon_present, send_request, DaemonRequest, DaemonResponse};
use argbfy_core::profile::{
    apply_zone_color, apply_zone_gradient, find_profile_in, Profile, ProfileCategory, ProfileEffect,
};
use argbfy_core::transport::{
    default_smbus_transport, HidApiTransport, HidTransport, LinuxSysfsTransport, SmbusTransport,
};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const BUSY_MESSAGE: &str = "The daemon is busy. Try again.";

/// Where a lighting command is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Target {
    #[default]
    All,
    Device(usize),
    Zone(usize, usize),
}

impl Target {
    pub fn device(self) -> Option<usize> {
        match self {
            Target::All => None,
            Target::Device(d) | Target::Zone(d, _) => Some(d),
        }
    }

    pub fn zone(self) -> Option<usize> {
        match self {
            Target::Zone(_, z) => Some(z),
            _ => None,
        }
    }

    /// The same target on the controller at `index`.
    pub fn with_device(self, index: usize) -> Self {
        match self {
            Target::All => Target::All,
            Target::Device(_) => Target::Device(index),
            Target::Zone(_, z) => Target::Zone(index, z),
        }
    }
}

/// Identity of one controller. It stays valid when the list order changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRef {
    key: String,
    location: String,
    /// No other controller had the same key when this reference was made.
    unique: bool,
}

impl DeviceRef {
    pub fn new(infos: &[&DeviceInfo], index: usize) -> Option<Self> {
        let info = infos.get(index)?;
        let key = info.config_key();
        let unique = infos.iter().filter(|i| i.config_key() == key).count() == 1;
        Some(Self {
            key,
            location: info.location.clone(),
            unique,
        })
    }

    /// Current index of this controller. The key alone is sufficient only when
    /// it is unique, because equal controllers can have no serial number.
    pub fn find(&self, infos: &[&DeviceInfo]) -> Option<usize> {
        let same_key: Vec<usize> = (0..infos.len())
            .filter(|&i| infos[i].config_key() == self.key)
            .collect();
        same_key
            .iter()
            .copied()
            .find(|&i| infos[i].location == self.location)
            .or(match same_key[..] {
                [only] if self.unique => Some(only),
                _ => None,
            })
    }
}

#[derive(Debug, Clone, Default)]
pub struct Status {
    pub daemon: bool,
    /// The daemon accepts connections but does not answer now. The other
    /// fields contain the last known state.
    pub busy: bool,
    pub devices: Vec<DeviceSnapshot>,
    /// Local devices that exist but that cannot be opened.
    pub inaccessible: Vec<String>,
    pub active_profile: Option<String>,
    pub luminosity: u8,
    pub curve: LuminosityCurve,
}

#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub message: String,
    pub warnings: Vec<String>,
}

/// Hardware access for direct (no daemon) mode. Tests replace it with a mock.
pub trait Hardware: Send {
    fn detect(&mut self, config: &AppConfig) -> Vec<Box<dyn RgbController>>;
    /// Record the resources after a detection. Returns the devices that cannot
    /// be opened.
    fn record(&mut self, config: &AppConfig, held: &HashSet<String>) -> Vec<String>;
    /// True when the local devices changed after the last `record`.
    fn changed(&mut self, config: &AppConfig) -> bool;
}

struct Probes {
    hid: HidApiTransport,
    smbus: Box<dyn SmbusTransport>,
    sysfs: LinuxSysfsTransport,
}

impl Probes {
    fn borrow(&self) -> WatchTransports<'_> {
        WatchTransports {
            hid: &self.hid,
            smbus: self.smbus.as_ref(),
            sysfs: &self.sysfs,
        }
    }
}

/// Real controllers of this computer.
struct LocalHardware {
    registry: DriverRegistry,
    watcher: ResourceWatcher,
    probes: Option<Probes>,
}

impl LocalHardware {
    fn new() -> Self {
        Self {
            registry: DriverRegistry::new(),
            watcher: ResourceWatcher::new(),
            probes: None,
        }
    }
}

impl Hardware for LocalHardware {
    fn detect(&mut self, config: &AppConfig) -> Vec<Box<dyn RgbController>> {
        HidApiTransport::new()
            .map(|t| self.registry.detect_all(&t, config))
            .unwrap_or_default()
    }

    fn record(&mut self, config: &AppConfig, held: &HashSet<String>) -> Vec<String> {
        if self.probes.is_none() {
            self.probes = HidApiTransport::new().ok().map(|hid| Probes {
                hid,
                smbus: default_smbus_transport(),
                sysfs: LinuxSysfsTransport::new(),
            });
        }
        let Some(p) = &self.probes else {
            return Vec::new();
        };
        self.watcher
            .record_scan(&self.registry, &p.borrow(), config, held);
        self.watcher
            .inaccessible()
            .into_iter()
            // The watcher also lists HID nodes that open but have no driver.
            .filter(|k| {
                k.strip_prefix("hid:")
                    .is_none_or(|path| p.hid.open_path(path).is_err())
            })
            .collect()
    }

    fn changed(&mut self, config: &AppConfig) -> bool {
        self.probes.as_ref().is_some_and(|p| {
            self.watcher
                .poll(&self.registry, &p.borrow(), config)
                .is_some()
        })
    }
}

/// Applies one lighting action to a controller. Returns an optional warning.
type ApplyFn<'a> =
    dyn FnMut(&mut dyn RgbController) -> Result<Option<String>, ControllerError> + 'a;

#[derive(Debug, Clone)]
enum DirectAction {
    Profile(String),
    Color(Rgb),
    Gradient {
        palette: Vec<Rgb>,
        cycle_leds: usize,
        animate: bool,
    },
    Mode {
        mode: String,
        color: Option<Rgb>,
    },
}

fn needs_daemon(name: &str) -> String {
    format!("'{name}' is a software effect. It does not move without the daemon.")
}

/// Last command issued by this process while in direct (no daemon) mode.
#[derive(Debug, Clone)]
struct DirectLast {
    action: DirectAction,
    target: Target,
    device: Option<DeviceRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DaemonState {
    Alive,
    Busy,
    Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    Daemon,
    Direct,
}

/// Network endpoints have no hotplug event, so an empty result is detected again
/// after this time.
const EMPTY_REDETECT: Duration = Duration::from_secs(20);

pub struct Backend {
    socket: PathBuf,
    config_path: PathBuf,
    hardware: Box<dyn Hardware>,
    direct: Option<Vec<Box<dyn RgbController>>>,
    direct_empty_at: Option<Instant>,
    direct_inaccessible: Vec<String>,
    direct_active: Option<String>,
    direct_luminosity: u8,
    direct_mode_keeper: ModeKeeper,
    direct_last: Option<DirectLast>,
    last_status: Option<Status>,
}

impl Backend {
    pub fn new() -> Self {
        Self::with_parts(
            AppConfig::default_socket_path(),
            AppConfig::config_path(),
            Box::new(LocalHardware::new()),
        )
    }

    pub fn with_parts(socket: PathBuf, config_path: PathBuf, hardware: Box<dyn Hardware>) -> Self {
        let luminosity = AppConfig::load_from(&config_path)
            .default_luminosity
            .min(100);
        Self {
            socket,
            config_path,
            hardware,
            direct: None,
            direct_empty_at: None,
            direct_inaccessible: Vec::new(),
            direct_active: None,
            direct_luminosity: luminosity,
            direct_mode_keeper: ModeKeeper::default(),
            direct_last: None,
            last_status: None,
        }
    }

    fn config(&self) -> AppConfig {
        AppConfig::load_from(&self.config_path)
    }

    fn find_profile(&self, name: &str) -> Option<Profile> {
        find_profile_in(&self.config_path.with_file_name("profiles"), name)
    }

    fn probe(&self) -> DaemonState {
        use std::io::ErrorKind;
        match send_request(&self.socket, &DaemonRequest::Ping) {
            Ok(DaemonResponse::Pong { .. }) => DaemonState::Alive,
            Ok(_) => DaemonState::Busy,
            Err(e) => match e.kind() {
                ErrorKind::NotFound | ErrorKind::ConnectionRefused => DaemonState::Absent,
                // On Windows, a connect timeout and a read timeout are equal.
                ErrorKind::TimedOut if cfg!(windows) && !daemon_present() => DaemonState::Absent,
                _ => DaemonState::Busy,
            },
        }
    }

    /// Select the daemon or direct mode for one command. Direct mode is only
    /// for an absent daemon. Otherwise two processes write to one device.
    fn route(&mut self) -> Result<Route, String> {
        match self.probe() {
            DaemonState::Absent => Ok(Route::Direct),
            DaemonState::Alive => {
                self.direct = None;
                Ok(Route::Daemon)
            }
            DaemonState::Busy => {
                self.direct = None;
                Err(BUSY_MESSAGE.into())
            }
        }
    }

    fn request(&self, req: &DaemonRequest) -> Result<Outcome, String> {
        match send_request(&self.socket, req) {
            Ok(DaemonResponse::Ok { message, warnings }) => Ok(Outcome { message, warnings }),
            Ok(DaemonResponse::Error { message }) => Err(message),
            Ok(other) => Ok(Outcome {
                message: format!("{other:?}"),
                warnings: Vec::new(),
            }),
            Err(e) => Err(format!("The daemon did not answer: {e}")),
        }
    }

    fn direct_controllers(&mut self) -> &mut Vec<Box<dyn RgbController>> {
        if self.direct.is_none() {
            let cfg = self.config();
            let ctrls = self.hardware.detect(&cfg);
            let held = ctrls.iter().map(|c| c.info().location.clone()).collect();
            self.direct_inaccessible = self.hardware.record(&cfg, &held);
            self.direct_empty_at = ctrls.is_empty().then(Instant::now);
            self.direct = Some(ctrls);
        }
        self.direct.as_mut().unwrap()
    }

    /// Discard the direct controller list when the local devices changed.
    fn drop_stale_direct(&mut self) {
        if self.direct.is_none() {
            return;
        }
        let empty_expired = self
            .direct_empty_at
            .is_some_and(|t| t.elapsed() >= EMPTY_REDETECT);
        let cfg = self.config();
        if empty_expired || self.hardware.changed(&cfg) {
            self.direct = None;
        }
    }

    /// Read current controller list and lighting state.
    pub fn status(&mut self) -> Status {
        let status = match self.route() {
            Ok(Route::Direct) => self.direct_status(),
            Ok(Route::Daemon) => self.daemon_status().unwrap_or_else(|| self.busy_status()),
            Err(_) => self.busy_status(),
        };
        self.last_status = Some(status.clone());
        status
    }

    fn daemon_status(&self) -> Option<Status> {
        match send_request(&self.socket, &DaemonRequest::Status).ok()? {
            DaemonResponse::State {
                devices,
                active_profile,
                luminosity,
                curve,
                inaccessible,
                ..
            } => Some(Status {
                daemon: true,
                busy: false,
                devices,
                inaccessible,
                active_profile,
                luminosity,
                curve,
            }),
            // Older daemon without Status support.
            DaemonResponse::Error { .. } => {
                match send_request(&self.socket, &DaemonRequest::List).ok()? {
                    DaemonResponse::Devices { devices } => {
                        let cfg = self.config();
                        Some(Status {
                            daemon: true,
                            devices,
                            luminosity: cfg.default_luminosity,
                            curve: cfg.luminosity_curve,
                            ..Status::default()
                        })
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn busy_status(&self) -> Status {
        let last = self.last_status.clone().unwrap_or_else(|| {
            let cfg = self.config();
            Status {
                luminosity: cfg.default_luminosity.min(100),
                curve: cfg.luminosity_curve,
                ..Status::default()
            }
        });
        Status {
            daemon: true,
            busy: true,
            ..last
        }
    }

    fn direct_status(&mut self) -> Status {
        self.drop_stale_direct();
        let devices = self
            .direct_controllers()
            .iter()
            .enumerate()
            .map(|(i, c)| c.snapshot(i))
            .collect();
        Status {
            daemon: false,
            busy: false,
            devices,
            inaccessible: self.direct_inaccessible.clone(),
            active_profile: self.direct_active.clone(),
            luminosity: self.direct_luminosity,
            curve: self.config().luminosity_curve,
        }
    }

    /// Run `f` on each controller of the target. One controller that fails does
    /// not stop the others. Returns the warnings.
    fn each_direct(&mut self, target: Target, f: &mut ApplyFn<'_>) -> Result<Vec<String>, String> {
        let mut mode_keeper = std::mem::take(&mut self.direct_mode_keeper);
        let result = self.each_direct_with(target, f, &mut mode_keeper);
        self.direct_mode_keeper = mode_keeper;
        result
    }

    fn each_direct_with(
        &mut self,
        target: Target,
        f: &mut ApplyFn<'_>,
        mode_keeper: &mut ModeKeeper,
    ) -> Result<Vec<String>, String> {
        let ctrls = self.direct_controllers();
        let len = ctrls.len();
        if len == 0 {
            return Err("ARGBfy found no supported RGB/ARGB controllers".into());
        }
        if let Some(d) = target.device() {
            let ctrl = ctrls
                .get(d)
                .ok_or_else(|| format!("device index {d} out of range (0..{len})"))?;
            if let Some(z) = target.zone().filter(|z| *z >= ctrl.zones().len()) {
                return Err(format!("zone {z} not found"));
            }
        }
        let mut warnings = Vec::new();
        let mut errors = Vec::new();
        let mut handle_failed = false;
        let mut done = 0;
        for (i, c) in ctrls.iter_mut().enumerate() {
            if target.device().is_some_and(|d| d != i) {
                continue;
            }
            mode_keeper.before_command(i, c.as_mut(), Instant::now());
            match f(c.as_mut()) {
                Ok(w) => {
                    done += 1;
                    warnings.extend(w);
                }
                Err(e) => {
                    handle_failed |= !matches!(
                        e,
                        ControllerError::UnsupportedMode(..)
                            | ControllerError::InvalidZone(..)
                            | ControllerError::InvalidZoneSize { .. }
                            | ControllerError::InvalidDevice(_)
                    );
                    errors.push(format!("{}: {e}", c.info().name));
                }
            }
        }
        if handle_failed {
            // The handle is possibly stale. The next refresh detects again.
            self.direct = None;
        }
        if done == 0 {
            return Err(errors.join(" | "));
        }
        warnings.extend(errors);
        Ok(warnings)
    }

    fn remember(&mut self, action: DirectAction, target: Target, device: Option<DeviceRef>) {
        self.direct_last = Some(DirectLast {
            action,
            target,
            device,
        });
    }

    fn device_ref(&mut self, target: Target) -> Option<DeviceRef> {
        let index = target.device()?;
        let ctrls = self.direct_controllers();
        let infos: Vec<&DeviceInfo> = ctrls.iter().map(|c| c.info()).collect();
        DeviceRef::new(&infos, index)
    }

    pub fn apply_profile(
        &mut self,
        profile: &str,
        luminosity: Option<u8>,
        curve: LuminosityCurve,
        target: Target,
    ) -> Result<Outcome, String> {
        match self.route()? {
            Route::Daemon => self.request(&DaemonRequest::ApplyProfile {
                profile: profile.to_string(),
                luminosity,
                curve,
                device: target.device(),
                zone: target.zone(),
            }),
            Route::Direct => self.direct_profile(profile, luminosity, curve, target),
        }
    }

    fn direct_profile(
        &mut self,
        profile: &str,
        luminosity: Option<u8>,
        curve: LuminosityCurve,
        target: Target,
    ) -> Result<Outcome, String> {
        let prof = self
            .find_profile(profile)
            .ok_or_else(|| format!("profile '{profile}' not found"))?;
        let device = self.device_ref(target);
        let mut software = matches!(prof.effect, ProfileEffect::Gradient { animate: true, .. });
        let mut warnings = self.each_direct(target, &mut |c| {
            if let ProfileEffect::HardwareMode { mode, .. } = &prof.effect {
                software |= c.find_mode(mode).is_none() && is_renderable(mode);
            }
            match target.zone() {
                Some(z) => prof.apply_to_zone(c, z, luminosity, curve),
                None => prof.apply(c, luminosity, curve),
            }
        })?;
        if software && luminosity.unwrap_or(prof.luminosity) > 0 {
            warnings.push(needs_daemon(&prof.name));
        }
        self.direct_active = Some(prof.name.clone());
        // Dark Zero turns LEDs off without resetting the user's luminosity.
        let is_dark_zero = prof.name.trim().eq_ignore_ascii_case("Dark Zero");
        if !(is_dark_zero && luminosity.is_none()) {
            self.direct_luminosity = luminosity.unwrap_or(prof.luminosity).min(100);
        }
        self.remember(DirectAction::Profile(prof.name.clone()), target, device);
        Ok(Outcome {
            message: format!("Applied profile '{}'", prof.name),
            warnings,
        })
    }

    /// Tell the daemon that the window changed a saved profile. Without the
    /// daemon, the LEDs already show the first frame of the gradient.
    pub fn profile_changed(&mut self, name: &str) -> Result<Outcome, String> {
        if self.route()? == Route::Daemon {
            return self.request(&DaemonRequest::ProfileChanged {
                profile: name.to_string(),
            });
        }
        let animated = self
            .find_profile(name)
            .is_some_and(|p| matches!(p.effect, ProfileEffect::Gradient { animate: true, .. }));
        Ok(Outcome {
            message: format!("Saved profile '{name}'"),
            warnings: animated.then(|| needs_daemon(name)).into_iter().collect(),
        })
    }

    pub fn set_color(
        &mut self,
        color: Rgb,
        luminosity: u8,
        curve: LuminosityCurve,
        target: Target,
    ) -> Result<Outcome, String> {
        match self.route()? {
            Route::Daemon => self.request(&DaemonRequest::SetColor {
                color,
                luminosity,
                curve,
                device: target.device(),
                zone: target.zone(),
            }),
            Route::Direct => self.direct_color(color, luminosity, curve, target),
        }
    }

    fn direct_color(
        &mut self,
        color: Rgb,
        luminosity: u8,
        curve: LuminosityCurve,
        target: Target,
    ) -> Result<Outcome, String> {
        let scaled = color.scale_luminosity(luminosity, curve);
        let device = self.device_ref(target);
        let warnings = self.each_direct(target, &mut |c| {
            match target.zone() {
                Some(z) => apply_zone_color(c, z, scaled)?,
                None => {
                    let total = c.total_leds();
                    c.set_all_leds(&vec![scaled; total])?;
                }
            }
            Ok(None)
        })?;
        self.direct_active = Some(format!("Color {color}"));
        self.direct_luminosity = luminosity.min(100);
        self.remember(DirectAction::Color(color), target, device);
        Ok(Outcome {
            message: format!("Set color {color} at {luminosity}%"),
            warnings,
        })
    }

    pub fn apply_gradient(
        &mut self,
        palette: &[Rgb],
        cycle_leds: usize,
        animate: bool,
        luminosity: u8,
        curve: LuminosityCurve,
        target: Target,
    ) -> Result<Outcome, String> {
        if palette.is_empty() {
            return Err("add at least one gradient stop".into());
        }
        match self.route()? {
            Route::Daemon => self.request(&DaemonRequest::ApplyGradient {
                palette: palette.to_vec(),
                cycle_leds,
                animate,
                luminosity,
                curve,
                device: target.device(),
                zone: target.zone(),
            }),
            Route::Direct => {
                self.direct_gradient(palette, cycle_leds, animate, luminosity, curve, target)
            }
        }
    }

    fn direct_gradient(
        &mut self,
        palette: &[Rgb],
        cycle_leds: usize,
        animate: bool,
        luminosity: u8,
        curve: LuminosityCurve,
        target: Target,
    ) -> Result<Outcome, String> {
        let scaled = scale_colors(palette, luminosity, curve);
        let prof = Profile {
            name: "Custom gradient".into(),
            category: ProfileCategory::Custom,
            description: String::new(),
            effect: ProfileEffect::Gradient {
                palette: palette.to_vec(),
                cycle_leds,
                animate,
            },
            luminosity: 100,
        };
        let device = self.device_ref(target);
        let mut warnings = self.each_direct(target, &mut |c| match target.zone() {
            Some(z) => apply_zone_gradient(c, z, &scaled, cycle_leds).map(|()| None),
            None => prof.apply(c, Some(luminosity), curve),
        })?;
        if animate && luminosity > 0 {
            warnings.push(needs_daemon(&prof.name));
        }
        self.direct_active = Some(prof.name);
        self.direct_luminosity = luminosity.min(100);
        self.remember(
            DirectAction::Gradient {
                palette: palette.to_vec(),
                cycle_leds,
                animate,
            },
            target,
            device,
        );
        Ok(Outcome {
            message: format!("Applied custom gradient at {luminosity}%"),
            warnings,
        })
    }

    pub fn set_mode(
        &mut self,
        mode: &str,
        color: Option<Rgb>,
        luminosity: Option<u8>,
        device: Option<usize>,
    ) -> Result<Outcome, String> {
        match self.route()? {
            Route::Daemon => self.request(&DaemonRequest::SetMode {
                mode: mode.to_string(),
                color,
                luminosity,
                device,
            }),
            Route::Direct => {
                let target = device.map_or(Target::All, Target::Device);
                self.direct_mode(mode, color, luminosity, target)
            }
        }
    }

    fn direct_mode(
        &mut self,
        mode: &str,
        color: Option<Rgb>,
        luminosity: Option<u8>,
        target: Target,
    ) -> Result<Outcome, String> {
        let device = self.device_ref(target);
        let mut applied = 0;
        let warnings = self.each_direct(target, &mut |c| {
            if let Some(idx) = c.find_mode(mode) {
                c.set_mode(idx, color, luminosity)?;
                applied += 1;
            }
            Ok(None)
        })?;
        if applied == 0 {
            return Err(if warnings.is_empty() {
                format!("mode '{mode}' is not supported by the target")
            } else {
                warnings.join(" | ")
            });
        }
        self.direct_active = Some(format!("Mode {mode}"));
        if let Some(l) = luminosity {
            self.direct_luminosity = l.min(100);
        }
        self.remember(
            DirectAction::Mode {
                mode: mode.to_string(),
                color,
            },
            target,
            device,
        );
        Ok(Outcome {
            message: format!("Set mode '{mode}' on {applied} device(s)"),
            warnings,
        })
    }

    pub fn set_luminosity(
        &mut self,
        luminosity: u8,
        curve: LuminosityCurve,
    ) -> Result<Outcome, String> {
        let lum = luminosity.min(100);
        match self.route()? {
            Route::Daemon => self.request(&DaemonRequest::SetLuminosity {
                luminosity: lum,
                curve,
            }),
            Route::Direct => self.direct_set_luminosity(lum, curve),
        }
    }

    fn direct_set_luminosity(
        &mut self,
        lum: u8,
        curve: LuminosityCurve,
    ) -> Result<Outcome, String> {
        let Some(last) = self.direct_last.clone() else {
            // Send nothing. The firmware lighting must stay on.
            self.direct_luminosity = lum;
            return Ok(Outcome {
                message: format!("Luminosity is {lum}%. It applies to the next profile or color."),
                warnings: Vec::new(),
            });
        };
        let mut target = last.target;
        if let Some(device) = &last.device {
            let ctrls = self.direct_controllers();
            let infos: Vec<&DeviceInfo> = ctrls.iter().map(|c| c.info()).collect();
            let index = device
                .find(&infos)
                .ok_or("The controller of the last action is not connected.")?;
            target = target.with_device(index);
        }
        let out = match last.action {
            DirectAction::Profile(name) => self.direct_profile(&name, Some(lum), curve, target),
            DirectAction::Color(color) => self.direct_color(color, lum, curve, target),
            DirectAction::Gradient {
                palette,
                cycle_leds,
                animate,
            } => self.direct_gradient(&palette, cycle_leds, animate, lum, curve, target),
            DirectAction::Mode { mode, color } => self.direct_mode(&mode, color, Some(lum), target),
        }?;
        self.direct_luminosity = lum;
        Ok(out)
    }

    pub fn resize_zone(
        &mut self,
        device: usize,
        zone: usize,
        size: usize,
    ) -> Result<Outcome, String> {
        if self.route()? == Route::Daemon {
            return self.request(&DaemonRequest::ResizeZone { device, zone, size });
        }
        let ctrl = self
            .direct_controllers()
            .get_mut(device)
            .ok_or_else(|| format!("device {device} not found"))?;
        ctrl.resize_zone(zone, size).map_err(|e| e.to_string())?;
        let key = ctrl.info().config_key();
        let sizes: Vec<usize> = ctrl.zones().iter().map(|z| z.leds_count).collect();
        let mut cfg = self.config();
        cfg.set_zone_size(&key, zone, &sizes, size);
        cfg.save_to(&self.config_path).map_err(|e| e.to_string())?;
        Ok(Outcome {
            message: format!("Resized zone {zone} to {size} LEDs"),
            warnings: Vec::new(),
        })
    }

    pub fn reload(&mut self) -> Result<Outcome, String> {
        if self.route()? == Route::Daemon {
            return self.request(&DaemonRequest::ReloadDevices);
        }
        self.direct = None;
        let n = self.direct_controllers().len();
        Ok(Outcome {
            message: format!("Reloaded {n} controller(s)"),
            warnings: Vec::new(),
        })
    }
}

#[cfg(test)]
#[cfg_attr(not(unix), allow(dead_code))]
pub mod testing {
    use super::*;
    use argbfy_core::controller::{DeviceType, Mode, Zone, ZoneType};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    pub fn info(serial: &str, location: &str) -> DeviceInfo {
        DeviceInfo {
            driver: "mock".into(),
            vendor: "Mock".into(),
            name: format!("Mock {location}"),
            description: String::new(),
            device_type: DeviceType::Motherboard,
            vendor_id: 0x1234,
            product_id: 0x5678,
            firmware: String::new(),
            serial: serial.into(),
            location: location.into(),
        }
    }

    pub fn zones(counts: &[usize]) -> Vec<Zone> {
        counts
            .iter()
            .enumerate()
            .map(|(i, n)| Zone {
                name: format!("Zone {i}"),
                zone_type: ZoneType::Linear,
                leds_count: *n,
                leds_min: 0,
                leds_max: 120,
            })
            .collect()
    }

    pub fn snapshot(index: usize, info: DeviceInfo, counts: &[usize]) -> DeviceSnapshot {
        DeviceSnapshot {
            index,
            info,
            zones: zones(counts),
            modes: vec![Mode::direct(0)],
            active_mode: 0,
            total_leds: counts.iter().sum(),
        }
    }

    /// Everything that the mock hardware shares with the test.
    #[derive(Default)]
    pub struct Bench {
        /// (serial, location) of each connected controller.
        pub connected: Mutex<Vec<(String, String)>>,
        pub writes: Mutex<Vec<(String, usize, Vec<Rgb>)>>,
        /// Locations where each write fails.
        pub broken: Mutex<Vec<String>>,
        pub detections: AtomicUsize,
        pub changed: Mutex<bool>,
        pub reacquired: AtomicUsize,
    }

    impl Bench {
        pub fn new(devices: &[(&str, &str)]) -> Arc<Self> {
            let bench = Self::default();
            bench.connect(devices);
            Arc::new(bench)
        }

        pub fn connect(&self, devices: &[(&str, &str)]) {
            *self.connected.lock().unwrap() = devices
                .iter()
                .map(|(s, l)| (s.to_string(), l.to_string()))
                .collect();
        }

        pub fn detections(&self) -> usize {
            self.detections.load(Ordering::SeqCst)
        }

        pub fn take_writes(&self) -> Vec<(String, usize, Vec<Rgb>)> {
            std::mem::take(&mut self.writes.lock().unwrap())
        }
    }

    struct MockCtrl {
        info: DeviceInfo,
        zones: Vec<Zone>,
        modes: Vec<Mode>,
        bench: Arc<Bench>,
    }

    impl RgbController for MockCtrl {
        fn info(&self) -> &DeviceInfo {
            &self.info
        }
        fn zones(&self) -> &[Zone] {
            &self.zones
        }
        fn modes(&self) -> &[Mode] {
            &self.modes
        }
        fn active_mode(&self) -> usize {
            0
        }
        fn resize_zone(&mut self, zone: usize, size: usize) -> argbfy_core::controller::Result<()> {
            self.zones[zone].leds_count = size;
            Ok(())
        }
        fn set_mode(
            &mut self,
            _mode: usize,
            _color: Option<Rgb>,
            _brightness: Option<u8>,
        ) -> argbfy_core::controller::Result<()> {
            Ok(())
        }
        fn reacquire(&mut self) -> argbfy_core::controller::Result<()> {
            self.bench.reacquired.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn set_zone_leds(
            &mut self,
            zone: usize,
            colors: &[Rgb],
        ) -> argbfy_core::controller::Result<()> {
            let location = &self.info.location;
            if self.bench.broken.lock().unwrap().contains(location) {
                return Err(ControllerError::Hid("no device".into()));
            }
            self.bench
                .writes
                .lock()
                .unwrap()
                .push((location.clone(), zone, colors.to_vec()));
            Ok(())
        }
    }

    pub struct MockHardware(pub Arc<Bench>);

    impl Hardware for MockHardware {
        fn detect(&mut self, _config: &AppConfig) -> Vec<Box<dyn RgbController>> {
            self.0.detections.fetch_add(1, Ordering::SeqCst);
            self.0
                .connected
                .lock()
                .unwrap()
                .iter()
                .map(|(serial, location)| {
                    Box::new(MockCtrl {
                        info: info(serial, location),
                        zones: zones(&[2]),
                        modes: vec![Mode::direct(0)],
                        bench: Arc::clone(&self.0),
                    }) as Box<dyn RgbController>
                })
                .collect()
        }
        fn record(&mut self, _config: &AppConfig, _held: &HashSet<String>) -> Vec<String> {
            Vec::new()
        }
        fn changed(&mut self, _config: &AppConfig) -> bool {
            std::mem::take(&mut self.0.changed.lock().unwrap())
        }
    }

    /// New empty folder for one test.
    pub fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("argbfy-gui-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Backend with mock hardware and a socket path that only the test uses.
    pub fn backend(dir: &std::path::Path, bench: &Arc<Bench>) -> Backend {
        Backend::with_parts(
            dir.join("d.sock"),
            dir.join("config.toml"),
            Box::new(MockHardware(Arc::clone(bench))),
        )
    }
}

// The tests use a Unix socket path. On Windows the daemon port is fixed.
#[cfg(all(test, unix))]
mod tests {
    use super::testing::*;
    use super::*;
    use std::sync::atomic::Ordering;

    const RED: Rgb = Rgb::new(255, 0, 0);
    const LINEAR: LuminosityCurve = LuminosityCurve::Linear;

    #[test]
    fn busy_daemon_never_opens_the_hardware() {
        let dir = temp_dir("busy");
        let bench = Bench::new(&[("A", "/dev/hidraw1")]);
        let mut b = backend(&dir, &bench);
        // The listener accepts connections in its backlog and never answers.
        let listener = std::os::unix::net::UnixListener::bind(dir.join("d.sock")).unwrap();
        let st = b.status();
        assert!(st.daemon && st.busy);
        assert_eq!(
            b.set_color(RED, 100, LINEAR, Target::All).unwrap_err(),
            BUSY_MESSAGE
        );
        assert_eq!(bench.detections(), 0);
        assert!(bench.take_writes().is_empty());

        drop(listener);
        let st = b.status();
        assert!(!st.daemon, "a refused connection means no daemon");
        assert_eq!(st.devices.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn busy_daemon_keeps_the_last_status_and_releases_direct_handles() {
        let dir = temp_dir("busy-last");
        let bench = Bench::new(&[("A", "/dev/hidraw1")]);
        let mut b = backend(&dir, &bench);
        assert_eq!(b.status().devices.len(), 1);
        let _listener = std::os::unix::net::UnixListener::bind(dir.join("d.sock")).unwrap();
        let st = b.status();
        assert!(st.busy);
        assert_eq!(st.devices.len(), 1);
        assert!(b.direct.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn luminosity_without_a_last_action_writes_nothing() {
        let dir = temp_dir("lum");
        let bench = Bench::new(&[("A", "/dev/hidraw1")]);
        let mut b = backend(&dir, &bench);
        let out = b.set_luminosity(80, LINEAR).unwrap();
        assert_eq!(
            out.message,
            "Luminosity is 80%. It applies to the next profile or color."
        );
        assert!(bench.take_writes().is_empty());
        assert_eq!(b.status().luminosity, 80);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_direct_command_sends_the_mode_again() {
        let dir = temp_dir("mode-again");
        let bench = Bench::new(&[("A", "/dev/hidraw1")]);
        let mut b = backend(&dir, &bench);
        b.set_color(RED, 100, LINEAR, Target::All).unwrap();
        b.set_color(RED, 90, LINEAR, Target::All).unwrap();
        assert_eq!(bench.reacquired.load(Ordering::SeqCst), 1, "one series");
        b.direct_mode_keeper.clear();
        b.set_luminosity(50, LINEAR).unwrap();
        assert_eq!(bench.reacquired.load(Ordering::SeqCst), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn luminosity_scales_the_last_color() {
        let dir = temp_dir("lum-last");
        let bench = Bench::new(&[("A", "/dev/hidraw1")]);
        let mut b = backend(&dir, &bench);
        b.set_color(RED, 100, LINEAR, Target::All).unwrap();
        bench.take_writes();
        b.set_luminosity(0, LINEAR).unwrap();
        assert_eq!(
            bench.take_writes(),
            vec![("/dev/hidraw1".to_string(), 0, vec![Rgb::BLACK; 2])]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn commands_fail_when_no_controller_matches() {
        let dir = temp_dir("none");
        let bench = Bench::new(&[]);
        let mut b = backend(&dir, &bench);
        let none = "ARGBfy found no supported RGB/ARGB controllers";
        assert_eq!(
            b.set_color(RED, 100, LINEAR, Target::All).unwrap_err(),
            none
        );
        assert_eq!(
            b.apply_profile("Dark Zero", None, LINEAR, Target::All)
                .unwrap_err(),
            none
        );
        assert_eq!(
            b.apply_gradient(&[RED], 4, false, 100, LINEAR, Target::All)
                .unwrap_err(),
            none
        );
        bench.connect(&[("A", "/dev/hidraw1")]);
        b.reload().unwrap();
        assert_eq!(
            b.set_color(RED, 100, LINEAR, Target::Device(3))
                .unwrap_err(),
            "device index 3 out of range (0..1)"
        );
        assert_eq!(
            b.set_color(RED, 100, LINEAR, Target::Zone(0, 9))
                .unwrap_err(),
            "zone 9 not found"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn write_error_or_hotplug_detects_again() {
        let dir = temp_dir("stale");
        let bench = Bench::new(&[("A", "/dev/hidraw1"), ("B", "/dev/hidraw2")]);
        let mut b = backend(&dir, &bench);
        b.status();
        b.status();
        assert_eq!(bench.detections(), 1);

        bench.broken.lock().unwrap().push("/dev/hidraw1".into());
        let out = b.set_color(RED, 100, LINEAR, Target::All).unwrap();
        assert_eq!(out.warnings.len(), 1);
        assert_eq!(
            bench.take_writes(),
            vec![("/dev/hidraw2".to_string(), 0, vec![RED; 2])]
        );
        b.status();
        assert_eq!(bench.detections(), 2);

        *bench.changed.lock().unwrap() = true;
        bench.connect(&[("B", "/dev/hidraw2")]);
        assert_eq!(b.status().devices.len(), 1);
        assert_eq!(bench.detections(), 3);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn luminosity_follows_the_controller_of_the_last_action() {
        let dir = temp_dir("follow");
        let bench = Bench::new(&[("A", "/dev/hidraw1"), ("B", "/dev/hidraw2")]);
        let mut b = backend(&dir, &bench);
        b.set_color(RED, 100, LINEAR, Target::Device(1)).unwrap();
        bench.connect(&[("B", "/dev/hidraw7")]);
        b.reload().unwrap();
        bench.take_writes();
        b.set_luminosity(100, LINEAR).unwrap();
        assert_eq!(bench.take_writes()[0].0, "/dev/hidraw7");
        bench.connect(&[("A", "/dev/hidraw1")]);
        b.reload().unwrap();
        assert!(b.set_luminosity(50, LINEAR).is_err());
        assert!(bench.take_writes().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn software_effect_without_the_daemon_gives_a_warning() {
        let dir = temp_dir("soft");
        let bench = Bench::new(&[("A", "/dev/hidraw1")]);
        let mut b = backend(&dir, &bench);
        let out = b
            .apply_profile("Candle Flicker", Some(100), LINEAR, Target::All)
            .unwrap();
        assert!(
            out.warnings
                .iter()
                .any(|w| w.contains("without the daemon")),
            "{:?}",
            out.warnings
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn device_ref_needs_the_location_for_equal_controllers() {
        let a = info("", "/dev/hidraw1");
        let b = info("", "/dev/hidraw2");
        let r = DeviceRef::new(&[&a, &b], 0).unwrap();
        assert_eq!(r.find(&[&b, &a]), Some(1));
        assert_eq!(
            r.find(&[&b]),
            None,
            "the equal controller is not the target"
        );
        let s = info("S", "/dev/hidraw1");
        let moved = info("S", "/dev/hidraw9");
        let r = DeviceRef::new(&[&s, &b], 0).unwrap();
        assert_eq!(r.find(&[&b, &moved]), Some(1));
    }

    #[cfg(unix)]
    #[test]
    fn animated_gradient_without_the_daemon_gives_a_warning() {
        let dir = temp_dir("grad");
        let bench = Bench::new(&[("A", "/dev/hidraw1")]);
        let mut b = backend(&dir, &bench);
        let palette = [Rgb::WHITE, Rgb::BLACK];
        let mut warns = |animate| {
            let out = b.apply_gradient(&palette, 12, animate, 100, LINEAR, Target::All);
            let warnings = out.unwrap().warnings;
            warnings.iter().any(|w| w.contains("without the daemon"))
        };
        assert!(!warns(false));
        assert!(warns(true));

        argbfy_core::profile::set_gradient_animation_in(&dir.join("profiles"), "sunset", true)
            .unwrap();
        let out = b.apply_profile("sunset", Some(100), LINEAR, Target::All);
        assert!(out.unwrap().warnings[0].contains("without the daemon"));
        bench.take_writes();
        let out = b.profile_changed("sunset").unwrap();
        assert!(out.warnings[0].contains("without the daemon"), "{out:?}");
        assert!(bench.take_writes().is_empty(), "the first frame is equal");
        let _ = std::fs::remove_dir_all(dir);
    }
}
