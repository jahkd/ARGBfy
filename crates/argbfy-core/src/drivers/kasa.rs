//! TP-Link Kasa Smart Bulb / Light Strip TCP driver (port 9999, XOR autokey 0xAB).
//!
//! Bulbs and light strips use different services. A strip has a `length` field in its
//! `get_sysinfo` reply, so the driver reads that reply before the first color write.

use crate::color::Rgb;
use crate::config::KasaEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::nanoleaf::rgb_to_hsv_deg_pct;
use crate::drivers::DriverDescriptor;
use crate::transport::TcpTransport;
use serde_json::{json, Value};
use std::sync::Arc;

const BULB_SERVICE: (&str, &str) = (
    "smartlife.iot.smartbulb.lightingservice",
    "transition_light_state",
);
const STRIP_SERVICE: (&str, &str) = ("smartlife.iot.lightStrip", "set_light_state");
/// Largest reply that the driver accepts from a device.
const MAX_REPLY_LEN: usize = 64 * 1024;

pub fn kasa_encrypt(plain: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + plain.len());
    out.extend_from_slice(&(plain.len() as u32).to_be_bytes());
    let mut key: u8 = 0xAB;
    for &b in plain {
        let enc = b ^ key;
        key = enc;
        out.push(enc);
    }
    out
}

pub fn kasa_decrypt(cipher: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(cipher.len());
    let mut key: u8 = 0xAB;
    for &b in cipher {
        out.push(b ^ key);
        key = b;
    }
    out
}

pub struct KasaDriver;

impl KasaDriver {
    pub fn descriptor() -> DriverDescriptor {
        DriverDescriptor {
            id: "tplink-kasa",
            vendor: "TP-Link Kasa",
            protocol: "Kasa Smart TCP XOR (port 9999)",
            devices: Vec::new(),
        }
    }

    pub fn connect(ep: &KasaEndpoint, transport: Arc<dyn TcpTransport>) -> Box<dyn RgbController> {
        let addr = format!("{}:{}", ep.host, ep.port);
        let name = if ep.name.is_empty() {
            format!("TP-Link Kasa ({})", ep.host)
        } else {
            ep.name.clone()
        };
        Box::new(KasaController {
            addr: addr.clone(),
            transport,
            info: DeviceInfo {
                driver: "kasa".into(),
                firmware: String::new(),
                name,
                vendor: "TP-Link Kasa".into(),
                description: format!("TP-Link Kasa smart light at {addr}"),
                serial: format!("kasa-{addr}"),
                location: format!("tcp://{addr}"),
                vendor_id: 0,
                product_id: 0,
                device_type: DeviceType::Network,
            },
            zones: vec![Zone {
                name: "Light".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            }],
            modes: vec![Mode::direct(0)],
            active_mode: 0,
            service: None,
            leds: vec![Rgb::BLACK],
        })
    }
}

pub struct KasaController {
    addr: String,
    transport: Arc<dyn TcpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    /// Lighting service and method. None until the driver reads `get_sysinfo`.
    service: Option<(&'static str, &'static str)>,
    leds: Vec<Rgb>,
}

impl KasaController {
    /// Send one command and return its result object. An error code is an error.
    fn query(&self, service: &str, method: &str, args: Value) -> Result<Value> {
        let request = json!({ service: { method: args } }).to_string();
        let mut stream = self.transport.connect(&self.addr, 1500)?;
        stream.write_all(&kasa_encrypt(request.as_bytes()))?;

        let mut len = [0u8; 4];
        stream.read_exact(&mut len)?;
        let len = u32::from_be_bytes(len) as usize;
        if len > MAX_REPLY_LEN {
            return Err(ControllerError::Protocol(format!(
                "the Kasa reply is too large: {len} bytes. The maximum is {MAX_REPLY_LEN} bytes."
            )));
        }
        let mut body = vec![0u8; len];
        stream.read_exact(&mut body)?;
        let mut reply: Value = serde_json::from_slice(&kasa_decrypt(&body))
            .map_err(|e| ControllerError::Protocol(format!("invalid Kasa JSON: {e}")))?;

        // The error code is in the service object or in the method object.
        for node in [&reply[service], &reply[service][method]] {
            let code = &node["err_code"];
            if !code.is_null() && code.as_i64() != Some(0) {
                return Err(ControllerError::Protocol(format!(
                    "the Kasa device rejected {method}: error code {code}"
                )));
            }
        }
        if !reply[service][method].is_object() {
            return Err(ControllerError::Protocol(format!(
                "the Kasa reply has no {method} result"
            )));
        }
        Ok(reply[service][method].take())
    }

    fn send_color(&mut self, c: Rgb) -> Result<()> {
        let (service, method) = match self.service {
            Some(s) => s,
            None => {
                let info = self.query("system", "get_sysinfo", json!({}))?;
                let found = if info.get("length").is_some() {
                    STRIP_SERVICE
                } else {
                    BULB_SERVICE
                };
                *self.service.insert(found)
            }
        };
        let state = if c == Rgb::BLACK {
            json!({ "on_off": 0, "transition_period": 0 })
        } else {
            let (h, s, v) = rgb_to_hsv_deg_pct(c);
            json!({
                "on_off": 1,
                "hue": h,
                "saturation": s,
                "brightness": v.max(1),
                "color_temp": 0,
                "transition_period": 0
            })
        };
        self.query(service, method, state)?;
        Ok(())
    }
}

