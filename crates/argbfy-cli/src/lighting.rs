//! Lighting actions, and the ordered list that the daemon replays.

use argbfy_core::animation::{is_renderable, render_frame, render_gradient};
use argbfy_core::color::{scale_colors, LuminosityCurve, Rgb};
use argbfy_core::config::AppConfig;
use argbfy_core::controller::RgbController;
use argbfy_core::profile::{find_profile, Profile, ProfileCategory, ProfileEffect};
use std::collections::HashMap;
use std::path::Path;

pub type Controllers = Vec<Box<dyn RgbController>>;

/// Brightness of a lighting action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    pub luminosity: u8,
    pub curve: LuminosityCurve,
}

/// What a lighting command shows, without its target and its luminosity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lighting {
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

impl Lighting {
    /// Name for the 'active profile' field of the daemon status.
    pub fn label(&self) -> String {
        match self {
            Lighting::Profile(name) => name.clone(),
            Lighting::Color(color) => format!("Color {color}"),
            Lighting::Gradient { .. } => "Custom gradient".to_string(),
            Lighting::Mode { mode, .. } => format!("Mode {mode}"),
        }
    }

    /// The profile that gives this lighting. Named profiles come from disk.
    fn resolve(&self) -> Result<Profile, String> {
        let effect = match self {
            Lighting::Profile(name) => {
                return find_profile(name).ok_or_else(|| format!("profile '{name}' not found"));
            }
            Lighting::Color(color) => ProfileEffect::Solid { color: *color },
            Lighting::Gradient { palette, .. } if palette.is_empty() => {
                return Err("gradient needs at least one color stop".to_string());
            }
            Lighting::Gradient {
                palette,
                cycle_leds,
                animate,
            } => ProfileEffect::Gradient {
                palette: palette.clone(),
                cycle_leds: *cycle_leds,
                animate: *animate,
            },
            Lighting::Mode { mode, color } => ProfileEffect::HardwareMode {
                mode: mode.clone(),
                color: *color,
            },
        };
        Ok(Profile {
            name: self.label(),
            category: ProfileCategory::Custom,
            description: String::new(),
            effect,
            luminosity: 100,
        })
    }
}

/// Result of a lighting command that at least one controller accepted.
#[derive(Debug)]
pub struct Applied {
    pub message: String,
    pub warnings: Vec<String>,
    /// Controllers that accepted the command.
    pub succeeded: Vec<usize>,
    /// Controllers that returned an error. `warnings` contains each error.
    pub failed: Vec<usize>,
}

pub fn target_indices(len: usize, device: Option<usize>) -> Result<Vec<usize>, String> {
    if len == 0 {
        return Err("ARGBfy found no supported RGB/ARGB controllers".to_string());
    }
    match device {
        Some(idx) if idx < len => Ok(vec![idx]),
        Some(idx) => Err(format!("device index {idx} out of range (0..{len})")),
        None => Ok((0..len).collect()),
    }
}

fn apply_to_one(
    prof: &Profile,
    ctrl: &mut dyn RgbController,
    zone: Option<usize>,
    luminosity: Option<u8>,
    curve: LuminosityCurve,
) -> Result<Option<String>, String> {
    match zone {
        Some(z) => prof.apply_to_zone(ctrl, z, luminosity, curve),
        None => prof.apply(ctrl, luminosity, curve),
    }
    .map_err(|e| e.to_string())
}

