//! Mock controller for the daemon tests. It records all writes.

use argbfy_core::color::Rgb;
use argbfy_core::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use argbfy_core::dynamic_lighting::{DynamicLighting, LightingStore};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Leds(usize, Vec<Rgb>),
    Mode(String, Option<Rgb>, Option<u8>),
}

/// Shared view of the calls that a mock controller received.
#[derive(Clone, Default)]
pub struct Log {
    calls: Arc<Mutex<Vec<Call>>>,
    failing: Arc<Mutex<bool>>,
    reacquired: Arc<Mutex<usize>>,
}

impl Log {
    pub fn calls(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    /// Number of calls to `reacquire`. The list of calls does not contain them.
    pub fn reacquired(&self) -> usize {
        *self.reacquired.lock().unwrap()
    }

    pub fn take(&self) -> Vec<Call> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }

    pub fn set_failing(&self, failing: bool) {
        *self.failing.lock().unwrap() = failing;
    }

    fn add(&self, call: Call) -> Result<()> {
        self.calls.lock().unwrap().push(call);
        if *self.failing.lock().unwrap() {
            return Err(ControllerError::Network("offline".into()));
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct MockCtrl {
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active: usize,
    log: Log,
}

impl MockCtrl {
    /// A USB controller with one zone of 2 LEDs and the Direct mode only.
    pub fn usb(serial: &str) -> Self {
        Self::new("mock-usb", serial, DeviceType::LedStrip)
    }

    pub fn network(driver: &str) -> Self {
        Self::new(driver, "net", DeviceType::Network)
    }

    fn new(driver: &str, serial: &str, device_type: DeviceType) -> Self {
        Self {
            info: DeviceInfo {
                driver: driver.into(),
                vendor: "Mock".into(),
                name: format!("Mock {serial}"),
                description: String::new(),
                device_type,
                vendor_id: 1,
                product_id: 2,
                firmware: String::new(),
                serial: serial.into(),
                location: "/dev/hidraw-mock".into(),
            },
            zones: Vec::new(),
            modes: vec![Mode::direct(0)],
            active: 0,
            log: Log::default(),
        }
        .zones(1)
    }

    pub fn zones(mut self, count: usize) -> Self {
        self.zones = (0..count)
            .map(|i| Zone {
                name: format!("Zone {i}"),
                zone_type: ZoneType::Linear,
                leds_count: 2,
                leds_min: 0,
                leds_max: 100,
            })
            .collect();
        self
    }

    /// Add a native effect that cannot dim.
    pub fn mode(mut self, name: &str) -> Self {
        self.modes.push(Mode::hardware_effect(name, 1, false));
        self
    }

    pub fn failing(self) -> Self {
        self.log.set_failing(true);
        self
    }

    pub fn build(self) -> (Box<dyn RgbController>, Log) {
        let log = self.log.clone();
        (Box::new(self), log)
    }
}

impl RgbController for MockCtrl {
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
        self.active
    }
    fn resize_zone(&mut self, zone_idx: usize, new_size: usize) -> Result<()> {
        let len = self.zones.len();
        let zone = self
            .zones
            .get_mut(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, len))?;
        zone.leds_count = new_size;
        Ok(())
    }
    fn set_mode(&mut self, idx: usize, color: Option<Rgb>, pct: Option<u8>) -> Result<()> {
        self.active = idx;
        self.log
            .add(Call::Mode(self.modes[idx].name.clone(), color, pct))
    }
    fn reacquire(&mut self) -> Result<()> {
        *self.log.reacquired.lock().unwrap() += 1;
        Ok(())
    }
    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        self.active = 0;
        self.log.add(Call::Leds(zone_idx, colors.to_vec()))
    }
}

/// Dynamic Lighting settings with one device, which has the USB ID of `MockCtrl`.
#[derive(Clone)]
pub struct MemoryLighting {
    value: Arc<Mutex<Option<u32>>>,
    /// Each change fails.
    broken: Arc<Mutex<bool>>,
    record: std::path::PathBuf,
}

const LIGHTING_DEVICE: &str = "HID#VID_0001&PID_0002#1";

impl MemoryLighting {
    pub fn new(name: &str, value: u32) -> Self {
        let file = format!("argbfy-takeover-{name}-{}.json", std::process::id());
        let record = std::env::temp_dir().join(file);
        let _ = std::fs::remove_file(&record);
        Self {
            value: Arc::new(Mutex::new(Some(value))),
            broken: Arc::default(),
            record,
        }
    }

    pub fn lighting(&self) -> DynamicLighting {
        DynamicLighting::new(Box::new(self.clone()), self.record.clone())
    }

    pub fn value(&self) -> Option<u32> {
        *self.value.lock().unwrap()
    }

    pub fn set_broken(&self, broken: bool) {
        *self.broken.lock().unwrap() = broken;
    }

    pub fn set(&self, value: u32) {
        *self.value.lock().unwrap() = Some(value);
    }
}

impl LightingStore for MemoryLighting {
    fn devices(&self) -> std::io::Result<Vec<String>> {
        Ok(vec![LIGHTING_DEVICE.to_string()])
    }
    fn switch(&self, device: Option<&str>) -> std::io::Result<Option<u32>> {
        Ok(device.map_or(Some(1), |_| self.value()))
    }
    fn set_switch(&self, _device: &str, value: Option<u32>) -> std::io::Result<()> {
        if *self.broken.lock().unwrap() {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        *self.value.lock().unwrap() = value;
        Ok(())
    }
}
