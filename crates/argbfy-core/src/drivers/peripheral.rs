//! Common controller for the peripheral drivers.
//!
//! [`PeripheralController`] keeps the zones, the modes, and one color buffer for
//! all LEDs. A [`Protocol`] changes the buffer into the packets of one device.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Color for a hardware effect when the caller gives no color.
const DEFAULT_EFFECT_COLOR: Rgb = Rgb::new(0, 255, 100);

/// Packet format of one device.
pub(crate) trait Protocol: Send {
    /// Show one color for each LED. The slice holds the LEDs of all zones in order.
    fn write_frame(&mut self, colors: &[Rgb]) -> Result<()>;

    /// Start a hardware effect. `brightness` is a percentage from 0 to 100.
    fn set_effect(&mut self, mode: &Mode, _color: Rgb, _brightness: u8) -> Result<()> {
        Err(ControllerError::Protocol(format!(
            "the device has no hardware mode '{}'",
            mode.name
        )))
    }

    /// Send the new zone sizes to the device.
    fn sizes_changed(&mut self, _zones: &[Zone]) -> Result<()> {
        Ok(())
    }

    /// Forget the mode that the protocol set before. The next frame sends it again.
    /// See [`RgbController::reacquire`].
    fn reacquire(&mut self) -> Result<()> {
        Ok(())
    }

    /// Send the packet that keeps the software lighting active.
    fn keepalive(&mut self) -> Result<()> {
        Ok(())
    }
}

struct Shared {
    protocol: Box<dyn Protocol>,
    /// Time of the last packet. `None` until the first lighting write.
    last_write: Option<Instant>,
}

struct Keepalive {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Keepalive {
    fn drop(&mut self) {
        // The thread stops when the sender goes away.
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) struct PeripheralController {
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    frame: Vec<Rgb>,
    // Declared before `shared`: the thread must stop before the handle closes.
    keepalive: Option<Keepalive>,
    shared: Arc<Mutex<Shared>>,
}

impl PeripheralController {
    pub(crate) fn new(
        info: DeviceInfo,
        zones: Vec<Zone>,
        modes: Vec<Mode>,
        protocol: Box<dyn Protocol>,
    ) -> Self {
        let total = zones.iter().map(|z| z.leds_count).sum();
        Self {
            info,
            zones,
            modes,
            active_mode: 0,
            frame: vec![Rgb::BLACK; total],
            keepalive: None,
            shared: Arc::new(Mutex::new(Shared {
                protocol,
                last_write: None,
            })),
        }
    }

    /// Send a keepalive packet when no lighting write occurs for `idle`.
    /// The packets start after the first lighting write.
    pub(crate) fn with_keepalive(mut self, idle: Duration) -> Self {
        let (stop, stopped) = channel::<()>();
        let shared = Arc::clone(&self.shared);
        let thread = std::thread::spawn(move || loop {
            match stopped.recv_timeout(idle / 2) {
                Err(RecvTimeoutError::Timeout) => {}
                _ => return,
            }
            let mut guard = lock(&shared);
            if guard.last_write.is_some_and(|t| t.elapsed() >= idle) {
                // A lost device gives an error. The hotplug watcher reports it.
                let _ = guard.protocol.keepalive();
                guard.last_write = Some(Instant::now());
            }
        });
        self.keepalive = Some(Keepalive {
            stop: Some(stop),
            thread: Some(thread),
        });
        self
    }

    fn with_protocol(&self, f: impl FnOnce(&mut dyn Protocol) -> Result<()>) -> Result<()> {
        let mut guard = lock(&self.shared);
        f(guard.protocol.as_mut())?;
        guard.last_write = Some(Instant::now());
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        self.with_protocol(|p| p.write_frame(&self.frame))?;
        self.active_mode = self
            .modes
            .iter()
            .position(|m| m.capabilities.per_led)
            .unwrap_or(0);
        Ok(())
    }

    fn zone_start(&self, zone_idx: usize) -> usize {
        self.zones[..zone_idx].iter().map(|z| z.leds_count).sum()
    }
}

impl RgbController for PeripheralController {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn zones(&self) -> &[Zone] {
        &self.zones
    }

    fn modes(&self) -> &[Mode] {
        &self.modes
    }

    fn active_mode(&self) -> usize {
        self.active_mode
    }

