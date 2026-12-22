//! Lighting profiles, built-in categorized catalog, luminosity scaling, and hardware application.

use crate::animation::PATTERN_LEDS;
use crate::color::{interpolate_palette, scale_colors, LuminosityCurve, Rgb};
use crate::config::AppConfig;
use crate::controller::{ControllerError, Result, RgbController};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Display groups for built-in and user profiles, in display order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileCategory {
    Essentials,
    Solids,
    Ambient,
    Neon,
    Nature,
    Hardware,
    /// User-created profiles saved from the desktop utility or CLI.
    #[default]
    Custom,
}

impl ProfileCategory {
    /// All categories in display order.
    pub const ALL: [ProfileCategory; 7] = [
        ProfileCategory::Essentials,
        ProfileCategory::Solids,
        ProfileCategory::Ambient,
        ProfileCategory::Neon,
        ProfileCategory::Nature,
        ProfileCategory::Hardware,
        ProfileCategory::Custom,
    ];

    /// Human-readable group label.
    pub fn label(self) -> &'static str {
        match self {
            ProfileCategory::Essentials => "Essentials",
            ProfileCategory::Solids => "Solids & Accents",
            ProfileCategory::Ambient => "Ambient & Workspace",
            ProfileCategory::Neon => "Neon & Synth",
            ProfileCategory::Nature => "Nature & Sky",
            ProfileCategory::Hardware => "Hardware Effects",
            ProfileCategory::Custom => "Custom",
        }
    }

    /// Stable identifier used in JSON and CLI filters.
    pub fn id(self) -> &'static str {
        match self {
            ProfileCategory::Essentials => "essentials",
            ProfileCategory::Solids => "solids",
            ProfileCategory::Ambient => "ambient",
            ProfileCategory::Neon => "neon",
            ProfileCategory::Nature => "nature",
            ProfileCategory::Hardware => "hardware",
            ProfileCategory::Custom => "custom",
        }
    }

    /// Parse a category from an id, label, or legacy (pre-1.0.4) name.
    /// Legacy `utility`, `gradient`, and `animated` map to their closest group;
    /// unknown values map to `Custom`.
    pub fn parse(s: &str) -> Option<ProfileCategory> {
        let k = s.trim().to_lowercase().replace(['_', '-', '&'], " ");
        let k = k.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(match k.as_str() {
            "essentials" | "essential" | "utility" => ProfileCategory::Essentials,
            "solids" | "solid" | "solids accents" | "accents" => ProfileCategory::Solids,
            "ambient" | "ambient workspace" | "workspace" => ProfileCategory::Ambient,
            "neon" | "neon synth" | "synth" => ProfileCategory::Neon,
            "nature" | "nature sky" | "sky" | "gradient" | "gradients" => ProfileCategory::Nature,
            "hardware" | "hardware effects" | "animated" => ProfileCategory::Hardware,
            "custom" => ProfileCategory::Custom,
            _ => return None,
        })
    }

    fn order(self) -> usize {
        Self::ALL
            .iter()
            .position(|c| *c == self)
            .unwrap_or(usize::MAX)
    }
}

impl std::fmt::Display for ProfileCategory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

impl<'de> Deserialize<'de> for ProfileCategory {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let raw = Option::<String>::deserialize(deserializer)?;
        Ok(raw
            .as_deref()
            .and_then(ProfileCategory::parse)
            .unwrap_or(ProfileCategory::Custom))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProfileEffect {
    /// Solid color pushed to every LED in Direct mode.
    Solid { color: Rgb },
    /// Smooth cyclic gradient across palette pushed in Direct mode. With
    /// `animate`, the daemon moves the pattern along the LEDs.
    Gradient {
        palette: Vec<Rgb>,
        #[serde(default = "default_cycle_leds")]
        cycle_leds: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        animate: bool,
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
    #[serde(default)]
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
    ///
    /// The new profile contains the scaled colors, so its own luminosity is 100.
    /// A hardware mode without a color has nothing to scale and keeps `percent`.
    pub fn scaled(&self, percent: u8, curve: LuminosityCurve, new_name: Option<String>) -> Self {
        let pct = percent.min(100);
        let effect = match &self.effect {
            ProfileEffect::Solid { color } => ProfileEffect::Solid {
                color: color.scale_luminosity(pct, curve),
            },
            ProfileEffect::Gradient {
                palette,
                cycle_leds,
                animate,
            } => ProfileEffect::Gradient {
                palette: scale_colors(palette, pct, curve),
                cycle_leds: *cycle_leds,
                animate: *animate,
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
            luminosity: match &effect {
                ProfileEffect::HardwareMode { color: None, .. } => pct,
                _ => 100,
            },
            effect,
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
                ..
            } => {
                let scaled_palette = scale_colors(palette, effective_lum, curve);
                let zone_counts: Vec<usize> = ctrl.zones().iter().map(|z| z.leds_count).collect();
                let mut zones = Vec::new();
                for (zi, count) in zone_counts.into_iter().enumerate() {
                    if count == 0 {
                        continue;
                    }
                    let colors = if count == 1 {
                        vec![scaled_palette.first().copied().unwrap_or(Rgb::BLACK)]
                    } else {
                        interpolate_palette(&scaled_palette, count, *cycle_leds)
                    };
                    zones.push((zi, colors));
                }
                ctrl.set_zones(&zones)?;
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
                let Some(mode_idx) = ctrl.find_mode(mode) else {
                    if crate::animation::is_renderable(mode) {
                        // Software-only effect: write the first frame now. The
                        // daemon animates it in Direct mode. Without the daemon
                        // (--direct) the LEDs keep this first frame.
                        render_software_first_frame(ctrl, mode, *color, effective_lum, curve)?;
                        return Ok(None);
                    }
                    return Err(ControllerError::UnsupportedMode(
                        mode.clone(),
                        ctrl.info().name.clone(),
                    ));
                };
                let caps = ctrl.modes()[mode_idx].capabilities;
                let scaled_color = color.map(|c| c.scale_luminosity(effective_lum, curve));
                let uses_color =
                    scaled_color.is_some() && (caps.mode_specific_color || caps.per_led);
                if effective_lum < 100 && !caps.hardware_brightness && !uses_color {
                    warning = Some(format!(
                        "mode '{}' on '{}' is hardware-animated without a hardware brightness slider; luminosity {}% cannot be applied",
                        mode,
                        ctrl.info().name,
                        effective_lum
                    ));
                }
                // The color already contains the luminosity. A second level here
                // would dim the LEDs two times.
                let level = if uses_color { 100 } else { effective_lum };
                ctrl.set_mode(mode_idx, scaled_color, Some(level))?;
            }
        }
        Ok(warning)
    }
}

fn render_software_first_frame(
    ctrl: &mut dyn RgbController,
    mode: &str,
    color: Option<Rgb>,
    luminosity: u8,
    curve: LuminosityCurve,
) -> Result<()> {
    let counts: Vec<usize> = ctrl.zones().iter().map(|z| z.leds_count).collect();
    let mut zones = Vec::new();
    for (zi, count) in counts.into_iter().enumerate() {
        if count == 0 {
            continue;
        }
        let frame = crate::animation::render_frame(mode, count, 0.0, color);
        zones.push((zi, scale_colors(&frame, luminosity, curve)));
    }
    ctrl.set_zones(&zones)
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
                ..
            } => {
                let scaled = scale_colors(palette, effective_lum, curve);
                apply_zone_gradient(ctrl, zone_idx, &scaled, *cycle_leds)?;
                Ok(None)
            }
            ProfileEffect::HardwareMode { mode, color }
                if ctrl.find_mode(mode).is_none() && crate::animation::is_renderable(mode) =>
            {
                // Software effect: write the first frame to this zone only. The
                // daemon animates the same zone.
                let count = ctrl
                    .zones()
                    .get(zone_idx)
                    .ok_or(ControllerError::InvalidZone(zone_idx, ctrl.zones().len()))?
                    .leds_count;
                if count > 0 && effective_lum > 0 {
                    let frame = crate::animation::render_frame(mode, count, 0.0, *color);
                    ctrl.set_zone_leds(zone_idx, &scale_colors(&frame, effective_lum, curve))?;
                } else if count > 0 {
                    ctrl.set_zone_leds(zone_idx, &vec![Rgb::BLACK; count])?;
                }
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

/// Check that a profile name is safe to use as a file name.
pub fn validate_profile_name(name: &str) -> Result<&str> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed == "."
        || trimmed.contains(':')
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7F)
        || !is_single_normal_component(trimmed)
    {
        return Err(ControllerError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("invalid profile name '{name}'"),
        )));
    }
    Ok(trimmed)
}

