//! Lighting profiles, built-in 19-profile catalog, luminosity scaling, and hardware application.

use crate::color::{interpolate_palette, scale_colors, LuminosityCurve, Rgb};
use crate::config::AppConfig;
use crate::controller::{ControllerError, Result, RgbController};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileCategory {
    Utility,
    Gradient,
    Animated,
    /// User-created profiles saved from the desktop utility or CLI.
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProfileEffect {
    /// Solid color pushed to every LED in Direct mode.
    Solid { color: Rgb },
    /// Smooth cyclic gradient across palette pushed in Direct mode.
    Gradient {
        palette: Vec<Rgb>,
        #[serde(default = "default_cycle_leds")]
        cycle_leds: usize,
    },
    /// Native controller hardware effect (e.g. Rainbow, Spectrum Cycle, Breathing).
    HardwareMode {
        mode: String,
        #[serde(default)]
        color: Option<Rgb>,
    },
}

fn default_cycle_leds() -> usize {
    16
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub category: ProfileCategory,
    pub description: String,
    pub effect: ProfileEffect,
    /// Optional baked luminosity percentage (default 100).
    #[serde(default = "default_profile_lum")]
    pub luminosity: u8,
}

fn default_profile_lum() -> u8 {
    100
}

impl Profile {
    /// Returns true if this profile can be luminosity-scaled in software.
    pub fn supports_software_luminosity(&self) -> bool {
        match &self.effect {
            ProfileEffect::Solid { .. } | ProfileEffect::Gradient { .. } => true,
            ProfileEffect::HardwareMode { color, .. } => color.is_some(),
        }
    }

    /// Return a new profile with luminosity scaled to percent (0..=100).
    pub fn scaled(&self, percent: u8, curve: LuminosityCurve, new_name: Option<String>) -> Self {
        let pct = percent.min(100);
        let effect = match &self.effect {
            ProfileEffect::Solid { color } => ProfileEffect::Solid {
                color: color.scale_luminosity(pct, curve),
            },
            ProfileEffect::Gradient {
                palette,
                cycle_leds,
            } => ProfileEffect::Gradient {
                palette: scale_colors(palette, pct, curve),
                cycle_leds: *cycle_leds,
            },
            ProfileEffect::HardwareMode { mode, color } => ProfileEffect::HardwareMode {
                mode: mode.clone(),
                color: color.map(|c| c.scale_luminosity(pct, curve)),
            },
        };
        Self {
            name: new_name.unwrap_or_else(|| self.name.clone()),
            category: self.category,
            description: self.description.clone(),
            effect,
            luminosity: pct,
        }
    }

    /// Apply this profile to a controller, optionally overriding luminosity.
    /// Returns a human-readable warning if a hardware-only animated mode ignores software dimming.
    pub fn apply(
        &self,
        ctrl: &mut dyn RgbController,
        luminosity_override: Option<u8>,
        curve: LuminosityCurve,
    ) -> Result<Option<String>> {
        let effective_lum = luminosity_override.unwrap_or(self.luminosity).min(100);
        let mut warning = None;

        match &self.effect {
            ProfileEffect::Solid { color } => {
                let scaled = color.scale_luminosity(effective_lum, curve);
                let total = ctrl.total_leds();
                if total > 0 {
                    ctrl.set_all_leds(&vec![scaled; total])?;
                }
            }
            ProfileEffect::Gradient {
                palette,
                cycle_leds,
            } => {
                let scaled_palette = scale_colors(palette, effective_lum, curve);
                let zone_counts: Vec<usize> = ctrl.zones().iter().map(|z| z.leds_count).collect();
                for (zi, count) in zone_counts.into_iter().enumerate() {
                    if count == 0 {
                        continue;
                    }
                    let colors = if count == 1 {
                        vec![scaled_palette.first().copied().unwrap_or(Rgb::BLACK)]
                    } else {
                        interpolate_palette(&scaled_palette, count, *cycle_leds)
                    };
                    ctrl.set_zone_leds(zi, &colors)?;
                }
            }
            ProfileEffect::HardwareMode { mode, color } => {
                if effective_lum == 0 {
                    // 0% luminosity always turns LEDs off, including hardware-animated modes.
                    let total = ctrl.total_leds();
                    if total > 0 {
                        ctrl.set_all_leds(&vec![Rgb::BLACK; total])?;
                    }
                    return Ok(None);
                }
                let mode_idx = ctrl.find_mode(mode).ok_or_else(|| {
                    ControllerError::UnsupportedMode(mode.clone(), ctrl.info().name.clone())
                })?;
                let hw_brightness = ctrl.modes()[mode_idx].capabilities.hardware_brightness;
                let scaled_color = color.map(|c| c.scale_luminosity(effective_lum, curve));
                if effective_lum < 100 && !hw_brightness && scaled_color.is_none() {
                    warning = Some(format!(
                        "mode '{}' on '{}' is hardware-animated without a hardware brightness slider; luminosity {}% cannot be applied",
                        mode,
                        ctrl.info().name,
                        effective_lum
                    ));
                }
                ctrl.set_mode(mode_idx, scaled_color, Some(effective_lum))?;
            }
        }
        Ok(warning)
    }
}

/// Apply a solid color (already luminosity-scaled by the caller) to one zone.
pub fn apply_zone_color(ctrl: &mut dyn RgbController, zone_idx: usize, color: Rgb) -> Result<()> {
    let count = ctrl
        .zones()
        .get(zone_idx)
        .ok_or(ControllerError::InvalidZone(zone_idx, ctrl.zones().len()))?
        .leds_count;
    if count == 0 {
        return Ok(());
    }
    ctrl.set_zone_leds(zone_idx, &vec![color; count])
}

/// Apply a cyclic gradient palette to one zone.
pub fn apply_zone_gradient(
    ctrl: &mut dyn RgbController,
    zone_idx: usize,
    palette: &[Rgb],
    cycle_leds: usize,
) -> Result<()> {
    let count = ctrl
        .zones()
        .get(zone_idx)
        .ok_or(ControllerError::InvalidZone(zone_idx, ctrl.zones().len()))?
        .leds_count;
    if count == 0 {
        return Ok(());
    }
    let colors = if count == 1 {
        vec![palette.first().copied().unwrap_or(Rgb::BLACK)]
    } else {
        interpolate_palette(palette, count, cycle_leds.max(1))
    };
    ctrl.set_zone_leds(zone_idx, &colors)
}

impl Profile {
    /// Apply this profile to a single zone of a controller.
    ///
    /// Solid and gradient effects are written per zone. Hardware effects are
    /// controller-wide on most devices, so they fall back to applying the mode
    /// to the whole controller.
    pub fn apply_to_zone(
        &self,
        ctrl: &mut dyn RgbController,
        zone_idx: usize,
        luminosity_override: Option<u8>,
        curve: LuminosityCurve,
    ) -> Result<Option<String>> {
        let effective_lum = luminosity_override.unwrap_or(self.luminosity).min(100);
        match &self.effect {
            ProfileEffect::Solid { color } => {
                apply_zone_color(ctrl, zone_idx, color.scale_luminosity(effective_lum, curve))?;
                Ok(None)
            }
            ProfileEffect::Gradient {
                palette,
                cycle_leds,
            } => {
                let scaled = scale_colors(palette, effective_lum, curve);
                apply_zone_gradient(ctrl, zone_idx, &scaled, *cycle_leds)?;
                Ok(None)
            }
            ProfileEffect::HardwareMode { mode, .. } => {
                let warning = self.apply(ctrl, luminosity_override, curve)?;
                Ok(Some(warning.unwrap_or_else(|| {
                    format!(
                        "hardware mode '{mode}' is controller-wide; applied to all zones of '{}'",
                        ctrl.info().name
                    )
                })))
            }
        }
    }

    /// Representative preview colors for swatches and gradient bars.
    pub fn preview_palette(&self) -> Vec<Rgb> {
        match &self.effect {
            ProfileEffect::Solid { color } => vec![*color],
            ProfileEffect::Gradient { palette, .. } => palette.clone(),
            ProfileEffect::HardwareMode { color, mode } => match color {
                Some(c) => vec![*c],
                None => {
                    if mode.eq_ignore_ascii_case("off") {
                        vec![Rgb::BLACK]
                    } else {
                        [
                            "#FF0000", "#FFFF00", "#00FF00", "#00FFFF", "#0000FF", "#FF00FF",
                        ]
                        .iter()
                        .map(|h| h.parse().unwrap())
                        .collect()
                    }
                }
            },
        }
    }
}

/// Delete a saved profile JSON file by name. Built-in presets can be re-created with 'profile init'.
pub fn validate_profile_name(name: &str) -> Result<&str> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed == "."
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7F)
    {
        return Err(ControllerError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("invalid profile name '{name}'"),
        )));
    }
    Ok(trimmed)
}

