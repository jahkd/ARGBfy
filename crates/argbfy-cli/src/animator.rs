//! Software animation for controllers whose hardware modes cannot dim, or that
//! do not have the effect.

use crate::lighting::{AnimTarget, Controllers, Level};
use argbfy_core::animation::{min_frame_interval, FrameCache, FRAME_INTERVAL_MS};
use argbfy_core::color::LuminosityCurve;
use argbfy_core::controller::{DeviceType, RgbController};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub type SharedControllers = Arc<Mutex<Controllers>>;

/// Lock a mutex. A thread that panicked must not stop the daemon.
pub fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(|p| p.into_inner())
}

const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Controllers that returned an error, with the time of the next attempt.
///
/// An offline light blocks for up to 3 seconds for each attempt. The wait starts
/// at 1 second (5 seconds for a network controller) and doubles up to 30 seconds.
#[derive(Debug, Default)]
pub struct Backoff {
    failures: HashMap<usize, (u32, Instant)>,
}

impl Backoff {
    pub fn is_waiting(&self, device: usize, now: Instant) -> bool {
        self.failures.get(&device).is_some_and(|(_, at)| now < *at)
    }

    /// Record an error. Returns true for the first error.
    pub fn failed(&mut self, device: usize, network: bool, now: Instant) -> bool {
        let count = self.failures.get(&device).map_or(0, |(n, _)| *n);
        let first = Duration::from_secs(if network { 5 } else { 1 });
        let wait = (first * (1 << count.min(5))).min(MAX_BACKOFF);
        self.failures.insert(device, (count + 1, now + wait));
        count == 0
    }

    /// Record a success. Returns true when the controller had an error before.
    pub fn succeeded(&mut self, device: usize) -> bool {
        self.failures.remove(&device).is_some()
    }

    /// Forget all errors, for example when the device indices change.
    pub fn clear(&mut self) {
        self.failures.clear();
    }
}

pub fn is_network(ctrl: &dyn RgbController) -> bool {
    ctrl.info().device_type == DeviceType::Network
}

/// State of one running animation.
struct Renderer {
    targets: Vec<AnimTarget>,
    /// Earliest time of the next frame for each target.
    due: Vec<Option<Instant>>,
    cache: FrameCache,
}

impl Renderer {
    fn new(targets: Vec<AnimTarget>) -> Self {
        Self {
            due: vec![None; targets.len()],
            targets,
            cache: FrameCache::new(),
        }
    }

    /// Render one frame. `level` replaces the brightness of all targets.
    ///
    /// The lock is free between two targets, so a slow controller does not
    /// block the other users of the list for the full frame.
    fn frame(
        &mut self,
        ctrls: &Mutex<Controllers>,
        backoff: &Mutex<Backoff>,
        time_s: f64,
        level: Option<Level>,
        running: impl Fn() -> bool,
    ) {
        for (target, due) in self.targets.iter().zip(&mut self.due) {
            if !running() {
                return;
            }
            let now = Instant::now();
            if due.is_some_and(|at| now < at) || lock(backoff).is_waiting(target.device, now) {
                continue;
            }
            let mut guard = lock(ctrls);
            let Some(ctrl) = guard.get_mut(target.device) else {
                continue;
            };
            let result = draw(ctrl.as_mut(), target, time_s, level, &mut self.cache);
            let name = ctrl.info().name.clone();
            let network = is_network(ctrl.as_ref());
            let interval = min_frame_interval(ctrl.info());
            drop(guard);

            let now = Instant::now();
            match result {
                Ok(false) => {}
                Ok(true) => {
                    *due = Some(now + interval);
                    if lock(backoff).succeeded(target.device) {
                        println!("[daemon] '{name}' accepts the animation again");
                    }
                }
                Err(e) => {
                    self.cache.forget(target.device);
                    if lock(backoff).failed(target.device, network, now) {
                        eprintln!(
                            "[daemon] the animation on '{name}' failed: {e}. The daemon tries again."
                        );
                    }
                }
            }
        }
    }
}

/// Write the changed zones. Returns true when the controller got data.
fn draw(
    ctrl: &mut dyn RgbController,
    target: &AnimTarget,
    time_s: f64,
    level: Option<Level>,
    cache: &mut FrameCache,
) -> argbfy_core::controller::Result<bool> {
    let level = level.unwrap_or(target.level);
    let mut changed = Vec::new();
    for &zone in &target.zones {
        let count = ctrl.zones().get(zone).map_or(0, |z| z.leds_count);
        if count == 0 {
            continue;
        }
        let frame = target.animation.frame(count, time_s, level);
        if cache.has_changed(target.device, zone, &frame) {
            changed.push((zone, frame));
        }
    }
    if changed.is_empty() {
        return Ok(false);
    }
    ctrl.set_zones(&changed)?;
    for (zone, colors) in changed {
        cache.record(target.device, zone, colors);
    }
    Ok(true)
}

