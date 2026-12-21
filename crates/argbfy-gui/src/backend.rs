//! Backend access layer shared by the desktop window and the tray icon.
//!
//! Prefers the local ARGBfy daemon (so HID handles are never contended) and
//! falls back to opening controllers directly when the daemon is not running.

use argbfy_core::color::{scale_colors, LuminosityCurve, Rgb};
use argbfy_core::config::AppConfig;
use argbfy_core::controller::{DeviceSnapshot, RgbController};
use argbfy_core::drivers::DriverRegistry;
use argbfy_core::ipc::{send_request, DaemonRequest, DaemonResponse};
use argbfy_core::profile::{
    apply_zone_gradient, find_profile, Profile, ProfileCategory, ProfileEffect,
};
use argbfy_core::transport::HidApiTransport;
use std::path::PathBuf;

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
}

#[derive(Debug, Clone)]
pub struct Status {
    pub daemon: bool,
    pub devices: Vec<DeviceSnapshot>,
    pub active_profile: Option<String>,
    pub luminosity: u8,
    pub curve: LuminosityCurve,
}

#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub message: String,
    pub warnings: Vec<String>,
}

/// Last command issued by this process while in direct (no daemon) mode.
#[derive(Debug, Clone)]
enum DirectLast {
    Profile {
        name: String,
        target: Target,
    },
    Color {
        color: Rgb,
        target: Target,
    },
    Gradient {
        palette: Vec<Rgb>,
        cycle_leds: usize,
        target: Target,
    },
    Mode {
        mode: String,
        color: Option<Rgb>,
        device: Option<usize>,
    },
}

const EMPTY_REDETECT: std::time::Duration = std::time::Duration::from_secs(20);

pub struct Backend {
    socket: PathBuf,
    direct: Option<Vec<Box<dyn RgbController>>>,
    /// When direct detection last found nothing. An empty result is detected
    /// again after `EMPTY_REDETECT`, not on each 3 s refresh (detection can
    /// take seconds with network endpoints and runs on the UI thread).
    direct_empty_at: Option<std::time::Instant>,
    direct_active: Option<String>,
    direct_luminosity: u8,
    direct_last: Option<DirectLast>,
}

impl Default for Backend {
    fn default() -> Self {
        Self::new()
    }
}

impl Backend {
    pub fn new() -> Self {
        let cfg = AppConfig::load();
        Self {
            socket: AppConfig::default_socket_path(),
            direct: None,
            direct_active: None,
            direct_luminosity: cfg.default_luminosity.min(100),
            direct_last: None,
            direct_empty_at: None,
        }
    }

    fn daemon_alive(&self) -> bool {
        matches!(
            send_request(&self.socket, &DaemonRequest::Ping),
            Ok(DaemonResponse::Pong { .. })
        )
    }

    fn request(&self, req: &DaemonRequest) -> Result<Outcome, String> {
        match send_request(&self.socket, req) {
            Ok(DaemonResponse::Ok { message, warnings }) => Ok(Outcome { message, warnings }),
            Ok(DaemonResponse::Error { message }) => Err(message),
            Ok(other) => Ok(Outcome {
                message: format!("{other:?}"),
                warnings: Vec::new(),
            }),
            Err(e) => Err(format!("daemon communication failed: {e}")),
        }
    }

    fn direct_controllers(&mut self) -> &mut Vec<Box<dyn RgbController>> {
        // An empty result (e.g. udev ACL not applied yet right after login) is
        // not cached, so the next refresh detects again.
        if self.direct.as_ref().is_some_and(|d| d.is_empty())
            && self
                .direct_empty_at
                .is_none_or(|t| t.elapsed() >= EMPTY_REDETECT)
        {
            self.direct = None;
        }
        if self.direct.is_none() {
            let cfg = AppConfig::load();
            let ctrls = HidApiTransport::new()
                .map(|t| DriverRegistry::new().detect_all(&t, &cfg))
                .unwrap_or_default();
            self.direct_empty_at = ctrls.is_empty().then(std::time::Instant::now);
            self.direct = Some(ctrls);
        }
        self.direct.as_mut().unwrap()
    }

    /// Read current controller list and lighting state.
    pub fn status(&mut self) -> Status {
        if self.daemon_alive() {
            self.direct = None;
            match send_request(&self.socket, &DaemonRequest::Status) {
                Ok(DaemonResponse::State {
                    devices,
                    active_profile,
                    luminosity,
                    curve,
                    ..
                }) => {
                    return Status {
                        daemon: true,
                        devices,
                        active_profile,
                        luminosity,
                        curve,
                    }
                }
                _ => {
                    // Older daemon without Status support.
                    if let Ok(DaemonResponse::Devices { devices }) =
                        send_request(&self.socket, &DaemonRequest::List)
                    {
                        let cfg = AppConfig::load();
                        return Status {
                            daemon: true,
                            devices,
                            active_profile: None,
                            luminosity: cfg.default_luminosity,
                            curve: cfg.luminosity_curve,
                        };
                    }
                }
            }
        }
        let cfg = AppConfig::load();
        let devices = self
            .direct_controllers()
            .iter()
            .enumerate()
            .map(|(i, c)| c.snapshot(i))
            .collect();
        Status {
            daemon: false,
            devices,
            active_profile: self.direct_active.clone(),
            luminosity: self.direct_luminosity,
            curve: cfg.luminosity_curve,
        }
    }