pub fn delete_profile(name: &str) -> Result<bool> {
    let safe = validate_profile_name(name)?;
    let path = AppConfig::profiles_dir().join(format!("{safe}.json"));
    if path.is_file() {
        std::fs::remove_file(path)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

/// True if the profile name matches one of the 19 built-in presets.
pub fn is_builtin(name: &str) -> bool {
    builtin_profiles()
        .iter()
        .any(|p| p.name.eq_ignore_ascii_case(name.trim()))
}

fn hex(s: &str) -> Rgb {
    s.parse().expect("valid built-in hex color")
}

/// All 19 built-in ARGBfy presets (4 utility, 10 gradients, 5 hardware animated).
pub fn builtin_profiles() -> Vec<Profile> {
    vec![
        // Utility (4)
        Profile {
            name: "Dark Zero".into(),
            category: ProfileCategory::Utility,
            description: "All LEDs off (#000000), Direct mode".into(),
            effect: ProfileEffect::Solid { color: Rgb::BLACK },
            luminosity: 100,
        },
        Profile {
            name: "warm-white".into(),
            category: ProfileCategory::Utility,
            description: "Warm white (#FFCC88)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FFCC88"),
            },
            luminosity: 100,
        },
        Profile {
            name: "cool-cyan".into(),
            category: ProfileCategory::Utility,
            description: "Cyan (#00D4FF)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#00D4FF"),
            },
            luminosity: 100,
        },
        Profile {
            name: "night-red".into(),
            category: ProfileCategory::Utility,
            description: "Dark red (#440000), low brightness".into(),
            effect: ProfileEffect::Solid {
                color: hex("#440000"),
            },
            luminosity: 100,
        },
        // Gradients (10)
        Profile {
            name: "aurora".into(),
            category: ProfileCategory::Gradient,
            description: "Emerald, teal, and violet gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#00FF87"),
                    hex("#00C8FF"),
                    hex("#7B2CBF"),
                    hex("#00E5A0"),
                ],
                cycle_leds: 20,
            },
            luminosity: 100,
        },
        Profile {
            name: "cyberpunk".into(),
            category: ProfileCategory::Gradient,
            description: "Magenta, cyan, and violet gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#FF0099"),
                    hex("#00F0FF"),
                    hex("#9D00FF"),
                    hex("#FF006E"),
                ],
                cycle_leds: 16,
            },
            luminosity: 100,
        },
        Profile {
            name: "dracula".into(),
            category: ProfileCategory::Gradient,
            description: "Dracula palette: purple, pink, and cyan".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#BD93F9"),
                    hex("#FF79C6"),
                    hex("#8BE9FD"),
                    hex("#6272A4"),
                ],
                cycle_leds: 18,
            },
            luminosity: 100,
        },
        Profile {
            name: "lava".into(),
            category: ProfileCategory::Gradient,
            description: "Crimson, orange, and gold gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#8B0000"),
                    hex("#FF2400"),
                    hex("#FF7A00"),
                    hex("#CC1100"),
                ],
                cycle_leds: 16,
            },
            luminosity: 100,
        },
        Profile {
            name: "matrix".into(),
            category: ProfileCategory::Gradient,
            description: "Dark green to lime gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#003B00"),
                    hex("#00FF41"),
                    hex("#008F11"),
                    hex("#00CC33"),
                ],
                cycle_leds: 16,
            },
            luminosity: 100,
        },
        Profile {
            name: "nord".into(),
            category: ProfileCategory::Gradient,
            description: "Nord palette: blues and slate cyan".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#88C0D0"),
                    hex("#81A1C1"),
                    hex("#5E81AC"),
                    hex("#8FBCBB"),
                ],
                cycle_leds: 20,
            },
            luminosity: 100,
        },
        Profile {
            name: "ocean".into(),
            category: ProfileCategory::Gradient,
            description: "Deep blue to aqua gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#001D6E"),
                    hex("#0066FF"),
                    hex("#00D4FF"),
                    hex("#003B99"),
                ],
                cycle_leds: 18,
            },
            luminosity: 100,
        },
        Profile {
            name: "sunset".into(),
            category: ProfileCategory::Gradient,
            description: "Orange, coral, and purple gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#FF4500"),
                    hex("#FF8C00"),
                    hex("#FF2E93"),
                    hex("#6A0DAD"),
                ],
                cycle_leds: 18,
            },
            luminosity: 100,
        },
        Profile {
            name: "synthwave".into(),
            category: ProfileCategory::Gradient,
            description: "Hot pink, violet, and blue gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#FF1E8E"),
                    hex("#7A04EB"),
                    hex("#00B8FF"),
                    hex("#FF5F1F"),
                ],
                cycle_leds: 16,
            },
            luminosity: 100,
        },
        Profile {
            name: "vaporwave".into(),
            category: ProfileCategory::Gradient,
            description: "Pastel pink, lavender, and mint gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#FF71CE"),
                    hex("#B967FF"),
                    hex("#01CDFE"),
                    hex("#05FFA1"),
                ],
                cycle_leds: 20,
            },
            luminosity: 100,
        },
        // Hardware animated (5)
        Profile {
            name: "motherboard-default".into(),
            category: ProfileCategory::Animated,
            description: "Motherboard default hardware Rainbow effect".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Rainbow".into(),
                color: None,
            },
            luminosity: 100,
        },
        Profile {
            name: "rainbow".into(),
            category: ProfileCategory::Animated,
            description: "Hardware Rainbow effect".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Rainbow".into(),
                color: None,
            },
            luminosity: 100,
        },
        Profile {
            name: "spectrum-cycle".into(),
            category: ProfileCategory::Animated,
            description: "Hardware Spectrum Cycle effect".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Spectrum Cycle".into(),
                color: None,
            },
            luminosity: 100,
        },
        Profile {
            name: "breathing-blue".into(),
            category: ProfileCategory::Animated,
            description: "Hardware Breathing effect in blue (#0066FF)".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Breathing".into(),
                color: Some(hex("#0066FF")),
            },
            luminosity: 100,
        },
        Profile {
            name: "gentle-transition".into(),
            category: ProfileCategory::Animated,
            description: "Hardware Gentle Transition effect".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Gentle Transition".into(),
                color: None,
            },
            luminosity: 100,
        },
    ]
}