/// True when `name` is exactly one plain path component (no root, prefix,
/// parent, or current-dir components on any platform).
fn is_single_normal_component(name: &str) -> bool {
    let mut comps = Path::new(name).components();
    matches!(
        (comps.next(), comps.next()),
        (Some(std::path::Component::Normal(_)), None)
    )
}

/// Delete a saved profile JSON file by name. 'profile init' creates the built-in presets again.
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

/// True if the profile name matches one of the built-in presets.
pub fn is_builtin(name: &str) -> bool {
    BUILTINS
        .iter()
        .any(|p| p.name.eq_ignore_ascii_case(name.trim()))
}

fn hex(s: &str) -> Rgb {
    s.parse().expect("valid built-in hex color")
}

/// The built-in presets. ARGBfy makes this list one time only, because it reads
/// the list for each profile file.
static BUILTINS: LazyLock<Vec<Profile>> = LazyLock::new(make_builtins);

/// All built-in ARGBfy presets, ordered by category.
pub fn builtin_profiles() -> Vec<Profile> {
    BUILTINS.clone()
}

fn make_builtins() -> Vec<Profile> {
    vec![
        // Essentials
        Profile {
            name: "Dark Zero".into(),
            category: ProfileCategory::Essentials,
            description: "All LEDs off (#000000), Direct mode".into(),
            effect: ProfileEffect::Solid { color: Rgb::BLACK },
            luminosity: 100,
        },
        Profile {
            name: "Pure White".into(),
            category: ProfileCategory::Essentials,
            description: "Neutral white (#FFFFFF)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FFFFFF"),
            },
            luminosity: 100,
        },
        Profile {
            name: "warm-white".into(),
            category: ProfileCategory::Essentials,
            description: "Solid warm white (#FFCC88)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FFCC88"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Daylight".into(),
            category: ProfileCategory::Essentials,
            description: "Cool daylight white (#E6F0FF)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#E6F0FF"),
            },
            luminosity: 100,
        },
        Profile {
            name: "night-red".into(),
            category: ProfileCategory::Essentials,
            description: "Dim dark red (#440000) for night".into(),
            effect: ProfileEffect::Solid {
                color: hex("#440000"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Warm White 2700K".into(),
            category: ProfileCategory::Essentials,
            description: "Warm white (#FFA757), near 2700K".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FFA757"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Neutral White 4000K".into(),
            category: ProfileCategory::Essentials,
            description: "Neutral white (#FFD1A3), near 4000K".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FFD1A3"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Daylight 6500K".into(),
            category: ProfileCategory::Essentials,
            description: "Daylight white (#FFF9FD), near 6500K".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FFF9FD"),
            },
            luminosity: 100,
        },
        // Solids & Accents
        Profile {
            name: "Crimson".into(),
            category: ProfileCategory::Solids,
            description: "Solid crimson red (#DC143C)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#DC143C"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Amber".into(),
            category: ProfileCategory::Solids,
            description: "Solid amber (#FFB000)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FFB000"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Emerald".into(),
            category: ProfileCategory::Solids,
            description: "Solid emerald green (#00C853)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#00C853"),
            },
            luminosity: 100,
        },
        Profile {
            name: "cool-cyan".into(),
            category: ProfileCategory::Solids,
            description: "Solid cyan (#00D4FF)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#00D4FF"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Ice Blue".into(),
            category: ProfileCategory::Solids,
            description: "Pale ice blue (#A5D8FF)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#A5D8FF"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Cobalt".into(),
            category: ProfileCategory::Solids,
            description: "Solid cobalt blue (#0047FF)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#0047FF"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Violet".into(),
            category: ProfileCategory::Solids,
            description: "Solid violet (#8A2BE2)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#8A2BE2"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Pastel Pink".into(),
            category: ProfileCategory::Solids,
            description: "Soft pastel pink (#FFB3D1)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FFB3D1"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Pastel Mint".into(),
            category: ProfileCategory::Solids,
            description: "Soft pastel mint (#B5F5D0)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#B5F5D0"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Pastel Lavender".into(),
            category: ProfileCategory::Solids,
            description: "Soft pastel lavender (#CDB4FF)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#CDB4FF"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Pastel Peach".into(),
            category: ProfileCategory::Solids,
            description: "Soft pastel peach (#FFCBA4)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FFCBA4"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Pastel Sky".into(),
            category: ProfileCategory::Solids,
            description: "Soft pastel sky blue (#A7D8FF)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#A7D8FF"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Teal".into(),
            category: ProfileCategory::Solids,
            description: "Solid teal (#00B3A4)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#00B3A4"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Magenta".into(),
            category: ProfileCategory::Solids,
            description: "Solid magenta (#FF00AA)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FF00AA"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Gold".into(),
            category: ProfileCategory::Solids,
            description: "Solid gold (#FFC800)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FFC800"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Blaze Orange".into(),
            category: ProfileCategory::Solids,
            description: "Solid blaze orange (#FF5A00)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FF5A00"),
            },
            luminosity: 100,
        },
        // Ambient & Workspace
        Profile {
            name: "Warm Desk".into(),
            category: ProfileCategory::Ambient,
            description: "Soft warm amber (#FFB46B) for desk lighting".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FFB46B"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Focus Cool".into(),
            category: ProfileCategory::Ambient,
            description: "Muted cool blue-white (#CFE8FF)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#CFE8FF"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Candlelight".into(),
            category: ProfileCategory::Ambient,
            description: "Dim candlelight orange (#FF9329) at low level".into(),
            effect: ProfileEffect::Solid {
                color: hex("#FF9329"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Matcha".into(),
            category: ProfileCategory::Ambient,
            description: "Muted matcha green (#A8C97F)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#A8C97F"),
            },
            luminosity: 100,
        },
        Profile {
            name: "nord".into(),
            category: ProfileCategory::Ambient,
            description: "Nord palette: blues and slate cyan".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#88C0D0"),
                    hex("#81A1C1"),
                    hex("#5E81AC"),
                    hex("#8FBCBB"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Midnight Desk".into(),
            category: ProfileCategory::Ambient,
            description: "Deep navy and indigo gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#0B1D51"),
                    hex("#1B3A8A"),
                    hex("#2E2A6E"),
                    hex("#14213D"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Mono Slate".into(),
            category: ProfileCategory::Ambient,
            description: "Monochrome slate and steel gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![hex("#2E3440"), hex("#6B7A8F"), hex("#B8C4D6")],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Reading Nook".into(),
            category: ProfileCategory::Ambient,
            description: "Warm amber to soft cream gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![hex("#FF9E4A"), hex("#FFC98B"), hex("#FFE7C2")],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        // Neon & Synth
        Profile {
            name: "cyberpunk".into(),
            category: ProfileCategory::Neon,
            description: "Magenta, cyan, and violet gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#FF0099"),
                    hex("#00F0FF"),
                    hex("#9D00FF"),
                    hex("#FF006E"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "synthwave".into(),
            category: ProfileCategory::Neon,
            description: "Hot pink, violet, and blue gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#FF1E8E"),
                    hex("#7A04EB"),
                    hex("#00B8FF"),
                    hex("#FF5F1F"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "vaporwave".into(),
            category: ProfileCategory::Neon,
            description: "Pastel pink, lavender, and mint gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#FF71CE"),
                    hex("#B967FF"),
                    hex("#01CDFE"),
                    hex("#05FFA1"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "matrix".into(),
            category: ProfileCategory::Neon,
            description: "Dark green to lime gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#003B00"),
                    hex("#00FF41"),
                    hex("#008F11"),
                    hex("#00CC33"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "dracula".into(),
            category: ProfileCategory::Neon,
            description: "Dracula palette: purple, pink, and cyan".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#BD93F9"),
                    hex("#FF79C6"),
                    hex("#8BE9FD"),
                    hex("#6272A4"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Tokyo Night".into(),
            category: ProfileCategory::Neon,
            description: "Tokyo Night palette: blue, purple, and rose".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#7AA2F7"),
                    hex("#BB9AF7"),
                    hex("#F7768E"),
                    hex("#7DCFFF"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Outrun".into(),
            category: ProfileCategory::Neon,
            description: "Orange, magenta, and electric blue gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#FF6C11"),
                    hex("#FF2975"),
                    hex("#8C1EFF"),
                    hex("#00E5FF"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Ultraviolet".into(),
            category: ProfileCategory::Neon,
            description: "Deep ultraviolet (#6A00FF)".into(),
            effect: ProfileEffect::Solid {
                color: hex("#6A00FF"),
            },
            luminosity: 100,
        },
        Profile {
            name: "Miami Nights".into(),
            category: ProfileCategory::Neon,
            description: "Hot pink, aqua, and purple gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![hex("#FF3CAC"), hex("#2BD2FF"), hex("#784BA0")],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Acid Rave".into(),
            category: ProfileCategory::Neon,
            description: "Acid green, yellow, and magenta gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![hex("#B6FF00"), hex("#FFF000"), hex("#FF00C8")],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Hotline".into(),
            category: ProfileCategory::Neon,
            description: "Neon pink and electric blue gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![hex("#FF2079"), hex("#1C1CFF")],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Pride".into(),
            category: ProfileCategory::Neon,
            description: "Six-stripe rainbow flag gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#E40303"),
                    hex("#FF8C00"),
                    hex("#FFED00"),
                    hex("#008026"),
                    hex("#004DFF"),
                    hex("#750787"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Trans Pride".into(),
            category: ProfileCategory::Neon,
            description: "Light blue, pink, and white flag gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#5BCEFA"),
                    hex("#F5A9B8"),
                    hex("#FFFFFF"),
                    hex("#F5A9B8"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Bi Pride".into(),
            category: ProfileCategory::Neon,
            description: "Magenta, lavender, and royal blue flag gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![hex("#D60270"), hex("#9B4F96"), hex("#0038A8")],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        // Nature & Sky
        Profile {
            name: "aurora".into(),
            category: ProfileCategory::Nature,
            description: "Emerald, teal, and violet gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#00FF87"),
                    hex("#00C8FF"),
                    hex("#7B2CBF"),
                    hex("#00E5A0"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "sunset".into(),
            category: ProfileCategory::Nature,
            description: "Orange, coral, and purple gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#FF4500"),
                    hex("#FF8C00"),
                    hex("#FF2E93"),
                    hex("#6A0DAD"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "ocean".into(),
            category: ProfileCategory::Nature,
            description: "Deep blue to aqua gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#001D6E"),
                    hex("#0066FF"),
                    hex("#00D4FF"),
                    hex("#003B99"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "lava".into(),
            category: ProfileCategory::Nature,
            description: "Crimson, orange, and gold gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#8B0000"),
                    hex("#FF2400"),
                    hex("#FF7A00"),
                    hex("#CC1100"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Forest".into(),
            category: ProfileCategory::Nature,
            description: "Pine green, moss, and fern gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#0B3D0B"),
                    hex("#1E7F3C"),
                    hex("#6BBF59"),
                    hex("#2E5E2A"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Glacier".into(),
            category: ProfileCategory::Nature,
            description: "Pale cyan, white-blue, and steel gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#D6F4FF"),
                    hex("#8ED8F8"),
                    hex("#4FA3D1"),
                    hex("#BFE9FF"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Sakura".into(),
            category: ProfileCategory::Nature,
            description: "Cherry blossom pink and soft white gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#FFD1DC"),
                    hex("#FF9EBB"),
                    hex("#FFF0F5"),
                    hex("#F7B7C8"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Sunrise".into(),
            category: ProfileCategory::Nature,
            description: "Peach, gold, and pale sky gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#FF7E5F"),
                    hex("#FEB47B"),
                    hex("#FFE29A"),
                    hex("#9AD0EC"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Northern Lights".into(),
            category: ProfileCategory::Nature,
            description: "Green and teal bands on deep blue".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#0B3D91"),
                    hex("#00FFA3"),
                    hex("#03E1FF"),
                    hex("#2B1055"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Ocean Depth".into(),
            category: ProfileCategory::Nature,
            description: "Cyan to deep navy gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#00C6FF"),
                    hex("#0072FF"),
                    hex("#00337A"),
                    hex("#001233"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Forest Canopy".into(),
            category: ProfileCategory::Nature,
            description: "Moss, fern, and pine green gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#1B4332"),
                    hex("#40916C"),
                    hex("#95D5B2"),
                    hex("#2D6A4F"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Galaxy".into(),
            category: ProfileCategory::Nature,
            description: "Indigo, violet, and pink gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#0F0C29"),
                    hex("#302B63"),
                    hex("#8E44AD"),
                    hex("#FF6FD8"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Ember".into(),
            category: ProfileCategory::Nature,
            description: "Dark red, orange, and gold gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#7A0000"),
                    hex("#FF3D00"),
                    hex("#FF9100"),
                    hex("#FFC400"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        Profile {
            name: "Autumn".into(),
            category: ProfileCategory::Nature,
            description: "Russet, pumpkin, and golden leaf gradient".into(),
            effect: ProfileEffect::Gradient {
                palette: vec![
                    hex("#8B2500"),
                    hex("#D2691E"),
                    hex("#FFB000"),
                    hex("#A0522D"),
                ],
                cycle_leds: PATTERN_LEDS,
                animate: false,
            },
            luminosity: 100,
        },
        // Hardware Effects
        Profile {
            name: "motherboard-default".into(),
            category: ProfileCategory::Hardware,
            description: "Motherboard default hardware Rainbow effect".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Rainbow".into(),
                color: None,
            },
            luminosity: 100,
        },
        Profile {
            name: "rainbow".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Rainbow animation effect".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Rainbow".into(),
                color: None,
            },
            luminosity: 100,
        },
        Profile {
            name: "spectrum-cycle".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Spectrum Cycle color animation".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Spectrum Cycle".into(),
                color: None,
            },
            luminosity: 100,
        },
        Profile {
            name: "breathing-blue".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Breathing effect in blue (#0066FF)".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Breathing".into(),
                color: Some(hex("#0066FF")),
            },
            luminosity: 100,
        },
        Profile {
            name: "gentle-transition".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Gentle Transition color animation".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Gentle Transition".into(),
                color: None,
            },
            luminosity: 100,
        },
        Profile {
            name: "Wave Propagation".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Wave Propagation animation effect".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Wave Propagation".into(),
                color: None,
            },
            luminosity: 100,
        },
        Profile {
            name: "Chase".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Chase effect in white (#FFFFFF)".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Chase".into(),
                color: Some(hex("#FFFFFF")),
            },
            luminosity: 100,
        },
        Profile {
            name: "Red Pulse".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Red Pulse animation effect".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Red Pulse".into(),
                color: None,
            },
            luminosity: 100,
        },
        Profile {
            name: "Breathing Red".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Breathing effect in red (#FF0000)".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Breathing".into(),
                color: Some(hex("#FF0000")),
            },
            luminosity: 100,
        },
        Profile {
            name: "Breathing Green".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Breathing effect in green (#00FF40)".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Breathing".into(),
                color: Some(hex("#00FF40")),
            },
            luminosity: 100,
        },
        Profile {
            name: "Breathing White".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Breathing effect in white (#FFFFFF)".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Breathing".into(),
                color: Some(hex("#FFFFFF")),
            },
            luminosity: 100,
        },
        Profile {
            name: "Breathing Purple".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Breathing effect in purple (#9D00FF)".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Breathing".into(),
                color: Some(hex("#9D00FF")),
            },
            luminosity: 100,
        },
        Profile {
            name: "Breathing Amber".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Breathing effect in amber (#FFB000)".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Breathing".into(),
                color: Some(hex("#FFB000")),
            },
            luminosity: 100,
        },
        Profile {
            name: "Chase Cyan".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Chase effect in cyan (#00E5FF)".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Chase".into(),
                color: Some(hex("#00E5FF")),
            },
            luminosity: 100,
        },
        Profile {
            name: "Flashing Red Alert".into(),
            category: ProfileCategory::Hardware,
            description: "Hardware Flashing effect in red (#FF0000)".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Flashing".into(),
                color: Some(hex("#FF0000")),
            },
            luminosity: 100,
        },
        Profile {
            name: "Candle Flicker".into(),
            category: ProfileCategory::Hardware,
            description: "Software effect: flickering warm candle light.".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Candle Flicker".into(),
                color: Some(hex("#FF8A1E")),
            },
            luminosity: 100,
        },
        Profile {
            name: "Fireplace".into(),
            category: ProfileCategory::Hardware,
            description: "Software effect: red and orange flames.".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Fire".into(),
                color: None,
            },
            luminosity: 100,
        },
        Profile {
            name: "Heartbeat".into(),
            category: ProfileCategory::Hardware,
            description: "Software effect: red double pulse like a heartbeat.".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Heartbeat".into(),
                color: Some(hex("#FF0020")),
            },
            luminosity: 100,
        },
        Profile {
            name: "Comet Cyan".into(),
            category: ProfileCategory::Hardware,
            description: "Software effect: cyan comet with a fading tail.".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Comet".into(),
                color: Some(hex("#00D4FF")),
            },
            luminosity: 100,
        },
        Profile {
            name: "Starfield".into(),
            category: ProfileCategory::Hardware,
            description: "Software effect: white stars that twinkle at random.".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Starfield".into(),
                color: Some(hex("#FFFFFF")),
            },
            luminosity: 100,
        },
        Profile {
            name: "Police Lights".into(),
            category: ProfileCategory::Hardware,
            description: "Software effect: red and blue flashes.".into(),
            effect: ProfileEffect::HardwareMode {
                mode: "Police".into(),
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
    write_profile_file(&path, profile)?;
    Ok(path)
}

fn write_profile_file(path: &Path, profile: &Profile) -> Result<()> {
    let json = serde_json::to_string_pretty(profile)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok(std::fs::write(path, json)?)
}

/// Turn the animation of a gradient profile on or off, and save the profile.
/// Returns the saved profile.
pub fn set_gradient_animation_in(
    dir: &Path,
    name: &str,
    on: bool,
) -> std::result::Result<Profile, String> {
    let mut profile =
        find_profile_in(dir, name).ok_or_else(|| format!("profile '{}' not found", name.trim()))?;
    let ProfileEffect::Gradient { animate, .. } = &mut profile.effect else {
        return Err(format!(
            "'{}' is not a gradient. Only gradients have this setting.",
            profile.name
        ));
    };
    *animate = on;
    // The name of the file can be different from the name of the profile.
    let own_file = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .find(|path| read_profile_file(path).is_some_and(|p| p.name == profile.name));
    let written = match own_file {
        Some(path) => write_profile_file(&path, &profile),
        None => save_profile_to(dir, &profile).map(|_| ()),
    };
    written.map_err(|e| e.to_string())?;
    Ok(profile)
}

/// Install missing built-in profiles into ~/.config/argbfy/profiles/ and backfill categories.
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
    written += backfill_categories_in(dir)?;
    Ok(written)
}

