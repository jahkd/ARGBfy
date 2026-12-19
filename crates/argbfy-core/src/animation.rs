//! Software rendering of hardware lighting effects for controllers that cannot
//! dim their built-in animations. The daemon streams these frames in Direct
//! mode and scales every pixel by the active luminosity.

use std::collections::HashMap;

use crate::color::{Hsv, Rgb};

/// Frame interval for the daemon animation loop (10 FPS).
pub const FRAME_INTERVAL_MS: u64 = 100;

/// Tracks the last rendered RGB frame per `(device, zone)` so the daemon skips
/// redundant USB/transport writes when quantized or dimmed frames are identical.
#[derive(Debug, Default)]
pub struct FrameCache {
    last: HashMap<(usize, usize), Vec<Rgb>>,
}

impl FrameCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` when `frame` differs from the previous frame sent for `(device, zone)`.
    pub fn has_changed(&self, device: usize, zone: usize, frame: &[Rgb]) -> bool {
        self.last
            .get(&(device, zone))
            .is_none_or(|prev| prev.as_slice() != frame)
    }

    /// Records `frame` as the last frame sent for `(device, zone)`.
    pub fn record(&mut self, device: usize, zone: usize, frame: Vec<Rgb>) {
        self.last.insert((device, zone), frame);
    }
}

fn hue(h: f64) -> Rgb {
    Hsv { h, s: 1.0, v: 1.0 }.to_rgb()
}

fn dim(c: Rgb, level: f64) -> Rgb {
    let l = level.clamp(0.0, 1.0);
    let ch = |v: u8| (f64::from(v) * l).round().clamp(0.0, 255.0) as u8;
    Rgb {
        r: ch(c.r),
        g: ch(c.g),
        b: ch(c.b),
    }
}

/// Deterministic pseudo-random value in 0..1 for flicker effects.
fn noise(a: u64, b: u64) -> f64 {
    let mut x = a
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(b.wrapping_mul(0xBF58_476D_1CE4_E5B9));
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 11) as f64 / (1u64 << 53) as f64
}

fn norm(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

/// Returns true when the daemon can render this hardware mode in software.
pub fn is_renderable(mode: &str) -> bool {
    matches!(
        norm(mode).as_str(),
        "rainbow"
            | "rainbow wave"
            | "spectrum"
            | "spectrum cycle"
            | "spectrum cycle breathing"
            | "spectrum cycle wave"
            | "spectrum cycle chase"
            | "spectrum cycle chase fade"
            | "chase rainbow pulse"
            | "random flicker"
            | "gentle transition"
            | "wave propagation"
            | "wave propagation pause"
            | "red pulse"
            | "breathing"
            | "flashing"
            | "chase"
            | "chase fade"
            | "pulse"
            | "color pulse"
            | "color shift"
    )
}

/// Render one frame of a hardware effect for a zone with [count] LEDs at
/// [time_s] seconds since the effect started. Colors are full brightness;
/// the caller scales them by luminosity. [color] is the mode color when the
/// mode accepts one.
pub fn render_frame(mode: &str, count: usize, time_s: f64, color: Option<Rgb>) -> Vec<Rgb> {
    if count == 0 {
        return Vec::new();
    }
    let n = count as f64;
    let base = color.unwrap_or(Rgb {
        r: 0,
        g: 0x66,
        b: 0xff,
    });
    let name = norm(mode);
    let t = time_s.max(0.0);
    (0..count)
        .map(|i| {
            let p = i as f64 / n;
            match name.as_str() {
                "spectrum" | "spectrum cycle" => hue(t * 60.0),
                "spectrum cycle breathing" => {
                    let level = 0.5 - 0.5 * (t * std::f64::consts::TAU / 3.0).cos();
                    dim(hue(t * 60.0), level)
                }
                "rainbow" | "rainbow wave" | "spectrum cycle wave" => hue(p * 360.0 - t * 90.0),
                "spectrum cycle chase" => {
                    let head = (t * 0.6).fract();
                    let d = (p - head).rem_euclid(1.0);
                    if d < 0.25 {
                        hue(t * 60.0)
                    } else {
                        Rgb::BLACK
                    }
                }
                "spectrum cycle chase fade" => {
                    let head = (t * 0.6).fract();
                    let d = (p - head).rem_euclid(1.0);
                    dim(hue(p * 360.0 + t * 60.0), 1.0 - d)
                }
                "chase rainbow pulse" => {
                    let head = (t * 0.5).fract();
                    let d = (p - head).rem_euclid(1.0);
                    let pulse = 0.5 - 0.5 * (t * std::f64::consts::TAU).cos();
                    if d < 0.3 {
                        dim(hue(p * 360.0 - t * 45.0), 0.2 + 0.8 * pulse)
                    } else {
                        Rgb::BLACK
                    }
                }
                "random flicker" => {
                    let bucket = (t * 8.0) as u64;
                    let v = noise(i as u64 + 1, bucket);
                    if v > 0.6 {
                        hue(noise(i as u64 + 7, bucket) * 360.0)
                    } else {
                        dim(hue(p * 360.0), 0.15)
                    }
                }
                "gentle transition" | "color shift" => hue(t * 30.0),
                "wave propagation" => {
                    let phase = (p * 2.0 - t * 0.5).rem_euclid(1.0);
                    dim(
                        hue(p * 360.0),
                        0.5 - 0.5 * (phase * std::f64::consts::TAU).cos(),
                    )
                }
                "wave propagation pause" => {
                    let cycle = (t * 0.25).fract();
                    let travel = (cycle / 0.7).min(1.0);
                    let front = travel;
                    let level = if cycle < 0.7 {
                        if p <= front {
                            1.0
                        } else {
                            0.1
                        }
                    } else {
                        1.0
                    };
                    dim(hue(p * 360.0), level)
                }
                "red pulse" | "pulse" | "color pulse" => {
                    let level = 0.5 - 0.5 * (t * std::f64::consts::TAU / 2.0).cos();
                    let c = if name == "red pulse" {
                        Rgb { r: 255, g: 0, b: 0 }
                    } else {
                        base
                    };
                    dim(c, level)
                }
                "breathing" => {
                    let level = 0.5 - 0.5 * (t * std::f64::consts::TAU / 3.0).cos();
                    dim(base, level)
                }
                "flashing" => {
                    if (t * 2.0).fract() < 0.5 {
                        base
                    } else {
                        Rgb::BLACK
                    }
                }
                "chase" | "chase fade" => {
                    let head = (t * 0.6).fract();
                    let d = (p - head).rem_euclid(1.0);
                    if name == "chase" {
                        if d < 0.25 {
                            base
                        } else {
                            Rgb::BLACK
                        }
                    } else {
                        dim(base, 1.0 - d)
                    }
                }
                _ => hue(p * 360.0 - t * 90.0),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{scale_colors, LuminosityCurve};

    const MODES: [&str; 12] = [
        "Rainbow",
        "Spectrum Cycle",
        "Spectrum Cycle Breathing",
        "Spectrum Cycle Wave",
        "Spectrum Cycle Chase",
        "Spectrum Cycle Chase Fade",
        "Chase Rainbow Pulse",
        "Random Flicker",
        "Gentle Transition",
        "Wave Propagation",
        "Wave Propagation Pause",
        "Red Pulse",
    ];

    #[test]
    fn every_listed_mode_is_renderable_and_sized() {
        for m in MODES {
            assert!(is_renderable(m), "{m}");
            let f = render_frame(m, 30, 1.3, None);
            assert_eq!(f.len(), 30, "{m}");
        }
        assert!(render_frame("Rainbow", 0, 0.0, None).is_empty());
    }

    #[test]
    fn frames_change_over_time() {
        for m in MODES {
            let a = render_frame(m, 24, 0.0, None);
            let b = render_frame(m, 24, 0.7, None);
            assert_ne!(a, b, "{m} should animate");
        }
    }

    #[test]
    fn luminosity_scales_frame_and_zero_turns_off() {
        let frame = render_frame("Rainbow", 16, 0.4, None);
        let full = scale_colors(&frame, 100, LuminosityCurve::Perceptual);
        assert_eq!(full, frame);
        let low = scale_colors(&frame, 10, LuminosityCurve::Perceptual);
        let sum = |v: &[Rgb]| -> u32 {
            v.iter()
                .map(|c| u32::from(c.r) + u32::from(c.g) + u32::from(c.b))
                .sum()
        };
        assert!(sum(&low) < sum(&full));
        let off = scale_colors(&frame, 0, LuminosityCurve::Perceptual);
        assert!(off.iter().all(|c| *c == Rgb::BLACK));
    }

    #[test]
    fn frame_interval_is_ten_fps() {
        assert_eq!(FRAME_INTERVAL_MS, 100);
    }

    #[test]
    fn frame_cache_skips_unchanged_and_tracks_zones_independently() {
        let mut cache = FrameCache::new();
        let frame_a = vec![
            Rgb {
                r: 10,
                g: 20,
                b: 30
            };
            4
        ];
        let frame_b = vec![
            Rgb {
                r: 10,
                g: 21,
                b: 30
            };
            4
        ];

        assert!(cache.has_changed(0, 1, &frame_a));
        cache.record(0, 1, frame_a.clone());

        // Identical frame on the same (device, zone) is skipped.
        assert!(!cache.has_changed(0, 1, &frame_a));

        // Other zones or devices are tracked independently.
        assert!(cache.has_changed(0, 2, &frame_a));
        assert!(cache.has_changed(1, 1, &frame_a));

        // Any RGB change invalidates the cache entry.
        assert!(cache.has_changed(0, 1, &frame_b));
        cache.record(0, 1, frame_b.clone());
        assert!(!cache.has_changed(0, 1, &frame_b));
    }
}