/// Save a profile as JSON in dir/<name>.json.
pub fn save_profile_to(dir: &Path, profile: &Profile) -> Result<PathBuf> {
    let safe = validate_profile_name(&profile.name)?;
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{safe}.json"));
    let json = serde_json::to_string_pretty(profile)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(&path, json)?;
    Ok(path)
}

/// Write all 19 built-in profiles into ~/.config/argbfy/profiles/.
pub fn init_profiles(luminosity: u8, curve: LuminosityCurve, force: bool) -> Result<usize> {
    init_profiles_in(&AppConfig::profiles_dir(), luminosity, curve, force)
}

pub fn init_profiles_in(
    dir: &Path,
    luminosity: u8,
    curve: LuminosityCurve,
    force: bool,
) -> Result<usize> {
    std::fs::create_dir_all(dir)?;
    let mut written = 0usize;
    for preset in builtin_profiles() {
        let target = dir.join(format!("{}.json", preset.name));
        if target.exists() && !force {
            continue;
        }
        let prof = if luminosity < 100 {
            preset.scaled(luminosity, curve, None)
        } else {
            preset
        };
        save_profile_to(dir, &prof)?;
        written += 1;
    }
    Ok(written)
}

/// List all available profiles (saved on disk merged with built-ins).
pub fn list_profiles() -> Vec<Profile> {
    list_profiles_in(&AppConfig::profiles_dir())
}

