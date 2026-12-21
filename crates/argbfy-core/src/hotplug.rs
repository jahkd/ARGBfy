//! Hotplug, permission and resume watcher for locally attached controllers.
//!
//! Detection at daemon start-up is not enough on a real desktop:
//!
//! - On Linux the `uaccess` ACL on `/dev/hidraw*` (and `/dev/i2c-*` when the
//!   rules tag it) is only granted once the user's seat session becomes active.
//!   A systemd user service started at login can run a few seconds earlier, see
//!   `EACCES`, and would otherwise report zero controllers for the whole session.
//! - USB controllers re-enumerate after suspend/resume or a hub reset, often
//!   with a new hidraw path, and most of them lose the lighting state too.
//! - Devices can be plugged in (USB PSU, AIO, fan hub, keyboard, serial strip)
//!   long after the daemon started.
//!
//! [`ResourceWatcher`] keeps a cheap fingerprint of every local resource a
//! driver could use (HID interfaces claimed by a driver, SMBus/I2C buses when
//! enabled, configured serial ports, sysfs RGB LEDs) together with whether each
//! one was accessible at the last scan. It never sends a packet to a device: HID
//! and I2C probes only open and close the node, serial ports are only checked
//! for existence (opening a tty can reset Arduino-based strips), and sysfs LEDs
//! are opened for write without writing.
//!
//! Steady state cost is one HID enumeration plus a directory read every tick;
//! only resources that were inaccessible at the last scan are probed again, so a
//! device that a driver deliberately rejects never causes a rescan loop.

use crate::config::AppConfig;
use crate::drivers::DriverRegistry;
use crate::transport::{HidTransport, SmbusTransport, SysfsTransport};
use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant, SystemTime};

/// Extra rescans for a HID interface that the OS opens but no driver claimed.
const UNCLAIMED_RETRIES: u8 = 2;

/// Why the daemon should rebuild its controller list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RescanReason {
    /// A resource appeared or disappeared (hotplug, re-enumeration).
    Changed {
        added: Vec<String>,
        removed: Vec<String>,
    },
    /// A resource that could not be opened at the last scan can be opened now
    /// (for example the logind `uaccess` ACL was granted after login).
    BecameAccessible(Vec<String>),
    /// The machine resumed from suspend/hibernate; controllers usually reset.
    Resumed,
}

impl std::fmt::Display for RescanReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RescanReason::Changed { added, removed } => {
                write!(
                    f,
                    "devices changed (added: [{}], removed: [{}])",
                    added.join(", "),
                    removed.join(", ")
                )
            }
            RescanReason::BecameAccessible(keys) => {
                write!(f, "devices became accessible: [{}]", keys.join(", "))
            }
            RescanReason::Resumed => write!(f, "system resumed from suspend"),
        }
    }
}

/// Transports the watcher probes. Borrowed so tests can pass mocks.
pub struct WatchTransports<'a> {
    pub hid: &'a dyn HidTransport,
    pub smbus: &'a dyn SmbusTransport,
    pub sysfs: &'a dyn SysfsTransport,
}

/// Tracks local controller resources between daemon scans.
pub struct ResourceWatcher {
    /// resource key -> accessible at the last scan
    known: BTreeMap<String, bool>,
    /// Retries left for HID interfaces that the OS opens but that no driver
    /// claimed. A controller can fail its init packets right after a resume.
    unclaimed_retries: BTreeMap<String, u8>,
    last_wall: SystemTime,
    last_mono: Instant,
    /// A wall-clock jump larger than the monotonic one by this much is a resume.
    resume_threshold: Duration,
    /// Monotonic gap between polls that also means a resume. Needed on Windows,
    /// where `Instant` (QueryPerformanceCounter) keeps counting during sleep so
    /// the wall-vs-monotonic comparison never fires. The daemon polls every
    /// couple of seconds, so a gap this long means the process was frozen.
    resume_gap: Duration,
}

impl Default for ResourceWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl ResourceWatcher {
    pub fn new() -> Self {
        Self {
            known: BTreeMap::new(),
            unclaimed_retries: BTreeMap::new(),
            last_wall: SystemTime::now(),
            last_mono: Instant::now(),
            resume_threshold: Duration::from_secs(5),
            resume_gap: Duration::from_secs(30),
        }
    }

