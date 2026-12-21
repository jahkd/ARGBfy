//! Multi-transport abstractions (HID, HTTP, UDP, Serial, SMBus/I2C) and
//! deterministic in-memory mocks for protocol and driver unit tests.

use crate::controller::{ControllerError, Result};
use std::collections::{HashMap, VecDeque};
use std::ffi::CString;
use std::io::Write;
use std::net::UdpSocket;
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ============================================================================
// HID Transport
// ============================================================================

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

/// Production hidapi transport using Linux hidraw or Windows HID.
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

/// Shared state for a mock HID handle so unit tests can assert exact packet bytes.
#[derive(Debug, Default)]
pub struct MockHidState {
    pub writes: Vec<Vec<u8>>,
    pub feature_writes: Vec<Vec<u8>>,
    pub read_queue: VecDeque<Vec<u8>>,
    /// Reports already sitting in the input buffer; only non-blocking reads
    /// (timeout 0) return these, modelling stale data before a request.
    pub stale_queue: VecDeque<Vec<u8>>,
    pub feature_read_queue: VecDeque<Vec<u8>>,
}

/// Cloneable in-memory HID device handle for deterministic tests.
#[derive(Debug, Clone, Default)]
pub struct MockHidHandle {
    pub state: Arc<Mutex<MockHidState>>,
}

impl MockHidHandle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_read_response(&self, packet: Vec<u8>) {
        self.state.lock().unwrap().read_queue.push_back(packet);
    }

    pub fn push_stale_report(&self, packet: Vec<u8>) {
        self.state.lock().unwrap().stale_queue.push_back(packet);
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

    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        let mut st = self.state.lock().unwrap();
        let next = if timeout_ms == 0 {
            st.stale_queue.pop_front()
        } else {
            st.stale_queue
                .pop_front()
                .or_else(|| st.read_queue.pop_front())
        };
        if let Some(pkt) = next {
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
        let mut st = self.state.lock().unwrap();
        if let Some(pkt) = st.feature_read_queue.pop_front() {
            let n = pkt.len().min(buf.len());
            buf[..n].copy_from_slice(&pkt[..n]);
            Ok(n)
        } else {
            Ok(0)
        }
    }
}

/// In-memory mock HID transport holding pre-registered virtual devices.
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

// ============================================================================
// HTTP Transport (WLED, Twinkly)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

pub trait HttpTransport: Send + Sync {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse>;
    fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &serde_json::Value,
    ) -> Result<HttpResponse>;
    fn put_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &serde_json::Value,
    ) -> Result<HttpResponse>;
}

/// Production HTTP transport backed by ureq.
pub struct UreqHttpTransport {
    agent: ureq::Agent,
}

impl Default for UreqHttpTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqHttpTransport {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(2))
            .timeout(Duration::from_secs(3))
            .build();
        Self { agent }
    }
}

impl HttpTransport for UreqHttpTransport {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse> {
        let mut req = self.agent.get(url);
        for &(k, v) in headers {
            req = req.set(k, v);
        }
        let resp = req
            .call()
            .map_err(|e| ControllerError::Network(format!("GET {url}: {e}")))?;
        let status = resp.status();
        let body = resp
            .into_string()
            .map_err(|e| ControllerError::Network(format!("GET {url} body: {e}")))?;
        Ok(HttpResponse { status, body })
    }

    fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &serde_json::Value,
    ) -> Result<HttpResponse> {
        let mut req = self.agent.post(url);
        for &(k, v) in headers {
            req = req.set(k, v);
        }
        let resp = req
            .send_json(body.clone())
            .map_err(|e| ControllerError::Network(format!("POST {url}: {e}")))?;
        let status = resp.status();
        let text = resp
            .into_string()
            .map_err(|e| ControllerError::Network(format!("POST {url} body: {e}")))?;
        Ok(HttpResponse { status, body: text })
    }

    fn put_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &serde_json::Value,
    ) -> Result<HttpResponse> {
        let mut req = self.agent.put(url);
        for &(k, v) in headers {
            req = req.set(k, v);
        }
        let resp = req
            .send_json(body.clone())
            .map_err(|e| ControllerError::Network(format!("PUT {url}: {e}")))?;
        let status = resp.status();
        let text = resp
            .into_string()
            .map_err(|e| ControllerError::Network(format!("PUT {url} body: {e}")))?;
        Ok(HttpResponse { status, body: text })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordedHttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<serde_json::Value>,
}

#[derive(Debug, Default)]
pub struct MockHttpState {
    pub requests: Vec<RecordedHttpRequest>,
    pub responses: VecDeque<HttpResponse>,
}

#[derive(Debug, Clone, Default)]
pub struct MockHttpTransport {
    pub state: Arc<Mutex<MockHttpState>>,
}

impl MockHttpTransport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_response(&self, status: u16, body: impl Into<String>) {
        self.state
            .lock()
            .unwrap()
            .responses
            .push_back(HttpResponse {
                status,
                body: body.into(),
            });
    }

    pub fn recorded_requests(&self) -> Vec<RecordedHttpRequest> {
        self.state.lock().unwrap().requests.clone()
    }
}

impl HttpTransport for MockHttpTransport {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse> {
        let mut st = self.state.lock().unwrap();
        st.requests.push(RecordedHttpRequest {
            method: "GET".to_string(),
            url: url.to_string(),
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
            body: None,
        });
        st.responses
            .pop_front()
            .ok_or_else(|| ControllerError::Network(format!("no mock HTTP response for GET {url}")))
    }

    fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &serde_json::Value,
    ) -> Result<HttpResponse> {
        let mut st = self.state.lock().unwrap();
        st.requests.push(RecordedHttpRequest {
            method: "POST".to_string(),
            url: url.to_string(),
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
            body: Some(body.clone()),
        });
        Ok(st.responses.pop_front().unwrap_or(HttpResponse {
            status: 200,
            body: "{}".to_string(),
        }))
    }

    fn put_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &serde_json::Value,
    ) -> Result<HttpResponse> {
        let mut st = self.state.lock().unwrap();
        st.requests.push(RecordedHttpRequest {
            method: "PUT".to_string(),
            url: url.to_string(),
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
            body: Some(body.clone()),
        });
        st.responses
            .pop_front()
            .ok_or_else(|| ControllerError::Network(format!("no mock HTTP response for PUT {url}")))
    }
}

// ============================================================================
// UDP Transport (E1.31, DDP, Art-Net, Govee LAN, WiZ, Twinkly Realtime)
// ============================================================================

pub trait UdpTransport: Send + Sync {
    fn send_to(&self, addr: &str, payload: &[u8]) -> Result<usize>;
    fn send_and_recv(&self, addr: &str, payload: &[u8], timeout_ms: u64) -> Result<Vec<u8>>;
}

/// Production UDP transport backed by std::net::UdpSocket.
#[derive(Default)]
pub struct StdUdpTransport;

impl StdUdpTransport {
    pub fn new() -> Self {
        Self
    }
}

impl UdpTransport for StdUdpTransport {
    fn send_to(&self, addr: &str, payload: &[u8]) -> Result<usize> {
        let sock = UdpSocket::bind("0.0.0.0:0")
            .map_err(|e| ControllerError::Network(format!("UDP bind failed: {e}")))?;
        sock.send_to(payload, addr)
            .map_err(|e| ControllerError::Network(format!("UDP send to {addr}: {e}")))
    }

    fn send_and_recv(&self, addr: &str, payload: &[u8], timeout_ms: u64) -> Result<Vec<u8>> {
        let sock = UdpSocket::bind("0.0.0.0:0")
            .map_err(|e| ControllerError::Network(format!("UDP bind failed: {e}")))?;
        sock.set_read_timeout(Some(Duration::from_millis(timeout_ms)))
            .map_err(|e| ControllerError::Network(format!("UDP timeout: {e}")))?;
        sock.send_to(payload, addr)
            .map_err(|e| ControllerError::Network(format!("UDP send to {addr}: {e}")))?;
        let mut buf = vec![0u8; 2048];
        let (n, _) = sock
            .recv_from(&mut buf)
            .map_err(|e| ControllerError::Network(format!("UDP recv from {addr}: {e}")))?;
        buf.truncate(n);
        Ok(buf)
    }
}

#[derive(Debug, Default)]
pub struct MockUdpState {
    pub sent: Vec<(String, Vec<u8>)>,
    pub recv_queue: VecDeque<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
pub struct MockUdpTransport {
    pub state: Arc<Mutex<MockUdpState>>,
}

impl MockUdpTransport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_recv(&self, payload: Vec<u8>) {
        self.state.lock().unwrap().recv_queue.push_back(payload);
    }

    pub fn recorded_packets(&self) -> Vec<(String, Vec<u8>)> {
        self.state.lock().unwrap().sent.clone()
    }
}

impl UdpTransport for MockUdpTransport {
    fn send_to(&self, addr: &str, payload: &[u8]) -> Result<usize> {
        self.state
            .lock()
            .unwrap()
            .sent
            .push((addr.to_string(), payload.to_vec()));
        Ok(payload.len())
    }

    fn send_and_recv(&self, addr: &str, payload: &[u8], _timeout_ms: u64) -> Result<Vec<u8>> {
        let mut st = self.state.lock().unwrap();
        st.sent.push((addr.to_string(), payload.to_vec()));
        st.recv_queue
            .pop_front()
            .ok_or_else(|| ControllerError::Network(format!("no mock UDP reply from {addr}")))
    }
}

// ============================================================================
// Serial Transport (Adalight, TPM2)
// ============================================================================

pub trait SerialPortHandle: Send {
    fn write_all(&mut self, data: &[u8]) -> Result<()>;
}

pub trait SerialTransport: Send + Sync {
    fn open(&self, port: &str, baud_rate: u32) -> Result<Box<dyn SerialPortHandle>>;
}

/// Production OS serial transport (pure Rust termios on Linux, file handle on Windows).
#[derive(Default)]
pub struct OsSerialTransport;

impl OsSerialTransport {
    pub fn new() -> Self {
        Self
    }
}

struct FileSerialHandle {
    file: std::fs::File,
}

impl SerialPortHandle for FileSerialHandle {
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
        self.file
            .write_all(data)
            .map_err(|e| ControllerError::Serial(format!("serial write: {e}")))?;
        self.file
            .flush()
            .map_err(|e| ControllerError::Serial(format!("serial flush: {e}")))
    }
}

