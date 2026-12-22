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
//! A HID enumeration is expensive (about 12 ms and 11,000 system calls on Linux).
//! The watcher enumerates only when [`HidTransport::change_signature`] changes,
//! and at least every 60 seconds. A transport without a signature enumerates on
//! each poll. The watcher probes again only the resources that were not
//! accessible at the last scan, so a device that a driver rejects does not cause
//! a rescan loop.
//!
//! [`EndpointRetrier`] does the same work for network endpoints that did not
//! answer during detection.

use crate::config::{AppConfig, OpenRgbBridgeEndpoint, TwinklyEndpoint};
use crate::controller::{Result, RgbController};
use crate::drivers::{
    apply_saved_zone_sizes, twinkly::TwinklyController, wled, wled::WledController, DriverRegistry,
};
use crate::openrgb_sdk::OpenRgbBridgeDriver;
use crate::transport::{
    HidTransport, HttpTransport, SmbusTransport, StdTcpTransport, StdUdpTransport, SysfsTransport,
    TcpTransport, UdpTransport, UreqHttpTransport,
};
use std::collections::{BTreeMap, HashSet};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// Extra rescans for a HID interface that the OS opens but no driver claimed.
const UNCLAIMED_RETRIES: u8 = 2;
/// Extra enumerations after a change, because udev can still set up the device.
const SETTLE_POLLS: u8 = 2;
/// Longest time that the watcher uses a cached HID list.
const HID_CACHE_MAX_AGE: Duration = Duration::from_secs(60);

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
    /// A HID interface opens, but no driver claimed it at the last scan. Its
    /// controller can fail the first packets right after a resume.
    RetryUnclaimed(Vec<String>),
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
            RescanReason::RetryUnclaimed(keys) => {
                write!(f, "no driver claimed these devices: [{}]", keys.join(", "))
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

/// State of a resource at the last scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    /// In use, accessible, or accepted without a driver.
    Ok,
    /// The operating system did not permit access.
    Denied,
    /// Accessible, but no driver claimed it. The watcher asks for a new scan.
    Unclaimed,
}

/// HID candidates from the last enumeration.
struct HidCache {
    signature: u64,
    paths: Vec<String>,
    read_at: Instant,
    /// Enumerations that must still occur although the signature is the same.
    settle: u8,
}