fn builtin_category(name: &str) -> Option<ProfileCategory> {
    BUILTINS
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(name.trim()))
        .map(|p| p.category)
}

/// Normalize a loaded profile's category.
///
/// Built-in names always use their catalog category, so files written by
/// earlier versions (legacy `utility`, `gradient`, `animated`) land in the
/// right group. Other profiles keep their stored category.
pub fn normalize_category(profile: &mut Profile) {
    if let Some(cat) = builtin_category(&profile.name) {
        profile.category = cat;
    }
}

/// Rewrite the `category` field of saved profile JSON files whose category is
/// missing or uses a legacy name. Other fields are preserved byte-for-byte in
/// value, so user edits to colors or descriptions are kept. Returns the number
/// of files updated.
pub fn backfill_categories_in(dir: &Path) -> Result<usize> {
    let mut updated = 0usize;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(0);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(obj) = value.as_object_mut() else {
            continue;
        };
        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let stored = obj.get("category").and_then(|v| v.as_str());
        let target = match builtin_category(&name) {
            Some(cat) => cat,
            None => match stored.and_then(ProfileCategory::parse) {
                Some(cat) => cat,
                None => ProfileCategory::Custom,
            },
        };
        if stored == Some(target.id()) {
            continue;
        }
        obj.insert(
            "category".into(),
            serde_json::Value::String(target.id().to_string()),
        );
        let json = serde_json::to_string_pretty(&value)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(&path, json)?;
        updated += 1;
    }
    Ok(updated)
}