/// Apply lighting to one controller or to all controllers.
///
/// With `device: None`, a controller that fails does not stop the others. Its
/// error becomes a warning. The result is an error only when all fail.
pub fn apply_lighting(
    ctrls: &mut [Box<dyn RgbController>],
    lighting: &Lighting,
    luminosity: Option<u8>,
    curve: LuminosityCurve,
    device: Option<usize>,
    zone: Option<usize>,
) -> Result<Applied, String> {
    let prof = lighting.resolve()?;
    // Check the zone before the first write. The client can have an old device list.
    if let (Some(d), Some(z)) = (device, zone) {
        let count = ctrls.get(d).map_or(0, |c| c.zones().len());
        if d < ctrls.len() && z >= count {
            return Err(format!("zone index {z} out of range (0..{count})"));
        }
    }
    let mut warnings = Vec::new();
    let mut failures = Vec::new();
    let mut succeeded = Vec::new();
    let mut failed = Vec::new();
    for idx in target_indices(ctrls.len(), device)? {
        let ctrl = ctrls[idx].as_mut();
        let result = match (lighting, luminosity) {
            // Without a luminosity, keep the brightness of the hardware mode.
            (Lighting::Mode { mode, color }, None) if ctrl.find_mode(mode).is_some() => {
                let mode_idx = ctrl.find_mode(mode).unwrap_or_default();
                ctrl.set_mode(mode_idx, *color, None)
                    .map(|()| None)
                    .map_err(|e| e.to_string())
            }
            _ => apply_to_one(&prof, ctrl, zone, luminosity, curve),
        };
        match result {
            Ok(warning) => {
                succeeded.push(idx);
                warnings.extend(warning);
            }
            Err(e) if device.is_some() => return Err(e),
            Err(e) => {
                failed.push(idx);
                failures.push(format!("{}: {e}", ctrl.info().name));
            }
        }
    }
    if succeeded.is_empty() {
        return Err(failures.join("; "));
    }
    warnings.extend(failures);
    let target = match (device, zone) {
        (Some(d), Some(z)) => {
            let ctrl = &ctrls[d];
            format!(
                "[{d}] {} zone {z} ('{}')",
                ctrl.info().name,
                ctrl.zones()[z].name
            )
        }
        (None, Some(z)) => format!("zone {z} of {} device(s)", succeeded.len()),
        _ => format!("{} device(s)", succeeded.len()),
    };
    Ok(Applied {
        message: describe(lighting, &prof, luminosity, curve, &target),
        warnings,
        succeeded,
        failed,
    })
}

fn describe(
    lighting: &Lighting,
    prof: &Profile,
    luminosity: Option<u8>,
    curve: LuminosityCurve,
    target: &str,
) -> String {
    let at = luminosity
        .map(|l| format!(" at {l}% luminosity"))
        .unwrap_or_default();
    match lighting {
        Lighting::Profile(_) => {
            let kind = match prof.effect {
                ProfileEffect::Solid { .. } => "solid",
                ProfileEffect::Gradient { animate: true, .. } => "animated gradient",
                ProfileEffect::Gradient { .. } => "gradient",
                ProfileEffect::HardwareMode { .. } => "hardware mode",
            };
            format!("Applied profile '{}' ({kind}){at} to {target}", prof.name)
        }
        Lighting::Color(color) => {
            let l = luminosity.unwrap_or(100);
            let scaled = color.scale_luminosity(l, curve);
            format!("Set color {color} (effective {scaled} at {l}%) on {target}")
        }
        Lighting::Gradient { palette, .. } => format!(
            "Applied custom gradient ({} stops){at} to {target}",
            palette.len()
        ),
        Lighting::Mode { mode, .. } => format!("Set mode '{mode}' on {target}"),
    }
}

/// Identity of a controller that stays the same after a rescan.
///
/// Two equal controllers without a serial number have the same `config_key`, so
/// `ordinal` separates them by their order in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceKey {
    config_key: String,
    ordinal: usize,
}

pub fn device_keys(ctrls: &[Box<dyn RgbController>]) -> Vec<DeviceKey> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    ctrls
        .iter()
        .map(|c| {
            let config_key = c.info().config_key();
            let count = seen.entry(config_key.clone()).or_default();
            *count += 1;
            DeviceKey {
                config_key,
                ordinal: *count - 1,
            }
        })
        .collect()
}

#[derive(Debug, Clone)]
struct Entry {
    /// `None` is all controllers.
    device: Option<DeviceKey>,
    /// `None` is all zones.
    zone: Option<usize>,
    lighting: Lighting,
    level: Level,
}

/// An entry with its profile, or `None` when the profile does not exist now.
type Step<'a> = (&'a Entry, Option<Profile>);

fn native_hardware_mode(prof: &Profile, ctrl: &dyn RgbController) -> bool {
    matches!(&prof.effect, ProfileEffect::HardwareMode { mode, .. } if ctrl.find_mode(mode).is_some())
}

/// True when a step changes all zones of the controller. A native hardware mode
/// does this also when the user selects one zone.
fn covers_controller(step: &Step<'_>, ctrl: &dyn RgbController) -> bool {
    step.0.zone.is_none()
        || step
            .1
            .as_ref()
            .is_some_and(|p| native_hardware_mode(p, ctrl))
}