/// Tracks local controller resources between daemon scans.
pub struct ResourceWatcher {
    known: BTreeMap<String, Access>,
    hid_cache: Option<HidCache>,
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
            hid_cache: None,
            unclaimed_retries: BTreeMap::new(),
            last_wall: SystemTime::now(),
            last_mono: Instant::now(),
            resume_threshold: Duration::from_secs(5),
            resume_gap: Duration::from_secs(30),
        }
    }

    /// Paths of the HID interfaces that a driver would claim.
    fn hid_paths(&mut self, registry: &DriverRegistry, hid: &dyn HidTransport) -> Vec<String> {
        // Read the signature first. A change during the enumeration then gives a
        // different signature at the next poll.
        let signature = hid.change_signature();
        let mut settle = SETTLE_POLLS;
        if let (Some(sig), Some(cache)) = (signature, &self.hid_cache) {
            if cache.signature == sig {
                if cache.settle == 0 && cache.read_at.elapsed() < HID_CACHE_MAX_AGE {
                    return cache.paths.clone();
                }
                settle = cache.settle.saturating_sub(1);
            }
        }
        let paths: Vec<String> = registry
            .hid_candidates(hid)
            .into_iter()
            .map(|d| d.path)
            .collect();
        self.hid_cache = signature.map(|signature| HidCache {
            signature,
            paths: paths.clone(),
            read_at: Instant::now(),
            settle,
        });
        paths
    }

    /// Resource keys present right now, without probing access.
    fn present(
        &mut self,
        registry: &DriverRegistry,
        t: &WatchTransports<'_>,
        config: &AppConfig,
    ) -> Vec<(String, Probe)> {
        let mut out = Vec::new();
        for path in self.hid_paths(registry, t.hid) {
            out.push((format!("hid:{path}"), Probe::Hid(path)));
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
        self.hid_cache = None;
        let present = self.present(registry, t, config);
        let mut known = BTreeMap::new();
        let mut retries = BTreeMap::new();
        for (key, probe) in present {
            let access = match &probe {
                Probe::Hid(path) if held_locations.contains(path) => Access::Ok,
                Probe::Hid(_) if probe.accessible(t) => {
                    // Openable but unclaimed: retry a few times, then accept it.
                    let left = self
                        .unclaimed_retries
                        .get(&key)
                        .copied()
                        .unwrap_or(UNCLAIMED_RETRIES);
                    if left > 0 {
                        retries.insert(key.clone(), left - 1);
                        Access::Unclaimed
                    } else {
                        retries.insert(key.clone(), 0);
                        Access::Ok
                    }
                }
                _ if probe.accessible(t) => Access::Ok,
                _ => Access::Denied,
            };
            known.insert(key, access);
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
        let present = self.present(registry, t, config);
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
        let (mut granted, mut unclaimed) = (Vec::new(), Vec::new());
        for (key, probe) in present {
            let list = match self.known.get(&key) {
                Some(Access::Denied) => &mut granted,
                Some(Access::Unclaimed) => &mut unclaimed,
                _ => continue,
            };
            if probe.accessible(t) {
                list.push(key);
            }
        }
        if !granted.is_empty() {
            Some(RescanReason::BecameAccessible(granted))
        } else if !unclaimed.is_empty() {
            Some(RescanReason::RetryUnclaimed(unclaimed))
        } else {
            None
        }
    }

    /// Forget the baseline so the next poll rescans (used after a failed rescan).
    pub fn invalidate(&mut self) {
        self.hid_cache = None;
        self.known.clear();
        self.known
            .insert("forced-rescan".to_string(), Access::Denied);
    }

    /// Keys that were present but that the operating system did not let the
    /// daemon open at the last scan.
    pub fn inaccessible(&self) -> Vec<String> {
        self.known
            .iter()
            .filter(|(_, access)| **access == Access::Denied)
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

    #[cfg(test)]
    fn age_hid_cache(&mut self) {
        if let Some(c) = &mut self.hid_cache {
            c.read_at = c.read_at.checked_sub(HID_CACHE_MAX_AGE).unwrap();
        }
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

/// A network endpoint that ARGBfy must reach before it can add a controller.
/// The other network drivers do not need a connection during detection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkEndpoint {
    Wled(String),
    Twinkly(TwinklyEndpoint),
    OpenRgbBridge(OpenRgbBridgeEndpoint),
}

impl std::fmt::Display for NetworkEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // The URL can contain a password.
            Self::Wled(host) => write!(f, "WLED '{}'", wled::public_url(host)),
            Self::Twinkly(ep) => write!(f, "Twinkly '{}'", ep.host),
            Self::OpenRgbBridge(ep) => write!(f, "OpenRGB bridge '{}:{}'", ep.host, ep.port),
        }
    }
}

impl NetworkEndpoint {
    /// Connect with the production transports and use the saved zone sizes.
    pub fn connect(&self, config: &AppConfig) -> Result<Vec<Box<dyn RgbController>>> {
        self.connect_with_transports(
            config,
            Arc::new(UreqHttpTransport::new()),
            Arc::new(StdUdpTransport::new()),
            Arc::new(StdTcpTransport::new()),
        )
    }

    fn connect_with_transports(
        &self,
        config: &AppConfig,
        http: Arc<dyn HttpTransport>,
        udp: Arc<dyn UdpTransport>,
        tcp: Arc<dyn TcpTransport>,
    ) -> Result<Vec<Box<dyn RgbController>>> {
        let mut found: Vec<Box<dyn RgbController>> = match self {
            Self::Wled(host) => vec![Box::new(WledController::connect_with_transport(
                host, http,
            )?)],
            Self::Twinkly(ep) => vec![Box::new(TwinklyController::connect_with_transports(
                ep, http, udp,
            )?)],
            Self::OpenRgbBridge(ep) => OpenRgbBridgeDriver::connect(ep, tcp)?,
        };
        for ctrl in &mut found {
            apply_saved_zone_sizes(ctrl.as_mut(), config);
        }
        Ok(found)
    }

