//! Color primitives, color space conversions, cyclic gradient interpolation,
//! and perceptual (gamma-aware) or linear luminosity scaling.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// Perceptual gamma used for sRGB-like luminosity scaling.
pub const PERCEPTUAL_GAMMA: f64 = 2.2;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ColorParseError {
    #[error("invalid hex color '{0}': expected #RRGGBB or RRGGBB")]
    InvalidHex(String),
}

/// Luminosity scaling curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LuminosityCurve {
    /// Gamma-aware perceptual scaling (gamma = 2.2).
    #[default]
    Perceptual,
    /// Straight linear RGB channel multiplication.
    Linear,
}

/// 24-bit RGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const BLACK: Self = Self { r: 0, g: 0, b: 0 };
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
    };

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn from_u32_rgb(val: u32) -> Self {
        Self {
            r: ((val >> 16) & 0xFF) as u8,
            g: ((val >> 8) & 0xFF) as u8,
            b: (val & 0xFF) as u8,
        }
    }

    pub const fn to_u32_rgb(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Scale this color's luminosity to percent (0..=100).
    pub fn scale_luminosity(self, percent: u8, curve: LuminosityCurve) -> Self {
        let clamped = percent.min(100);
        if clamped == 0 {
            return Self::BLACK;
        }
        if clamped == 100 {
            return self;
        }
        let factor = f64::from(clamped) / 100.0;
        let scale_ch = |ch: u8| -> u8 {
            if ch == 0 {
                return 0;
            }
            let out = match curve {
                LuminosityCurve::Linear => f64::from(ch) * factor,
                LuminosityCurve::Perceptual => {
                    let norm = f64::from(ch) / 255.0;
                    255.0 * (norm.powf(PERCEPTUAL_GAMMA) * factor).powf(1.0 / PERCEPTUAL_GAMMA)
                }
            };
            out.round().clamp(0.0, 255.0) as u8
        };
        Self {
            r: scale_ch(self.r),
            g: scale_ch(self.g),
            b: scale_ch(self.b),
        }
    }

    /// Linearly interpolate between self and other with t in 0.0..=1.0.
    pub fn lerp(self, other: Self, t: f64) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mix = |a: u8, b: u8| -> u8 {
            (f64::from(a) + (f64::from(b) - f64::from(a)) * t)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Self {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
        }
    }

    pub fn to_hsv(self) -> Hsv {
        let r = f64::from(self.r) / 255.0;
        let g = f64::from(self.g) / 255.0;
        let b = f64::from(self.b) / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;

        let h = if delta == 0.0 {
            0.0
        } else if (max - r).abs() < f64::EPSILON {
            60.0 * (((g - b) / delta).rem_euclid(6.0))
        } else if (max - g).abs() < f64::EPSILON {
            60.0 * (((b - r) / delta) + 2.0)
        } else {
            60.0 * (((r - g) / delta) + 4.0)
        };

        let s = if max == 0.0 { 0.0 } else { delta / max };
        Hsv { h, s, v: max }
    }

    pub fn to_hsl(self) -> Hsl {
        let r = f64::from(self.r) / 255.0;
        let g = f64::from(self.g) / 255.0;
        let b = f64::from(self.b) / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) / 2.0;
        let delta = max - min;

        let (h, s) = if delta == 0.0 {
            (0.0, 0.0)
        } else {
            let s = delta / (1.0 - (2.0 * l - 1.0).abs());
            let h = if (max - r).abs() < f64::EPSILON {
                60.0 * (((g - b) / delta).rem_euclid(6.0))
            } else if (max - g).abs() < f64::EPSILON {
                60.0 * (((b - r) / delta) + 2.0)
            } else {
                60.0 * (((r - g) / delta) + 4.0)
            };
            (h, s)
        };
        Hsl { h, s, l }
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

impl FromStr for Rgb {
    type Err = ColorParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim().strip_prefix('#').unwrap_or(s.trim());
        if trimmed.len() != 6 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ColorParseError::InvalidHex(s.to_string()));
        }
        let r = u8::from_str_radix(&trimmed[0..2], 16)
            .map_err(|_| ColorParseError::InvalidHex(s.to_string()))?;
        let g = u8::from_str_radix(&trimmed[2..4], 16)
            .map_err(|_| ColorParseError::InvalidHex(s.to_string()))?;
        let b = u8::from_str_radix(&trimmed[4..6], 16)
            .map_err(|_| ColorParseError::InvalidHex(s.to_string()))?;
        Ok(Self { r, g, b })
    }
}

/// HSV color (h in 0..360, s and v in 0..=1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hsv {
    pub h: f64,
    pub s: f64,
    pub v: f64,
}