#[cfg(target_os = "linux")]
fn configure_linux_serial(file: &std::fs::File, baud_rate: u32) -> Result<()> {
    use std::os::unix::io::AsRawFd;
    let fd = file.as_raw_fd();
    let speed = match baud_rate {
        9_600 => libc::B9600,
        19_200 => libc::B19200,
        38_400 => libc::B38400,
        57_600 => libc::B57600,
        115_200 => libc::B115200,
        230_400 => libc::B230400,
        460_800 => libc::B460800,
        500_000 => libc::B500000,
        921_600 => libc::B921600,
        1_000_000 => libc::B1000000,
        _ => libc::B115200,
    };
    let mut tio: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(fd, &mut tio) } != 0 {
        return Err(ControllerError::Serial(format!(
            "tcgetattr failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    unsafe {
        libc::cfmakeraw(&mut tio);
        libc::cfsetispeed(&mut tio, speed);
        libc::cfsetospeed(&mut tio, speed);
    }
    tio.c_cflag |= libc::CREAD | libc::CLOCAL;
    if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &tio) } != 0 {
        return Err(ControllerError::Serial(format!(
            "tcsetattr failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    Ok(())
}

impl SerialTransport for OsSerialTransport {
    fn open(&self, port: &str, baud_rate: u32) -> Result<Box<dyn SerialPortHandle>> {
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true).write(true);
        // Without O_NONBLOCK, open() on a tty whose termios lacks CLOCAL blocks
        // until DCD is asserted, which hung detection on some USB adapters.
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
        }
        let file = opts
            .open(port)
            .map_err(|e| ControllerError::Serial(format!("open '{port}': {e}")))?;
        #[cfg(target_os = "linux")]
        {
            configure_linux_serial(&file, baud_rate)?;
            use std::os::unix::io::AsRawFd;
            let fd = file.as_raw_fd();
            // Back to blocking writes once CLOCAL is set.
            unsafe {
                let flags = libc::fcntl(fd, libc::F_GETFL);
                if flags >= 0 {
                    libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK);
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = baud_rate;
        Ok(Box::new(FileSerialHandle { file }))
    }
}

#[derive(Debug, Clone, Default)]
pub struct MockSerialHandle {
    pub writes: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl MockSerialHandle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn recorded_writes(&self) -> Vec<Vec<u8>> {
        self.writes.lock().unwrap().clone()
    }
}

impl SerialPortHandle for MockSerialHandle {
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
        self.writes.lock().unwrap().push(data.to_vec());
        Ok(())
    }
}

#[derive(Default)]
pub struct MockSerialTransport {
    ports: HashMap<String, MockSerialHandle>,
}

impl MockSerialTransport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_port(&mut self, port: impl Into<String>, handle: MockSerialHandle) {
        self.ports.insert(port.into(), handle);
    }
}

impl SerialTransport for MockSerialTransport {
    fn open(&self, port: &str, _baud_rate: u32) -> Result<Box<dyn SerialPortHandle>> {
        self.ports
            .get(port)
            .cloned()
            .map(|h| Box::new(h) as Box<dyn SerialPortHandle>)
            .ok_or_else(|| ControllerError::Serial(format!("mock serial port not found: {port}")))
    }
}

// ============================================================================
// SMBus / I2C Transport (DRAM, Motherboards, GPUs)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmbusBusInfo {
    pub bus_id: u32,
    pub name: String,
    pub pci_vendor: u16,
    pub pci_device: u16,
    pub pci_subvendor: u16,
    pub pci_subdevice: u16,
}

pub trait SmbusBus: Send {
    fn info(&self) -> &SmbusBusInfo;
    fn read_byte_data(&mut self, addr: u8, reg: u8) -> Result<u8>;
    fn read_word_data(&mut self, addr: u8, reg: u8) -> Result<u16>;
    fn write_byte_data(&mut self, addr: u8, reg: u8, val: u8) -> Result<()>;
    fn write_word_data(&mut self, addr: u8, reg: u8, val: u16) -> Result<()>;
    fn write_block_data(&mut self, addr: u8, reg: u8, data: &[u8]) -> Result<()>;
    fn write_i2c_block_data(&mut self, addr: u8, reg: u8, data: &[u8]) -> Result<()>;
    fn write_quick(&mut self, addr: u8, read_write: u8) -> Result<()>;
}

pub trait SmbusTransport: Send + Sync {
    fn enumerate_buses(&self) -> Result<Vec<SmbusBusInfo>>;
    fn open_bus(&self, bus_id: u32) -> Result<Box<dyn SmbusBus>>;
}

/// Production Linux /dev/i2c-* SMBus transport using pure-Rust ioctl.
/// Returns no buses on non-Linux platforms.
#[derive(Default)]
pub struct LinuxI2cSmbusTransport;

impl LinuxI2cSmbusTransport {
    pub fn new() -> Self {
        Self
    }
}

#[cfg(target_os = "linux")]
mod linux_i2c {
    use super::*;
    use std::os::unix::io::AsRawFd;
    use std::path::Path;

    const I2C_SLAVE: libc::Ioctl = 0x0703;
    const I2C_SMBUS: libc::Ioctl = 0x0720;

    const I2C_SMBUS_READ: u8 = 1;
    const I2C_SMBUS_WRITE: u8 = 0;

    const I2C_SMBUS_QUICK: u32 = 0;
    const I2C_SMBUS_BYTE_DATA: u32 = 2;
    const I2C_SMBUS_WORD_DATA: u32 = 3;
    const I2C_SMBUS_BLOCK_DATA: u32 = 5;
    const I2C_SMBUS_I2C_BLOCK_DATA: u32 = 8;

    #[repr(C)]
    union I2cSmbusData {
        byte: u8,
        word: u16,
        block: [u8; 34],
    }

    #[repr(C)]
    struct I2cSmbusIoctlData {
        read_write: u8,
        command: u8,
        size: u32,
        data: *mut I2cSmbusData,
    }

    fn read_hex_u16(path: &Path) -> u16 {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| u16::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok())
            .unwrap_or(0)
    }

    pub fn enumerate() -> Result<Vec<SmbusBusInfo>> {
        let mut buses = Vec::new();
        let entries = match std::fs::read_dir("/sys/bus/i2c/devices") {
            Ok(e) => e,
            Err(_) => return Ok(buses),
        };
        for entry in entries.flatten() {
            let fname = entry.file_name();
            let s = fname.to_string_lossy();
            let Some(id_str) = s.strip_prefix("i2c-") else {
                continue;
            };
            let Ok(bus_id) = id_str.parse::<u32>() else {
                continue;
            };
            let dir = entry.path();
            let name = std::fs::read_to_string(dir.join("name"))
                .unwrap_or_default()
                .trim()
                .to_string();
            let dev_dir = dir.join("device");
            let pci_vendor = read_hex_u16(&dev_dir.join("vendor"));
            let pci_device = read_hex_u16(&dev_dir.join("device"));
            let pci_subvendor = read_hex_u16(&dev_dir.join("subsystem_vendor"));
            let pci_subdevice = read_hex_u16(&dev_dir.join("subsystem_device"));
            buses.push(SmbusBusInfo {
                bus_id,
                name,
                pci_vendor,
                pci_device,
                pci_subvendor,
                pci_subdevice,
            });
        }
        buses.sort_by_key(|b| b.bus_id);
        Ok(buses)
    }

    pub struct LinuxI2cBus {
        info: SmbusBusInfo,
        file: std::fs::File,
    }

    impl LinuxI2cBus {
        pub fn open(info: SmbusBusInfo) -> Result<Self> {
            let path = format!("/dev/i2c-{}", info.bus_id);
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .map_err(|e| ControllerError::Smbus(format!("open '{path}': {e}")))?;
            Ok(Self { info, file })
        }

        fn set_slave(&self, addr: u8) -> Result<()> {
            let rc =
                unsafe { libc::ioctl(self.file.as_raw_fd(), I2C_SLAVE, addr as libc::c_ulong) };
            if rc < 0 {
                return Err(ControllerError::Smbus(format!(
                    "I2C_SLAVE 0x{addr:02x}: {}",
                    std::io::Error::last_os_error()
                )));
            }
            Ok(())
        }

        fn smbus_ioctl(
            &self,
            addr: u8,
            read_write: u8,
            command: u8,
            size: u32,
            data: *mut I2cSmbusData,
        ) -> Result<()> {
            self.set_slave(addr)?;
            let mut args = I2cSmbusIoctlData {
                read_write,
                command,
                size,
                data,
            };
            let rc = unsafe { libc::ioctl(self.file.as_raw_fd(), I2C_SMBUS, &mut args) };
            if rc < 0 {
                return Err(ControllerError::Smbus(format!(
                    "I2C_SMBUS addr=0x{addr:02x} cmd=0x{command:02x}: {}",
                    std::io::Error::last_os_error()
                )));
            }
            Ok(())
        }
    }

    impl SmbusBus for LinuxI2cBus {
        fn info(&self) -> &SmbusBusInfo {
            &self.info
        }

        fn read_byte_data(&mut self, addr: u8, reg: u8) -> Result<u8> {
            let mut data = I2cSmbusData { byte: 0 };
            self.smbus_ioctl(addr, I2C_SMBUS_READ, reg, I2C_SMBUS_BYTE_DATA, &mut data)?;
            Ok(unsafe { data.byte })
        }

        fn read_word_data(&mut self, addr: u8, reg: u8) -> Result<u16> {
            let mut data = I2cSmbusData { word: 0 };
            self.smbus_ioctl(addr, I2C_SMBUS_READ, reg, I2C_SMBUS_WORD_DATA, &mut data)?;
            Ok(unsafe { data.word })
        }

        fn write_byte_data(&mut self, addr: u8, reg: u8, val: u8) -> Result<()> {
            let mut data = I2cSmbusData { byte: val };
            self.smbus_ioctl(addr, I2C_SMBUS_WRITE, reg, I2C_SMBUS_BYTE_DATA, &mut data)
        }

        fn write_word_data(&mut self, addr: u8, reg: u8, val: u16) -> Result<()> {
            let mut data = I2cSmbusData { word: val };
            self.smbus_ioctl(addr, I2C_SMBUS_WRITE, reg, I2C_SMBUS_WORD_DATA, &mut data)
        }

        fn write_block_data(&mut self, addr: u8, reg: u8, bytes: &[u8]) -> Result<()> {
            let len = bytes.len().min(32);
            let mut block = [0u8; 34];
            block[0] = len as u8;
            block[1..1 + len].copy_from_slice(&bytes[..len]);
            let mut data = I2cSmbusData { block };
            self.smbus_ioctl(addr, I2C_SMBUS_WRITE, reg, I2C_SMBUS_BLOCK_DATA, &mut data)
        }

        fn write_i2c_block_data(&mut self, addr: u8, reg: u8, bytes: &[u8]) -> Result<()> {
            let len = bytes.len().min(32);
            let mut block = [0u8; 34];
            block[0] = len as u8;
            block[1..1 + len].copy_from_slice(&bytes[..len]);
            let mut data = I2cSmbusData { block };
            self.smbus_ioctl(
                addr,
                I2C_SMBUS_WRITE,
                reg,
                I2C_SMBUS_I2C_BLOCK_DATA,
                &mut data,
            )
        }

        fn write_quick(&mut self, addr: u8, read_write: u8) -> Result<()> {
            self.smbus_ioctl(addr, read_write, 0, I2C_SMBUS_QUICK, std::ptr::null_mut())
        }
    }
}