    /// True when `ctrl` is a controller of this endpoint.
    fn owns(&self, ctrl: &dyn RgbController) -> bool {
        let info = ctrl.info();
        match self {
            Self::Wled(host) => {
                info.driver == "wled-http" && info.location == wled::public_url(host)
            }
            Self::Twinkly(ep) => {
                let url = wled::normalize_base_url(&ep.host);
                let host = url.split_once("://").map_or(url.as_str(), |(_, h)| h);
                info.driver == "twinkly-xled"
                    && info.location.rsplit_once(':').map(|(h, _)| h) == Some(host)
            }
            Self::OpenRgbBridge(ep) => info
                .location
                .starts_with(&format!("openrgb://{}:{}/", ep.host, ep.port)),
        }
    }
}

/// Configured endpoints that have no controller in the detection result.
pub fn unreachable_endpoints(
    config: &AppConfig,
    ctrls: &[Box<dyn RgbController>],
) -> Vec<NetworkEndpoint> {
    let wled = config.wled_endpoints.iter().cloned();
    let twinkly = config.twinkly_endpoints.iter().cloned();
    let bridges = config.openrgb_bridge_endpoints.iter().cloned();
    wled.map(NetworkEndpoint::Wled)
        .chain(twinkly.map(NetworkEndpoint::Twinkly))
        .chain(bridges.map(NetworkEndpoint::OpenRgbBridge))
        .filter(|ep| !ctrls.iter().any(|c| ep.owns(c.as_ref())))
        .collect()
}

/// Waits between the connection attempts. The last value repeats.
const ENDPOINT_RETRY_DELAYS: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

type ConnectFn =
    dyn Fn(&NetworkEndpoint, &AppConfig) -> Result<Vec<Box<dyn RgbController>>> + Send + Sync;

/// Connects to unreachable network endpoints on a helper thread, so an offline
/// light does not delay the daemon.
pub struct EndpointRetrier {
    connect: Arc<ConnectFn>,
    delays: Vec<Duration>,
    active: Option<RetryRun>,
}

/// One helper thread. The thread stops when the daemon drops this value.
struct RetryRun {
    _cancel: Sender<()>,
    connected: Receiver<Vec<Box<dyn RgbController>>>,
}

impl Default for EndpointRetrier {
    fn default() -> Self {
        Self::new()
    }
}

impl EndpointRetrier {
    pub fn new() -> Self {
        Self::with_connect(
            Arc::new(NetworkEndpoint::connect),
            ENDPOINT_RETRY_DELAYS.to_vec(),
        )
    }

    fn with_connect(connect: Arc<ConnectFn>, delays: Vec<Duration>) -> Self {
        Self {
            connect,
            delays,
            active: None,
        }
    }

    /// Start to retry the endpoints that have no controller in `ctrls`. This
    /// replaces the endpoints of the previous call and their late results.
    pub fn watch(&mut self, config: &AppConfig, ctrls: &[Box<dyn RgbController>]) {
        self.active = None;
        let mut pending = unreachable_endpoints(config, ctrls);
        if pending.is_empty() {
            return;
        }
        let (cancel, cancelled) = channel::<()>();
        let (results, connected) = channel();
        let connect = Arc::clone(&self.connect);
        let delays = self.delays.clone();
        let config = config.clone();
        let spawned = std::thread::Builder::new()
            .name("argbfy-endpoints".into())
            .spawn(move || {
                let mut attempt = 0;
                while !pending.is_empty() {
                    let Some(delay) = delays.get(attempt).or(delays.last()) else {
                        return;
                    };
                    match cancelled.recv_timeout(*delay) {
                        Err(RecvTimeoutError::Timeout) => {}
                        _ => return,
                    }
                    attempt += 1;
                    pending.retain(|ep| {
                        if cancelled.try_recv() == Err(TryRecvError::Disconnected) {
                            return false;
                        }
                        match connect(ep, &config) {
                            Ok(ctrls) => {
                                println!("[argbfy] {ep} answers now");
                                let _ = results.send(ctrls);
                                false
                            }
                            Err(_) => true,
                        }
                    });
                }
            });
        match spawned {
            Ok(_) => {
                self.active = Some(RetryRun {
                    _cancel: cancel,
                    connected,
                });
            }
            Err(e) => eprintln!("[argbfy] cannot start the network retry thread: {e}"),
        }
    }

