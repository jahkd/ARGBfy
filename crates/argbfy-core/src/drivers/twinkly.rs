//! Twinkly Gen2/Pro smart LED controller driver (HTTP xled v1 + UDP 7777 realtime).
//!
//! The device leaves realtime mode after some time without UDP frames. A thread
//! sends the last frame again each second, so a static color stays on. The login
//! token has a limited life, so the driver logs in again before the token expires.

use crate::color::Rgb;
use crate::config::TwinklyEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{
    HttpResponse, HttpTransport, StdUdpTransport, UdpTransport, UreqHttpTransport,
};
use serde::Deserialize;
use serde_json::json;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const TWINKLY_UDP_PORT: u16 = 7777;
const TWINKLY_RT_V3_MAGIC: u8 = 0x03;
const TWINKLY_MAX_PAYLOAD_BYTES: usize = 900;
/// Upper limit for the LED count that a device reports.
const TWINKLY_MAX_LEDS: usize = 16_384;
/// Time between two copies of the last frame.
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(1);
/// Time after which a new frame sets the realtime mode again. The request also
/// finds a token that the device no longer accepts, for example after a restart.
const MODE_CHECK_INTERVAL: Duration = Duration::from_secs(10);
/// Time that the keepalive thread waits after a failed login.
const LOGIN_RETRY_INTERVAL: Duration = Duration::from_secs(30);

pub fn descriptor() -> DriverDescriptor {
    DriverDescriptor {
        id: "twinkly-xled",
        vendor: "Twinkly",
        protocol: "HTTP xled v1 + UDP Realtime v3 (port 7777)",
        devices: Vec::new(),
    }
}

#[derive(Debug, Deserialize)]
struct GestaltResp {
    #[serde(default)]
    device_name: String,
    #[serde(default)]
    product_code: String,
    #[serde(default)]
    mac: String,
    #[serde(default)]
    number_of_led: usize,
    /// 3 for RGB and 4 for RGBW.
    #[serde(default = "default_bytes_per_led")]
    bytes_per_led: usize,
}

fn default_bytes_per_led() -> usize {
    3
}

fn default_token_seconds() -> u64 {
    14_400
}

#[derive(Debug, Deserialize)]
struct LoginResp {
    authentication_token: String,
    #[serde(default = "default_token_seconds")]
    authentication_token_expires_in: u64,
    #[serde(default)]
    #[serde(rename = "challenge-response")]
    challenge_response: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LedMode {
    Off,
    Realtime,
}

/// Login, LED mode, and last frame of one device.
struct Session {
    host: String,
    http: Arc<dyn HttpTransport>,
    udp: Arc<dyn UdpTransport>,
    bytes_per_led: usize,
    token: String,
    token_bytes: [u8; 8],
    /// The driver logs in again at this time.
    renew_at: Instant,
    /// Last mode that the driver set, and the time. None after a new login.
    mode: Option<(LedMode, Instant)>,
    /// Color bytes of the last frame. None when the device is off.
    frame: Option<Vec<u8>>,
    last_sent: Instant,
    keepalive_running: bool,
    login_retry_at: Option<Instant>,
}

fn lock_session(session: &Mutex<Session>) -> MutexGuard<'_, Session> {
    match session.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

fn is_unauthorized(result: &Result<HttpResponse>) -> bool {
    match result {
        Ok(r) => r.status == 401,
        // UreqHttpTransport ends its error text with the status code.
        Err(e) => e.to_string().ends_with("HTTP status 401"),
    }
}

impl Session {
    fn post(&self, path: &str, body: &serde_json::Value) -> Result<HttpResponse> {
        self.http.post_json(
            &format!("http://{}/xled/v1/{path}", self.host),
            &[("X-Auth-Token", self.token.as_str())],
            body,
        )
    }