impl SmbusTransport for LinuxI2cSmbusTransport {
    fn enumerate_buses(&self) -> Result<Vec<SmbusBusInfo>> {
        #[cfg(target_os = "linux")]
        {
            linux_i2c::enumerate()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Ok(Vec::new())
        }
    }

    fn open_bus(&self, bus_id: u32) -> Result<Box<dyn SmbusBus>> {
        #[cfg(target_os = "linux")]
        {
            let buses = linux_i2c::enumerate()?;
            let info = buses
                .into_iter()
                .find(|b| b.bus_id == bus_id)
                .ok_or_else(|| ControllerError::Smbus(format!("i2c bus {bus_id} not found")))?;
            Ok(Box::new(linux_i2c::LinuxI2cBus::open(info)?))
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(ControllerError::Smbus(format!(
                "Linux /dev/i2c-{bus_id} unavailable on this platform"
            )))
        }
    }
}

/// Recorded SMBus transaction for deterministic unit testing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SmbusOp {
    ReadByte { addr: u8, reg: u8 },
    ReadWord { addr: u8, reg: u8 },
    WriteByte { addr: u8, reg: u8, val: u8 },
    WriteWord { addr: u8, reg: u8, val: u16 },
    WriteBlock { addr: u8, reg: u8, data: Vec<u8> },
    WriteI2cBlock { addr: u8, reg: u8, data: Vec<u8> },
    WriteQuick { addr: u8, read_write: u8 },
}

