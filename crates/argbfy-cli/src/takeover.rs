//! Keeps the control of the LEDs when Windows Dynamic Lighting wants them too.
//!
//! Windows needs some time to release a device. Then the firmware of the device
//! starts its own effect, and some controllers ignore Direct packets until they get
//! the Direct mode again. For this reason the daemon sends the lighting again some
//! times after each change.

use argbfy_core::dynamic_lighting::{DynamicLighting, UsbId};
use std::collections::{BTreeSet, VecDeque};
use std::time::{Duration, Instant};

/// When the daemon sends the lighting again. The late times are for the services
/// of other vendors, which can start after ARGBfy at login.
const REPEAT_AFTER: [Duration; 5] = [
    Duration::from_millis(500),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
];

pub const WINDOWS_CONTROLS: &str = "Windows Dynamic Lighting controls this device, so its LEDs can ignore ARGBfy. Run 'argbfy dynamic-lighting take'.";

pub struct Takeover {
    lighting: DynamicLighting,
    /// Devices that Dynamic Lighting controlled at the last check.
    seen: Vec<String>,
    /// Devices that ARGBfy took at some time. The background check leaves them as
    /// they are, because the user can give them back to Dynamic Lighting.
    known: BTreeSet<String>,
    due: VecDeque<Instant>,
    last_error: Option<String>,
}

impl Takeover {
    pub fn new(lighting: DynamicLighting) -> Self {
        // A release can come before the first check. An error shows again there.
        let known = lighting.taken().unwrap_or_default().into_iter().collect();
        Self {
            lighting,
            seen: Vec::new(),
            known,
            due: VecDeque::new(),
            last_error: None,
        }
    }

    pub fn schedule(&mut self, now: Instant) {
        self.due = REPEAT_AFTER.iter().map(|d| now + *d).collect();
    }

    pub fn next_due(&self) -> Option<Instant> {
        self.due.front().copied()
    }

    /// True one time for each scheduled time that is over.
    pub fn take_due(&mut self, now: Instant) -> bool {
        let before = self.due.len();
        self.due.retain(|at| *at > now);
        self.due.len() != before
    }

    /// Take the devices after a command of the user. Returns warnings.
    pub fn claim(&mut self, ids: &[UsbId], allowed: bool, now: Instant) -> Vec<String> {
        let result = self.lighting.active(ids).and_then(|active| {
            if active.is_empty() {
                return Ok(Vec::new());
            }
            if !allowed {
                self.seen = active;
                return Ok(vec![WINDOWS_CONTROLS.to_string()]);
            }
            self.take(&active, now)?;
            Ok(Vec::new())
        });
        result.unwrap_or_else(|e| {
            vec![format!(
                "ARGBfy cannot change the Dynamic Lighting setting of Windows: {e}"
            )]
        })
    }

    fn take(&mut self, devices: &[String], now: Instant) -> std::io::Result<()> {
        let result = self.lighting.take(devices);
        self.known.extend(self.lighting.taken()?);
        // After an error, some of the devices can have changed.
        let changed = result.is_ok()
            || self
                .lighting
                .switches()?
                .iter()
                .any(|d| !d.on && devices.contains(&d.device));
        if changed {
            self.schedule(now);
        }
        result
    }

    /// Check the devices between the commands. Take only devices that ARGBfy did
    /// not take before, because the user can turn Dynamic Lighting on again.
    pub fn watch(&mut self, ids: &[UsbId], allowed: bool, now: Instant) {
        match self.check(ids, allowed, now) {
            Ok(()) => self.last_error = None,
            Err(e) => {
                let e = e.to_string();
                if self.last_error.as_ref() != Some(&e) {
                    eprintln!("[daemon] cannot check Windows Dynamic Lighting: {e}");
                    self.last_error = Some(e);
                }
            }
        }
    }