/// Install built-in profiles that are not yet saved in the default profiles
/// directory and backfill missing or legacy categories. Existing files are
/// never overwritten.
pub fn sync_builtin_profiles() -> Result<usize> {
    sync_builtin_profiles_in(&AppConfig::profiles_dir())
}

/// True when a saved built-in gradient has the colors of `preset` and a pattern
/// length from version 1.2.1 or older (14 to 24 LEDs). A small fan does not show
/// all colors of such a pattern. A profile that the user changed is different.
fn has_old_gradient_length(path: &Path, preset: &Profile) -> bool {
    let saved = std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Profile>(&raw).ok());
    let Some(saved) = saved else {
        return false;
    };
    match (&saved.effect, &preset.effect) {
        (
            ProfileEffect::Gradient {
                palette: old,
                cycle_leds,
                ..
            },
            ProfileEffect::Gradient { palette: new, .. },
        ) => old == new && (14..=24).contains(cycle_leds) && saved.luminosity == preset.luminosity,
        _ => false,
    }
}

pub fn sync_builtin_profiles_in(dir: &Path) -> Result<usize> {
    std::fs::create_dir_all(dir)?;
    let mut changed = 0usize;
    for preset in BUILTINS.iter() {
        let target = dir.join(format!("{}.json", preset.name));
        if !target.exists() || has_old_gradient_length(&target, preset) {
            save_profile_to(dir, preset)?;
            changed += 1;
        }
    }
    changed += backfill_categories_in(dir)?;
    Ok(changed)
}