    pub fn apply_profile(
        &mut self,
        profile: &str,
        luminosity: Option<u8>,
        curve: LuminosityCurve,
        target: Target,
    ) -> Result<Outcome, String> {
        if self.daemon_alive() {
            return self.request(&DaemonRequest::ApplyProfile {
                profile: profile.to_string(),
                luminosity,
                curve,
                device: target.device(),
                zone: target.zone(),
            });
        }
        let prof = find_profile(profile).ok_or_else(|| format!("profile '{profile}' not found"))?;
        let mut warnings = Vec::new();
        {
            let ctrls = self.direct_controllers();
            match target {
                Target::Zone(d, z) => {
                    let ctrl = ctrls
                        .get_mut(d)
                        .ok_or_else(|| format!("device {d} not found"))?;
                    if let Some(w) = prof
                        .apply_to_zone(ctrl.as_mut(), z, luminosity, curve)
                        .map_err(|e| e.to_string())?
                    {
                        warnings.push(w);
                    }
                }
                _ => {
                    for (i, c) in ctrls.iter_mut().enumerate() {
                        if target.device().is_some_and(|d| d != i) {
                            continue;
                        }
                        if let Some(w) = c_apply(&prof, c.as_mut(), luminosity, curve)? {
                            warnings.push(w);
                        }
                    }
                }
            }
        }
        self.direct_active = Some(prof.name.clone());
        // Dark Zero turns LEDs off without resetting the user's luminosity.
        let is_dark_zero = prof.name.trim().eq_ignore_ascii_case("Dark Zero");
        if !(is_dark_zero && luminosity.is_none()) {
            self.direct_luminosity = luminosity.unwrap_or(prof.luminosity).min(100);
        }
        self.direct_last = Some(DirectLast::Profile {
            name: prof.name.clone(),
            target,
        });
        Ok(Outcome {
            message: format!("Applied profile '{}'", prof.name),
            warnings,
        })
    }