/// Steps that decide what the controller shows now, oldest first.
fn steps_for<'s, 'a>(
    steps: &'s [Step<'a>],
    key: &DeviceKey,
    ctrl: &dyn RgbController,
) -> Vec<&'s Step<'a>> {
    let mut mine: Vec<&Step<'_>> = steps
        .iter()
        .filter(|s| s.0.device.as_ref().is_none_or(|d| d == key))
        .collect();
    let start = mine
        .iter()
        .rposition(|s| covers_controller(s, ctrl))
        .unwrap_or(0);
    mine.split_off(start)
}

/// Result of a replay of the action list.
#[derive(Debug, Default)]
pub struct Replay {
    /// Controllers that have an entry in the list.
    pub targeted: usize,
    pub succeeded: Vec<usize>,
    pub failed: Vec<usize>,
    pub warnings: Vec<String>,
}

/// What the daemon renders frame by frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Animation {
    Effect {
        mode: String,
        color: Option<Rgb>,
    },
    Gradient {
        palette: Vec<Rgb>,
        cycle_leds: usize,
    },
}

impl Animation {
    /// Colors of one zone with `count` LEDs at `time_s` seconds.
    pub fn frame(&self, count: usize, time_s: f64, level: Level) -> Vec<Rgb> {
        let Level { luminosity, curve } = level;
        match self {
            Animation::Effect { mode, color } => scale_colors(
                &render_frame(mode, count, time_s, *color),
                luminosity,
                curve,
            ),
            // Scale the palette first, as the still gradient does.
            Animation::Gradient {
                palette,
                cycle_leds,
            } => {
                let palette = scale_colors(palette, luminosity, curve);
                render_gradient(&palette, count, *cycle_leds, time_s)
            }
        }
    }
}

/// A controller and the zones that the daemon animates in software.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimTarget {
    pub device: usize,
    pub zones: Vec<usize>,
    pub animation: Animation,
    pub level: Level,
}

#[derive(Debug, Default)]
pub struct AnimationPlan {
    pub targets: Vec<AnimTarget>,
    /// True when the animation drives all LEDs that the action list controls.
    pub complete: bool,
}

/// Lighting commands that together give the current state of all controllers.
#[derive(Debug, Clone, Default)]
pub struct ActionList {
    entries: Vec<Entry>,
}

impl ActionList {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Add a command, and remove the older commands that it overrides.
    pub fn record(
        &mut self,
        device: Option<DeviceKey>,
        zone: Option<usize>,
        lighting: Lighting,
        level: Level,
    ) {
        self.entries.retain(|e| match (&device, zone) {
            (None, None) => false,
            (None, Some(z)) => e.zone != Some(z),
            (Some(d), None) => e.device.as_ref() != Some(d),
            (Some(d), Some(z)) => e.device.as_ref() != Some(d) || e.zone != Some(z),
        });
        self.entries.push(Entry {
            device,
            zone,
            lighting,
            level,
        });
    }

    /// Set the same brightness for all commands.
    pub fn set_level(&mut self, level: Level) {
        for e in &mut self.entries {
            e.level = level;
        }
    }

    pub fn last_label(&self) -> Option<String> {
        self.entries.last().map(|e| e.lighting.label())
    }

    /// Controllers that have an entry in the list.
    pub fn controlled(&self, ctrls: &[Box<dyn RgbController>]) -> Vec<usize> {
        let keys = device_keys(ctrls);
        (0..ctrls.len())
            .filter(|&i| {
                self.entries
                    .iter()
                    .any(|e| e.device.as_ref().is_none_or(|d| *d == keys[i]))
            })
            .collect()
    }

    /// True when a command is for a controller that is not connected now.
    pub fn has_absent_device(&self, ctrls: &[Box<dyn RgbController>]) -> bool {
        let keys = device_keys(ctrls);
        self.entries
            .iter()
            .filter_map(|e| e.device.as_ref())
            .any(|d| !keys.contains(d))
    }