#[derive(Debug, Default)]
pub struct MockSmbusState {
    pub ops: Vec<SmbusOp>,
    pub present_addrs: HashMap<u8, bool>,
    pub bytes: HashMap<(u8, u8), u8>,
    pub words: HashMap<(u8, u8), u16>,
    /// ENE/Crucial 16-bit paged register map: (addr, reg16) -> byte
    pub paged_bytes: HashMap<(u8, u16), u8>,
    pub active_page: HashMap<u8, u16>,
}

#[derive(Debug, Clone)]
pub struct MockSmbusBus {
    info: SmbusBusInfo,
    pub state: Arc<Mutex<MockSmbusState>>,
}

impl MockSmbusBus {
    pub fn new(info: SmbusBusInfo) -> Self {
        Self {
            info,
            state: Arc::new(Mutex::new(MockSmbusState::default())),
        }
    }

    pub fn set_present(&self, addr: u8) {
        self.state.lock().unwrap().present_addrs.insert(addr, true);
    }

    pub fn set_byte(&self, addr: u8, reg: u8, val: u8) {
        let mut st = self.state.lock().unwrap();
        st.present_addrs.insert(addr, true);
        st.bytes.insert((addr, reg), val);
    }

    pub fn set_word(&self, addr: u8, reg: u8, val: u16) {
        let mut st = self.state.lock().unwrap();
        st.present_addrs.insert(addr, true);
        st.words.insert((addr, reg), val);
    }

    pub fn set_paged_bytes(&self, addr: u8, start_reg: u16, data: &[u8]) {
        let mut st = self.state.lock().unwrap();
        st.present_addrs.insert(addr, true);
        for (i, &b) in data.iter().enumerate() {
            st.paged_bytes.insert((addr, start_reg + i as u16), b);
        }
    }

    pub fn recorded_ops(&self) -> Vec<SmbusOp> {
        self.state.lock().unwrap().ops.clone()
    }
}

impl SmbusBus for MockSmbusBus {
    fn info(&self) -> &SmbusBusInfo {
        &self.info
    }

    fn read_byte_data(&mut self, addr: u8, reg: u8) -> Result<u8> {
        let mut st = self.state.lock().unwrap();
        st.ops.push(SmbusOp::ReadByte { addr, reg });
        if !st.present_addrs.get(&addr).copied().unwrap_or(false) {
            return Err(ControllerError::Smbus(format!("no device at 0x{addr:02x}")));
        }
        if reg == 0x81 {
            if let Some(&reg16) = st.active_page.get(&addr) {
                if let Some(&val) = st.paged_bytes.get(&(addr, reg16)) {
                    return Ok(val);
                }
            }
        }
        st.bytes
            .get(&(addr, reg))
            .copied()
            .ok_or_else(|| ControllerError::Smbus(format!("no byte at 0x{addr:02x}:0x{reg:02x}")))
    }

    fn read_word_data(&mut self, addr: u8, reg: u8) -> Result<u16> {
        let mut st = self.state.lock().unwrap();
        st.ops.push(SmbusOp::ReadWord { addr, reg });
        if !st.present_addrs.get(&addr).copied().unwrap_or(false) {
            return Err(ControllerError::Smbus(format!("no device at 0x{addr:02x}")));
        }
        if let Some(&w) = st.words.get(&(addr, reg)) {
            return Ok(w);
        }
        if let Some(&b) = st.bytes.get(&(addr, reg)) {
            return Ok((b as u16) << 8);
        }
        Err(ControllerError::Smbus(format!(
            "no word at 0x{addr:02x}:0x{reg:02x}"
        )))
    }

    fn write_byte_data(&mut self, addr: u8, reg: u8, val: u8) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.ops.push(SmbusOp::WriteByte { addr, reg, val });
        if !st.present_addrs.get(&addr).copied().unwrap_or(false) {
            return Err(ControllerError::Smbus(format!("no device at 0x{addr:02x}")));
        }
        if reg == 0x01 {
            if let Some(&reg16) = st.active_page.get(&addr) {
                st.paged_bytes.insert((addr, reg16), val);
            }
        }
        st.bytes.insert((addr, reg), val);
        Ok(())
    }

    fn write_word_data(&mut self, addr: u8, reg: u8, val: u16) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.ops.push(SmbusOp::WriteWord { addr, reg, val });
        if !st.present_addrs.get(&addr).copied().unwrap_or(false) {
            return Err(ControllerError::Smbus(format!("no device at 0x{addr:02x}")));
        }
        if reg == 0x00 {
            st.active_page.insert(addr, val.swap_bytes());
        }
        st.words.insert((addr, reg), val);
        Ok(())
    }

    fn write_block_data(&mut self, addr: u8, reg: u8, data: &[u8]) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.ops.push(SmbusOp::WriteBlock {
            addr,
            reg,
            data: data.to_vec(),
        });
        if !st.present_addrs.get(&addr).copied().unwrap_or(false) {
            return Err(ControllerError::Smbus(format!("no device at 0x{addr:02x}")));
        }
        if reg == 0x03 {
            if let Some(&reg16) = st.active_page.get(&addr) {
                for (i, &b) in data.iter().enumerate() {
                    st.paged_bytes.insert((addr, reg16 + i as u16), b);
                }
            }
        }
        Ok(())
    }

    fn write_i2c_block_data(&mut self, addr: u8, reg: u8, data: &[u8]) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.ops.push(SmbusOp::WriteI2cBlock {
            addr,
            reg,
            data: data.to_vec(),
        });
        if !st.present_addrs.get(&addr).copied().unwrap_or(false) {
            return Err(ControllerError::Smbus(format!("no device at 0x{addr:02x}")));
        }
        Ok(())
    }

    fn write_quick(&mut self, addr: u8, read_write: u8) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.ops.push(SmbusOp::WriteQuick { addr, read_write });
        if st.present_addrs.get(&addr).copied().unwrap_or(false) {
            Ok(())
        } else {
            Err(ControllerError::Smbus(format!("no device at 0x{addr:02x}")))
        }
    }
}