    fn resize_zone(&mut self, zone_idx: usize, new_size: usize) -> Result<()> {
        let count = self.zones.len();
        let zone = self
            .zones
            .get(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, count))?;
        if !(zone.leds_min..=zone.leds_max).contains(&new_size) {
            return Err(ControllerError::InvalidZoneSize {
                zone: zone.name.clone(),
                size: new_size,
                min: zone.leds_min,
                max: zone.leds_max,
            });
        }
        let start = self.zone_start(zone_idx);
        let old = self.zones[zone_idx].leds_count;
        if old == new_size {
            return Ok(());
        }
        let mut zones = self.zones.clone();
        zones[zone_idx].leds_count = new_size;
        // A size packet is not a lighting write, so it does not start the keepalive.
        lock(&self.shared).protocol.sizes_changed(&zones)?;
        let mut leds = self.frame[start..start + old].to_vec();
        leds.resize(new_size, Rgb::BLACK);
        self.frame.splice(start..start + old, leds);
        self.zones = zones;
        Ok(())
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        brightness_pct: Option<u8>,
    ) -> Result<()> {
        let mode = self.modes.get(mode_idx).cloned().ok_or_else(|| {
            ControllerError::UnsupportedMode(mode_idx.to_string(), self.info.name.clone())
        })?;
        if mode.capabilities.per_led {
            if let Some(c) = color {
                self.frame.fill(c);
            }
            return self.flush();
        }
        // The caller scales a given color in software. A hardware brightness
        // below 100% would then dim the LEDs two times.
        let scaled = color.is_some() && mode.capabilities.mode_specific_color;
        let brightness = if scaled {
            100
        } else {
            brightness_pct.unwrap_or(100).min(100)
        };
        let effect_color = color.unwrap_or(DEFAULT_EFFECT_COLOR);
        self.with_protocol(|p| p.set_effect(&mode, effect_color, brightness))?;
        self.active_mode = mode_idx;
        Ok(())
    }

    fn reacquire(&mut self) -> Result<()> {
        // This is not a lighting write, so it does not start the keepalive.
        lock(&self.shared).protocol.reacquire()
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx >= self.zones.len() {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        let start = self.zone_start(zone_idx);
        let count = self.zones[zone_idx].leds_count;
        for (dst, src) in self.frame[start..start + count].iter_mut().zip(colors) {
            *dst = *src;
        }
        self.flush()
    }

    fn set_all_leds(&mut self, colors: &[Rgb]) -> Result<()> {
        let fill = colors.last().copied().unwrap_or(Rgb::BLACK);
        for (i, dst) in self.frame.iter_mut().enumerate() {
            *dst = colors.get(i).copied().unwrap_or(fill);
        }
        self.flush()
    }
}

/// Zone with a size that the user cannot change.
pub(crate) fn fixed_zone(name: &str, zone_type: ZoneType, leds: usize) -> Zone {
    Zone {
        name: name.to_string(),
        zone_type,
        leds_count: leds,
        leds_min: leds,
        leds_max: leds,
    }
}

/// Hardware effect with a brightness setting.
pub(crate) fn dimmable_effect(name: &str, value: u16, mode_color: bool) -> Mode {
    let mut mode = Mode::hardware_effect(name, value, mode_color);
    mode.capabilities.hardware_brightness = true;
    mode.brightness_max = 100;
    mode.brightness = 100;
    mode
}

pub(crate) fn device_info(
    driver: &str,
    vendor: &str,
    name: &str,
    description: &str,
    device_type: DeviceType,
    dev: &HidDeviceInfo,
) -> DeviceInfo {
    DeviceInfo {
        driver: driver.to_string(),
        vendor: vendor.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        device_type,
        vendor_id: dev.vendor_id,
        product_id: dev.product_id,
        firmware: String::new(),
        serial: dev.serial_number.clone(),
        location: dev.path.clone(),
    }
}

/// HID collection that a driver uses. `None` accepts all values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HidFilter {
    pub interface: Option<i32>,
    pub usage_page: Option<u16>,
    pub usage: Option<u16>,
}

impl HidFilter {
    /// Interface, usage page, and usage.
    pub(crate) const fn ipu(interface: i32, usage_page: u16, usage: u16) -> Self {
        Self {
            interface: Some(interface),
            usage_page: Some(usage_page),
            usage: Some(usage),
        }
    }

    /// Interface and usage page.
    pub(crate) const fn ip(interface: i32, usage_page: u16) -> Self {
        Self {
            interface: Some(interface),
            usage_page: Some(usage_page),
            usage: None,
        }
    }

    /// Usage page and usage on all interfaces.
    pub(crate) const fn pu(usage_page: u16, usage: u16) -> Self {
        Self {
            interface: None,
            usage_page: Some(usage_page),
            usage: Some(usage),
        }
    }

    /// Interface only.
    pub(crate) const fn i(interface: i32) -> Self {
        Self {
            interface: Some(interface),
            usage_page: None,
            usage: None,
        }
    }

