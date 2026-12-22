//! Software rendering of hardware lighting effects for controllers that cannot
//! dim their built-in animations. The daemon streams these frames in Direct
//! mode and scales every pixel by the active luminosity.

use std::collections::HashMap;

use crate::color::{interpolate_palette_at, Hsv, Rgb};
use crate::controller::DeviceInfo;
use std::time::Duration;

/// Frame interval for the daemon animation loop (10 FPS).
pub const FRAME_INTERVAL_MS: u64 = 100;

/// Length of one effect pattern. Longer zones repeat the pattern.
///
/// The LED count of an ARGB header is often larger than the number of LEDs that
/// are connected. The first LEDs must show the complete pattern, so a fan shows
/// all colors.
pub const PATTERN_LEDS: usize = 12;

/// Time in seconds for an animated gradient to move by one full pattern.
pub const GRADIENT_CYCLE_S: f64 = 6.0;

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

    /// Forget all frames of one device. Its state is unknown after an error.
    pub fn forget(&mut self, device: usize) {
        self.last.retain(|(d, _), _| *d != device);
    }
}

/// Shortest time between two animation frames for a controller.
///
/// Smart lights open one HTTP or TCP connection for each frame, so they get at
/// most 2 frames per second. USB controllers and UDP pixel protocols have no limit.
pub fn min_frame_interval(info: &DeviceInfo) -> Duration {
    match info.driver.as_str() {
        "wled-http" | "philips-hue" | "nanoleaf" | "elgato" | "yeelight" | "kasa" | "ha-mqtt" => {
            Duration::from_millis(500)
        }
        _ => Duration::ZERO,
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

/// Render one frame of an animated gradient at `time_s` seconds since its start.
/// The first frame is equal to the still gradient, so the start shows no jump.
pub fn render_gradient(palette: &[Rgb], count: usize, cycle_leds: usize, time_s: f64) -> Vec<Rgb> {
    let phase = (time_s.max(0.0) / GRADIENT_CYCLE_S).fract();
    interpolate_palette_at(palette, count, cycle_leds, phase)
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
            | "comet"
            | "candle"
            | "candle flicker"
            | "twinkle"
            | "starfield"
            | "heartbeat"
            | "police"
            | "fire"
            | "strobe"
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
    let span = count.min(PATTERN_LEDS);
    let base = color.unwrap_or(Rgb {
        r: 0,
        g: 0x66,
        b: 0xff,
    });
    let name = norm(mode);
    let t = time_s.max(0.0);
    (0..count)
        .map(|i| {
            // Position in the pattern, from 0 to 1.
            let p = (i % span) as f64 / span as f64;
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
                    if t.fract() < 0.5 {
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
                "comet" => {
                    // Bright head with an exponentially fading tail.
                    let head = (t * 0.5).fract();
                    let d = (head - p).rem_euclid(1.0);
                    dim(base, (-d * 12.0).exp())
                }
                "candle" | "candle flicker" => {
                    // Warm flame whose level wobbles slowly with small per-LED jitter.
                    let flame = color.unwrap_or(Rgb {
                        r: 0xFF,
                        g: 0x93,
                        b: 0x29,
                    });
                    let slow = (t * 4.0) as u64;
                    let frac = (t * 4.0).fract();
                    let a = noise(slow, 3);
                    let b = noise(slow + 1, 3);
                    let global = a + (b - a) * frac;
                    let jitter = noise(i as u64 + 11, (t * 10.0) as u64);
                    dim(flame, 0.55 + 0.35 * global + 0.1 * jitter)
                }
                "twinkle" | "starfield" => {
                    // Each LED twinkles on its own phase over a dim background.
                    let period = 2.0 + 2.0 * noise(i as u64 + 101, 17);
                    let offset = noise(i as u64 + 202, 29) * period;
                    let phase = ((t + offset) / period).fract();
                    let spark = (1.0 - (phase * 2.0 - 1.0).abs()).powi(3);
                    let star = color.unwrap_or(Rgb {
                        r: 0xFF,
                        g: 0xF4,
                        b: 0xE0,
                    });
                    dim(star, 0.05 + 0.95 * spark)
                }
                "heartbeat" => {
                    // Lub-dub double pulse once per ~1.2 s.
                    let c = color.unwrap_or(Rgb { r: 255, g: 0, b: 0 });
                    let phase = (t / 1.2).fract();
                    let beat = |center: f64, width: f64| {
                        let x = (phase - center) / width;
                        (-x * x).exp()
                    };
                    // Each beat is wider than one frame, so no beat is lost.
                    let level = beat(0.12, 0.09).max(0.7 * beat(0.42, 0.09));
                    dim(c, 0.05 + 0.95 * level)
                }
                "police" => {
                    // A double flash with red and blue halves. Then the halves
                    // exchange their colors, so each LED shows red and blue.
                    // A slot is longer than one frame, so no flash is lost.
                    let slot = (t * 5.0) as u64 % 8;
                    if slot % 2 == 1 {
                        Rgb::BLACK
                    } else if (slot < 4) == (p < 0.5) {
                        Rgb { r: 255, g: 0, b: 0 }
                    } else {
                        Rgb { r: 0, g: 0, b: 255 }
                    }
                }
                "fire" => {
                    // Flickering red-orange-yellow heat per LED.
                    let bucket = (t * 12.0) as u64;
                    let heat = 0.35 + 0.65 * noise(i as u64 + 5, bucket);
                    let g = (heat * heat * 180.0).round() as u8;
                    dim(Rgb { r: 255, g, b: 0 }, heat)
                }
                "strobe" => {
                    // Each half is longer than one frame, so no flash is lost.
                    if (t * 2.5).fract() < 0.5 {
                        color.unwrap_or(Rgb {
                            r: 255,
                            g: 255,
                            b: 255,
                        })
                    } else {
                        Rgb::BLACK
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

    const SOFTWARE_MODES: [&str; 9] = [
        "Comet",
        "Candle",
        "Candle Flicker",
        "Twinkle",
        "Starfield",
        "Heartbeat",
        "Police",
        "Fire",
        "Strobe",
    ];

    #[test]
    fn software_modes_are_renderable_sized_and_safe_for_tiny_zones() {
        for m in SOFTWARE_MODES {
            assert!(is_renderable(m), "{m}");
            assert!(render_frame(m, 0, 1.0, None).is_empty(), "{m}");
            assert_eq!(render_frame(m, 1, 1.0, None).len(), 1, "{m}");
            assert_eq!(render_frame(m, 37, 2.5, None).len(), 37, "{m}");
            let colored = render_frame(
                m,
                8,
                0.4,
                Some(Rgb {
                    r: 9,
                    g: 200,
                    b: 50,
                }),
            );
            assert_eq!(colored.len(), 8, "{m}");
            // Negative or huge times never panic.
            assert_eq!(render_frame(m, 4, -3.0, None).len(), 4, "{m}");
            assert_eq!(render_frame(m, 4, 1.0e7, None).len(), 4, "{m}");
        }
    }

    #[test]
    fn software_modes_are_deterministic_and_animate() {
        for m in SOFTWARE_MODES {
            let a = render_frame(m, 24, 1.37, None);
            let b = render_frame(m, 24, 1.37, None);
            assert_eq!(a, b, "{m} must be deterministic");
            let changed = [0.05, 0.13, 0.31, 0.77, 1.9]
                .iter()
                .any(|dt| render_frame(m, 24, 1.37 + dt, None) != a);
            assert!(changed, "{m} should animate");
        }
    }

    #[test]
    fn police_halves_exchange_their_colors() {
        let red = Rgb { r: 255, g: 0, b: 0 };
        let blue = Rgb { r: 0, g: 0, b: 255 };
        let first = render_frame("Police", 12, 0.1, None);
        assert_eq!((first[0], first[11]), (red, blue));
        let second = render_frame("Police", 12, 0.9, None);
        assert_eq!((second[0], second[11]), (blue, red));
        // Dark between the two flashes.
        assert!(render_frame("Police", 12, 0.3, None)
            .iter()
            .all(|c| *c == Rgb::BLACK));
    }

    #[test]
    fn comet_head_is_brightest() {
        let c = Rgb {
            r: 0,
            g: 200,
            b: 255,
        };
        let f = render_frame("Comet", 20, 0.0, Some(c));
        assert_eq!(f[0], c);
        let lum = |x: &Rgb| u32::from(x.r) + u32::from(x.g) + u32::from(x.b);
        assert!(f.iter().all(|x| lum(x) <= lum(&c)));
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

        // After an error, the device gets the same frame again.
        cache.record(1, 0, frame_b.clone());
        cache.forget(0);
        assert!(cache.has_changed(0, 1, &frame_b));
        assert!(!cache.has_changed(1, 0, &frame_b));
    }
}