/// Sort profiles by category (display order), then by name (case-insensitive).
pub fn sort_profiles(profiles: &mut [Profile]) {
    profiles.sort_by(|a, b| {
        a.category
            .order()
            .cmp(&b.category.order())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

/// Group profiles by category in display order. Empty categories are omitted,
/// and profiles inside each group are sorted by name.
pub fn group_profiles(profiles: &[Profile]) -> Vec<(ProfileCategory, Vec<Profile>)> {
    let mut sorted = profiles.to_vec();
    for p in &mut sorted {
        normalize_category(p);
    }
    sort_profiles(&mut sorted);
    let mut groups: Vec<(ProfileCategory, Vec<Profile>)> = Vec::new();
    for p in sorted {
        match groups.last_mut() {
            Some((cat, items)) if *cat == p.category => items.push(p),
            _ => groups.push((p.category, vec![p])),
        }
    }
    groups
}

/// List all available profiles (saved on disk merged with built-ins),
/// ordered by category then name.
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
                    if let Ok(mut p) = serde_json::from_str::<Profile>(&raw) {
                        normalize_category(&mut p);
                        profiles.push(p);
                    }
                }
            }
        }
    }
    for preset in BUILTINS.iter() {
        if !profiles
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(&preset.name))
        {
            profiles.push(preset.clone());
        }
    }
    sort_profiles(&mut profiles);
    profiles
}

/// Resolve a profile by name (case-insensitive), checking disk first then built-ins.
pub fn find_profile(name: &str) -> Option<Profile> {
    find_profile_in(&AppConfig::profiles_dir(), name)
}

pub fn find_profile_in(dir: &Path, name: &str) -> Option<Profile> {
    let needle = name.trim();
    // Names arrive over daemon IPC: never join an unvalidated name onto the
    // profiles dir. Invalid names can still match built-ins or stored names.
    if let Ok(safe) = validate_profile_name(needle) {
        let exact = dir.join(format!("{safe}.json"));
        if let Some(p) = read_profile_file(&exact) {
            return Some(p);
        }
    }
    list_profiles_in(dir)
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case(needle))
}