    pub(crate) fn matches(&self, dev: &HidDeviceInfo) -> bool {
        self.interface.is_none_or(|v| v == dev.interface_number)
            && self.usage_page.is_none_or(|v| v == dev.usage_page)
            && self.usage.is_none_or(|v| v == dev.usage)
    }
}

/// Refuse `dev` when a different node of the same model is a better match.
///
/// Some models have a different collection on each operating system or firmware.
/// When two collections match, only the one with the first filter is valid.
pub(crate) fn require_first_match(
    dev: &HidDeviceInfo,
    transport: &dyn HidTransport,
    filters: &[HidFilter],
) -> Result<()> {
    let priority = |d: &HidDeviceInfo| filters.iter().position(|f| f.matches(d));
    let own = priority(dev);
    if filters.len() > 1
        && transport.enumerate()?.iter().any(|other| {
            other.vendor_id == dev.vendor_id
                && other.product_id == dev.product_id
                && other.path != dev.path
                && priority(other).is_some_and(|p| Some(p) < own)
        })
    {
        return Err(ControllerError::Protocol(
            "a different HID collection controls this device".to_string(),
        ));
    }
    Ok(())
}

/// Find the second HID node of the device that owns `dev`.
///
/// The function returns an error when more than one node can be the correct one.
pub(crate) fn find_sibling(
    dev: &HidDeviceInfo,
    transport: &dyn HidTransport,
    filter: HidFilter,
) -> Result<HidDeviceInfo> {
    let mut found: Vec<HidDeviceInfo> = Vec::new();
    for candidate in transport.enumerate()? {
        if candidate.vendor_id == dev.vendor_id
            && candidate.product_id == dev.product_id
            && candidate.path != dev.path
            && filter.matches(&candidate)
            && found.iter().all(|f| f.path != candidate.path)
        {
            found.push(candidate);
        }
    }
    if found.len() > 1 && !dev.serial_number.is_empty() {
        let same: Vec<_> = found
            .iter()
            .filter(|c| c.serial_number == dev.serial_number)
            .cloned()
            .collect();
        if same.len() == 1 {
            found = same;
        }
    }
    if found.len() > 1 {
        if let Some(parent) = usb_parent(&dev.path) {
            found.retain(|c| usb_parent(&c.path).as_ref() == Some(&parent));
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(ControllerError::Protocol(
            "the second HID interface of the device is not available".to_string(),
        )),
        n => Err(ControllerError::Protocol(format!(
            "{n} HID interfaces can belong to this device, connect one device of this model only"
        ))),
    }
}

/// USB device directory that owns a `/dev/hidrawN` node.
#[cfg(target_os = "linux")]
fn usb_parent(path: &str) -> Option<std::path::PathBuf> {
    let node = path.strip_prefix("/dev/")?;
    let hid = std::fs::canonicalize(format!("/sys/class/hidraw/{node}/device")).ok()?;
    // .../<USB device>/<USB interface>/<HID device>
    hid.parent()?.parent().map(std::path::Path::to_path_buf)
}

#[cfg(not(target_os = "linux"))]
fn usb_parent(_path: &str) -> Option<std::path::PathBuf> {
    None
}

/// Discard the input reports that arrived before a request.
pub(crate) fn drain_input(handle: &mut dyn HidDeviceHandle) {
    let mut buf = [0u8; 256];
    for _ in 0..64 {
        match handle.read_timeout(&mut buf, 0) {
            Ok(n) if n > 0 => {}
            _ => break,
        }
    }
}

#[cfg(test)]
pub(crate) mod test_util {
    use crate::color::Rgb;
    use crate::controller::RgbController;
    use crate::transport::HidDeviceInfo;

    /// A driver sends its mode only with the first frame. After `reacquire` it must
    /// send all packets of the first frame again. `reports` gives all reports.
    pub(crate) fn assert_reacquire_sends_the_mode_again(
        ctrl: &mut dyn RgbController,
        reports: &dyn Fn() -> Vec<Vec<u8>>,
    ) {
        let colors = vec![Rgb::new(1, 2, 3); ctrl.total_leds()];
        let mut frame = |reacquire: bool| {
            let before = reports();
            if reacquire {
                ctrl.reacquire().unwrap();
            }
            ctrl.set_all_leds(&colors).unwrap();
            let mut new = reports();
            for old in before {
                let position = new.iter().position(|r| *r == old).unwrap();
                new.remove(position);
            }
            new
        };
        let first = frame(false);
        let second = frame(false);
        assert!(
            second.len() < first.len(),
            "the mode is not sent one time only"
        );
        assert_eq!(frame(true), first);
        assert_eq!(frame(false), second);
    }

    pub(crate) fn hid_info(
        path: &str,
        ids: (u16, u16),
        interface_number: i32,
        usage_page: u16,
        usage: u16,
    ) -> HidDeviceInfo {
        HidDeviceInfo {
            path: path.into(),
            vendor_id: ids.0,
            product_id: ids.1,
            serial_number: String::new(),
            manufacturer: String::new(),
            product: String::new(),
            interface_number,
            usage_page,
            usage,
        }
    }

    /// Packet of `len` bytes that starts with `head`. All other bytes are zero.
    pub(crate) fn padded(head: &[u8], len: usize) -> Vec<u8> {
        let mut packet = head.to_vec();
        packet.resize(len, 0);
        packet
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::hid_info;
    use super::*;
    use crate::transport::{MockHidHandle, MockHidTransport};

    struct Recorder {
        frames: Arc<Mutex<Vec<String>>>,
    }

    impl Protocol for Recorder {
        fn write_frame(&mut self, colors: &[Rgb]) -> Result<()> {
            let reds: Vec<u8> = colors.iter().map(|c| c.r).collect();
            self.frames.lock().unwrap().push(format!("frame {reds:?}"));
            Ok(())
        }
        fn set_effect(&mut self, mode: &Mode, color: Rgb, brightness: u8) -> Result<()> {
            self.frames
                .lock()
                .unwrap()
                .push(format!("{} {} {brightness}", mode.name, color.r));
            Ok(())
        }
        fn keepalive(&mut self) -> Result<()> {
            self.frames.lock().unwrap().push("keepalive".into());
            Ok(())
        }
    }

    fn controller() -> (PeripheralController, Arc<Mutex<Vec<String>>>) {
        let frames = Arc::new(Mutex::new(Vec::new()));
        let dev = hid_info("/dev/hidraw0", (1, 2), 0, 0, 0);
        let mut strip = fixed_zone("Strip", ZoneType::Linear, 2);
        strip.leds_max = 4;
        let ctrl = PeripheralController::new(
            device_info("test", "Test", "Test", "Test", DeviceType::Peripheral, &dev),
            vec![strip, fixed_zone("Logo", ZoneType::Single, 1)],
            vec![
                Mode::direct(0),
                dimmable_effect("Static", 1, true),
                dimmable_effect("Wave", 2, false),
            ],
            Box::new(Recorder {
                frames: Arc::clone(&frames),
            }),
        );
        (ctrl, frames)
    }

    #[test]
    fn one_zone_write_keeps_the_other_zones() {
        let (mut ctrl, frames) = controller();
        ctrl.set_all_leds(&[Rgb::new(7, 0, 0)]).unwrap();
        ctrl.set_zone_leds(1, &[Rgb::new(9, 0, 0)]).unwrap();
        ctrl.resize_zone(0, 3).unwrap();
        ctrl.set_zone_leds(1, &[Rgb::new(8, 0, 0); 5]).unwrap();
        assert!(ctrl.resize_zone(1, 2).is_err());
        assert_eq!(
            *frames.lock().unwrap(),
            ["frame [7, 7, 7]", "frame [7, 7, 9]", "frame [7, 7, 0, 8]"]
        );
    }

    #[test]
    fn scaled_color_uses_full_hardware_brightness() {
        let (mut ctrl, frames) = controller();
        ctrl.set_mode(1, Some(Rgb::new(50, 0, 0)), Some(40))
            .unwrap();
        ctrl.set_mode(2, None, Some(40)).unwrap();
        assert_eq!(ctrl.active_mode(), 2);
        assert_eq!(*frames.lock().unwrap(), ["Static 50 100", "Wave 0 40"]);
        assert!(ctrl.set_mode(3, None, None).is_err());
    }

    #[test]
    fn keepalive_starts_after_the_first_write_and_stops_on_drop() {
        let (ctrl, frames) = controller();
        let mut ctrl = ctrl.with_keepalive(Duration::from_millis(20));
        std::thread::sleep(Duration::from_millis(80));
        assert!(frames.lock().unwrap().is_empty());
        ctrl.set_mode(0, None, None).unwrap();
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(frames.lock().unwrap()[1], "keepalive");
        drop(ctrl);
        let count = frames.lock().unwrap().len();
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(frames.lock().unwrap().len(), count);
    }

    #[test]
    fn sibling_must_be_unambiguous() {
        let mut tr = MockHidTransport::new();
        let dev = hid_info("a", (1, 2), 0, 0, 0);
        tr.add_device(dev.clone(), MockHidHandle::new());
        assert!(find_sibling(&dev, &tr, HidFilter::i(1)).is_err());
        tr.add_device(hid_info("b", (1, 2), 1, 0, 0), MockHidHandle::new());
        assert_eq!(find_sibling(&dev, &tr, HidFilter::i(1)).unwrap().path, "b");
        tr.add_device(hid_info("c", (1, 2), 1, 0, 0), MockHidHandle::new());
        assert!(find_sibling(&dev, &tr, HidFilter::i(1)).is_err());
    }
}