    /// Resource keys present right now, without probing access.
    fn present(
        registry: &DriverRegistry,
        t: &WatchTransports<'_>,
        config: &AppConfig,
    ) -> Vec<(String, Probe)> {
        let mut out = Vec::new();
        for dev in registry.hid_candidates(t.hid) {
            out.push((format!("hid:{}", dev.path), Probe::Hid(dev.path)));
        }
        if config.smbus_enabled {
            if let Ok(buses) = t.smbus.enumerate_buses() {
                for b in buses {
                    out.push((format!("i2c:{}", b.bus_id), Probe::Smbus(b.bus_id)));
                }
            }
        }
        for strip in &config.serial_strips {
            if serial_port_present(&strip.port) {
                out.push((format!("serial:{}", strip.port), Probe::Present));
            }
        }
        if config.sysfs_leds_enabled {
            if let Ok(leds) = t.sysfs.enumerate_leds() {
                for led in leds {
                    out.push((format!("sysfs:{}", led.name), Probe::Sysfs(led.path)));
                }
            }
        }
        out
    }

    /// Record the state right after the daemon (re)detected its controllers.
    ///
    /// `held_locations` are the `DeviceInfo::location` values of the controllers
    /// the daemon now holds; those HID interfaces are not reopened to probe them.
    pub fn record_scan(
        &mut self,
        registry: &DriverRegistry,
        t: &WatchTransports<'_>,
        config: &AppConfig,
        held_locations: &HashSet<String>,
    ) {
        let present = Self::present(registry, t, config);
        let mut known = BTreeMap::new();
        let mut retries = BTreeMap::new();
        for (key, probe) in present {
            let ok = match &probe {
                Probe::Hid(path) if held_locations.contains(path) => true,
                Probe::Hid(_) if probe.accessible(t) => {
                    // Openable but unclaimed: retry a few times, then accept it.
                    let left = self
                        .unclaimed_retries
                        .get(&key)
                        .copied()
                        .unwrap_or(UNCLAIMED_RETRIES);
                    if left > 0 {
                        retries.insert(key.clone(), left - 1);
                        false
                    } else {
                        retries.insert(key.clone(), 0);
                        true
                    }
                }
                _ => probe.accessible(t),
            };
            known.insert(key, ok);
        }
        self.known = known;
        self.unclaimed_retries = retries;
        self.mark_time();
    }

    /// Check whether a rescan is needed. Cheap enough to call every second or two.
    pub fn poll(
        &mut self,
        registry: &DriverRegistry,
        t: &WatchTransports<'_>,
        config: &AppConfig,
    ) -> Option<RescanReason> {
        if self.check_resumed() {
            return Some(RescanReason::Resumed);
        }
        let present = Self::present(registry, t, config);
        let now_keys: HashSet<&String> = present.iter().map(|(k, _)| k).collect();
        let added: Vec<String> = present
            .iter()
            .filter(|(k, _)| !self.known.contains_key(k))
            .map(|(k, _)| k.clone())
            .collect();
        let removed: Vec<String> = self
            .known
            .keys()
            .filter(|k| !now_keys.contains(k))
            .cloned()
            .collect();
        if !added.is_empty() || !removed.is_empty() {
            return Some(RescanReason::Changed { added, removed });
        }
        let newly: Vec<String> = present
            .into_iter()
            .filter(|(k, _)| self.known.get(k) == Some(&false))
            .filter(|(_, probe)| probe.accessible(t))
            .map(|(k, _)| k)
            .collect();
        if newly.is_empty() {
            None
        } else {
            Some(RescanReason::BecameAccessible(newly))
        }
    }

    /// Forget the baseline so the next poll rescans (used after a failed rescan).
    pub fn invalidate(&mut self) {
        self.known.clear();
        self.known.insert("forced-rescan".to_string(), false);
    }

    /// Keys that were present but not accessible at the last scan.
    pub fn inaccessible(&self) -> Vec<String> {
        self.known
            .iter()
            .filter(|(_, ok)| !**ok)
            .map(|(k, _)| k.clone())
            .collect()
    }

    fn mark_time(&mut self) {
        self.last_wall = SystemTime::now();
        self.last_mono = Instant::now();
    }

    /// `Instant` does not advance during suspend on Linux (CLOCK_MONOTONIC) while
    /// wall-clock time does, so a large gap between the two means a resume.
    fn check_resumed(&mut self) -> bool {
        let wall = SystemTime::now()
            .duration_since(self.last_wall)
            .unwrap_or_default();
        let mono = self.last_mono.elapsed();
        self.mark_time();
        wall > mono + self.resume_threshold || (cfg!(windows) && mono > self.resume_gap)
    }

    #[cfg(test)]
    fn simulate_suspend(&mut self, secs: u64) {
        self.last_wall -= Duration::from_secs(secs);
    }
}

enum Probe {
    Hid(String),
    Smbus(u32),
    Sysfs(String),
    Present,
}