    fn check(&mut self, ids: &[UsbId], allowed: bool, now: Instant) -> std::io::Result<()> {
        self.known.extend(self.lighting.taken()?);
        let mut active = self.lighting.active(ids)?;
        let mut result = Ok(());
        let new: Vec<String> = active
            .iter()
            .filter(|d| allowed && !self.known.contains(*d))
            .cloned()
            .collect();
        if !new.is_empty() {
            result = self.take(&new, now);
            if result.is_ok() {
                println!(
                    "[daemon] took {} device(s) from Dynamic Lighting",
                    new.len()
                );
            }
            active = self.lighting.active(ids)?;
        }
        if self.seen.iter().any(|d| !active.contains(d)) {
            self.schedule(now);
        }
        self.seen = active;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::MemoryLighting;

    const ID: UsbId = (1, 2);

    #[test]
    fn claim_takes_the_device_and_schedules_the_repeats() {
        let store = MemoryLighting::new("claim", 1);
        let mut t = Takeover::new(store.lighting());
        let now = Instant::now();
        assert!(t.claim(&[(9, 9)], true, now).is_empty());
        assert_eq!((store.value(), t.next_due()), (Some(1), None));
        assert!(t.claim(&[ID], true, now).is_empty());
        assert_eq!(store.value(), Some(0));
        assert!(!t.take_due(now));
        for delay in REPEAT_AFTER {
            assert_eq!(t.next_due(), Some(now + delay));
            assert!(t.take_due(now + delay));
            assert!(!t.take_due(now + delay));
        }
        assert_eq!(t.next_due(), None);
    }

    #[test]
    fn claim_without_permission_only_warns() {
        let store = MemoryLighting::new("warn", 1);
        let mut t = Takeover::new(store.lighting());
        let now = Instant::now();
        assert_eq!(t.claim(&[ID], false, now), [WINDOWS_CONTROLS]);
        t.watch(&[ID], false, now);
        assert_eq!((store.value(), t.next_due()), (Some(1), None));
        // The user turns Dynamic Lighting off in Windows. The firmware then starts
        // its own effect, so the daemon must send the lighting again.
        store.set(0);
        t.watch(&[ID], false, now);
        assert!(t.next_due().is_some());
    }

    #[test]
    fn watch_takes_a_new_device_but_does_not_undo_the_user() {
        let store = MemoryLighting::new("watch", 1);
        let mut t = Takeover::new(store.lighting());
        let now = Instant::now();
        t.watch(&[ID], true, now);
        assert_eq!(store.value(), Some(0));
        store.set(1);
        t.watch(&[ID], true, now);
        assert_eq!(store.value(), Some(1), "the user turned it on again");
        t.claim(&[ID], true, now);
        assert_eq!(store.value(), Some(0), "a command takes it again");
    }

    #[test]
    fn watch_does_not_take_a_released_device_again() {
        let store = MemoryLighting::new("released", 1);
        let now = Instant::now();
        // A different ARGBfy process took the device before.
        store
            .lighting()
            .take(&store.lighting().active(&[ID]).unwrap())
            .unwrap();
        let mut t = Takeover::new(store.lighting());
        t.watch(&[ID], true, now);
        assert_eq!(store.lighting().release().unwrap(), 1);
        t.watch(&[ID], true, now);
        assert_eq!(store.value(), Some(1));
        t.claim(&[ID], true, now);
        assert_eq!(store.value(), Some(0), "a command takes it again");
    }

    #[test]
    fn a_failed_change_is_tried_again_without_a_repeat() {
        let store = MemoryLighting::new("broken", 1);
        store.set_broken(true);
        let mut t = Takeover::new(store.lighting());
        let now = Instant::now();
        assert_eq!(t.claim(&[ID], true, now).len(), 1);
        t.watch(&[ID], true, now);
        assert_eq!((store.value(), t.next_due()), (Some(1), None));
        store.set_broken(false);
        t.watch(&[ID], true, now);
        assert_eq!(store.value(), Some(0));
        assert!(t.next_due().is_some());
    }

    #[test]
    fn a_release_before_the_first_check_stays() {
        let store = MemoryLighting::new("early", 1);
        let now = Instant::now();
        Takeover::new(store.lighting()).claim(&[ID], true, now);
        // The daemon starts again, and the user releases the device immediately.
        let mut t = Takeover::new(store.lighting());
        store.lighting().release().unwrap();
        t.watch(&[ID], true, now);
        assert_eq!(store.value(), Some(1));
    }
}
