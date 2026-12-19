//! Twinkly Gen2/Pro smart LED controller driver (HTTP xled v1 + UDP 7777 realtime).

use crate::color::Rgb;
use crate::config::TwinklyEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{HttpTransport, StdUdpTransport, UdpTransport, UreqHttpTransport};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

const TWINKLY_UDP_PORT: u16 = 7777;
const TWINKLY_RT_V3_MAGIC: u8 = 0x03;
const TWINKLY_MAX_PAYLOAD_BYTES: usize = 900; // 300 RGB LEDs per UDP fragment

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
}

#[derive(Debug, Deserialize)]
struct LoginResp {
    authentication_token: String,
    #[serde(default)]
    #[serde(rename = "challenge-response")]
    challenge_response: String,
}

pub struct TwinklyController {
    host: String,
    http: Arc<dyn HttpTransport>,
    udp: Arc<dyn UdpTransport>,
    auth_token_b64: String,
    auth_token_bytes: [u8; 8],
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

        // Standard 32-byte zero challenge base64 ("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
        let login_raw = http.post_json(
            &format!("{base}/login"),
            &[],
            &json!({ "challenge": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" }),
        )?;
        let login: LoginResp = serde_json::from_str(&login_raw.body)
            .map_err(|e| ControllerError::Network(format!("invalid Twinkly login JSON: {e}")))?;

        let auth_headers = [("X-Auth-Token", login.authentication_token.as_str())];
        let _ = http.post_json(
            &format!("{base}/verify"),
            &auth_headers,
            &json!({ "challenge-response": login.challenge_response }),
        )?;
        let _ = http.post_json(
            &format!("{base}/led/mode"),
            &auth_headers,
            &json!({ "mode": "rt" }),
        )?;

        let decoded = decode_base64(&login.authentication_token);
        let mut token_bytes = [0u8; 8];
        for (i, b) in decoded.iter().take(8).enumerate() {
            token_bytes[i] = *b;
        }

        let led_count = gestalt.number_of_led.max(1);
        let name = if !endpoint.name.is_empty() {
            endpoint.name.clone()
        } else if !gestalt.device_name.is_empty() {
            gestalt.device_name
        } else {
            format!("Twinkly ({host})")
        };

        Ok(Self {
            host: host.clone(),
            http,
            udp,
            auth_token_b64: login.authentication_token,
            auth_token_bytes: token_bytes,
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
        let auth = [("X-Auth-Token", self.auth_token_b64.as_str())];
        if self.modes[mode_idx].name == "Off" || brightness_pct == Some(0) {
            self.http.post_json(
                &format!("http://{}/xled/v1/led/mode", self.host),
                &auth,
                &json!({ "mode": "off" }),
            )?;
            return Ok(());
        }
        self.http.post_json(
            &format!("http://{}/xled/v1/led/mode", self.host),
            &auth,
            &json!({ "mode": "rt" }),
        )?;
        let base = color.unwrap_or(Rgb::WHITE);
        let fill = match brightness_pct {
            Some(pct) => base.scale_luminosity(pct, crate::color::LuminosityCurve::Perceptual),
            None => base,
        };
        let count = self.zones[0].leds_count;
        self.set_zone_leds(0, &vec![fill; count])
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        if colors.is_empty() {
            return Ok(());
        }
        let addr = format!("{}:{TWINKLY_UDP_PORT}", self.host);
        let mut rgb = Vec::with_capacity(colors.len() * 3);
        for c in colors {
            rgb.push(c.r);
            rgb.push(c.g);
            rgb.push(c.b);
        }
        for (frag_idx, chunk) in rgb.chunks(TWINKLY_MAX_PAYLOAD_BYTES).enumerate() {
            let mut pkt = Vec::with_capacity(12 + chunk.len());
            pkt.push(TWINKLY_RT_V3_MAGIC);
            pkt.extend_from_slice(&self.auth_token_bytes);
            pkt.push(0x00);
            pkt.push(0x00);
            pkt.push(frag_idx as u8);
            pkt.extend_from_slice(chunk);
            self.udp.send_to(&addr, &pkt)?;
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
}