#[derive(Default)]
pub struct MockSmbusTransport {
    buses: Vec<SmbusBusInfo>,
    handles: HashMap<u32, MockSmbusBus>,
}

impl MockSmbusTransport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_bus(&mut self, bus: MockSmbusBus) {
        let info = bus.info().clone();
        self.handles.insert(info.bus_id, bus);
        self.buses.push(info);
    }
}

impl SmbusTransport for MockSmbusTransport {
    fn enumerate_buses(&self) -> Result<Vec<SmbusBusInfo>> {
        Ok(self.buses.clone())
    }

    fn open_bus(&self, bus_id: u32) -> Result<Box<dyn SmbusBus>> {
        self.handles
            .get(&bus_id)
            .cloned()
            .map(|b| Box::new(b) as Box<dyn SmbusBus>)
            .ok_or_else(|| ControllerError::Smbus(format!("mock i2c bus {bus_id} not found")))
    }
}

// ---------------------------------------------------------------------------
// TCP transport (Yeelight, TP-Link Kasa, Home Assistant MQTT, OpenRGB SDK)
// ---------------------------------------------------------------------------

pub trait TcpStreamHandle: Send {
    fn write_all(&mut self, data: &[u8]) -> Result<()>;
    fn read(&mut self, buf: &mut [u8]) -> Result<usize>;
    fn read_exact(&mut self, buf: &mut [u8]) -> Result<()> {
        let mut offset = 0;
        while offset < buf.len() {
            let n = self.read(&mut buf[offset..])?;
            if n == 0 {
                return Err(ControllerError::Network(
                    "unexpected EOF on TCP stream".into(),
                ));
            }
            offset += n;
        }
        Ok(())
    }
}

pub trait TcpTransport: Send + Sync {
    fn connect(&self, addr: &str, timeout_ms: u64) -> Result<Box<dyn TcpStreamHandle>>;
}

#[derive(Default)]
pub struct StdTcpTransport;

impl StdTcpTransport {
    pub fn new() -> Self {
        Self
    }
}

struct StdTcpHandle {
    stream: std::net::TcpStream,
}

impl TcpStreamHandle for StdTcpHandle {
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
        use std::io::Write;
        self.stream
            .write_all(data)
            .map_err(|e| ControllerError::Network(format!("TCP write failed: {e}")))
    }

    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        use std::io::Read;
        self.stream
            .read(buf)
            .map_err(|e| ControllerError::Network(format!("TCP read failed: {e}")))
    }
}

impl TcpTransport for StdTcpTransport {
    fn connect(&self, addr: &str, timeout_ms: u64) -> Result<Box<dyn TcpStreamHandle>> {
        use std::net::ToSocketAddrs;
        let timeout = std::time::Duration::from_millis(timeout_ms.max(100));
        let sock_addr = addr
            .to_socket_addrs()
            .map_err(|e| ControllerError::Network(format!("resolve {addr}: {e}")))?
            .next()
            .ok_or_else(|| ControllerError::Network(format!("no socket addresses for {addr}")))?;
        let stream = std::net::TcpStream::connect_timeout(&sock_addr, timeout)
            .map_err(|e| ControllerError::Network(format!("TCP connect {addr}: {e}")))?;
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));
        Ok(Box::new(StdTcpHandle { stream }))
    }
}

#[derive(Debug, Default)]
pub struct MockTcpState {
    pub writes: Vec<Vec<u8>>,
    pub read_queue: VecDeque<Vec<u8>>,
    pub connected_addrs: Vec<String>,
}

#[derive(Clone, Default)]
pub struct MockTcpStream {
    state: Arc<Mutex<MockTcpState>>,
    pending: Vec<u8>,
}

impl MockTcpStream {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_read_bytes(&self, bytes: Vec<u8>) {
        self.state.lock().unwrap().read_queue.push_back(bytes);
    }

    pub fn written_packets(&self) -> Vec<Vec<u8>> {
        self.state.lock().unwrap().writes.clone()
    }

    pub fn written_bytes(&self) -> Vec<u8> {
        self.state
            .lock()
            .unwrap()
            .writes
            .iter()
            .flat_map(|v| v.iter().copied())
            .collect()
    }
}

impl TcpStreamHandle for MockTcpStream {
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
        self.state.lock().unwrap().writes.push(data.to_vec());
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        if self.pending.is_empty() {
            if let Some(next) = self.state.lock().unwrap().read_queue.pop_front() {
                self.pending = next;
            } else {
                return Ok(0);
            }
        }
        let n = buf.len().min(self.pending.len());
        buf[..n].copy_from_slice(&self.pending[..n]);
        self.pending.drain(..n);
        Ok(n)
    }
}

#[derive(Clone, Default)]
pub struct MockTcpTransport {
    streams: Arc<Mutex<HashMap<String, MockTcpStream>>>,
}

impl MockTcpTransport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_endpoint(&self, addr: impl Into<String>, stream: MockTcpStream) {
        self.streams.lock().unwrap().insert(addr.into(), stream);
    }
}

impl TcpTransport for MockTcpTransport {
    fn connect(&self, addr: &str, _timeout_ms: u64) -> Result<Box<dyn TcpStreamHandle>> {
        let streams = self.streams.lock().unwrap();
        let s = streams.get(addr).cloned().ok_or_else(|| {
            ControllerError::Network(format!("mock TCP endpoint {addr} not found"))
        })?;
        s.state
            .lock()
            .unwrap()
            .connected_addrs
            .push(addr.to_string());
        Ok(Box::new(s))
    }
}

