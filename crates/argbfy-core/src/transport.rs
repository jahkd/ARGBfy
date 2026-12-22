//! Multi-transport abstractions (HID, HTTP, UDP, Serial, SMBus/I2C) and
//! deterministic in-memory mocks for protocol and driver unit tests.

use crate::controller::{ControllerError, Result};
use std::collections::{HashMap, VecDeque};
use std::ffi::CString;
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

    /// A cheap value that changes when the set of HID nodes or their permissions
    /// change. `None` means that the caller must enumerate each time.
    fn change_signature(&self) -> Option<u64> {
        None
    }
}

/// Hash the name, inode, device number, ctime and mode of each hidraw node.
/// This only calls `stat`. It does not open a node.
#[cfg(target_os = "linux")]
fn hidraw_signature(class_dir: &std::path::Path, dev_dir: &std::path::Path) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    use std::os::unix::fs::MetadataExt;
    let mut names: Vec<_> = std::fs::read_dir(class_dir)
        .ok()?
        .map(|e| e.map(|e| e.file_name()))
        .collect::<std::io::Result<_>>()
        .ok()?;
    names.sort();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for name in names {
        name.hash(&mut hasher);
        std::fs::metadata(dev_dir.join(&name))
            .ok()
            .map(|m| (m.ino(), m.rdev(), m.ctime(), m.ctime_nsec(), m.mode()))
            .hash(&mut hasher);
    }
    Some(hasher.finish())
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

    #[cfg(target_os = "linux")]
    fn change_signature(&self) -> Option<u64> {
        hidraw_signature(
            std::path::Path::new("/sys/class/hidraw"),
            std::path::Path::new("/dev"),
        )
    }
}

#[cfg(all(test, target_os = "linux"))]
mod signature_tests {
    use super::hidraw_signature;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn hidraw_signature_changes_with_nodes_and_permissions() {
        let root = std::env::temp_dir().join(format!("argbfy-sig-{}", std::process::id()));
        let (class, dev) = (root.join("class"), root.join("dev"));
        std::fs::create_dir_all(&class).unwrap();
        std::fs::create_dir_all(&dev).unwrap();
        assert_eq!(hidraw_signature(&root.join("absent"), &dev), None);

        std::fs::write(class.join("hidraw0"), "").unwrap();
        std::fs::write(dev.join("hidraw0"), "").unwrap();
        let first = hidraw_signature(&class, &dev).unwrap();
        assert_eq!(hidraw_signature(&class, &dev), Some(first));

        let mode = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(dev.join("hidraw0"), mode).unwrap();
        let after_mode = hidraw_signature(&class, &dev).unwrap();
        assert_ne!(after_mode, first);

        std::fs::write(class.join("hidraw1"), "").unwrap();
        assert_ne!(hidraw_signature(&class, &dev), Some(after_mode));
        let _ = std::fs::remove_dir_all(&root);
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

/// Scheme, host, and port of a URL. The path and the user information can hold an
/// API key, a token, or a password, so error text must not contain them.
pub fn url_origin(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("http", url));
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    format!("{scheme}://{host}")
}

/// Build error text without the request path. The Display text of a ureq error
/// repeats the full URL, so this function does not use it.
fn http_error(method: &str, url: &str, err: ureq::Error) -> ControllerError {
    use std::error::Error as _;
    let detail = match err {
        ureq::Error::Status(code, _) => format!("HTTP status {code}"),
        // The message of this kind can repeat a redirect URL.
        ureq::Error::Transport(t) if t.kind() == ureq::ErrorKind::InvalidUrl => {
            t.kind().to_string()
        }
        ureq::Error::Transport(t) => {
            let mut text = t.kind().to_string();
            if let Some(m) = t.message() {
                text.push_str(&format!(": {m}"));
            }
            if let Some(s) = t.source() {
                text.push_str(&format!(": {s}"));
            }
            text
        }
    };
    ControllerError::Network(format!("{method} {}: {detail}", url_origin(url)))
}

impl HttpTransport for UreqHttpTransport {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse> {
        let mut req = self.agent.get(url);
        for &(k, v) in headers {
            req = req.set(k, v);
        }
        let resp = req.call().map_err(|e| http_error("GET", url, e))?;
        let status = resp.status();
        let body = resp
            .into_string()
            .map_err(|e| ControllerError::Network(format!("GET {} body: {e}", url_origin(url))))?;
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
            .map_err(|e| http_error("POST", url, e))?;
        let status = resp.status();
        let text = resp
            .into_string()
            .map_err(|e| ControllerError::Network(format!("POST {} body: {e}", url_origin(url))))?;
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
            .map_err(|e| http_error("PUT", url, e))?;
        let status = resp.status();
        let text = resp
            .into_string()
            .map_err(|e| ControllerError::Network(format!("PUT {} body: {e}", url_origin(url))))?;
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

/// Production serial transport. It uses termios and works on Linux only.
#[derive(Default)]
pub struct OsSerialTransport;

impl OsSerialTransport {
    pub fn new() -> Self {
        Self
    }
}

#[cfg(target_os = "linux")]
mod linux_serial {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    use std::time::Instant;