    /// Controllers that connected since the last call. Add them at the end of
    /// the list, so the indices of the other controllers do not change.
    pub fn take_connected(&self) -> Vec<Box<dyn RgbController>> {
        self.active
            .iter()
            .flat_map(|run| run.connected.try_iter())
            .flatten()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::ControllerError;
    use crate::transport::{
        HidDeviceHandle, HidDeviceInfo, MockHidHandle, MockHttpTransport, MockSmbusTransport,
        MockSysfsTransport, MockUdpTransport, SysfsLedDevice,
    };
    use std::sync::Mutex;

    /// HID transport whose device list and open permission can change at runtime.
    #[derive(Default)]
    struct FlakyHid {
        devices: Mutex<Vec<HidDeviceInfo>>,
        denied: Mutex<HashSet<String>>,
        opens: Mutex<usize>,
        enumerations: Mutex<usize>,
        signature: Mutex<Option<u64>>,
    }

    impl HidTransport for FlakyHid {
        fn enumerate(&self) -> Result<Vec<HidDeviceInfo>> {
            *self.enumerations.lock().unwrap() += 1;
            Ok(self.devices.lock().unwrap().clone())
        }
        fn change_signature(&self) -> Option<u64> {
            *self.signature.lock().unwrap()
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
        assert!(
            w.inaccessible().is_empty(),
            "an interface that opens does not need udev rules"
        );
        for _ in 0..10 {
            if let Some(reason) = w.poll(&reg, &t, &config) {
                assert!(matches!(reason, RescanReason::RetryUnclaimed(_)));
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

    #[test]
    fn steady_state_uses_the_cached_hid_list() {
        let (hid, smbus, sysfs, config) = fixture();
        hid.devices.lock().unwrap().push(aura("/dev/hidraw4"));
        *hid.signature.lock().unwrap() = Some(1);
        let t = WatchTransports {
            hid: &hid,
            smbus: &smbus,
            sysfs: &sysfs,
        };
        let reg = DriverRegistry::new();
        let mut w = ResourceWatcher::new();
        let held: HashSet<String> = ["/dev/hidraw4".to_string()].into();
        let count = || *hid.enumerations.lock().unwrap();

        w.record_scan(&reg, &t, &config, &held);
        for _ in 0..50 {
            assert_eq!(w.poll(&reg, &t, &config), None);
        }
        assert_eq!(count(), 1 + SETTLE_POLLS as usize);

        // A change that the signature does not show is found after 60 seconds.
        w.age_hid_cache();
        for _ in 0..5 {
            assert_eq!(w.poll(&reg, &t, &config), None);
        }
        assert_eq!(count(), 2 + SETTLE_POLLS as usize);

        // The node appears first. Its data is ready one poll later.
        *hid.signature.lock().unwrap() = Some(2);
        assert_eq!(w.poll(&reg, &t, &config), None);
        hid.devices.lock().unwrap().push(aura("/dev/hidraw5"));
        assert!(matches!(
            w.poll(&reg, &t, &config),
            Some(RescanReason::Changed { ref added, .. }) if added == &["hid:/dev/hidraw5"]
        ));

        w.record_scan(&reg, &t, &config, &held);
        w.simulate_suspend(600);
        assert_eq!(w.poll(&reg, &t, &config), Some(RescanReason::Resumed));
    }

    #[test]
    fn cached_list_still_finds_a_late_permission() {
        let (hid, smbus, sysfs, config) = fixture();
        hid.devices.lock().unwrap().push(aura("/dev/hidraw4"));
        hid.denied.lock().unwrap().insert("/dev/hidraw4".into());
        *hid.signature.lock().unwrap() = Some(1);
        let t = WatchTransports {
            hid: &hid,
            smbus: &smbus,
            sysfs: &sysfs,
        };
        let reg = DriverRegistry::new();
        let mut w = ResourceWatcher::new();
        w.record_scan(&reg, &t, &config, &HashSet::new());
        for _ in 0..5 {
            assert_eq!(w.poll(&reg, &t, &config), None);
        }
        hid.denied.lock().unwrap().clear();
        assert!(matches!(
            w.poll(&reg, &t, &config),
            Some(RescanReason::BecameAccessible(_))
        ));
    }

    #[test]
    fn detection_skips_a_sysfs_led_that_is_not_writable() {
        struct ReadOnly;
        impl SysfsTransport for ReadOnly {
            fn enumerate_leds(&self) -> Result<Vec<SysfsLedDevice>> {
                Ok(vec![SysfsLedDevice {
                    name: "rgb:kbd".into(),
                    path: "/sys/class/leds/rgb:kbd".into(),
                    multi_index: vec!["red".into(), "green".into(), "blue".into()],
                    max_brightness: 255,
                }])
            }
            fn write_attr(&self, _: &str, _: &str, _: &str) -> Result<()> {
                panic!("detection must not write")
            }
            fn is_writable(&self, _: &str) -> bool {
                false
            }
        }
        let found = crate::drivers::sysfs_leds::SysfsLedsDriver::detect(Arc::new(ReadOnly));
        assert!(found.unwrap().is_empty());
    }

    fn mock_wled(host: &str, config: &AppConfig) -> Result<Vec<Box<dyn RgbController>>> {
        let http = MockHttpTransport::new();
        http.push_response(200, r#"{"name":"W","mac":"aa","leds":{"count":30}}"#);
        NetworkEndpoint::Wled(host.into()).connect_with_transports(
            config,
            Arc::new(http),
            Arc::new(MockUdpTransport::new()),
            Arc::new(StdTcpTransport::new()),
        )
    }

    #[test]
    fn only_endpoints_without_a_controller_are_unreachable() {
        let mut config = AppConfig {
            wled_endpoints: vec!["10.0.0.1/".into(), "http://10.0.0.2".into()],
            ..AppConfig::default()
        };
        config.zone_sizes.insert("0000:0000:aa".into(), vec![12]);
        let twinkly = TwinklyEndpoint {
            host: "http://10.0.0.3/".into(),
            name: String::new(),
        };
        config.twinkly_endpoints.push(twinkly.clone());

        let mut ctrls = mock_wled("10.0.0.1/", &config).unwrap();
        assert_eq!(ctrls[0].total_leds(), 12, "saved zone size");
        let http = MockHttpTransport::new();
        http.push_response(200, r#"{"mac":"t","number_of_led":5}"#);
        http.push_response(200, r#"{"authentication_token":"AAAAAAAAAAA="}"#);
        let http = Arc::new(http);
        assert_eq!(unreachable_endpoints(&config, &ctrls).len(), 2);
        let found = NetworkEndpoint::Twinkly(twinkly).connect_with_transports(
            &config,
            http,
            Arc::new(MockUdpTransport::new()),
            Arc::new(StdTcpTransport::new()),
        );
        ctrls.extend(found.unwrap());
        assert_eq!(
            unreachable_endpoints(&config, &ctrls),
            vec![NetworkEndpoint::Wled("http://10.0.0.2".into())]
        );
    }

    #[test]
    fn wled_url_with_a_password_has_one_controller_and_no_password_in_the_log() {
        let host = "http://user:pw@10.0.0.1";
        let config = AppConfig {
            wled_endpoints: vec![host.into()],
            ..AppConfig::default()
        };
        let ctrls = mock_wled(host, &config).unwrap();
        assert!(unreachable_endpoints(&config, &ctrls).is_empty());
        let text = NetworkEndpoint::Wled(host.into()).to_string();
        assert_eq!(text, "WLED 'http://10.0.0.1'");
    }

    #[test]
    fn retrier_connects_an_endpoint_that_answers_later() {
        let attempts = Arc::new(Mutex::new(0));
        let seen = Arc::clone(&attempts);
        let connect = move |ep: &NetworkEndpoint, config: &AppConfig| {
            let mut n = seen.lock().unwrap();
            *n += 1;
            match ep {
                NetworkEndpoint::Wled(host) if *n >= 3 => mock_wled(host, config),
                _ => Err(ControllerError::Network("offline".into())),
            }
        };
        let mut retrier =
            EndpointRetrier::with_connect(Arc::new(connect), vec![Duration::from_millis(2)]);
        let mut config = AppConfig::default();
        config.wled_endpoints.push("10.0.0.9".into());
        retrier.watch(&config, &[]);
        let deadline = Instant::now() + Duration::from_secs(10);
        let found = loop {
            let found = retrier.take_connected();
            if !found.is_empty() || Instant::now() > deadline {
                break found;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(found.len(), 1);
        assert_eq!(*attempts.lock().unwrap(), 3, "no attempt after success");

        // All endpoints are connected, so no thread runs.
        retrier.watch(&config, &found);
        assert!(retrier.active.is_none());
    }
}