impl RgbController for KasaController {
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

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        let c = colors.first().copied().unwrap_or(Rgb::BLACK);
        self.leds[0] = c;
        self.send_color(c)
    }

    fn resize_zone(&mut self, zone_idx: usize, new_size: usize) -> Result<()> {
        Err(ControllerError::InvalidZoneSize {
            zone: self
                .zones
                .get(zone_idx)
                .map(|z| z.name.clone())
                .unwrap_or_default(),
            size: new_size,
            min: 1,
            max: 1,
        })
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        _brightness_pct: Option<u8>,
    ) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        if let Some(c) = color {
            return self.set_zone_leds(0, &[c]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockTcpStream, MockTcpTransport};

    const ADDR: &str = "192.168.1.45:9999";

    fn setup(replies: &[&str]) -> (Box<dyn RgbController>, MockTcpStream) {
        let mock = Arc::new(MockTcpTransport::new());
        let stream = MockTcpStream::new();
        for r in replies {
            stream.push_read_bytes(kasa_encrypt(r.as_bytes()));
        }
        mock.add_endpoint(ADDR, stream.clone());
        let ep = KasaEndpoint {
            host: "192.168.1.45".into(),
            port: 9999,
            name: "KL130".into(),
        };
        (KasaDriver::connect(&ep, mock), stream)
    }

    fn sent(stream: &MockTcpStream) -> Vec<Value> {
        stream
            .written_packets()
            .iter()
            .map(|p| {
                let len = u32::from_be_bytes(p[0..4].try_into().unwrap()) as usize;
                assert_eq!(len, p.len() - 4);
                serde_json::from_slice(&kasa_decrypt(&p[4..])).unwrap()
            })
            .collect()
    }

    #[test]
    fn kasa_cipher_bytes() {
        // Each key is the previous cipher byte. The first key is 0xAB.
        assert_eq!(kasa_encrypt(b"{}"), vec![0, 0, 0, 2, 0xD0, 0xAD]);
        assert_eq!(kasa_decrypt(&[0xD0, 0xAD]), b"{}");
    }

    #[test]
    fn kasa_bulb_uses_the_bulb_service() {
        let ok = r#"{"smartlife.iot.smartbulb.lightingservice":{"transition_light_state":{"on_off":1,"err_code":0}}}"#;
        let (mut ctrl, stream) = setup(&[
            r#"{"system":{"get_sysinfo":{"model":"KL130(US)","err_code":0}}}"#,
            ok,
            ok,
        ]);
        ctrl.set_all_leds(&[Rgb::new(255, 0, 0)]).unwrap();
        ctrl.set_all_leds(&[Rgb::BLACK]).unwrap();
        // The driver reads get_sysinfo one time only.
        assert_eq!(
            sent(&stream),
            vec![
                json!({"system":{"get_sysinfo":{}}}),
                json!({"smartlife.iot.smartbulb.lightingservice":{"transition_light_state":{
                    "on_off":1,"hue":0,"saturation":100,"brightness":100,
                    "color_temp":0,"transition_period":0}}}),
                json!({"smartlife.iot.smartbulb.lightingservice":{"transition_light_state":{
                    "on_off":0,"transition_period":0}}}),
            ]
        );
    }

    #[test]
    fn kasa_strip_uses_the_strip_service() {
        let (mut ctrl, stream) = setup(&[
            r#"{"system":{"get_sysinfo":{"model":"KL430(US)","length":16,"err_code":0}}}"#,
            r#"{"smartlife.iot.lightStrip":{"set_light_state":{"on_off":1,"err_code":0}}}"#,
        ]);
        ctrl.set_all_leds(&[Rgb::new(0, 0, 255)]).unwrap();
        assert_eq!(
            sent(&stream)[1],
            json!({"smartlife.iot.lightStrip":{"set_light_state":{
                "on_off":1,"hue":240,"saturation":100,"brightness":100,
                "color_temp":0,"transition_period":0}}})
        );
    }

    #[test]
    fn kasa_reports_a_rejected_command() {
        let info = r#"{"system":{"get_sysinfo":{"err_code":0}}}"#;
        for bad in [
            r#"{"smartlife.iot.smartbulb.lightingservice":{"err_code":-1,"err_msg":"module not support"}}"#,
            r#"{"smartlife.iot.smartbulb.lightingservice":{"transition_light_state":{"err_code":-3}}}"#,
            r#"{}"#,
        ] {
            let (mut ctrl, _) = setup(&[info, bad]);
            assert!(ctrl.set_all_leds(&[Rgb::new(1, 2, 3)]).is_err(), "{bad}");
        }
    }

    #[test]
    fn kasa_rejects_an_oversized_reply() {
        let (mut ctrl, stream) = setup(&[]);
        stream.push_read_bytes(vec![0xFF, 0xFF, 0xFF, 0xFF]);
        let err = ctrl.set_all_leds(&[Rgb::new(1, 2, 3)]).unwrap_err();
        assert!(err.to_string().contains("too large"));
    }
}