fn read_profile_file(path: &Path) -> Option<Profile> {
    if !path.is_file() {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    let mut p = serde_json::from_str::<Profile>(&raw).ok()?;
    normalize_category(&mut p);
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::asus_aura::AsusAuraController;
    use crate::transport::{HidDeviceInfo, MockHidHandle};
    use std::collections::HashSet;

    const CMD_DIRECT: u8 = 0x40;

    fn mock_asus() -> (AsusAuraController, MockHidHandle) {
        let handle = MockHidHandle::new();
        let mut fw = vec![0u8; 65];
        fw[0] = 0xEC;
        fw[1] = 0x02;
        fw[2..17].copy_from_slice(b"AULA3-AR32-0309");
        handle.push_read_response(fw);
        let mut cfg = vec![0u8; 65];
        cfg[0] = 0xEC;
        cfg[1] = 0x30;
        cfg[4 + 0x02] = 3;
        cfg[4 + 0x1B] = 1;
        handle.push_read_response(cfg);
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
        let ctrl = AsusAuraController::new(&dev, Box::new(handle.clone())).unwrap();
        (ctrl, handle)
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "argbfy-profiles-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Sum of color bytes in Direct-mode packets recorded since `before`.
    fn direct_energy(handle: &MockHidHandle, before: usize) -> (usize, u64) {
        let writes = handle.recorded_writes();
        let direct: Vec<&Vec<u8>> = writes[before..]
            .iter()
            .filter(|p| p.len() > 5 && p[1] == CMD_DIRECT)
            .collect();
        let sum = direct
            .iter()
            .map(|p| p[5..].iter().map(|b| u64::from(*b)).sum::<u64>())
            .sum();
        (direct.len(), sum)
    }

    #[test]
    fn builtin_catalog_keeps_original_19_and_expands() {
        let all = builtin_profiles();
        assert!(
            (70..=90).contains(&all.len()),
            "unexpected catalog size {}",
            all.len()
        );
        for name in [
            "Dark Zero",
            "warm-white",
            "cool-cyan",
            "night-red",
            "aurora",
            "cyberpunk",
            "dracula",
            "lava",
            "matrix",
            "nord",
            "ocean",
            "sunset",
            "synthwave",
            "vaporwave",
            "motherboard-default",
            "rainbow",
            "spectrum-cycle",
            "breathing-blue",
            "gentle-transition",
        ] {
            assert!(
                all.iter().any(|p| p.name == name),
                "missing original profile {name}"
            );
        }
    }

    #[test]
    fn every_builtin_profile_is_well_formed() {
        let (ctrl, _) = mock_asus();
        let mut names = HashSet::new();
        for p in builtin_profiles() {
            assert!(!p.name.trim().is_empty());
            assert!(validate_profile_name(&p.name).is_ok(), "{}", p.name);
            assert!(
                names.insert(p.name.to_lowercase()),
                "duplicate name {}",
                p.name
            );
            assert_ne!(p.category, ProfileCategory::Custom, "{} is Custom", p.name);
            let words = p.description.split_whitespace().count();
            assert!(
                (3..=8).contains(&words),
                "{}: description has {words} words",
                p.name
            );
            assert_eq!(p.luminosity, 100);
            match &p.effect {
                ProfileEffect::Solid { .. } => {}
                ProfileEffect::Gradient {
                    palette,
                    cycle_leds,
                    ..
                } => {
                    assert!(palette.len() >= 2, "{}: gradient needs 2+ stops", p.name);
                    assert!(*cycle_leds > 0, "{}: cycle_leds must be > 0", p.name);
                }
                ProfileEffect::HardwareMode { mode, .. } => {
                    assert!(
                        ctrl.find_mode(mode).is_some() || crate::animation::is_renderable(mode),
                        "{}: mode {mode} is neither an ASUS mode nor a software effect",
                        p.name
                    );
                    assert_eq!(p.category, ProfileCategory::Hardware);
                }
            }
            assert!(!p.preview_palette().is_empty(), "{}", p.name);
        }
    }

    #[test]
    fn validate_profile_name_rejects_drive_prefixes_and_multi_component_paths() {
        for bad in [
            "C:x",
            "C:",
            "a:b",
            "..",
            ".",
            "../etc",
            "a/b",
            "a\\b",
            "/abs",
            "\\\\server\\share",
            "",
            "   ",
            "bad\nname",
        ] {
            assert!(
                validate_profile_name(bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
        for good in [
            "Dark Zero",
            "Warm White 2700K",
            "my-profile_1",
            "  padded  ",
        ] {
            assert!(
                validate_profile_name(good).is_ok(),
                "{good:?} should be accepted"
            );
        }
    }

    #[test]
    fn find_profile_in_never_reads_outside_dir_for_invalid_names() {
        let root = temp_dir("find-escape");
        let dir = root.join("profiles");
        std::fs::create_dir_all(&dir).unwrap();
        let mut outside = builtin_profiles()[1].clone();
        outside.name = "Outside Secret".into();
        std::fs::write(
            root.join("escape.json"),
            serde_json::to_string(&outside).unwrap(),
        )
        .unwrap();
        assert!(find_profile_in(&dir, "../escape").is_none());
        let abs = root.join("escape");
        assert!(find_profile_in(&dir, abs.to_str().unwrap()).is_none());
        // Built-in names still resolve, case-insensitively.
        let p = find_profile_in(&dir, "  breathing red ").unwrap();
        assert_eq!(p.name, "Breathing Red");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn new_builtin_profiles_are_present_in_expected_categories() {
        let all = builtin_profiles();
        let cat_of = |n: &str| {
            all.iter()
                .find(|p| p.name == n)
                .unwrap_or_else(|| panic!("missing {n}"))
                .category
        };
        for n in ["Warm White 2700K", "Neutral White 4000K", "Daylight 6500K"] {
            assert_eq!(cat_of(n), ProfileCategory::Essentials, "{n}");
        }
        for n in [
            "Pastel Pink",
            "Pastel Mint",
            "Pastel Lavender",
            "Teal",
            "Gold",
        ] {
            assert_eq!(cat_of(n), ProfileCategory::Solids, "{n}");
        }
        for n in ["Miami Nights", "Pride", "Trans Pride", "Bi Pride"] {
            assert_eq!(cat_of(n), ProfileCategory::Neon, "{n}");
        }
        for n in [
            "Sunrise",
            "Northern Lights",
            "Ocean Depth",
            "Galaxy",
            "Ember",
        ] {
            assert_eq!(cat_of(n), ProfileCategory::Nature, "{n}");
        }
        for n in [
            "Breathing Red",
            "Breathing White",
            "Chase Cyan",
            "Flashing Red Alert",
        ] {
            assert_eq!(cat_of(n), ProfileCategory::Hardware, "{n}");
        }
        assert!(
            all.len() >= 70,
            "expected expanded catalog, got {}",
            all.len()
        );
        for p in &all {
            assert!(p.name.is_ascii(), "{} must be ASCII", p.name);
            assert!(
                p.description.is_ascii(),
                "{} description must be ASCII",
                p.name
            );
        }
    }

    #[test]
    fn every_category_except_custom_has_builtins() {
        let all = builtin_profiles();
        for cat in ProfileCategory::ALL {
            let n = all.iter().filter(|p| p.category == cat).count();
            if cat == ProfileCategory::Custom {
                assert_eq!(n, 0);
            } else {
                assert!(n > 0, "category {} is empty", cat.label());
            }
        }
    }

    #[test]
    fn every_builtin_applies_to_mock_asus_at_all_luminosity_levels() {
        for p in builtin_profiles() {
            let (mut ctrl, handle) = mock_asus();
            let is_black = p.preview_palette().iter().all(|c| *c == Rgb::BLACK);
            let mut energies = Vec::new();
            for lum in [0u8, 10, 50, 100] {
                let before = handle.recorded_writes().len();
                p.apply(&mut ctrl, Some(lum), LuminosityCurve::Perceptual)
                    .unwrap_or_else(|e| panic!("{} at {lum}%: {e}", p.name));
                let (direct, energy) = direct_energy(&handle, before);
                if lum == 0 {
                    if let ProfileEffect::HardwareMode { .. } = p.effect {
                        assert_eq!(ctrl.active_mode(), 0, "{}: 0% must use Direct", p.name);
                    }
                    if direct > 0 {
                        assert_eq!(energy, 0, "{}: 0% must write black", p.name);
                    } else if let ProfileEffect::HardwareMode { mode, .. } = &p.effect {
                        assert!(mode.eq_ignore_ascii_case("off"));
                    }
                }
                energies.push(energy);
            }
            let scalable = matches!(
                p.effect,
                ProfileEffect::Solid { .. } | ProfileEffect::Gradient { .. }
            );
            if scalable && !is_black {
                // Very dark colors may quantize to black at 10% under the perceptual curve.
                assert!(
                    energies[1] <= energies[2] && energies[2] <= energies[3],
                    "{}: luminosity not monotonic: {energies:?}",
                    p.name
                );
                assert!(
                    energies[3] > energies[1],
                    "{}: no increase 10% -> 100%",
                    p.name
                );
            }
            if let ProfileEffect::HardwareMode { color: Some(_), .. } = p.effect {
                // Color-capable hardware modes receive scaled effect colors.
                let mut sums = Vec::new();
                for lum in [10u8, 50, 100] {
                    let (mut c2, h2) = mock_asus();
                    p.apply(&mut c2, Some(lum), LuminosityCurve::Perceptual)
                        .unwrap();
                    let sum: u64 = h2
                        .recorded_writes()
                        .iter()
                        .filter(|w| w[1] == 0x36)
                        .map(|w| w[5..8].iter().map(|b| u64::from(*b)).sum::<u64>())
                        .sum();
                    sums.push(sum);
                }
                assert!(
                    sums[0] <= sums[1] && sums[1] <= sums[2],
                    "{}: {sums:?}",
                    p.name
                );
            }
        }
    }

    #[test]
    fn profile_json_roundtrip_preserves_category() {
        for p in builtin_profiles() {
            let json = serde_json::to_string(&p).unwrap();
            let back: Profile = serde_json::from_str(&json).unwrap();
            assert_eq!(p, back);
            assert!(json.contains(&format!("\"category\":\"{}\"", p.category.id())));
        }
    }

    #[test]
    fn legacy_profile_json_without_category_deserializes() {
        let legacy = r##"{
            "name": "my-legacy",
            "description": "old",
            "effect": { "kind": "solid", "color": { "r": 1, "g": 2, "b": 3 } }
        }"##;
        let p: Profile = serde_json::from_str(legacy).unwrap();
        assert_eq!(p.category, ProfileCategory::Custom);
        assert_eq!(p.luminosity, 100);

        for (legacy_cat, expected) in [
            ("utility", ProfileCategory::Essentials),
            ("gradient", ProfileCategory::Nature),
            ("animated", ProfileCategory::Hardware),
            ("custom", ProfileCategory::Custom),
        ] {
            let raw = format!(
                r##"{{"name":"x","category":"{legacy_cat}","description":"","effect":{{"kind":"solid","color":{{"r":0,"g":0,"b":0}}}}}}"##
            );
            let p: Profile = serde_json::from_str(&raw).unwrap();
            assert_eq!(p.category, expected, "{legacy_cat}");
        }
    }

    #[test]
    fn legacy_builtin_files_are_listed_in_catalog_category() {
        let dir = temp_dir("legacy-list");
        std::fs::write(
            dir.join("nord.json"),
            r##"{"name":"nord","category":"gradient","description":"edited","effect":{"kind":"solid","color":{"r":1,"g":2,"b":3}}}"##,
        )
        .unwrap();
        std::fs::write(
            dir.join("mine.json"),
            r##"{"name":"mine","description":"no category","effect":{"kind":"solid","color":{"r":9,"g":9,"b":9}}}"##,
        )
        .unwrap();
        let list = list_profiles_in(&dir);
        let nord = list.iter().find(|p| p.name == "nord").unwrap();
        assert_eq!(nord.category, ProfileCategory::Ambient);
        assert_eq!(nord.description, "edited", "user edits must be preserved");
        let mine = list.iter().find(|p| p.name == "mine").unwrap();
        assert_eq!(mine.category, ProfileCategory::Custom);
        assert_eq!(list.len(), builtin_profiles().len() + 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_installs_missing_builtins_and_backfills_without_overwriting() {
        let dir = temp_dir("sync");
        let edited = r##"{
  "name": "cyberpunk",
  "category": "gradient",
  "description": "my cyberpunk",
  "effect": { "kind": "solid", "color": { "r": 5, "g": 6, "b": 7 } },
  "luminosity": 42
}"##;
        std::fs::write(dir.join("cyberpunk.json"), edited).unwrap();
        std::fs::write(
            dir.join("mine.json"),
            r##"{"name":"mine","category":"custom","description":"mine","effect":{"kind":"solid","color":{"r":9,"g":9,"b":9}},"luminosity":100}"##,
        )
        .unwrap();

        let changed = sync_builtin_profiles_in(&dir).unwrap();
        assert_eq!(changed, builtin_profiles().len());
        let cyber: Profile =
            serde_json::from_str(&std::fs::read_to_string(dir.join("cyberpunk.json")).unwrap())
                .unwrap();
        assert_eq!(cyber.description, "my cyberpunk");
        assert_eq!(cyber.luminosity, 42);
        assert_eq!(
            cyber.effect,
            ProfileEffect::Solid {
                color: Rgb::new(5, 6, 7)
            }
        );
        assert_eq!(cyber.category, ProfileCategory::Neon);
        for p in builtin_profiles() {
            assert!(dir.join(format!("{}.json", p.name)).is_file(), "{}", p.name);
        }
        // Idempotent.
        assert_eq!(sync_builtin_profiles_in(&dir).unwrap(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn grouping_is_deterministic_ordered_and_complete() {
        let dir = temp_dir("group");
        std::fs::write(
            dir.join("mine.json"),
            r##"{"name":"mine","description":"custom","effect":{"kind":"solid","color":{"r":9,"g":9,"b":9}}}"##,
        )
        .unwrap();
        let list = list_profiles_in(&dir);
        let groups = group_profiles(&list);
        assert_eq!(groups, group_profiles(&list));
        let order: Vec<usize> = groups
            .iter()
            .map(|(c, _)| ProfileCategory::ALL.iter().position(|x| x == c).unwrap())
            .collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
        let mut seen = HashSet::new();
        let mut total = 0;
        for (cat, items) in &groups {
            assert!(!items.is_empty());
            let names: Vec<String> = items.iter().map(|p| p.name.to_lowercase()).collect();
            assert!(names.windows(2).all(|w| w[0] <= w[1]), "unsorted {cat}");
            for p in items {
                assert_eq!(p.category, *cat);
                assert!(seen.insert(p.name.to_lowercase()), "duplicate {}", p.name);
                total += 1;
            }
        }
        assert_eq!(total, list.len());
        assert_eq!(groups.last().unwrap().0, ProfileCategory::Custom);
        let sorted_names: Vec<_> = list.iter().map(|p| p.name.clone()).collect();
        let grouped_names: Vec<_> = groups
            .iter()
            .flat_map(|(_, i)| i.iter().map(|p| p.name.clone()))
            .collect();
        assert_eq!(sorted_names, grouped_names, "list_profiles must be grouped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn category_parse_accepts_ids_labels_and_legacy_names() {
        for cat in ProfileCategory::ALL {
            assert_eq!(ProfileCategory::parse(cat.id()), Some(cat));
            assert_eq!(ProfileCategory::parse(cat.label()), Some(cat));
        }
        assert_eq!(
            ProfileCategory::parse("Solids & Accents"),
            Some(ProfileCategory::Solids)
        );
        assert_eq!(ProfileCategory::parse("nope"), None);
    }

    #[test]
    fn applying_scaled_gradient_and_dark_zero_to_asus_mock() {
        let (mut ctrl, _) = mock_asus();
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

    #[test]
    fn scaled_profile_is_dimmed_one_time() {
        let white = Profile {
            name: "w".into(),
            category: ProfileCategory::Custom,
            description: String::new(),
            effect: ProfileEffect::Solid { color: Rgb::WHITE },
            luminosity: 100,
        };
        let curve = LuminosityCurve::Perceptual;
        let half = white.scaled(50, curve, Some("half".into()));
        assert_eq!(half.luminosity, 100);
        let want = Rgb::WHITE.scale_luminosity(50, curve);

        let http = std::sync::Arc::new(crate::transport::MockHttpTransport::new());
        let mut ctrl = mock_wled(&http);
        half.apply(&mut ctrl, None, curve).unwrap();
        let body = http.recorded_requests().pop().unwrap().body.unwrap();
        assert_eq!(
            body["seg"][0]["col"][0],
            serde_json::json!([want.r, want.g, want.b])
        );

        let mode = Profile {
            effect: ProfileEffect::HardwareMode {
                mode: "Rainbow".into(),
                color: None,
            },
            ..white
        };
        assert_eq!(mode.scaled(50, curve, None).luminosity, 50);
    }

    fn mock_wled(
        http: &std::sync::Arc<crate::transport::MockHttpTransport>,
    ) -> crate::drivers::wled::WledController {
        http.push_response(200, r#"{"name":"W","mac":"aa","leds":{"count":3}}"#);
        crate::drivers::wled::WledController::connect_with_transport("w", http.clone()).unwrap()
    }

    #[test]
    fn mode_with_color_equals_solid_color_at_half_luminosity() {
        let http = std::sync::Arc::new(crate::transport::MockHttpTransport::new());
        let mut ctrl = mock_wled(&http);
        let color = Rgb::new(200, 100, 50);
        for effect in [
            ProfileEffect::Solid { color },
            ProfileEffect::HardwareMode {
                mode: "Static".into(),
                color: Some(color),
            },
            ProfileEffect::HardwareMode {
                mode: "Direct".into(),
                color: Some(color),
            },
        ] {
            Profile {
                name: "p".into(),
                category: ProfileCategory::Custom,
                description: String::new(),
                effect,
                luminosity: 100,
            }
            .apply(&mut ctrl, Some(50), LuminosityCurve::Perceptual)
            .unwrap();
        }
        let bodies: Vec<_> = http
            .recorded_requests()
            .into_iter()
            .filter_map(|r| r.body)
            .collect();
        assert_eq!(bodies.len(), 3);
        assert_eq!(bodies[0]["bri"], 255);
        assert_eq!(bodies[1], bodies[0]);
        assert_eq!(bodies[2], bodies[0]);
    }

    #[test]
    fn sync_updates_old_gradient_lengths_and_keeps_user_changes() {
        let dir = std::env::temp_dir().join(format!("argbfy-gradient-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let preset = |name: &str| {
            builtin_profiles()
                .into_iter()
                .find(|p| p.name == name)
                .unwrap()
        };
        let with_length = |name: &str, length: usize| {
            let mut p = preset(name);
            if let ProfileEffect::Gradient { cycle_leds, .. } = &mut p.effect {
                *cycle_leds = length;
            }
            p
        };
        std::fs::create_dir_all(&dir).unwrap();
        save_profile_to(&dir, &with_length("Pride", 18)).unwrap();
        // The user selected a longer pattern, and other colors.
        save_profile_to(&dir, &with_length("Ember", 60)).unwrap();
        let mut own = with_length("Galaxy", 22);
        if let ProfileEffect::Gradient { palette, .. } = &mut own.effect {
            palette[0] = Rgb::WHITE;
        }
        save_profile_to(&dir, &own).unwrap();

        sync_builtin_profiles_in(&dir).unwrap();
        let length = |name: &str| {
            let raw = std::fs::read_to_string(dir.join(format!("{name}.json"))).unwrap();
            match serde_json::from_str::<Profile>(&raw).unwrap().effect {
                ProfileEffect::Gradient { cycle_leds, .. } => cycle_leds,
                other => panic!("unexpected {other:?}"),
            }
        };
        assert_eq!(length("Pride"), PATTERN_LEDS);
        assert_eq!(length("Ember"), 60);
        assert_eq!(length("Galaxy"), 22);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn animates(p: &Profile) -> bool {
        matches!(&p.effect, ProfileEffect::Gradient { animate: true, .. })
    }

    #[test]
    fn gradient_file_without_the_animate_field_stays_still() {
        let raw = r##"{"name":"g","description":"","effect":{"kind":"gradient","palette":[{"r":255,"g":0,"b":0},{"r":0,"g":0,"b":255}],"cycle_leds":12}}"##;
        let p: Profile = serde_json::from_str(raw).unwrap();
        assert!(!animates(&p));
        // A still gradient has the same file format as in older versions.
        assert!(!serde_json::to_string(&p).unwrap().contains("animate"));
    }

    #[test]
    fn animation_setting_is_saved_for_each_builtin_gradient() {
        let dir = temp_dir("animate");
        for preset in builtin_profiles() {
            let result = set_gradient_animation_in(&dir, &preset.name, true);
            if !matches!(preset.effect, ProfileEffect::Gradient { .. }) {
                assert!(result.is_err(), "{}", preset.name);
                assert!(!dir.join(format!("{}.json", preset.name)).exists());
                continue;
            }
            result.unwrap();
            assert!(animates(&find_profile_in(&dir, &preset.name).unwrap()));
        }
        // The daemon does this at each start. It must keep the setting.
        sync_builtin_profiles_in(&dir).unwrap();
        for preset in builtin_profiles() {
            let saved = find_profile_in(&dir, &preset.name).unwrap();
            let gradient = matches!(preset.effect, ProfileEffect::Gradient { .. });
            assert_eq!(animates(&saved), gradient, "{}", preset.name);
            if gradient {
                let off = set_gradient_animation_in(&dir, &preset.name, false).unwrap();
                assert_eq!(off, preset, "only the setting changes");
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn animation_setting_changes_the_file_that_holds_the_profile() {
        let dir = temp_dir("animate-file");
        let mut mine = builtin_profiles()
            .into_iter()
            .find(|p| matches!(p.effect, ProfileEffect::Gradient { .. }))
            .unwrap();
        mine.name = "My Desk".into();
        let raw = serde_json::to_string(&mine).unwrap();
        std::fs::write(dir.join("renamed.json"), raw).unwrap();
        set_gradient_animation_in(&dir, " my desk ", true).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        assert!(animates(&find_profile_in(&dir, "My Desk").unwrap()));
        assert!(set_gradient_animation_in(&dir, "../absent", true).is_err());
        assert!(set_gradient_animation_in(&dir, "absent", true).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn scaled_copy_keeps_the_animation() {
        let dir = temp_dir("animate-scaled");
        let p = set_gradient_animation_in(&dir, "sunset", true).unwrap();
        assert!(animates(&p.scaled(40, LuminosityCurve::Linear, None)));
        let _ = std::fs::remove_dir_all(dir);
    }
}