    /// Extra time for one frame, on top of the time that the baud rate needs.
    const WRITE_GRACE: Duration = Duration::from_millis(500);

    pub(super) fn baud_constant(baud_rate: u32) -> Option<libc::speed_t> {
        Some(match baud_rate {
            9_600 => libc::B9600,
            19_200 => libc::B19200,
            38_400 => libc::B38400,
            57_600 => libc::B57600,
            115_200 => libc::B115200,
            230_400 => libc::B230400,
            460_800 => libc::B460800,
            500_000 => libc::B500000,
            576_000 => libc::B576000,
            921_600 => libc::B921600,
            1_000_000 => libc::B1000000,
            1_152_000 => libc::B1152000,
            1_500_000 => libc::B1500000,
            2_000_000 => libc::B2000000,
            2_500_000 => libc::B2500000,
            3_000_000 => libc::B3000000,
            3_500_000 => libc::B3500000,
            4_000_000 => libc::B4000000,
            _ => return None,
        })
    }

    /// Longest time that a write of `len` bytes can take. One byte needs 10 bits (8N1).
    pub(super) fn write_deadline(len: usize, baud_rate: u32) -> Duration {
        let bits = len as u64 * 10;
        Duration::from_micros(bits * 1_000_000 / u64::from(baud_rate.max(1))) + WRITE_GRACE
    }

    pub(super) struct TtyHandle {
        file: std::fs::File,
        baud_rate: u32,
    }

    impl TtyHandle {
        pub(super) fn open(port: &str, baud_rate: u32) -> Result<Self> {
            let speed = baud_constant(baud_rate).ok_or_else(|| {
                ControllerError::Serial(format!(
                    "baud rate {baud_rate} is not supported. Use a standard rate from 9600 to 4000000"
                ))
            })?;
            // O_NONBLOCK stays set. Without it, open() waits for the DCD signal on some
            // adapters, and a write to a device that does not read never returns.
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
                .open(port)
                .map_err(|e| ControllerError::Serial(format!("open '{port}': {e}")))?;
            configure(&file, speed)?;
            Ok(Self { file, baud_rate })
        }
    }