// ---------------------------------------------------------------------------
// Sysfs LED class transport (Linux /sys/class/leds multicolor/RGB)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysfsLedDevice {
    pub name: String,
    pub path: String,
    pub max_brightness: u32,
    pub multi_index: Vec<String>,
}

pub trait SysfsTransport: Send + Sync {
    fn enumerate_leds(&self) -> Result<Vec<SysfsLedDevice>>;
    fn write_attr(&self, device_path: &str, attr: &str, value: &str) -> Result<()>;
    /// Whether the LED's attributes can be written right now (permission check
    /// without changing anything). Used by the daemon's hotplug watcher.
    fn is_writable(&self, _device_path: &str) -> bool {
        true
    }
}

#[derive(Default)]
pub struct LinuxSysfsTransport;

impl LinuxSysfsTransport {
    pub fn new() -> Self {
        Self
    }
}

impl SysfsTransport for LinuxSysfsTransport {
    fn is_writable(&self, device_path: &str) -> bool {
        // Opening for write without writing does not change the LED.
        std::fs::OpenOptions::new()
            .write(true)
            .open(std::path::Path::new(device_path).join("brightness"))
            .is_ok()
    }

    fn enumerate_leds(&self) -> Result<Vec<SysfsLedDevice>> {
        #[cfg(target_os = "linux")]
        {
            let mut found = Vec::new();
            let Ok(entries) = std::fs::read_dir("/sys/class/leds") else {
                return Ok(found);
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let multi_index_path = path.join("multi_index");
                if !multi_index_path.exists() {
                    continue;
                }
                let Ok(index_raw) = std::fs::read_to_string(&multi_index_path) else {
                    continue;
                };
                let multi_index: Vec<String> = index_raw
                    .split_whitespace()
                    .map(|s| s.to_ascii_lowercase())
                    .collect();
                if !(multi_index.iter().any(|c| c == "red")
                    && multi_index.iter().any(|c| c == "green")
                    && multi_index.iter().any(|c| c == "blue"))
                {
                    continue;
                }
                let max_brightness = std::fs::read_to_string(path.join("max_brightness"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .unwrap_or(255)
                    .max(1);
                found.push(SysfsLedDevice {
                    name: entry.file_name().to_string_lossy().to_string(),
                    path: path.to_string_lossy().to_string(),
                    max_brightness,
                    multi_index,
                });
            }
            found.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(found)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Ok(Vec::new())
        }
    }

    fn write_attr(&self, device_path: &str, attr: &str, value: &str) -> Result<()> {
        let p = std::path::Path::new(device_path).join(attr);
        std::fs::write(&p, value).map_err(ControllerError::Io)
    }
}

#[derive(Debug, Default)]
pub struct MockSysfsState {
    pub devices: Vec<SysfsLedDevice>,
    pub writes: Vec<(String, String, String)>,
}

#[derive(Clone, Default)]
pub struct MockSysfsTransport {
    state: Arc<Mutex<MockSysfsState>>,
}

impl MockSysfsTransport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_device(&self, dev: SysfsLedDevice) {
        self.state.lock().unwrap().devices.push(dev);
    }

    pub fn recorded_writes(&self) -> Vec<(String, String, String)> {
        self.state.lock().unwrap().writes.clone()
    }
}

impl SysfsTransport for MockSysfsTransport {
    fn enumerate_leds(&self) -> Result<Vec<SysfsLedDevice>> {
        Ok(self.state.lock().unwrap().devices.clone())
    }