pub fn list_profiles_in(dir: &Path) -> Vec<Profile> {
    let mut profiles: Vec<Profile> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("json") {
                if let Ok(raw) = std::fs::read_to_string(&path) {
                    if let Ok(p) = serde_json::from_str::<Profile>(&raw) {
                        profiles.push(p);
                    }
                }
            }
        }
    }
    for preset in builtin_profiles() {
        if !profiles
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(&preset.name))
        {
            profiles.push(preset);
        }
    }
    profiles.sort_by_key(|a| a.name.to_lowercase());
    profiles
}

/// Resolve a profile by name (case-insensitive), checking disk first then built-ins.
pub fn find_profile(name: &str) -> Option<Profile> {
    find_profile_in(&AppConfig::profiles_dir(), name)
}

pub fn find_profile_in(dir: &Path, name: &str) -> Option<Profile> {
    let needle = name.trim();
    let exact = dir.join(format!("{needle}.json"));
    if exact.is_file() {
        if let Ok(raw) = std::fs::read_to_string(&exact) {
            if let Ok(p) = serde_json::from_str::<Profile>(&raw) {
                return Some(p);
            }
        }
    }
    list_profiles_in(dir)
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case(needle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::asus_aura::AsusAuraController;
    use crate::transport::{HidDeviceInfo, MockHidHandle};

    #[test]
    fn builtin_catalog_has_all_19_profiles() {
        let all = builtin_profiles();
        assert_eq!(all.len(), 19);
        assert!(all.iter().any(|p| p.name == "Dark Zero"));
        assert!(all.iter().any(|p| p.name == "motherboard-default"));
        assert!(all.iter().any(|p| p.name == "cyberpunk"));
    }

    #[test]
    fn applying_scaled_gradient_and_dark_zero_to_asus_mock() {
        let handle = MockHidHandle::new();
        let dev = HidDeviceInfo {
            path: "/dev/hidraw4".into(),
            vendor_id: 0x0B05,
            product_id: 0x19AF,
            serial_number: "9876543210".into(),
            manufacturer: "ASUS".into(),
            product: "AURA".into(),
            interface_number: 2,
            usage_page: 0xFF72,
            usage: 0x00A1,
        };
        let mut ctrl = AsusAuraController::new(&dev, Box::new(handle.clone())).unwrap();
        let cyber = builtin_profiles()
            .into_iter()
            .find(|p| p.name == "cyberpunk")
            .unwrap();
        let warn = cyber
            .apply(&mut ctrl, Some(40), LuminosityCurve::Perceptual)
            .unwrap();
        assert!(warn.is_none());

        let dark = builtin_profiles()
            .into_iter()
            .find(|p| p.name == "Dark Zero")
            .unwrap();
        dark.apply(&mut ctrl, None, LuminosityCurve::Perceptual)
            .unwrap();

        let mb_default = builtin_profiles()
            .into_iter()
            .find(|p| p.name == "motherboard-default")
            .unwrap();
        let warn_hw = mb_default
            .apply(&mut ctrl, Some(50), LuminosityCurve::Perceptual)
            .unwrap();
        assert!(warn_hw.is_some());
    }
}