    fn configure(file: &std::fs::File, speed: libc::speed_t) -> Result<()> {
        let fd = file.as_raw_fd();
        let mut tio: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut tio) } != 0 {
            return Err(ControllerError::Serial(format!(
                "tcgetattr failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        let speed_ok = unsafe {
            libc::cfmakeraw(&mut tio);
            libc::cfsetispeed(&mut tio, speed) == 0 && libc::cfsetospeed(&mut tio, speed) == 0
        };
        if !speed_ok {
            return Err(ControllerError::Serial(format!(
                "cannot set the baud rate: {}",
                std::io::Error::last_os_error()
            )));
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

    impl SerialPortHandle for TtyHandle {
        fn write_all(&mut self, data: &[u8]) -> Result<()> {
            let fd = self.file.as_raw_fd();
            let limit = write_deadline(data.len(), self.baud_rate);
            let end = Instant::now() + limit;
            let mut rest = data;
            while !rest.is_empty() {
                match self.file.write(rest) {
                    Ok(n) if n > 0 => {
                        rest = &rest[n..];
                        continue;
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(ControllerError::Serial(format!("serial write: {e}"))),
                }
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    // Discard the partial frame, so that the next frame starts clean.
                    unsafe { libc::tcflush(fd, libc::TCOFLUSH) };
                    return Err(ControllerError::Serial(format!(
                        "the serial device did not accept data for {} ms",
                        limit.as_millis()
                    )));
                }
                let mut pfd = libc::pollfd {
                    fd,
                    events: libc::POLLOUT,
                    revents: 0,
                };
                let wait_ms = left.as_millis().clamp(1, 1_000) as libc::c_int;
                let rc = unsafe { libc::poll(&mut pfd, 1, wait_ms) };
                if rc < 0 {
                    let e = std::io::Error::last_os_error();
                    if e.kind() != std::io::ErrorKind::Interrupted {
                        return Err(ControllerError::Serial(format!("serial poll: {e}")));
                    }
                } else if rc > 0 && pfd.revents & (libc::POLLHUP | libc::POLLERR) != 0 {
                    return Err(ControllerError::Serial(
                        "the serial device disconnected".into(),
                    ));
                }
            }
            Ok(())
        }
    }
}

impl SerialTransport for OsSerialTransport {
    fn open(&self, port: &str, baud_rate: u32) -> Result<Box<dyn SerialPortHandle>> {
        #[cfg(target_os = "linux")]
        {
            Ok(Box::new(linux_serial::TtyHandle::open(port, baud_rate)?))
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(ControllerError::Serial(format!(
                "cannot open '{port}' at {baud_rate} baud. Serial LED strips are supported on Linux only"
            )))
        }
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

/// Error for a write to an SPD EEPROM address (0x50-0x57).
///
/// A write there can make a memory module or a monitor unusable, so each transport
/// calls this function before each write.
pub fn check_smbus_write_address(addr: u8) -> Result<()> {
    if (0x50..=0x57).contains(&addr) {
        return Err(ControllerError::Smbus(format!(
            "refused a write to SPD EEPROM address 0x{addr:02x}"
        )));
    }
    Ok(())
}

fn smbus_unsupported(op: &str) -> ControllerError {
    ControllerError::Smbus(format!("this bus does not support {op}"))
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

    /// Receives one byte without a register number.
    fn read_byte(&mut self, _addr: u8) -> Result<u8> {
        Err(smbus_unsupported("a single-byte read"))
    }
    /// Sends one byte without a register number.
    fn write_byte(&mut self, _addr: u8, _val: u8) -> Result<()> {
        Err(smbus_unsupported("a single-byte write"))
    }
    /// Reads up to 32 bytes that start at a register.
    fn read_i2c_block_data(&mut self, _addr: u8, _reg: u8, _len: usize) -> Result<Vec<u8>> {
        Err(smbus_unsupported("a block read"))
    }
    /// Reads bytes in one plain I2C message.
    fn raw_read(&mut self, _addr: u8, _len: usize) -> Result<Vec<u8>> {
        Err(smbus_unsupported("a plain I2C read"))
    }
    /// Sends bytes in one plain I2C message.
    fn raw_write(&mut self, _addr: u8, _data: &[u8]) -> Result<()> {
        Err(smbus_unsupported("a plain I2C write"))
    }
    /// Returns the SPD data of a memory slot (0-7) without a transfer on the bus.
    ///
    /// The data comes from the kernel ee1004 or spd5118 driver. `None` means that no
    /// such driver holds the module.
    fn spd_data(&mut self, _slot: u8) -> Option<Vec<u8>> {
        None
    }
}

pub trait SmbusTransport: Send + Sync {
    fn enumerate_buses(&self) -> Result<Vec<SmbusBusInfo>>;
    fn open_bus(&self, bus_id: u32) -> Result<Box<dyn SmbusBus>>;
}

/// Start of the names of the I2C adapters that can have an RGB controller.
///
/// The transport ignores all other adapters, for example monitor and touchpad buses.
/// The udev rules for SMBus use the same list.
pub const SMBUS_ADAPTER_NAMES: [&str; 5] = [
    "SMBus PIIX4",
    "SMBus I801",
    "NVIDIA i2c adapter",
    "AMDGPU DM i2c OEM bus",
    "AMDGPU i2c bit bus OEM 0x97",
];

/// Text of the error that SMBus functions return on other platforms.
pub const SMBUS_LINUX_ONLY: &str = "SMBus and I2C controllers are supported on Linux only";

/// Production Linux /dev/i2c-* SMBus transport using pure-Rust ioctl.
/// Other platforms have no SMBus support, and the transport returns an error there.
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
    use std::path::{Path, PathBuf};

    const I2C_SLAVE: libc::Ioctl = 0x0703;
    const I2C_RDWR: libc::Ioctl = 0x0707;
    const I2C_SMBUS: libc::Ioctl = 0x0720;

    const I2C_SMBUS_READ: u8 = 1;
    const I2C_SMBUS_WRITE: u8 = 0;

    const I2C_M_RD: u16 = 0x0001;

    const I2C_SMBUS_QUICK: u32 = 0;
    const I2C_SMBUS_BYTE: u32 = 1;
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

    #[repr(C)]
    struct I2cMsg {
        addr: u16,
        flags: u16,
        len: u16,
        buf: *mut u8,
    }

    #[repr(C)]
    struct I2cRdwrIoctlData {
        msgs: *mut I2cMsg,
        nmsgs: u32,
    }

    /// Finds the PCI device that owns an adapter. Some adapters are not direct
    /// children of the PCI device, for example the display buses of AMD cards.
    pub(super) fn pci_ancestor(adapter: &Path) -> Option<PathBuf> {
        let mut dir = std::fs::canonicalize(adapter).ok()?;
        loop {
            let is_pci = std::fs::read_link(dir.join("subsystem"))
                .is_ok_and(|link| link.file_name().is_some_and(|n| n == "pci"));
            if is_pci {
                return Some(dir);
            }
            if !dir.pop() {
                return None;
            }
        }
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
            if !SMBUS_ADAPTER_NAMES.iter().any(|n| name.starts_with(n)) {
                continue;
            }
            let dev_dir = pci_ancestor(&dir).unwrap_or_else(|| dir.join("device"));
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
            if read_write == I2C_SMBUS_WRITE {
                check_smbus_write_address(addr)?;
            }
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

        fn raw_transfer(&self, addr: u8, flags: u16, buf: &mut [u8]) -> Result<()> {
            // I2C_RDWR does not check for a kernel driver on the address. I2C_SLAVE does.
            self.set_slave(addr)?;
            let len = u16::try_from(buf.len())
                .map_err(|_| ControllerError::Smbus("the I2C message is too long".into()))?;
            let mut msg = I2cMsg {
                addr: u16::from(addr),
                flags,
                len,
                buf: buf.as_mut_ptr(),
            };
            let mut args = I2cRdwrIoctlData {
                msgs: &mut msg,
                nmsgs: 1,
            };
            let rc = unsafe { libc::ioctl(self.file.as_raw_fd(), I2C_RDWR, &mut args) };
            if rc < 0 {
                return Err(ControllerError::Smbus(format!(
                    "I2C_RDWR addr=0x{addr:02x}: {}",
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

        fn read_byte(&mut self, addr: u8) -> Result<u8> {
            let mut data = I2cSmbusData { byte: 0 };
            self.smbus_ioctl(addr, I2C_SMBUS_READ, 0, I2C_SMBUS_BYTE, &mut data)?;
            Ok(unsafe { data.byte })
        }

        fn write_byte(&mut self, addr: u8, val: u8) -> Result<()> {
            // For this transfer size, the command field holds the data byte.
            self.smbus_ioctl(
                addr,
                I2C_SMBUS_WRITE,
                val,
                I2C_SMBUS_BYTE,
                std::ptr::null_mut(),
            )
        }

        fn read_i2c_block_data(&mut self, addr: u8, reg: u8, len: usize) -> Result<Vec<u8>> {
            let mut block = [0u8; 34];
            block[0] = len.min(32) as u8;
            let mut data = I2cSmbusData { block };
            self.smbus_ioctl(
                addr,
                I2C_SMBUS_READ,
                reg,
                I2C_SMBUS_I2C_BLOCK_DATA,
                &mut data,
            )?;
            let block = unsafe { data.block };
            let got = usize::from(block[0]).min(32);
            Ok(block[1..1 + got].to_vec())
        }

        fn raw_read(&mut self, addr: u8, len: usize) -> Result<Vec<u8>> {
            let mut buf = vec![0u8; len];
            self.raw_transfer(addr, I2C_M_RD, &mut buf)?;
            Ok(buf)
        }

        fn raw_write(&mut self, addr: u8, data: &[u8]) -> Result<()> {
            check_smbus_write_address(addr)?;
            self.raw_transfer(addr, 0, &mut data.to_vec())
        }

        fn spd_data(&mut self, slot: u8) -> Option<Vec<u8>> {
            let bus = self.info.bus_id;
            let addr = 0x50 + (slot & 7);
            ["ee1004", "spd5118"].iter().find_map(|driver| {
                std::fs::read(format!(
                    "/sys/bus/i2c/drivers/{driver}/{bus}-{addr:04x}/eeprom"
                ))
                .ok()
            })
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
            Err(ControllerError::Smbus(SMBUS_LINUX_ONLY.into()))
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
                "cannot open bus {bus_id}. {SMBUS_LINUX_ONLY}"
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
    ReceiveByte { addr: u8 },
    SendByte { addr: u8, val: u8 },
    ReadI2cBlock { addr: u8, reg: u8, len: usize },
    RawRead { addr: u8, len: usize },
    RawWrite { addr: u8, data: Vec<u8> },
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
    /// Replies for transfers without a register number (single-byte and plain I2C reads).
    pub replies: HashMap<u8, VecDeque<Vec<u8>>>,
    /// Replies for block reads: (addr, reg) -> bytes
    pub blocks: HashMap<(u8, u8), Vec<u8>>,
    /// SPD data for each memory slot
    pub spd: HashMap<u8, Vec<u8>>,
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

    /// Adds a reply for the next plain read. A single-byte read takes one 1-byte reply.
    pub fn push_reply(&self, addr: u8, data: &[u8]) {
        let mut st = self.state.lock().unwrap();
        st.present_addrs.insert(addr, true);
        st.replies.entry(addr).or_default().push_back(data.to_vec());
    }

    pub fn set_block(&self, addr: u8, reg: u8, data: &[u8]) {
        let mut st = self.state.lock().unwrap();
        st.present_addrs.insert(addr, true);
        st.blocks.insert((addr, reg), data.to_vec());
    }

    pub fn set_spd(&self, slot: u8, data: Vec<u8>) {
        self.state.lock().unwrap().spd.insert(slot, data);
    }

    pub fn clear_ops(&self) {
        self.state.lock().unwrap().ops.clear();
    }

    /// The recorded transfers that change a device.
    pub fn recorded_writes(&self) -> Vec<SmbusOp> {
        self.recorded_ops()
            .into_iter()
            .filter(|op| {
                !matches!(
                    op,
                    SmbusOp::ReadByte { .. }
                        | SmbusOp::ReadWord { .. }
                        | SmbusOp::ReceiveByte { .. }
                        | SmbusOp::ReadI2cBlock { .. }
                        | SmbusOp::RawRead { .. }
                )
            })
            .collect()
    }

    fn reply(st: &mut MockSmbusState, addr: u8) -> Result<Vec<u8>> {
        st.replies
            .get_mut(&addr)
            .and_then(|q| q.pop_front())
            .ok_or_else(|| ControllerError::Smbus(format!("no reply from 0x{addr:02x}")))
    }

    fn require_present(st: &MockSmbusState, addr: u8) -> Result<()> {
        if st.present_addrs.get(&addr).copied().unwrap_or(false) {
            Ok(())
        } else {
            Err(ControllerError::Smbus(format!("no device at 0x{addr:02x}")))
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
        check_smbus_write_address(addr)?;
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
        check_smbus_write_address(addr)?;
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
        check_smbus_write_address(addr)?;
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
        check_smbus_write_address(addr)?;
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
        check_smbus_write_address(addr)?;
        let mut st = self.state.lock().unwrap();
        st.ops.push(SmbusOp::WriteQuick { addr, read_write });
        if st.present_addrs.get(&addr).copied().unwrap_or(false) {
            Ok(())
        } else {
            Err(ControllerError::Smbus(format!("no device at 0x{addr:02x}")))
        }
    }
    fn read_byte(&mut self, addr: u8) -> Result<u8> {
        let mut st = self.state.lock().unwrap();
        st.ops.push(SmbusOp::ReceiveByte { addr });
        Self::require_present(&st, addr)?;
        Ok(Self::reply(&mut st, addr)?.first().copied().unwrap_or(0))
    }

    fn write_byte(&mut self, addr: u8, val: u8) -> Result<()> {
        check_smbus_write_address(addr)?;
        let mut st = self.state.lock().unwrap();
        st.ops.push(SmbusOp::SendByte { addr, val });
        Self::require_present(&st, addr)
    }

    fn read_i2c_block_data(&mut self, addr: u8, reg: u8, len: usize) -> Result<Vec<u8>> {
        let mut st = self.state.lock().unwrap();
        st.ops.push(SmbusOp::ReadI2cBlock { addr, reg, len });
        Self::require_present(&st, addr)?;
        st.blocks
            .get(&(addr, reg))
            .map(|b| b.iter().take(len).copied().collect())
            .ok_or_else(|| ControllerError::Smbus(format!("no block at 0x{addr:02x}:0x{reg:02x}")))
    }

    fn raw_read(&mut self, addr: u8, len: usize) -> Result<Vec<u8>> {
        let mut st = self.state.lock().unwrap();
        st.ops.push(SmbusOp::RawRead { addr, len });
        Self::require_present(&st, addr)?;
        let mut data = Self::reply(&mut st, addr)?;
        data.resize(len, 0);
        Ok(data)
    }

    fn raw_write(&mut self, addr: u8, data: &[u8]) -> Result<()> {
        check_smbus_write_address(addr)?;
        let mut st = self.state.lock().unwrap();
        st.ops.push(SmbusOp::RawWrite {
            addr,
            data: data.to_vec(),
        });
        Self::require_present(&st, addr)
    }

    fn spd_data(&mut self, slot: u8) -> Option<Vec<u8>> {
        self.state.lock().unwrap().spd.get(&slot).cloned()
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
        // An open for write does not change the LED. The driver writes both attributes.
        ["brightness", "multi_intensity"].iter().all(|attr| {
            std::fs::OpenOptions::new()
                .write(true)
                .open(std::path::Path::new(device_path).join(attr))
                .is_ok()
        })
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
    pub read_only: Vec<String>,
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

    /// Makes one LED read-only, as for a user without write permission.
    pub fn set_read_only(&self, path: &str) {
        self.state.lock().unwrap().read_only.push(path.to_string());
    }

    pub fn recorded_writes(&self) -> Vec<(String, String, String)> {
        self.state.lock().unwrap().writes.clone()
    }
}

impl SysfsTransport for MockSysfsTransport {
    fn is_writable(&self, device_path: &str) -> bool {
        let st = self.state.lock().unwrap();
        !st.read_only.iter().any(|p| p == device_path)
    }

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

/// Returns the SMBus transport of this platform. Only Linux has SMBus support.
pub fn default_smbus_transport() -> Box<dyn SmbusTransport> {
    Box::new(LinuxI2cSmbusTransport::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bus() -> MockSmbusBus {
        MockSmbusBus::new(SmbusBusInfo {
            bus_id: 0,
            name: "SMBus I801 adapter at efa0".into(),
            pci_vendor: 0x8086,
            pci_device: 0x7AA3,
            pci_subvendor: 0,
            pci_subdevice: 0,
        })
    }

    #[test]
    fn all_write_types_to_spd_addresses_are_refused() {
        let mut bus = bus();
        for addr in 0x50..=0x57u8 {
            bus.set_present(addr);
            assert!(bus.write_byte_data(addr, 0, 0).is_err());
            assert!(bus.write_word_data(addr, 0, 0).is_err());
            assert!(bus.write_block_data(addr, 0, &[0]).is_err());
            assert!(bus.write_i2c_block_data(addr, 0, &[0]).is_err());
            assert!(bus.write_quick(addr, 0).is_err());
            assert!(bus.write_byte(addr, 0).is_err());
            assert!(bus.raw_write(addr, &[0]).is_err());
        }
        assert!(bus.recorded_ops().is_empty());
        for addr in [0x4Fu8, 0x58] {
            assert!(check_smbus_write_address(addr).is_ok());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pci_ancestor_walks_up_to_the_pci_device() {
        use std::os::unix::fs::symlink;
        let tmp = std::env::temp_dir().join(format!("argbfy-pci-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let root = std::fs::canonicalize(&tmp).unwrap();
        let pci = root.join("devices/0000:03:00.0");
        let adapter = pci.join("drm/card1/i2c-7");
        std::fs::create_dir_all(&adapter).unwrap();
        std::fs::create_dir_all(root.join("bus/pci")).unwrap();
        symlink(root.join("bus/pci"), pci.join("subsystem")).unwrap();
        assert_eq!(linux_i2c::pci_ancestor(&adapter), Some(pci));
        assert_eq!(linux_i2c::pci_ancestor(&root.join("bus")), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(target_os = "linux")]
    mod serial {
        use super::super::*;
        use std::ffi::CStr;
        use std::io::Read;
        use std::os::unix::io::{FromRawFd, RawFd};
        use std::time::Instant;

        /// Opens a pseudo-terminal and returns the master file and the slave path.
        fn pty() -> (std::fs::File, String) {
            unsafe {
                let fd: RawFd = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
                assert!(fd >= 0);
                assert_eq!(libc::grantpt(fd), 0);
                assert_eq!(libc::unlockpt(fd), 0);
                let mut name = [0 as libc::c_char; 128];
                assert_eq!(libc::ptsname_r(fd, name.as_mut_ptr(), name.len()), 0);
                let path = CStr::from_ptr(name.as_ptr()).to_string_lossy().into_owned();
                (std::fs::File::from_raw_fd(fd), path)
            }
        }

        #[test]
        fn unknown_baud_rate_is_an_error() {
            let (_master, path) = pty();
            let err = OsSerialTransport.open(&path, 123_456).err().unwrap();
            assert!(err.to_string().contains("123456"), "{err}");
            for rate in [9_600, 115_200, 1_500_000, 2_000_000, 3_000_000] {
                assert!(OsSerialTransport.open(&path, rate).is_ok(), "{rate}");
            }
        }

        #[test]
        fn write_deadline_follows_frame_size_and_baud_rate() {
            assert_eq!(
                linux_serial::write_deadline(960, 9_600),
                Duration::from_millis(1_500)
            );
            assert_eq!(
                linux_serial::write_deadline(0, 115_200),
                Duration::from_millis(500)
            );
        }

        #[test]
        fn frame_arrives_unchanged() {
            let (mut master, path) = pty();
            let mut port = OsSerialTransport.open(&path, 115_200).unwrap();
            let frame = [b'A', b'd', b'a', 0x0A, 0x0D, 0x11, 0x13, 0xFF];
            port.write_all(&frame).unwrap();
            let mut got = [0u8; 8];
            master.read_exact(&mut got).unwrap();
            assert_eq!(got, frame);
        }

        #[test]
        fn device_that_does_not_read_gives_a_timeout_error() {
            let (_master, path) = pty();
            let mut port = OsSerialTransport.open(&path, 4_000_000).unwrap();
            let start = Instant::now();
            let err = port.write_all(&vec![0x55; 200_000]).unwrap_err();
            assert!(err.to_string().contains("did not accept"), "{err}");
            assert!(start.elapsed() < Duration::from_secs(3));
        }
    }
}

#[cfg(test)]
mod http_error_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn url_origin_removes_path_and_user_information() {
        assert_eq!(
            url_origin("http://u:pw@10.0.0.2:80/api/KEY/lights"),
            "http://10.0.0.2:80"
        );
        assert_eq!(url_origin("https://h?token=KEY"), "https://h");
    }

    #[test]
    fn http_status_error_has_the_code_and_no_path() {
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            s.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        });
        let err = UreqHttpTransport::new()
            .get(&format!("http://{addr}/api/SECRETKEY/x"), &[])
            .unwrap_err();
        server.join().unwrap();
        assert_eq!(
            err.to_string(),
            format!("network transport error: GET http://{addr}: HTTP status 401")
        );
    }
}