    fn write_attr(&self, device_path: &str, attr: &str, value: &str) -> Result<()> {
        self.state.lock().unwrap().writes.push((
            device_path.to_string(),
            attr.to_string(),
            value.to_string(),
        ));
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Windows PawnIO SMBus transport (no WinRing0, pure Win32 FFI)
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
mod windows_pawnio {
    use super::*;
    use std::ffi::c_void;

    type Handle = *mut c_void;
    const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const OPEN_EXISTING: u32 = 3;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;

    // PawnIO device IOCTL: CTL_CODE(0x8000, 0x841, METHOD_BUFFERED, FILE_ANY_ACCESS)
    const IOCTL_PIO_EXECUTE_FN: u32 = 0x8000_2104;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *mut c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: Handle,
        ) -> Handle;

        fn DeviceIoControl(
            h_device: Handle,
            dw_io_control_code: u32,
            lp_in_buffer: *const c_void,
            n_in_buffer_size: u32,
            lp_out_buffer: *mut c_void,
            n_out_buffer_size: u32,
            lp_bytes_returned: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;

        fn CloseHandle(h_object: Handle) -> i32;
    }

    pub struct PawnIoBus {
        handle: Handle,
        info: SmbusBusInfo,
    }

    // SAFETY: Win32 file handles to \\.\PawnIO are thread-safe when serialized via &mut self.
    unsafe impl Send for PawnIoBus {}

    impl Drop for PawnIoBus {
        fn drop(&mut self) {
            if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.handle);
                }
            }
        }
    }

    impl PawnIoBus {
        fn execute(&self, fn_name: &str, inputs: &[u64], outputs: &mut [u64]) -> Result<()> {
            let mut in_buf = Vec::with_capacity(32 + inputs.len() * 8);
            let mut name_bytes = [0u8; 32];
            let raw = fn_name.as_bytes();
            let copy_len = raw.len().min(31);
            name_bytes[..copy_len].copy_from_slice(&raw[..copy_len]);
            in_buf.extend_from_slice(&name_bytes);
            for &v in inputs {
                in_buf.extend_from_slice(&v.to_le_bytes());
            }
            let mut out_bytes = vec![0u8; outputs.len() * 8];
            let mut returned: u32 = 0;
            let ok = unsafe {
                DeviceIoControl(
                    self.handle,
                    IOCTL_PIO_EXECUTE_FN,
                    in_buf.as_ptr() as *const c_void,
                    in_buf.len() as u32,
                    out_bytes.as_mut_ptr() as *mut c_void,
                    out_bytes.len() as u32,
                    &mut returned,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(ControllerError::Smbus(format!(
                    "PawnIO execute '{fn_name}' failed: {}",
                    std::io::Error::last_os_error()
                )));
            }
            let (chunks, _) = out_bytes.as_chunks::<8>();
            for (dst, chunk) in outputs.iter_mut().zip(chunks.iter()) {
                *dst = u64::from_le_bytes(*chunk);
            }
            Ok(())
        }
    }

    impl SmbusBus for PawnIoBus {
        fn info(&self) -> &SmbusBusInfo {
            &self.info
        }

        fn read_byte_data(&mut self, addr: u8, reg: u8) -> Result<u8> {
            let mut out = [0u64; 1];
            self.execute(
                "ioctl_smbus_xfer",
                &[addr as u64, 1, reg as u64, 2, 0],
                &mut out,
            )?;
            Ok((out[0] & 0xFF) as u8)
        }

        fn read_word_data(&mut self, addr: u8, reg: u8) -> Result<u16> {
            let mut out = [0u64; 1];
            self.execute(
                "ioctl_smbus_xfer",
                &[addr as u64, 1, reg as u64, 3, 0],
                &mut out,
            )?;
            Ok((out[0] & 0xFFFF) as u16)
        }

        fn write_byte_data(&mut self, addr: u8, reg: u8, val: u8) -> Result<()> {
            let mut out = [0u64; 1];
            self.execute(
                "ioctl_smbus_xfer",
                &[addr as u64, 0, reg as u64, 2, val as u64],
                &mut out,
            )
        }

        fn write_word_data(&mut self, addr: u8, reg: u8, val: u16) -> Result<()> {
            let mut out = [0u64; 1];
            self.execute(
                "ioctl_smbus_xfer",
                &[addr as u64, 0, reg as u64, 3, val as u64],
                &mut out,
            )
        }

        fn write_block_data(&mut self, addr: u8, reg: u8, data: &[u8]) -> Result<()> {
            let mut args = Vec::with_capacity(5 + data.len().min(32));
            args.extend_from_slice(&[addr as u64, 0, reg as u64, 5, data.len().min(32) as u64]);
            for &b in data.iter().take(32) {
                args.push(b as u64);
            }
            let mut out = [0u64; 1];
            self.execute("ioctl_smbus_xfer", &args, &mut out)
        }

        fn write_i2c_block_data(&mut self, addr: u8, reg: u8, data: &[u8]) -> Result<()> {
            let mut args = Vec::with_capacity(5 + data.len().min(32));
            args.extend_from_slice(&[addr as u64, 0, reg as u64, 8, data.len().min(32) as u64]);
            for &b in data.iter().take(32) {
                args.push(b as u64);
            }
            let mut out = [0u64; 1];
            self.execute("ioctl_smbus_xfer", &args, &mut out)
        }

        fn write_quick(&mut self, addr: u8, read_write: u8) -> Result<()> {
            let mut out = [0u64; 1];
            self.execute(
                "ioctl_smbus_xfer",
                &[addr as u64, read_write as u64, 0, 0, 0],
                &mut out,
            )
        }
    }

    pub fn open_pawnio_handle() -> Option<Handle> {
        let wide: Vec<u16> = "\\\\.\\PawnIO\0".encode_utf16().collect();
        let h = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(h)
        }
    }

    pub fn enumerate() -> Result<Vec<SmbusBusInfo>> {
        if let Some(h) = open_pawnio_handle() {
            unsafe {
                CloseHandle(h);
            }
            Ok(vec![SmbusBusInfo {
                bus_id: 0,
                name: "PawnIO SMBus (Windows)".into(),
                pci_vendor: 0,
                pci_device: 0,
                pci_subvendor: 0,
                pci_subdevice: 0,
            }])
        } else {
            Ok(Vec::new())
        }
    }

    pub fn open(bus_id: u32) -> Result<Box<dyn SmbusBus>> {
        let handle = open_pawnio_handle().ok_or_else(|| {
            ControllerError::Smbus(
                "PawnIO driver not available (install PawnIO to enable Windows SMBus)".into(),
            )
        })?;
        Ok(Box::new(PawnIoBus {
            handle,
            info: SmbusBusInfo {
                bus_id,
                name: "PawnIO SMBus (Windows)".into(),
                pci_vendor: 0,
                pci_device: 0,
                pci_subvendor: 0,
                pci_subdevice: 0,
            },
        }))
    }
}

/// Production Windows PawnIO SMBus transport (no WinRing0).
/// Returns no buses on non-Windows platforms.
#[derive(Default)]
pub struct WindowsPawnIoSmbusTransport;

impl WindowsPawnIoSmbusTransport {
    pub fn new() -> Self {
        Self
    }
}

impl SmbusTransport for WindowsPawnIoSmbusTransport {
    fn enumerate_buses(&self) -> Result<Vec<SmbusBusInfo>> {
        #[cfg(target_os = "windows")]
        {
            windows_pawnio::enumerate()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(Vec::new())
        }
    }

    fn open_bus(&self, bus_id: u32) -> Result<Box<dyn SmbusBus>> {
        #[cfg(target_os = "windows")]
        {
            windows_pawnio::open(bus_id)
        }
        #[cfg(not(target_os = "windows"))]
        {
            Err(ControllerError::Smbus(format!(
                "PawnIO SMBus bus {bus_id} is only available on Windows"
            )))
        }
    }
}

/// Returns the platform-appropriate SMBus transport (Linux /dev/i2c-* or Windows PawnIO).
pub fn default_smbus_transport() -> Box<dyn SmbusTransport> {
    #[cfg(target_os = "windows")]
    {
        Box::new(WindowsPawnIoSmbusTransport::new())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Box::new(LinuxI2cSmbusTransport::new())
    }
}