impl Hsv {
    pub fn to_rgb(self) -> Rgb {
        let h = self.h.rem_euclid(360.0);
        let s = self.s.clamp(0.0, 1.0);
        let v = self.v.clamp(0.0, 1.0);
        let c = v * s;
        let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
        let m = v - c;
        let (r1, g1, b1) = match h as u32 {
            0..=59 => (c, x, 0.0),
            60..=119 => (x, c, 0.0),
            120..=179 => (0.0, c, x),
            180..=239 => (0.0, x, c),
            240..=299 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        Rgb {
            r: ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
            g: ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
            b: ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        }
    }
}

/// HSL color (h in 0..360, s and l in 0..=1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hsl {
    pub h: f64,
    pub s: f64,
    pub l: f64,
}

impl Hsl {
    pub fn to_rgb(self) -> Rgb {
        let h = self.h.rem_euclid(360.0);
        let s = self.s.clamp(0.0, 1.0);
        let l = self.l.clamp(0.0, 1.0);
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
        let m = l - c / 2.0;
        let (r1, g1, b1) = match h as u32 {
            0..=59 => (c, x, 0.0),
            60..=119 => (x, c, 0.0),
            120..=179 => (0.0, c, x),
            180..=239 => (0.0, x, c),
            240..=299 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        Rgb {
            r: ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
            g: ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
            b: ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        }
    }
}

/// Generate count LED colors smoothly interpolated cyclically across palette.
pub fn interpolate_palette(palette: &[Rgb], count: usize, cycle_leds: usize) -> Vec<Rgb> {
    if count == 0 {
        return Vec::new();
    }
    if palette.is_empty() {
        return vec![Rgb::BLACK; count];
    }
    if palette.len() == 1 {
        return vec![palette[0]; count];
    }
    let span = cycle_leds.max(palette.len());
    let n = palette.len();
    (0..count)
        .map(|i| {
            let pos = ((i % span) as f64 / span as f64) * n as f64;
            let idx = (pos.floor() as usize) % n;
            let next = (idx + 1) % n;
            let frac = pos - pos.floor();
            palette[idx].lerp(palette[next], frac)
        })
        .collect()
}

/// Scale a slice of colors by luminosity.
pub fn scale_colors(colors: &[Rgb], percent: u8, curve: LuminosityCurve) -> Vec<Rgb> {
    colors
        .iter()
        .map(|c| c.scale_luminosity(percent, curve))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_colors() {
        assert_eq!("#FF00AA".parse::<Rgb>().unwrap(), Rgb::new(255, 0, 170));
        assert_eq!("00d4ff".parse::<Rgb>().unwrap(), Rgb::new(0, 212, 255));
        assert!("#12345".parse::<Rgb>().is_err());
        assert!("#GGGGGG".parse::<Rgb>().is_err());
    }

    #[test]
    fn luminosity_scaling_bounds_and_curves() {
        let c = Rgb::new(255, 128, 64);
        assert_eq!(
            c.scale_luminosity(0, LuminosityCurve::Perceptual),
            Rgb::BLACK
        );
        assert_eq!(c.scale_luminosity(100, LuminosityCurve::Perceptual), c);
        assert_eq!(
            c.scale_luminosity(50, LuminosityCurve::Linear),
            Rgb::new(128, 64, 32)
        );
        let perc = c.scale_luminosity(50, LuminosityCurve::Perceptual);
        assert!(perc.r > 128 && perc.r < 255);
    }

    #[test]
    fn hsv_and_hsl_roundtrip() {
        let orig = Rgb::new(0, 212, 255);
        let from_hsv = orig.to_hsv().to_rgb();
        let from_hsl = orig.to_hsl().to_rgb();
        assert!((i16::from(orig.r) - i16::from(from_hsv.r)).abs() <= 1);
        assert!((i16::from(orig.g) - i16::from(from_hsv.g)).abs() <= 1);
        assert!((i16::from(orig.b) - i16::from(from_hsv.b)).abs() <= 1);
        assert!((i16::from(orig.r) - i16::from(from_hsl.r)).abs() <= 1);
        assert!((i16::from(orig.g) - i16::from(from_hsl.g)).abs() <= 1);
        assert!((i16::from(orig.b) - i16::from(from_hsl.b)).abs() <= 1);
    }

    #[test]
    fn cyclic_palette_interpolation() {
        let palette = [Rgb::new(255, 0, 0), Rgb::new(0, 0, 255)];
        let out = interpolate_palette(&palette, 4, 4);
        assert_eq!(out.len(), 4);
        assert_eq!(out[0], Rgb::new(255, 0, 0));
        assert_eq!(out[1], Rgb::new(128, 0, 128));
        assert_eq!(out[2], Rgb::new(0, 0, 255));
        assert_eq!(out[3], Rgb::new(128, 0, 128));
    }
}