    /// Controllers that show this profile now, on one zone or on all zones.
    pub fn devices_with_profile(
        &self,
        ctrls: &[Box<dyn RgbController>],
        profile: &str,
    ) -> Vec<usize> {
        let shows = |step: &Step<'_>| {
            matches!(&step.0.lighting, Lighting::Profile(name)
                if name.trim().eq_ignore_ascii_case(profile.trim()))
        };
        let steps = self.steps();
        let keys = device_keys(ctrls);
        (0..ctrls.len())
            .filter(|&i| {
                let mine = steps_for(&steps, &keys[i], ctrls[i].as_ref());
                mine.into_iter().any(shows)
            })
            .collect()
    }

    fn steps(&self) -> Vec<Step<'_>> {
        self.entries
            .iter()
            .map(|e| (e, e.lighting.resolve().ok()))
            .collect()
    }

    /// Send the lighting again. `include` selects the controllers.
    pub fn replay(
        &self,
        ctrls: &mut [Box<dyn RgbController>],
        include: impl Fn(usize) -> bool,
    ) -> Replay {
        let steps = self.steps();
        let mut out = Replay::default();
        for (idx, key) in device_keys(ctrls).iter().enumerate() {
            let ctrl = ctrls[idx].as_mut();
            let mine = steps_for(&steps, key, ctrl);
            if mine.is_empty() || !include(idx) {
                continue;
            }
            out.targeted += 1;
            let mut error = None;
            for (entry, prof) in mine {
                let Level { luminosity, curve } = entry.level;
                let result = match prof {
                    Some(p) => apply_to_one(p, ctrl, entry.zone, Some(luminosity), curve),
                    None => Err(format!("profile '{}' not found", entry.lighting.label())),
                };
                match result {
                    Ok(warning) => out.warnings.extend(warning),
                    Err(e) => error = Some(e),
                }
            }
            match error {
                None => out.succeeded.push(idx),
                Some(e) => {
                    out.failed.push(idx);
                    out.warnings.push(format!("{}: {e}", ctrl.info().name));
                }
            }
        }
        out
    }

    /// Find the zones that need a software animation.
    pub fn animation_plan(&self, ctrls: &[Box<dyn RgbController>]) -> AnimationPlan {
        let steps = self.steps();
        let mut targets = Vec::new();
        let mut complete = true;
        for (idx, key) in device_keys(ctrls).iter().enumerate() {
            let ctrl = ctrls[idx].as_ref();
            let mine = steps_for(&steps, key, ctrl);
            let mut zones = vec![Vec::new(); mine.len()];
            for (zi, zone) in ctrl.zones().iter().enumerate() {
                let owner = mine
                    .iter()
                    .rposition(|s| s.0.zone == Some(zi) || covers_controller(s, ctrl));
                if let Some(owner) = owner.filter(|_| zone.leds_count > 0) {
                    zones[owner].push(zi);
                }
            }
            for ((entry, prof), zones) in mine.into_iter().zip(zones) {
                if zones.is_empty() {
                    continue;
                }
                let effect = prof.as_ref().map(|p| &p.effect);
                let animation = match effect {
                    Some(ProfileEffect::HardwareMode { mode, color }) => {
                        software_mode(ctrl, mode, *color, entry.level.luminosity).map(|mode| {
                            Animation::Effect {
                                mode,
                                color: *color,
                            }
                        })
                    }
                    Some(ProfileEffect::Gradient {
                        palette,
                        cycle_leds,
                        animate: true,
                    }) if palette.len() > 1 && entry.level.luminosity > 0 => {
                        Some(Animation::Gradient {
                            palette: palette.clone(),
                            cycle_leds: *cycle_leds,
                        })
                    }
                    _ => None,
                };
                match animation {
                    Some(animation) => targets.push(AnimTarget {
                        device: idx,
                        zones,
                        animation,
                        level: entry.level,
                    }),
                    None => complete = false,
                }
            }
        }
        complete &= !targets.is_empty();
        AnimationPlan { targets, complete }
    }
}

/// The mode that the daemon must animate in software on this controller:
/// - the controller does not have the effect, but ARGBfy can render it
///   (for example "Candle Flicker"), at any luminosity above 0, or
/// - the controller has the effect but cannot dim it in hardware, and the
///   luminosity is between 1% and 99%.
fn software_mode(
    ctrl: &dyn RgbController,
    mode: &str,
    color: Option<Rgb>,
    luminosity: u8,
) -> Option<String> {
    if luminosity == 0 {
        return None;
    }
    let Some(mi) = ctrl.find_mode(mode) else {
        return is_renderable(mode).then(|| mode.to_string());
    };
    let m = &ctrl.modes()[mi];
    let caps = m.capabilities;
    let dims_in_hardware =
        caps.hardware_brightness || (color.is_some() && (caps.mode_specific_color || caps.per_led));
    (luminosity < 100 && !dims_in_hardware && is_renderable(&m.name)).then(|| m.name.clone())
}