/// Background thread that sends the animation frames.
#[derive(Default)]
pub struct SoftwareAnimator {
    generation: Arc<AtomicU64>,
    level: Arc<Mutex<Option<Level>>>,
    backoff: Arc<Mutex<Backoff>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl SoftwareAnimator {
    /// False after an OpenRGB SDK client stopped the animation.
    pub fn is_running(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| !h.is_finished())
    }

    /// Counter that identifies the current animation. An increment stops it.
    pub fn generation(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.generation)
    }

    pub fn backoff(&self) -> &Mutex<Backoff> {
        &self.backoff
    }

    /// Change the brightness of the running animation without a restart.
    pub fn set_level(&self, luminosity: u8, curve: LuminosityCurve) {
        *lock(&self.level) = Some(Level { luminosity, curve });
    }

    /// Stop the animation thread and wait for its current frame to finish.
    pub fn stop(&mut self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            h.thread().unpark();
            let _ = h.join();
        }
    }

    pub fn start(&mut self, ctrls: SharedControllers, targets: Vec<AnimTarget>) {
        self.stop();
        if targets.is_empty() {
            return;
        }
        *lock(&self.level) = None;
        let generation = self.generation.load(Ordering::SeqCst);
        let current = Arc::clone(&self.generation);
        let level = Arc::clone(&self.level);
        let backoff = Arc::clone(&self.backoff);
        self.handle = std::thread::Builder::new()
            .name("argbfy-animator".into())
            .spawn(move || {
                let started = Instant::now();
                let mut renderer = Renderer::new(targets);
                let running = || current.load(Ordering::SeqCst) == generation;
                while running() {
                    let new_level = *lock(&level);
                    let time_s = started.elapsed().as_secs_f64();
                    renderer.frame(&ctrls, &backoff, time_s, new_level, running);
                    // `stop` ends this wait early.
                    std::thread::park_timeout(Duration::from_millis(FRAME_INTERVAL_MS));
                }
            })
            .ok();
    }
}

impl Drop for SoftwareAnimator {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::Animation;
    use crate::testing::MockCtrl;

    fn target(device: usize) -> AnimTarget {
        AnimTarget {
            device,
            zones: vec![0],
            animation: Animation::Effect {
                mode: "Rainbow".into(),
                color: None,
            },
            level: Level {
                luminosity: 50,
                curve: LuminosityCurve::Linear,
            },
        }
    }

    #[test]
    fn offline_controller_waits_and_the_others_continue() {
        let (offline, offline_log) = MockCtrl::network("kasa").failing().build();
        let (usb, usb_log) = MockCtrl::usb("A").build();
        let ctrls = Mutex::new(vec![offline, usb]);
        let backoff = Mutex::new(Backoff::default());
        let mut r = Renderer::new(vec![target(0), target(1)]);
        for i in 0..5 {
            r.frame(&ctrls, &backoff, f64::from(i) * 0.1, None, || true);
        }
        assert_eq!(offline_log.calls(), 1, "one attempt, then a wait");
        assert_eq!(usb_log.calls(), 5);
    }

    #[test]
    fn smart_light_gets_a_limited_frame_rate() {
        let (light, log) = MockCtrl::network("philips-hue").build();
        let ctrls = Mutex::new(vec![light]);
        let backoff = Mutex::new(Backoff::default());
        let mut r = Renderer::new(vec![target(0)]);
        for i in 0..5 {
            r.frame(&ctrls, &backoff, f64::from(i) * 0.1, None, || true);
        }
        assert_eq!(log.calls(), 1);
    }

    #[test]
    fn backoff_doubles_up_to_30_seconds_and_reports_state_changes_once() {
        let mut b = Backoff::default();
        let t = Instant::now();
        assert!(b.failed(3, false, t), "first error");
        for (secs, repeat) in [(1, false), (2, false), (4, false), (8, false), (16, false)] {
            assert!(b.is_waiting(3, t + Duration::from_millis(secs * 1000 - 1)));
            assert!(!b.is_waiting(3, t + Duration::from_secs(secs)));
            assert_eq!(b.failed(3, false, t), repeat);
        }
        for _ in 0..40 {
            b.failed(3, false, t);
        }
        assert!(!b.is_waiting(3, t + MAX_BACKOFF));
        assert!(b.succeeded(3));
        assert!(!b.succeeded(3));
        assert!(!b.is_waiting(3, t));
        b.failed(4, true, t);
        assert!(b.is_waiting(4, t + Duration::from_secs(4)));
    }

    #[test]
    fn stop_does_not_wait_for_the_next_frame() {
        let (usb, log) = MockCtrl::usb("A").build();
        let ctrls: SharedControllers = Arc::new(Mutex::new(vec![usb]));
        let mut animator = SoftwareAnimator::default();
        let mut waited = Duration::ZERO;
        for _ in 0..10 {
            let calls = log.calls();
            animator.start(Arc::clone(&ctrls), vec![target(0)]);
            while log.calls() == calls {
                std::thread::yield_now();
            }
            let begin = Instant::now();
            animator.stop();
            waited += begin.elapsed();
        }
        let interval = Duration::from_millis(FRAME_INTERVAL_MS);
        assert!(waited < interval * 5, "10 stops: {waited:?}");
    }
}