impl Probe {
    fn accessible(&self, t: &WatchTransports<'_>) -> bool {
        match self {
            // Opening and dropping a handle sends nothing to the device.
            Probe::Hid(path) => t.hid.open_path(path).is_ok(),
            Probe::Smbus(bus) => t.smbus.open_bus(*bus).is_ok(),
            Probe::Sysfs(path) => t.sysfs.is_writable(path),
            Probe::Present => true,
        }
    }
}

fn serial_port_present(port: &str) -> bool {
    #[cfg(unix)]
    {
        std::path::Path::new(port).exists()
    }
    #[cfg(not(unix))]
    {
        // COM ports are not filesystem paths; treat configured ports as present.
        let _ = port;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::{ControllerError, Result};
    use crate::transport::{
        HidDeviceHandle, HidDeviceInfo, MockHidHandle, MockSmbusTransport, MockSysfsTransport,
    };
    use std::sync::Mutex;

    /// HID transport whose device list and open permission can change at runtime.
    #[derive(Default)]
    struct FlakyHid {
        devices: Mutex<Vec<HidDeviceInfo>>,
        denied: Mutex<HashSet<String>>,
        opens: Mutex<usize>,
    }

    impl HidTransport for FlakyHid {
        fn enumerate(&self) -> Result<Vec<HidDeviceInfo>> {
            Ok(self.devices.lock().unwrap().clone())
        }
        fn open_path(&self, path: &str) -> Result<Box<dyn HidDeviceHandle>> {
            *self.opens.lock().unwrap() += 1;
            if self.denied.lock().unwrap().contains(path) {
                return Err(ControllerError::Hid(format!(
                    "failed to open '{path}': Permission denied (os error 13)"
                )));
            }
            Ok(Box::new(MockHidHandle::new()))
        }
    }

    fn aura(path: &str) -> HidDeviceInfo {
        HidDeviceInfo {
            path: path.into(),
            vendor_id: 0x0B05,
            product_id: 0x19AF,
            serial_number: String::new(),
            manufacturer: "ASUS".into(),
            product: "AURA LED Controller".into(),
            interface_number: 2,
            usage_page: 0xFF72,
            usage: 0x00A1,
        }
    }

    fn unrelated_mouse() -> HidDeviceInfo {
        HidDeviceInfo {
            path: "/dev/hidraw0".into(),
            vendor_id: 0x046D,
            product_id: 0xC077,
            serial_number: String::new(),
            manufacturer: String::new(),
            product: "Mouse".into(),
            interface_number: 0,
            usage_page: 0x0001,
            usage: 0x0002,
        }
    }

    fn fixture() -> (FlakyHid, MockSmbusTransport, MockSysfsTransport, AppConfig) {
        let config = AppConfig {
            sysfs_leds_enabled: false,
            ..AppConfig::default()
        };
        (
            FlakyHid::default(),
            MockSmbusTransport::new(),
            MockSysfsTransport::new(),
            config,
        )
    }

    #[test]
    fn permission_granted_after_login_triggers_rescan() {
        let (hid, smbus, sysfs, config) = fixture();
        hid.devices
            .lock()
            .unwrap()
            .extend([unrelated_mouse(), aura("/dev/hidraw4")]);
        hid.denied.lock().unwrap().insert("/dev/hidraw4".into());
        let t = WatchTransports {
            hid: &hid,
            smbus: &smbus,
            sysfs: &sysfs,
        };
        let reg = DriverRegistry::new();
        let mut w = ResourceWatcher::new();

        // Boot: daemon detected nothing because of EACCES.
        w.record_scan(&reg, &t, &config, &HashSet::new());
        assert_eq!(w.inaccessible(), vec!["hid:/dev/hidraw4".to_string()]);
        assert_eq!(w.poll(&reg, &t, &config), None, "still denied: no rescan");

        // logind grants the uaccess ACL once the seat session is active.
        hid.denied.lock().unwrap().clear();
        assert_eq!(
            w.poll(&reg, &t, &config),
            Some(RescanReason::BecameAccessible(vec![
                "hid:/dev/hidraw4".into()
            ]))
        );
    }

    #[test]
    fn held_devices_are_not_reopened_and_steady_state_is_quiet() {
        let (hid, smbus, sysfs, config) = fixture();
        hid.devices.lock().unwrap().push(aura("/dev/hidraw4"));
        let t = WatchTransports {
            hid: &hid,
            smbus: &smbus,
            sysfs: &sysfs,
        };
        let reg = DriverRegistry::new();
        let mut w = ResourceWatcher::new();
        let held: HashSet<String> = ["/dev/hidraw4".to_string()].into();
        w.record_scan(&reg, &t, &config, &held);
        for _ in 0..10 {
            assert_eq!(w.poll(&reg, &t, &config), None);
        }
        assert_eq!(
            *hid.opens.lock().unwrap(),
            0,
            "held device must never be probed"
        );
    }

    #[test]
    fn driver_rejected_but_openable_device_does_not_loop() {
        let (hid, smbus, sysfs, config) = fixture();
        hid.devices.lock().unwrap().push(aura("/dev/hidraw4"));
        let t = WatchTransports {
            hid: &hid,
            smbus: &smbus,
            sysfs: &sysfs,
        };
        let reg = DriverRegistry::new();
        let mut w = ResourceWatcher::new();
        // Openable, yet the driver produced no controller for it: a limited
        // number of retries (init can fail right after resume), then quiet.
        let mut rescans = 0;
        w.record_scan(&reg, &t, &config, &HashSet::new());
        for _ in 0..10 {
            if w.poll(&reg, &t, &config).is_some() {
                rescans += 1;
                w.record_scan(&reg, &t, &config, &HashSet::new());
            }
        }
        assert_eq!(rescans, UNCLAIMED_RETRIES as usize);
        assert!(w.inaccessible().is_empty());
        assert_eq!(w.poll(&reg, &t, &config), None);
    }

    #[test]
    fn hotplug_and_reenumeration_trigger_rescan() {
        let (hid, smbus, sysfs, config) = fixture();
        hid.devices.lock().unwrap().push(aura("/dev/hidraw4"));
        let t = WatchTransports {
            hid: &hid,
            smbus: &smbus,
            sysfs: &sysfs,
        };
        let reg = DriverRegistry::new();
        let mut w = ResourceWatcher::new();
        w.record_scan(&reg, &t, &config, &["/dev/hidraw4".to_string()].into());

        // Unrelated devices never matter.
        hid.devices.lock().unwrap().push(unrelated_mouse());
        assert_eq!(w.poll(&reg, &t, &config), None);

        // Controller re-enumerates under a new hidraw node.
        *hid.devices.lock().unwrap() = vec![unrelated_mouse(), aura("/dev/hidraw5")];
        assert_eq!(
            w.poll(&reg, &t, &config),
            Some(RescanReason::Changed {
                added: vec!["hid:/dev/hidraw5".into()],
                removed: vec!["hid:/dev/hidraw4".into()],
            })
        );
    }

    #[test]
    fn smbus_buses_are_watched_only_when_enabled() {
        let (hid, mut smbus, sysfs, mut config) = fixture();
        smbus.add_bus(crate::transport::MockSmbusBus::new(
            crate::transport::SmbusBusInfo {
                bus_id: 3,
                name: "SMBus PIIX4 adapter port 0".into(),
                pci_vendor: 0x1022,
                pci_device: 0x790B,
                pci_subvendor: 0,
                pci_subdevice: 0,
            },
        ));
        let t = WatchTransports {
            hid: &hid,
            smbus: &smbus,
            sysfs: &sysfs,
        };
        let reg = DriverRegistry::new();
        let mut w = ResourceWatcher::new();
        w.record_scan(&reg, &t, &config, &HashSet::new());
        assert!(w.known.is_empty(), "SMBus is opt-in");
        config.smbus_enabled = true;
        assert!(matches!(
            w.poll(&reg, &t, &config),
            Some(RescanReason::Changed { ref added, .. }) if added == &vec!["i2c:3".to_string()]
        ));
    }

    #[test]
    fn invalidate_forces_one_rescan() {
        let (hid, smbus, sysfs, config) = fixture();
        let t = WatchTransports {
            hid: &hid,
            smbus: &smbus,
            sysfs: &sysfs,
        };
        let reg = DriverRegistry::new();
        let mut w = ResourceWatcher::new();
        w.record_scan(&reg, &t, &config, &HashSet::new());
        w.invalidate();
        assert!(w.poll(&reg, &t, &config).is_some());
        w.record_scan(&reg, &t, &config, &HashSet::new());
        assert_eq!(w.poll(&reg, &t, &config), None);
    }

    #[test]
    fn resume_from_suspend_is_detected() {
        let (hid, smbus, sysfs, config) = fixture();
        let t = WatchTransports {
            hid: &hid,
            smbus: &smbus,
            sysfs: &sysfs,
        };
        let reg = DriverRegistry::new();
        let mut w = ResourceWatcher::new();
        w.record_scan(&reg, &t, &config, &HashSet::new());
        assert_eq!(w.poll(&reg, &t, &config), None);
        w.simulate_suspend(600);
        assert_eq!(w.poll(&reg, &t, &config), Some(RescanReason::Resumed));
        assert_eq!(w.poll(&reg, &t, &config), None);
    }
}
