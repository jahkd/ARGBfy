//! Small helpers that the USB HID motherboard, hub, and cooler drivers share.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::SupportedDevice;
use crate::transport::{HidDeviceHandle, HidDeviceInfo};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

/// Color for a hardware effect when the caller gives no color.
pub(crate) const DEFAULT_EFFECT_COLOR: Rgb = Rgb::new(0, 128, 255);

pub(crate) const fn usb(
    vendor: &'static str,
    model: &'static str,
    vendor_id: u16,
    product_id: u16,
) -> SupportedDevice {
    SupportedDevice {
        vendor,
        model,
        vendor_id,
        product_id,
    }
}

/// Finds the table entry for a device by VID and PID.
pub(crate) fn find_supported(
    list: &'static [SupportedDevice],
    dev: &HidDeviceInfo,
) -> Option<&'static SupportedDevice> {
    list.iter()
        .find(|d| d.vendor_id == dev.vendor_id && d.product_id == dev.product_id)
}

/// Accepts the exact usage pair. Also accepts usage page 0, because some
/// platforms do not report the usage.
pub(crate) fn usage_is(dev: &HidDeviceInfo, page: u16, usage: u16) -> bool {
    dev.usage_page == 0 || (dev.usage_page == page && dev.usage == usage)
}

pub(crate) fn zone(name: impl Into<String>, count: usize, min: usize, max: usize) -> Zone {
    Zone {
        name: name.into(),
        zone_type: if max == 1 {
            ZoneType::Single
        } else {
            ZoneType::Linear
        },
        leds_count: count,
        leds_min: min,
        leds_max: max,
    }
}

pub(crate) fn resize(zones: &mut [Zone], zone_idx: usize, new_size: usize) -> Result<()> {
    let len = zones.len();
    let zone = zones
        .get_mut(zone_idx)
        .ok_or(ControllerError::InvalidZone(zone_idx, len))?;
    if !(zone.leds_min..=zone.leds_max).contains(&new_size) {
        return Err(ControllerError::InvalidZoneSize {
            zone: zone.name.clone(),
            size: new_size,
            min: zone.leds_min,
            max: zone.leds_max,
        });
    }
    zone.leds_count = new_size;
    Ok(())
}

pub(crate) fn mode_at(modes: &[Mode], mode_idx: usize, device: &str) -> Result<Mode> {
    modes
        .get(mode_idx)
        .cloned()
        .ok_or_else(|| ControllerError::UnsupportedMode(mode_idx.to_string(), device.to_string()))
}

/// A hardware effect that the controller can dim (0-100%).
pub(crate) fn dimmable_effect(name: &str, value: u16, mode_color: bool) -> Mode {
    let mut mode = Mode::hardware_effect(name, value, mode_color);
    mode.capabilities.hardware_brightness = true;
    mode.brightness_max = 100;
    mode.brightness = 100;
    mode
}

/// Sets every LED of every zone to one color.
pub(crate) fn fill(controller: &mut dyn RgbController, color: Rgb) -> Result<()> {
    let total = controller.total_leds();
    controller.set_all_leds(&vec![color; total])
}

/// Rejects a zone index that is out of range.
pub(crate) fn check_zone(zones: &[Zone], zone_idx: usize) -> Result<()> {
    if zone_idx < zones.len() {
        Ok(())
    } else {
        Err(ControllerError::InvalidZone(zone_idx, zones.len()))
    }
}

/// Builds the metadata that is common to all USB HID drivers.
pub(crate) fn device_info(
    dev: &HidDeviceInfo,
    driver: &str,
    vendor: &str,
    name: String,
    description: &str,
    device_type: DeviceType,
    firmware: String,
) -> DeviceInfo {
    DeviceInfo {
        driver: driver.into(),
        vendor: vendor.into(),
        name,
        description: description.into(),
        device_type,
        vendor_id: dev.vendor_id,
        product_id: dev.product_id,
        firmware,
        serial: dev.serial_number.clone(),
        location: dev.path.clone(),
    }
}

/// Discards old input reports. The next read then gets the reply to the next request.
pub(crate) fn drain_input(handle: &mut dyn HidDeviceHandle) {
    let mut buf = [0u8; 1024];
    for _ in 0..64 {
        if !matches!(handle.read_timeout(&mut buf, 0), Ok(n) if n > 0) {
            break;
        }
    }
}

pub(crate) fn not_identified(device: &str, detail: &str) -> ControllerError {
    ControllerError::Protocol(format!(
        "{device} did not identify itself: {detail}. ARGBfy does not control this device"
    ))
}

pub(crate) fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Background thread that repeats a packet while a controller is open.
///
/// The callback returns the time to wait before the next call. The thread stops
/// when this value is dropped.
pub(crate) struct Keepalive {
    stop: Arc<(Mutex<bool>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Keepalive {
    pub(crate) fn spawn(mut tick: impl FnMut() -> Duration + Send + 'static) -> Self {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let thread_stop = Arc::clone(&stop);
        let thread = std::thread::spawn(move || loop {
            let wait = tick();
            let (flag, signal) = &*thread_stop;
            let (stopped, _) = signal
                .wait_timeout_while(lock(flag), wait, |stopped| !*stopped)
                .unwrap_or_else(PoisonError::into_inner);
            if *stopped {
                return;
            }
        });
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Keepalive {
    fn drop(&mut self) {
        *lock(&self.stop.0) = true;
        self.stop.1.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
pub(crate) fn test_device(
    vendor_id: u16,
    product_id: u16,
    interface_number: i32,
    usage_page: u16,
    usage: u16,
) -> HidDeviceInfo {
    HidDeviceInfo {
        path: "/dev/hidraw-test".into(),
        vendor_id,
        product_id,
        serial_number: "TEST".into(),
        manufacturer: "Test".into(),
        product: "Test".into(),
        interface_number,
        usage_page,
        usage,
    }
}

/// Builds a packet of `len` bytes. All bytes that the list does not name are 0.
#[cfg(test)]
pub(crate) fn packet(len: usize, parts: &[(usize, &[u8])]) -> Vec<u8> {
    let mut out = vec![0u8; len];
    for (offset, bytes) in parts {
        out[*offset..*offset + bytes.len()].copy_from_slice(bytes);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn keepalive_repeats_and_stops_on_drop() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let keepalive = Keepalive::spawn(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Duration::from_millis(1)
        });
        while calls.load(Ordering::SeqCst) < 3 {
            std::thread::yield_now();
        }
        drop(keepalive);
        let after = calls.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(10));
        assert_eq!(calls.load(Ordering::SeqCst), after);
    }
}
