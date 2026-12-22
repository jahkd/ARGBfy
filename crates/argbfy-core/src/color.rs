//! Color primitives, color space conversions, cyclic gradient interpolation,
//! and perceptual (gamma-aware LED PWM) or linear luminosity scaling.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// Perceptual LED dimming gamma.
///
/// WS2812B / ARGB LEDs drive linear PWM duty cycles from 0..255, while human
/// brightness perception follows an approximate power law (gamma ~2.2).
/// Scaling PWM by factor.powf(2.2) makes 50% look roughly half as bright
/// as 100% and 10% produce a gentle low-glare glow.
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
    /// Gamma-aware perceptual LED dimming (channel * (percent/100)^2.2).
    #[default]
    Perceptual,
    /// Straight linear RGB channel multiplication (channel * percent/100).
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
        let pwm_scale = match curve {
            LuminosityCurve::Linear => factor,
            LuminosityCurve::Perceptual => factor.powf(PERCEPTUAL_GAMMA),
        };
        let scale_ch = |ch: u8| -> u8 {
            if ch == 0 {
                return 0;
            }
            (f64::from(ch) * pwm_scale).round().clamp(0.0, 255.0) as u8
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
    interpolate_palette_at(palette, count, cycle_leds, 0.0)
}

/// The same as [`interpolate_palette`], with the pattern moved forward by
/// `phase` cycles.
pub fn interpolate_palette_at(
    palette: &[Rgb],
    count: usize,
    cycle_leds: usize,
    phase: f64,
) -> Vec<Rgb> {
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
            let pos = ((i % span) as f64 / span as f64 - phase).rem_euclid(1.0) * n as f64;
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
        assert_eq!(" #000000 ".parse::<Rgb>().unwrap(), Rgb::BLACK);
        assert!("#12345".parse::<Rgb>().is_err());
        assert!("#GGGGGG".parse::<Rgb>().is_err());
        assert!("".parse::<Rgb>().is_err());
    }

    #[test]
    fn luminosity_perceptual_ramp_is_monotonic_and_not_inverted() {
        let white = Rgb::WHITE;
        let steps = [0u8, 10, 25, 50, 75, 100];
        let perc: Vec<u8> = steps
            .iter()
            .map(|&p| white.scale_luminosity(p, LuminosityCurve::Perceptual).r)
            .collect();
        let lin: Vec<u8> = steps
            .iter()
            .map(|&p| white.scale_luminosity(p, LuminosityCurve::Linear).r)
            .collect();

        assert_eq!(perc[0], 0);
        assert_eq!(perc[5], 255);
        assert_eq!(lin[0], 0);
        assert_eq!(lin[5], 255);

        for w in perc.windows(2) {
            assert!(w[0] < w[1], "perceptual must strictly increase: {perc:?}");
        }
        for w in lin.windows(2) {
            assert!(w[0] < w[1], "linear must strictly increase: {lin:?}");
        }

        // Perceptual LED dimming (gamma 2.2): 10% -> 2, 25% -> 12, 50% -> 55, 75% -> 135
        assert!(perc[1] <= 5, "10% perceptual should be subtle: {}", perc[1]);
        assert!(
            perc[2] > perc[1] && perc[2] <= 20,
            "25% perceptual: {}",
            perc[2]
        );
        assert!(
            perc[3] >= 45 && perc[3] <= 65,
            "50% perceptual: {}",
            perc[3]
        );
        assert!(
            perc[4] >= 125 && perc[4] <= 145,
            "75% perceptual: {}",
            perc[4]
        );

        assert_eq!(lin, vec![0, 26, 64, 128, 191, 255]);
        assert_eq!(
            white.scale_luminosity(255, LuminosityCurve::Perceptual),
            white
        );
    }

    #[test]
    fn hsv_and_hsl_roundtrip() {
        for orig in [
            Rgb::new(0, 212, 255),
            Rgb::new(255, 0, 153),
            Rgb::new(255, 204, 136),
            Rgb::BLACK,
            Rgb::WHITE,
        ] {
            let from_hsv = orig.to_hsv().to_rgb();
            let from_hsl = orig.to_hsl().to_rgb();
            assert!((i16::from(orig.r) - i16::from(from_hsv.r)).abs() <= 1);
            assert!((i16::from(orig.g) - i16::from(from_hsv.g)).abs() <= 1);
            assert!((i16::from(orig.b) - i16::from(from_hsv.b)).abs() <= 1);
            assert!((i16::from(orig.r) - i16::from(from_hsl.r)).abs() <= 1);
            assert!((i16::from(orig.g) - i16::from(from_hsl.g)).abs() <= 1);
            assert!((i16::from(orig.b) - i16::from(from_hsl.b)).abs() <= 1);
        }
    }

    #[test]
    fn cyclic_palette_interpolation_edge_cases() {
        assert!(interpolate_palette(&[Rgb::WHITE], 0, 16).is_empty());
        assert_eq!(interpolate_palette(&[], 3, 16), vec![Rgb::BLACK; 3]);
        assert_eq!(
            interpolate_palette(&[Rgb::new(10, 20, 30)], 3, 16),
            vec![Rgb::new(10, 20, 30); 3]
        );
        let palette = [Rgb::new(255, 0, 0), Rgb::new(0, 0, 255)];
        let out = interpolate_palette(&palette, 4, 4);
        assert_eq!(out.len(), 4);
        assert_eq!(out[0], Rgb::new(255, 0, 0));
        assert_eq!(out[1], Rgb::new(128, 0, 128));
        assert_eq!(out[2], Rgb::new(0, 0, 255));
        assert_eq!(out[3], Rgb::new(128, 0, 128));

        let large = interpolate_palette(&palette, 361, 16);
        assert_eq!(large.len(), 361);
    }
}