    fn login(&mut self, now: Instant) -> Result<()> {
        // Standard 32-byte zero challenge base64
        let raw = self.http.post_json(
            &format!("http://{}/xled/v1/login", self.host),
            &[],
            &json!({ "challenge": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" }),
        )?;
        let login: LoginResp = serde_json::from_str(&raw.body)
            .map_err(|e| ControllerError::Network(format!("invalid Twinkly login JSON: {e}")))?;
        let mut token_bytes = [0u8; 8];
        for (dst, b) in token_bytes
            .iter_mut()
            .zip(decode_base64(&login.authentication_token))
        {
            *dst = b;
        }
        self.token = login.authentication_token;
        self.token_bytes = token_bytes;
        self.mode = None;
        let verified = self.post(
            "verify",
            &json!({ "challenge-response": login.challenge_response }),
        );
        if is_unauthorized(&verified) {
            return Err(ControllerError::Network(
                "the Twinkly device refused the login".into(),
            ));
        }
        verified?;
        // Renew after 7/8 of the token life: 3.5 hours for the usual 4 hours.
        let life = login.authentication_token_expires_in.clamp(60, 86_400);
        self.renew_at = now + Duration::from_secs(life * 7 / 8);
        self.login_retry_at = None;
        Ok(())
    }

    fn set_led_mode(&mut self, mode: LedMode, now: Instant) -> Result<()> {
        let body = json!({ "mode": if mode == LedMode::Off { "off" } else { "rt" } });
        let mut result = self.post("led/mode", &body);
        if is_unauthorized(&result) {
            self.login(now)?;
            result = self.post("led/mode", &body);
        }
        if is_unauthorized(&result) {
            return Err(ControllerError::Network(
                "the Twinkly device refused the login token".into(),
            ));
        }
        result?;
        self.mode = Some((mode, now));
        Ok(())
    }

    fn turn_off(&mut self, now: Instant) -> Result<()> {
        self.frame = None;
        if now >= self.renew_at {
            self.login(now)?;
        }
        self.set_led_mode(LedMode::Off, now)
    }

    /// Log in and set the realtime mode when necessary.
    fn prepare_realtime(&mut self, now: Instant) -> Result<()> {
        if now >= self.renew_at {
            self.login(now)?;
        }
        match self.mode {
            Some((LedMode::Realtime, at))
                if now.saturating_duration_since(at) < MODE_CHECK_INTERVAL =>
            {
                Ok(())
            }
            _ => self.set_led_mode(LedMode::Realtime, now),
        }
    }

    fn show(&mut self, colors: &[Rgb], now: Instant) -> Result<()> {
        self.prepare_realtime(now)?;
        let mut data = Vec::with_capacity(colors.len() * self.bytes_per_led);
        for c in colors {
            if self.bytes_per_led == 4 {
                data.push(0); // White comes before red on an RGBW string.
            }
            data.extend_from_slice(&[c.r, c.g, c.b]);
        }
        self.frame = Some(data);
        self.send_frame(now)
    }

    fn send_frame(&mut self, now: Instant) -> Result<()> {
        self.last_sent = now;
        let addr = format!("{}:{TWINKLY_UDP_PORT}", self.host);
        let data = self.frame.as_deref().unwrap_or_default();
        for (frag_idx, chunk) in data.chunks(TWINKLY_MAX_PAYLOAD_BYTES).enumerate() {
            let mut pkt = Vec::with_capacity(12 + chunk.len());
            pkt.push(TWINKLY_RT_V3_MAGIC);
            pkt.extend_from_slice(&self.token_bytes);
            pkt.extend_from_slice(&[0x00, 0x00, frag_idx as u8]);
            pkt.extend_from_slice(chunk);
            self.udp.send_to(&addr, &pkt)?;
        }
        Ok(())
    }

    /// Send the last frame again when it is old. Returns false when the device is
    /// off and the keepalive thread can stop.
    fn keepalive(&mut self, now: Instant) -> bool {
        if self.frame.is_none() {
            return false;
        }
        if now.saturating_duration_since(self.last_sent) < KEEPALIVE_INTERVAL {
            return true;
        }
        if now >= self.renew_at || self.mode.is_none() {
            if self.login_retry_at.is_some_and(|t| now < t) {
                return true;
            }
            if let Err(e) = self.prepare_realtime(now) {
                eprintln!("[argbfy] Twinkly {}: {e}", self.host);
                self.login_retry_at = Some(now + LOGIN_RETRY_INTERVAL);
                return true;
            }
        }
        // The next copy follows in one second, so the thread ignores a send error.
        let _ = self.send_frame(now);
        true
    }
}

fn spawn_keepalive(session: &Arc<Mutex<Session>>) {
    let weak = Arc::downgrade(session);
    std::thread::spawn(move || loop {
        std::thread::sleep(KEEPALIVE_INTERVAL);
        // The controller no longer exists.
        let Some(session) = weak.upgrade() else {
            return;
        };
        let mut session = lock_session(&session);
        if !session.keepalive(Instant::now()) {
            session.keepalive_running = false;
            return;
        }
    });
}

pub struct TwinklyController {
    session: Arc<Mutex<Session>>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl TwinklyController {
    pub fn connect(endpoint: &TwinklyEndpoint) -> Result<Self> {
        Self::connect_with_transports(
            endpoint,
            Arc::new(UreqHttpTransport::new()),
            Arc::new(StdUdpTransport::new()),
        )
    }

    pub fn connect_with_transports(
        endpoint: &TwinklyEndpoint,
        http: Arc<dyn HttpTransport>,
        udp: Arc<dyn UdpTransport>,
    ) -> Result<Self> {
        let host = endpoint
            .host
            .trim()
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .trim_end_matches('/')
            .to_string();
        let base = format!("http://{host}/xled/v1");

        let gestalt_raw = http.get(&format!("{base}/gestalt"), &[])?;
        let gestalt: GestaltResp = serde_json::from_str(&gestalt_raw.body)
            .map_err(|e| ControllerError::Network(format!("invalid Twinkly gestalt JSON: {e}")))?;

        let now = Instant::now();
        let mut session = Session {
            host: host.clone(),
            http,
            udp,
            bytes_per_led: if gestalt.bytes_per_led == 4 { 4 } else { 3 },
            token: String::new(),
            token_bytes: [0; 8],
            renew_at: now,
            mode: None,
            frame: None,
            last_sent: now,
            keepalive_running: false,
            login_retry_at: None,
        };
        session.login(now)?;

        let led_count = gestalt.number_of_led.clamp(1, TWINKLY_MAX_LEDS);
        let name = if !endpoint.name.is_empty() {
            endpoint.name.clone()
        } else if !gestalt.device_name.is_empty() {
            gestalt.device_name
        } else {
            format!("Twinkly ({host})")
        };

        Ok(Self {
            session: Arc::new(Mutex::new(session)),
            info: DeviceInfo {
                driver: "twinkly-xled".to_string(),
                vendor: "Twinkly".to_string(),
                name,
                description: format!("Twinkly {} at {host}", gestalt.product_code),
                device_type: DeviceType::Network,
                vendor_id: 0,
                product_id: 0,
                firmware: String::new(),
                serial: gestalt.mac,
                location: format!("{host}:{TWINKLY_UDP_PORT}"),
            },
            zones: vec![Zone {
                name: "LED String".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: led_count,
                leds_min: 1,
                leds_max: led_count.max(1000),
            }],
            modes: vec![Mode::direct(0), Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
        })
    }
}

fn decode_base64(input: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => break,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    out
}

impl RgbController for TwinklyController {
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
        let len = self.zones.len();
        let z = self
            .zones
            .get_mut(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, len))?;
        if new_size < z.leds_min || new_size > z.leds_max {
            return Err(ControllerError::InvalidZoneSize {
                zone: z.name.clone(),
                size: new_size,
                min: z.leds_min,
                max: z.leds_max,
            });
        }
        z.leds_count = new_size;
        Ok(())
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        brightness_pct: Option<u8>,
    ) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        if self.modes[mode_idx].name == "Off" || brightness_pct == Some(0) {
            return lock_session(&self.session).turn_off(Instant::now());
        }
        let base = color.unwrap_or(Rgb::WHITE);
        let fill = match brightness_pct {
            Some(pct) => base.scale_luminosity(pct, crate::color::LuminosityCurve::Perceptual),
            None => base,
        };
        let count = self.zones[0].leds_count;
        self.set_zone_leds(0, &vec![fill; count])
    }

    fn reacquire(&mut self) -> Result<()> {
        let mut session = lock_session(&self.session);
        if matches!(session.mode, Some((LedMode::Realtime, _))) {
            session.mode = None;
        }
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        if colors.is_empty() {
            return Ok(());
        }
        let mut session = lock_session(&self.session);
        session.show(colors, Instant::now())?;
        if !session.keepalive_running {
            session.keepalive_running = true;
            spawn_keepalive(&self.session);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockHttpTransport, MockUdpTransport};

    #[test]
    fn twinkly_authenticates_switches_to_rt_and_streams_udp_v3_frames() {
        let http = Arc::new(MockHttpTransport::new());
        let udp = Arc::new(MockUdpTransport::new());
        http.push_response(
            200,
            r#"{"device_name":"Tree","product_code":"TWS400","mac":"11:22:33:44:55:66","number_of_led":400}"#,
        );
        // Base64 of [1,2,3,4,5,6,7,8] is "AQIDBAUGBwg="
        http.push_response(
            200,
            r#"{"authentication_token":"AQIDBAUGBwg=","challenge-response":"ok"}"#,
        );
        http.push_response(200, r#"{"code":1000}"#);
        http.push_response(200, r#"{"code":1000}"#);

        let ep = TwinklyEndpoint {
            host: "192.168.1.120".into(),
            name: String::new(),
        };
        let mut ctrl =
            TwinklyController::connect_with_transports(&ep, http.clone(), udp.clone()).unwrap();
        assert_eq!(ctrl.info().name, "Tree");
        assert_eq!(ctrl.zones()[0].leds_count, 400);

        ctrl.set_zone_leds(0, &[Rgb::new(0x10, 0x20, 0x30); 400])
            .unwrap();

        let pkts = udp.recorded_packets();
        // 400 LEDs = 1200 bytes => 900 + 300 = 2 UDP fragments
        assert_eq!(pkts.len(), 2);
        assert_eq!(pkts[0].0, "192.168.1.120:7777");
        assert_eq!(pkts[0].1[0], 0x03);
        assert_eq!(&pkts[0].1[1..9], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(pkts[0].1[11], 0);
        assert_eq!(pkts[1].1[11], 1);
        assert_eq!(&pkts[0].1[12..15], &[0x10, 0x20, 0x30]);
    }

    const LOGIN: &str = r#"{"authentication_token":"AQIDBAUGBwg=","authentication_token_expires_in":14400,"challenge-response":"ok"}"#;
    // Base64 of [9; 8]
    const LOGIN2: &str = r#"{"authentication_token":"CQkJCQkJCQk=","challenge-response":"ok"}"#;
    const OK: &str = r#"{"code":1000}"#;
    const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };

    type Mocks = (
        TwinklyController,
        Arc<MockHttpTransport>,
        Arc<MockUdpTransport>,
    );

    /// A controller after its login. The request list of the mock is empty.
    fn setup(gestalt: &str) -> Mocks {
        let http = Arc::new(MockHttpTransport::new());
        let udp = Arc::new(MockUdpTransport::new());
        for body in [gestalt, LOGIN, OK] {
            http.push_response(200, body);
        }
        let ep = TwinklyEndpoint {
            host: "10.0.0.7".into(),
            name: String::new(),
        };
        let ctrl =
            TwinklyController::connect_with_transports(&ep, http.clone(), udp.clone()).unwrap();
        http.state.lock().unwrap().requests.clear();
        (ctrl, http, udp)
    }

    /// Path and mode of each request.
    fn requests(http: &MockHttpTransport) -> Vec<String> {
        let mut st = http.state.lock().unwrap();
        st.requests
            .drain(..)
            .map(|r| {
                let path = r.url.rsplit("/xled/v1/").next().unwrap().to_string();
                match r.body.as_ref().and_then(|b| b["mode"].as_str()) {
                    Some(m) => format!("{path} {m}"),
                    None => path,
                }
            })
            .collect()
    }

    #[test]
    fn twinkly_rgbw_frame_has_white_first() {
        let (mut ctrl, _, udp) = setup(r#"{"number_of_led":226,"bytes_per_led":4}"#);
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3); 226]).unwrap();
        let pkts = udp.recorded_packets();
        // 226 LEDs = 904 bytes => 900 + 4
        assert_eq!(pkts.len(), 2);
        assert_eq!(pkts[0].1.len(), 912);
        assert_eq!(&pkts[0].1[12..20], &[0, 1, 2, 3, 0, 1, 2, 3]);
        assert_eq!(
            pkts[1].1,
            vec![3, 1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 1, 0, 1, 2, 3]
        );
    }

    #[test]
    fn twinkly_leaves_off_mode_for_a_color() {
        let (mut ctrl, http, udp) = setup(r#"{"number_of_led":2}"#);
        ctrl.set_zone_leds(0, &[RED; 2]).unwrap();
        ctrl.set_zone_leds(0, &[RED; 2]).unwrap();
        assert_eq!(requests(&http), ["led/mode rt"]);
        ctrl.set_mode(1, None, None).unwrap();
        assert_eq!(requests(&http), ["led/mode off"]);
        ctrl.set_zone_leds(0, &[RED; 2]).unwrap();
        assert_eq!(requests(&http), ["led/mode rt"]);
        assert_eq!(udp.recorded_packets().len(), 3);
    }

    #[test]
    fn twinkly_logs_in_again_before_the_token_expires() {
        let (ctrl, http, udp) = setup(r#"{"number_of_led":1}"#);
        let start = Instant::now();
        let mut s = lock_session(&ctrl.session);
        s.show(&[RED], start).unwrap();
        requests(&http);
        http.push_response(200, LOGIN2);
        s.show(&[RED], start + Duration::from_secs(3 * 3600 + 1860))
            .unwrap();
        assert_eq!(requests(&http), ["login", "verify", "led/mode rt"]);
        assert_eq!(&udp.recorded_packets()[1].1[1..9], &[9; 8]);
    }

    #[test]
    fn twinkly_logs_in_again_after_status_401() {
        let (ctrl, http, udp) = setup(r#"{"number_of_led":1}"#);
        http.push_response(401, "Invalid Token.");
        http.push_response(200, LOGIN2);
        let mut s = lock_session(&ctrl.session);
        s.show(&[RED], Instant::now()).unwrap();
        assert_eq!(
            requests(&http),
            ["led/mode rt", "login", "verify", "led/mode rt"]
        );
        assert_eq!(&udp.recorded_packets()[0].1[1..9], &[9; 8]);
    }

    #[test]
    fn twinkly_keepalive_repeats_the_last_frame_until_off() {
        let (ctrl, http, udp) = setup(r#"{"number_of_led":1}"#);
        let start = Instant::now();
        let mut s = lock_session(&ctrl.session);
        assert!(!s.keepalive(start));
        s.show(&[RED], start).unwrap();
        assert!(s.keepalive(start + Duration::from_millis(500)));
        assert_eq!(udp.recorded_packets().len(), 1);
        assert!(s.keepalive(start + Duration::from_secs(1)));
        let pkts = udp.recorded_packets();
        assert_eq!(pkts.len(), 2);
        assert_eq!(pkts[0], pkts[1]);

        // A failed login stops the copies, and the thread waits before it tries again.
        requests(&http);
        let late = start + Duration::from_secs(4 * 3600);
        assert!(s.keepalive(late));
        assert!(s.keepalive(late + Duration::from_secs(2)));
        assert_eq!(requests(&http), ["login"]);
        http.push_response(200, LOGIN2);
        assert!(s.keepalive(late + LOGIN_RETRY_INTERVAL));
        assert_eq!(requests(&http), ["login", "verify", "led/mode rt"]);
        assert_eq!(udp.recorded_packets().len(), 3);

        s.turn_off(late + LOGIN_RETRY_INTERVAL).unwrap();
        assert!(!s.keepalive(late + Duration::from_secs(60)));
        assert_eq!(udp.recorded_packets().len(), 3);
    }

    #[test]
    fn twinkly_limits_the_reported_led_count() {
        let (ctrl, _, _) = setup(r#"{"number_of_led":4000000000}"#);
        assert_eq!(ctrl.zones()[0].leds_count, TWINKLY_MAX_LEDS);
    }

    #[test]
    fn reacquire_sends_the_realtime_mode_again() {
        let (mut ctrl, http, _) = setup(r#"{"number_of_led":1}"#);
        for _ in 0..2 {
            http.push_response(200, OK);
        }
        ctrl.set_zone_leds(0, &[RED]).unwrap();
        ctrl.set_zone_leds(0, &[RED]).unwrap();
        assert_eq!(requests(&http), ["led/mode rt"]);
        ctrl.reacquire().unwrap();
        ctrl.set_zone_leds(0, &[RED]).unwrap();
        assert_eq!(requests(&http), ["led/mode rt"]);
    }
}
