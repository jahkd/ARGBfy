//! Checks what a small fan shows for each built-in profile.
//!
//! Users often keep the default header size (120 LEDs) and connect a fan with
//! fewer LEDs. The fan shows only the first LEDs of the zone.

use argbfy_core::animation::{
    is_renderable, render_frame, render_gradient, FRAME_INTERVAL_MS, GRADIENT_CYCLE_S,
};
use argbfy_core::color::{interpolate_palette, Rgb};
use argbfy_core::profile::{builtin_profiles, ProfileEffect};
use std::collections::HashSet;

const HEADER_LEDS: usize = 120;
const FAN_LEDS: usize = 12;
/// Zone size and number of LEDs that exist: a fan on a large header, a fan with
/// the correct zone size, and a zone with one LED.
const SETUPS: [(usize, usize); 3] = [(HEADER_LEDS, FAN_LEDS), (8, 8), (1, 1)];

fn distance(a: Rgb, b: Rgb) -> i32 {
    let d = |x: u8, y: u8| (i32::from(x) - i32::from(y)).abs();
    d(a.r, b.r).max(d(a.g, b.g)).max(d(a.b, b.b))
}

fn level(c: Rgb) -> u8 {
    c.r.max(c.g).max(c.b)
}

/// The 12 hue sectors that a saturated color can have.
fn hue_sector(c: Rgb) -> Option<u8> {
    let (max, min) = (level(c), c.r.min(c.g).min(c.b));
    if max < 40 || max - min < max / 2 {
        return None;
    }
    let (r, g, b, d) = (
        f64::from(c.r),
        f64::from(c.g),
        f64::from(c.b),
        f64::from(max - min),
    );
    let h = if max == c.r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == c.g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    Some((h * 2.0) as u8 % 12)
}

/// Visible frames for 15 seconds. A real frame takes a little longer than the
/// interval, because the USB write needs time.
fn visible(mode: &str, color: Option<Rgb>, (zone, leds): (usize, usize)) -> Vec<Vec<Rgb>> {
    let step = FRAME_INTERVAL_MS as f64 / 1000.0 + 0.013;
    (0..(15.0 / step) as usize)
        .map(|i| {
            let mut f = render_frame(mode, zone, i as f64 * step, color);
            f.truncate(leds);
            f
        })
        .collect()
}

#[test]
fn each_gradient_shows_all_its_colors_on_a_small_fan() {
    let mut checked = 0;
    for p in builtin_profiles() {
        let ProfileEffect::Gradient {
            palette,
            cycle_leds,
            ..
        } = &p.effect
        else {
            continue;
        };
        let leds = interpolate_palette(palette, HEADER_LEDS, *cycle_leds);
        for want in palette {
            let best = leds[..FAN_LEDS]
                .iter()
                .map(|c| distance(*c, *want))
                .min()
                .unwrap();
            assert!(best <= 24, "{}: the fan does not show {want:?}", p.name);
        }
        checked += 1;
    }
    assert!(checked >= 30, "{checked}");
}

#[test]
fn each_effect_profile_works_on_a_small_fan() {
    let mut checked = 0;
    for p in builtin_profiles() {
        let ProfileEffect::HardwareMode { mode, color } = &p.effect else {
            continue;
        };
        assert!(is_renderable(mode), "{}", p.name);
        for setup in SETUPS {
            let frames = visible(mode, *color, setup);
            let brightest = |f: &Vec<Rgb>| f.iter().map(|c| level(*c)).max().unwrap();
            assert!(
                frames.iter().map(brightest).max().unwrap() >= 200,
                "{} is too dark on {setup:?}",
                p.name
            );
            // The longest time with no light.
            let (mut dark, mut longest) = (0, 0);
            for f in &frames {
                dark = if brightest(f) < 12 { dark + 1 } else { 0 };
                longest = longest.max(dark);
            }
            let limit = if setup.1 == 1 { 14 } else { 8 };
            assert!(
                longest <= limit,
                "{} is dark for {longest} frames on {setup:?}",
                p.name
            );
            let mut different: Vec<_> = frames.clone();
            different.dedup();
            assert!(different.len() > 15, "{} does not move", p.name);

            if let Some(want) = color {
                let best = frames.iter().flatten().map(|c| distance(*c, *want)).min();
                assert!(best.unwrap() <= 40, "{} color on {setup:?}", p.name);
            }
            let name = mode.to_ascii_lowercase();
            let multicolor = ["rainbow", "spectrum", "transition", "wave"];
            if multicolor.iter().any(|m| name.contains(m)) && setup.1 > 1 {
                let hues: HashSet<u8> = frames
                    .iter()
                    .flatten()
                    .filter_map(|c| hue_sector(*c))
                    .collect();
                assert!(
                    hues.len() >= 8,
                    "{}: {} hues on {setup:?}",
                    p.name,
                    hues.len()
                );
            }
        }
        checked += 1;
    }
    assert!(checked >= 21, "{checked}");
}