/// Resize a zone and save the size of the controller in the configuration file.
pub fn resize_and_persist(
    ctrls: &mut [Box<dyn RgbController>],
    config: &mut AppConfig,
    config_path: &Path,
    device: usize,
    zone: usize,
    count: usize,
) -> Result<String, String> {
    let ctrl = ctrls
        .get_mut(device)
        .ok_or_else(|| format!("device index {device} not found"))?;
    ctrl.resize_zone(zone, count).map_err(|e| e.to_string())?;
    let key = ctrl.info().config_key();
    let sizes: Vec<usize> = ctrl.zones().iter().map(|z| z.leds_count).collect();
    // Read the file again, so the settings that the GUI saved after the daemon
    // started stay in the file.
    let mut on_disk = AppConfig::load_from(config_path);
    on_disk.set_zone_size(&key, zone, &sizes, count);
    on_disk.save_to(config_path).map_err(|e| e.to_string())?;
    config.zone_sizes = on_disk.zone_sizes;
    Ok(format!(
        "Resized [{device}] {} zone {zone} ('{}') to {count} LEDs (saved to {})",
        ctrl.info().name,
        ctrl.zones()[zone].name,
        config_path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use argbfy_core::drivers::asus_aura::AsusAuraController;
    use argbfy_core::transport::{HidDeviceInfo, MockHidHandle};

    fn mock_asus() -> (Controllers, MockHidHandle) {
        let dev = HidDeviceInfo {
            path: "/dev/hidraw4".into(),
            vendor_id: 0x0B05,
            product_id: 0x19AF,
            serial_number: "T".into(),
            manufacturer: "ASUS".into(),
            product: "AURA LED Controller".into(),
            interface_number: 2,
            usage_page: 0xFF72,
            usage: 0x00A1,
        };
        let handle = MockHidHandle::new();
        let ctrl = AsusAuraController::new(&dev, Box::new(handle.clone())).unwrap();
        (vec![Box::new(ctrl)], handle)
    }

    const CURVE: LuminosityCurve = LuminosityCurve::Perceptual;

    #[test]
    fn software_mode_depends_on_the_effect_and_the_luminosity() {
        let (ctrls, _) = mock_asus();
        let mode = |name, lum| software_mode(ctrls[0].as_ref(), name, None, lum);
        assert_eq!(mode("Candle Flicker", 100), Some("Candle Flicker".into()));
        assert_eq!(mode("Candle Flicker", 0), None);
        // Rainbow has no hardware brightness, so ARGBfy dims it in software.
        assert_eq!(mode("Rainbow", 100), None);
        assert_eq!(mode("rainbow", 50), Some("Rainbow".into()));
        assert_eq!(mode("No Such Effect", 50), None);
    }

    #[test]
    fn software_effect_on_one_zone_writes_only_that_zone() {
        let (mut ctrls, handle) = mock_asus();
        let before = handle.recorded_writes().len();
        let candle = Lighting::Profile("Candle Flicker".into());
        apply_lighting(&mut ctrls, &candle, Some(80), CURVE, Some(0), Some(2)).unwrap();
        let direct: Vec<Vec<u8>> = handle.recorded_writes()[before..]
            .iter()
            .filter(|p| p[1] == 0x40)
            .cloned()
            .collect();
        assert!(!direct.is_empty());
        // Zone 2 is ARGB header 2, direct channel 0x01.
        assert!(direct.iter().all(|p| p[2] & 0x0F == 0x01));
    }

    #[test]
    fn software_only_profiles_apply_without_error() {
        let (mut ctrls, _) = mock_asus();
        for name in [
            "Candle Flicker",
            "Fireplace",
            "Heartbeat",
            "Comet Cyan",
            "Starfield",
            "Police Lights",
        ] {
            let lighting = Lighting::Profile(name.into());
            apply_lighting(&mut ctrls, &lighting, Some(60), CURVE, None, None)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
}