    pub fn set_color(
        &mut self,
        color: Rgb,
        luminosity: u8,
        curve: LuminosityCurve,
        target: Target,
    ) -> Result<Outcome, String> {
        if self.daemon_alive() {
            return self.request(&DaemonRequest::SetColor {
                color,
                luminosity,
                curve,
                device: target.device(),
                zone: target.zone(),
            });
        }
        let scaled = color.scale_luminosity(luminosity, curve);
        {
            let ctrls = self.direct_controllers();
            match target {
                Target::Zone(d, z) => {
                    let ctrl = ctrls
                        .get_mut(d)
                        .ok_or_else(|| format!("device {d} not found"))?;
                    let count = ctrl
                        .zones()
                        .get(z)
                        .ok_or_else(|| format!("zone {z} not found"))?
                        .leds_count;
                    ctrl.set_zone_leds(z, &vec![scaled; count])
                        .map_err(|e| e.to_string())?;
                }
                _ => {
                    for (i, c) in ctrls.iter_mut().enumerate() {
                        if target.device().is_some_and(|d| d != i) {
                            continue;
                        }
                        let total = c.total_leds();
                        c.set_all_leds(&vec![scaled; total])
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        self.direct_active = Some(format!("Color {color}"));
        self.direct_luminosity = luminosity.min(100);
        self.direct_last = Some(DirectLast::Color { color, target });
        Ok(Outcome {
            message: format!("Set color {color} at {luminosity}%"),
            warnings: Vec::new(),
        })
    }

    pub fn apply_gradient(
        &mut self,
        palette: &[Rgb],
        cycle_leds: usize,
        luminosity: u8,
        curve: LuminosityCurve,
        target: Target,
    ) -> Result<Outcome, String> {
        if palette.is_empty() {
            return Err("add at least one gradient stop".into());
        }
        if self.daemon_alive() {
            return self.request(&DaemonRequest::ApplyGradient {
                palette: palette.to_vec(),
                cycle_leds,
                luminosity,
                curve,
                device: target.device(),
                zone: target.zone(),
            });
        }
        let scaled = scale_colors(palette, luminosity, curve);
        {
            let ctrls = self.direct_controllers();
            match target {
                Target::Zone(d, z) => {
                    let ctrl = ctrls
                        .get_mut(d)
                        .ok_or_else(|| format!("device {d} not found"))?;
                    apply_zone_gradient(ctrl.as_mut(), z, &scaled, cycle_leds)
                        .map_err(|e| e.to_string())?;
                }
                _ => {
                    let prof = Profile {
                        name: "Custom gradient".into(),
                        category: ProfileCategory::Custom,
                        description: String::new(),
                        effect: ProfileEffect::Gradient {
                            palette: palette.to_vec(),
                            cycle_leds,
                        },
                        luminosity: 100,
                    };
                    for (i, c) in ctrls.iter_mut().enumerate() {
                        if target.device().is_some_and(|d| d != i) {
                            continue;
                        }
                        prof.apply(c.as_mut(), Some(luminosity), curve)
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        self.direct_active = Some("Custom gradient".into());
        self.direct_luminosity = luminosity.min(100);
        self.direct_last = Some(DirectLast::Gradient {
            palette: palette.to_vec(),
            cycle_leds,
            target,
        });
        Ok(Outcome {
            message: format!("Applied custom gradient at {luminosity}%"),
            warnings: Vec::new(),
        })
    }

    pub fn set_mode(
        &mut self,
        mode: &str,
        color: Option<Rgb>,
        luminosity: Option<u8>,
        device: Option<usize>,
    ) -> Result<Outcome, String> {
        if self.daemon_alive() {
            return self.request(&DaemonRequest::SetMode {
                mode: mode.to_string(),
                color,
                luminosity,
                device,
            });
        }
        let mut applied = 0;
        {
            let ctrls = self.direct_controllers();
            for (i, c) in ctrls.iter_mut().enumerate() {
                if device.is_some_and(|d| d != i) {
                    continue;
                }
                if let Some(idx) = c.find_mode(mode) {
                    c.set_mode(idx, color, luminosity)
                        .map_err(|e| e.to_string())?;
                    applied += 1;
                }
            }
        }
        if applied == 0 {
            return Err(format!("mode '{mode}' is not supported by the target"));
        }
        self.direct_active = Some(format!("Mode {mode}"));
        if let Some(l) = luminosity {
            self.direct_luminosity = l.min(100);
        }
        self.direct_last = Some(DirectLast::Mode {
            mode: mode.to_string(),
            color,
            device,
        });
        Ok(Outcome {
            message: format!("Set mode '{mode}' on {applied} device(s)"),
            warnings: Vec::new(),
        })
    }

    pub fn set_luminosity(
        &mut self,
        luminosity: u8,
        curve: LuminosityCurve,
    ) -> Result<Outcome, String> {
        let lum = luminosity.min(100);
        if self.daemon_alive() {
            return self.request(&DaemonRequest::SetLuminosity {
                luminosity: lum,
                curve,
            });
        }
        let last = self.direct_last.clone();
        let out = match last {
            Some(DirectLast::Profile { name, target }) => {
                self.apply_profile(&name, Some(lum), curve, target)?
            }
            Some(DirectLast::Color { color, target }) => {
                self.set_color(color, lum, curve, target)?
            }
            Some(DirectLast::Gradient {
                palette,
                cycle_leds,
                target,
            }) => self.apply_gradient(&palette, cycle_leds, lum, curve, target)?,
            Some(DirectLast::Mode {
                mode,
                color,
                device,
            }) => self.set_mode(&mode, color, Some(lum), device)?,
            None => self.apply_profile("Dark Zero", Some(lum), curve, Target::All)?,
        };
        self.direct_luminosity = lum;
        Ok(out)
    }

    pub fn resize_zone(
        &mut self,
        device: usize,
        zone: usize,
        size: usize,
    ) -> Result<Outcome, String> {
        if self.daemon_alive() {
            return self.request(&DaemonRequest::ResizeZone { device, zone, size });
        }
        let mut cfg = AppConfig::load();
        let ctrls = self.direct_controllers();
        let ctrl = ctrls
            .get_mut(device)
            .ok_or_else(|| format!("device {device} not found"))?;
        ctrl.resize_zone(zone, size).map_err(|e| e.to_string())?;
        let key = ctrl.info().config_key();
        let sizes: Vec<usize> = ctrl.zones().iter().map(|z| z.leds_count).collect();
        cfg.set_zone_size(&key, zone, &sizes, size);
        cfg.save().map_err(|e| e.to_string())?;
        Ok(Outcome {
            message: format!("Resized zone {zone} to {size} LEDs"),
            warnings: Vec::new(),
        })
    }

    pub fn reload(&mut self) -> Result<Outcome, String> {
        if self.daemon_alive() {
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

fn c_apply(
    prof: &Profile,
    ctrl: &mut dyn RgbController,
    luminosity: Option<u8>,
    curve: LuminosityCurve,
) -> Result<Option<String>, String> {
    prof.apply(ctrl, luminosity, curve)
        .map_err(|e| e.to_string())
}