#[test]
fn rainbow_shows_many_colors_at_the_same_time_on_a_small_fan() {
    for f in visible("Rainbow", None, SETUPS[0]) {
        let hues: HashSet<u8> = f.iter().filter_map(|c| hue_sector(*c)).collect();
        assert!(hues.len() >= 6, "{hues:?}");
    }
}

#[test]
fn police_flashes_red_and_blue_on_each_led() {
    for setup in SETUPS {
        let frames = visible("Police", None, setup);
        for led in 0..setup.1 {
            let count = |want: Rgb| frames.iter().filter(|f| f[led] == want).count();
            let (red, blue) = (count(Rgb::new(255, 0, 0)), count(Rgb::new(0, 0, 255)));
            assert!(
                red >= 20 && blue >= 20,
                "{setup:?} LED {led}: {red} red, {blue} blue"
            );
        }
    }
}

#[test]
fn flashing_effects_are_on_and_off_at_the_frame_rate() {
    for (mode, min_changes) in [("Flashing", 28), ("Strobe", 60)] {
        let frames = visible(mode, Some(Rgb::WHITE), SETUPS[0]);
        let on = frames.iter().filter(|f| f[0] == Rgb::WHITE).count();
        let share = on as f64 / frames.len() as f64;
        assert!((0.3..0.7).contains(&share), "{mode}: {share}");
        let changes = frames.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(changes >= min_changes, "{mode}: {changes} changes");
    }
}

#[test]
fn each_animated_gradient_starts_still_and_then_moves_smoothly() {
    let step = FRAME_INTERVAL_MS as f64 / 1000.0;
    let mut checked = 0;
    for p in builtin_profiles() {
        let ProfileEffect::Gradient {
            palette,
            cycle_leds,
            ..
        } = &p.effect
        else {
            continue;
        };
        for (zone, leds) in SETUPS {
            let frame = |t: f64| {
                let mut f = render_gradient(palette, zone, *cycle_leds, t);
                assert_eq!(f.len(), zone);
                f.truncate(leds);
                f
            };
            // No jump when the daemon starts the animation or repeats it.
            let mut still = interpolate_palette(palette, zone, *cycle_leds);
            still.truncate(leds);
            assert_eq!(frame(0.0), still, "{}", p.name);
            assert_eq!(frame(GRADIENT_CYCLE_S), still, "{}", p.name);

            let frames: Vec<Vec<Rgb>> = (0..(GRADIENT_CYCLE_S / step) as usize)
                .map(|i| frame(i as f64 * step))
                .collect();
            for led in 0..leds {
                // Each LED shows each color, also in a zone with one LED.
                for want in palette {
                    let best = frames.iter().map(|f| distance(f[led], *want)).min();
                    assert!(best.unwrap() <= 24, "{} LED {led}: {want:?}", p.name);
                }
                let jump = frames
                    .windows(2)
                    .map(|w| distance(w[0][led], w[1][led]))
                    .max();
                assert!(jump.unwrap() <= 40, "{} LED {led}: {jump:?}", p.name);
            }
        }
        checked += 1;
    }
    assert!(checked >= 30, "{checked}");
}
