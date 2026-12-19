//! HID transport abstraction: real hidapi implementation and an in-memory mock
//! for deterministic protocol and driver unit tests.

use crate::controller::{ControllerError, Result};
use std::collections::{HashMap, VecDeque};
use std::ffi::CString;
use std::sync::{Arc, Mutex};

/// Metadata describing an enumerated HID interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidDeviceInfo {
    pub path: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub serial_number: String,
    pub manufacturer: String,
    pub product: String,
    pub interface_number: i32,
    pub usage_page: u16,
    pub usage: u16,
}

/// An open HID device handle.
pub trait HidDeviceHandle: Send {
    fn write(&mut self, data: &[u8]) -> Result<usize>;
    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize>;
    fn send_feature_report(&mut self, data: &[u8]) -> Result<()>;
    fn get_feature_report(&mut self, buf: &mut [u8]) -> Result<usize>;
}

/// Enumerates and opens HID interfaces.
pub trait HidTransport: Send + Sync {
    fn enumerate(&self) -> Result<Vec<HidDeviceInfo>>;
    fn open_path(&self, path: &str) -> Result<Box<dyn HidDeviceHandle>>;
}

/// Production hidapi transport using Linux hidraw.
pub struct HidApiTransport {
    api: Mutex<hidapi::HidApi>,
}

impl HidApiTransport {
    pub fn new() -> Result<Self> {
        let api = hidapi::HidApi::new().map_err(|e| ControllerError::Hid(e.to_string()))?;
        Ok(Self {
            api: Mutex::new(api),
        })
    }
}

struct RealHidHandle {
    device: hidapi::HidDevice,
}

impl HidDeviceHandle for RealHidHandle {
    fn write(&mut self, data: &[u8]) -> Result<usize> {
        self.device
            .write(data)
            .map_err(|e| ControllerError::Hid(e.to_string()))
    }

    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        self.device
            .read_timeout(buf, timeout_ms)
            .map_err(|e| ControllerError::Hid(e.to_string()))
    }

    fn send_feature_report(&mut self, data: &[u8]) -> Result<()> {
        self.device
            .send_feature_report(data)
            .map_err(|e| ControllerError::Hid(e.to_string()))
    }

    fn get_feature_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        self.device
            .get_feature_report(buf)
            .map_err(|e| ControllerError::Hid(e.to_string()))
    }
}

impl HidTransport for HidApiTransport {
    fn enumerate(&self) -> Result<Vec<HidDeviceInfo>> {
        let mut api = self
            .api
            .lock()
            .map_err(|e| ControllerError::Hid(format!("hidapi lock poisoned: {e}")))?;
        api.refresh_devices()
            .map_err(|e| ControllerError::Hid(e.to_string()))?;
        let devices = api
            .device_list()
            .map(|d| HidDeviceInfo {
                path: d.path().to_string_lossy().into_owned(),
                vendor_id: d.vendor_id(),
                product_id: d.product_id(),
                serial_number: d.serial_number().unwrap_or_default().to_string(),
                manufacturer: d.manufacturer_string().unwrap_or_default().to_string(),
                product: d.product_string().unwrap_or_default().to_string(),
                interface_number: d.interface_number(),
                usage_page: d.usage_page(),
                usage: d.usage(),
            })
            .collect();
        Ok(devices)
    }

    fn open_path(&self, path: &str) -> Result<Box<dyn HidDeviceHandle>> {
        let api = self
            .api
            .lock()
            .map_err(|e| ControllerError::Hid(format!("hidapi lock poisoned: {e}")))?;
        let c_path = CString::new(path)
            .map_err(|e| ControllerError::Hid(format!("invalid device path '{path}': {e}")))?;
        let device = api
            .open_path(&c_path)
            .map_err(|e| ControllerError::Hid(format!("failed to open '{path}': {e}")))?;
        Ok(Box::new(RealHidHandle { device }))
    }
}

/// Recorded packets and queued responses for a mock HID device.
#[derive(Debug, Default)]
pub struct MockDeviceState {
    pub writes: Vec<Vec<u8>>,
    pub feature_writes: Vec<Vec<u8>>,
    pub read_queue: VecDeque<Vec<u8>>,
    pub feature_read_queue: VecDeque<Vec<u8>>,
}

/// In-memory HID handle for deterministic unit tests.
#[derive(Clone, Default)]
pub struct MockHidHandle {
    pub state: Arc<Mutex<MockDeviceState>>,
}

impl MockHidHandle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_read_response(&self, packet: Vec<u8>) {
        self.state.lock().unwrap().read_queue.push_back(packet);
    }

    pub fn push_feature_response(&self, packet: Vec<u8>) {
        self.state
            .lock()
            .unwrap()
            .feature_read_queue
            .push_back(packet);
    }

    pub fn recorded_writes(&self) -> Vec<Vec<u8>> {
        self.state.lock().unwrap().writes.clone()
    }

    pub fn recorded_feature_writes(&self) -> Vec<Vec<u8>> {
        self.state.lock().unwrap().feature_writes.clone()
    }
}

impl HidDeviceHandle for MockHidHandle {
    fn write(&mut self, data: &[u8]) -> Result<usize> {
        self.state.lock().unwrap().writes.push(data.to_vec());
        Ok(data.len())
    }

    fn read_timeout(&mut self, buf: &mut [u8], _timeout_ms: i32) -> Result<usize> {
        if let Some(pkt) = self.state.lock().unwrap().read_queue.pop_front() {
            let n = pkt.len().min(buf.len());
            buf[..n].copy_from_slice(&pkt[..n]);
            Ok(n)
        } else {
            Ok(0)
        }
    }

    fn send_feature_report(&mut self, data: &[u8]) -> Result<()> {
        self.state
            .lock()
            .unwrap()
            .feature_writes
            .push(data.to_vec());
        Ok(())
    }

    fn get_feature_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        if let Some(pkt) = self.state.lock().unwrap().feature_read_queue.pop_front() {
            let n = pkt.len().min(buf.len());
            buf[..n].copy_from_slice(&pkt[..n]);
            Ok(n)
        } else {
            Ok(0)
        }
    }
}

/// In-memory HidTransport for multi-driver detection tests.
#[derive(Default)]
pub struct MockHidTransport {
    devices: Vec<HidDeviceInfo>,
    handles: HashMap<String, MockHidHandle>,
}

impl MockHidTransport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_device(&mut self, info: HidDeviceInfo, handle: MockHidHandle) {
        self.handles.insert(info.path.clone(), handle);
        self.devices.push(info);
    }
}

impl HidTransport for MockHidTransport {
    fn enumerate(&self) -> Result<Vec<HidDeviceInfo>> {
        Ok(self.devices.clone())
    }

    fn open_path(&self, path: &str) -> Result<Box<dyn HidDeviceHandle>> {
        self.handles
            .get(path)
            .cloned()
            .map(|h| Box::new(h) as Box<dyn HidDeviceHandle>)
            .ok_or_else(|| ControllerError::Hid(format!("mock device not found: {path}")))
    }
}
