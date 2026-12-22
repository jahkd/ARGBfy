//! Home Assistant MQTT Discovery RGB Light driver (MQTT 3.1.1 over TCP).
//!
//! Pure-Rust minimal MQTT 3.1.1 client publishing Home Assistant JSON schema
//! payloads so Matter, Thread, Zigbee, and Home Assistant lights can be controlled
//! directly from ARGBfy.

use crate::color::Rgb;
use crate::config::HaMqttEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::TcpTransport;
use std::sync::Arc;

fn encode_remaining_len(mut len: usize, out: &mut Vec<u8>) {
    loop {
        let mut byte = (len % 128) as u8;
        len /= 128;
        if len > 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if len == 0 {
            break;
        }
    }
}

fn push_mqtt_str(s: &str, out: &mut Vec<u8>) {
    let bytes = s.as_bytes();
    out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    out.extend_from_slice(bytes);
}

pub fn build_mqtt_connect(client_id: &str, username: &str, password: &str) -> Vec<u8> {
    let mut var_payload = Vec::new();
    push_mqtt_str("MQTT", &mut var_payload);
    var_payload.push(0x04); // MQTT 3.1.1
    let mut flags: u8 = 0x02; // Clean session
    if !username.is_empty() {
        flags |= 0x80;
        if !password.is_empty() {
            flags |= 0x40;
        }
    }
    var_payload.push(flags);
    var_payload.extend_from_slice(&30u16.to_be_bytes()); // keepalive
    push_mqtt_str(client_id, &mut var_payload);
    if !username.is_empty() {
        push_mqtt_str(username, &mut var_payload);
        if !password.is_empty() {
            push_mqtt_str(password, &mut var_payload);
        }
    }
    let mut pkt = vec![0x10]; // CONNECT
    encode_remaining_len(var_payload.len(), &mut pkt);
    pkt.extend_from_slice(&var_payload);
    pkt
}

pub fn build_mqtt_publish(topic: &str, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(2 + topic.len() + payload.len());
    push_mqtt_str(topic, &mut body);
    body.extend_from_slice(payload);
    let mut pkt = vec![0x30]; // PUBLISH QoS 0
    encode_remaining_len(body.len(), &mut pkt);
    pkt.extend_from_slice(&body);
    pkt
}

/// Check a CONNACK packet (MQTT 3.1.1, section 3.2).
fn check_connack(pkt: &[u8; 4]) -> Result<()> {
    if pkt[0] != 0x20 || pkt[1] != 0x02 {
        return Err(ControllerError::Protocol(
            "the MQTT broker did not send a CONNACK packet".into(),
        ));
    }
    let reason = match pkt[3] {
        0 => return Ok(()),
        1 => "unacceptable protocol version",
        2 => "client identifier rejected",
        3 => "server unavailable",
        4 => "bad user name or password",
        5 => "not authorized",
        _ => "unknown reason",
    };
    Err(ControllerError::Network(format!(
        "the MQTT broker refused the connection: code {} ({reason})",
        pkt[3]
    )))
}

pub struct HaMqttDriver;

impl HaMqttDriver {
    pub fn descriptor() -> DriverDescriptor {
        DriverDescriptor {
            id: "home-assistant-mqtt",
            vendor: "Home Assistant",
            protocol: "Home Assistant MQTT 3.1.1 (Matter/Thread/Zigbee)",
            devices: Vec::new(),
        }
    }

    pub fn connect(
        ep: &HaMqttEndpoint,
        transport: Arc<dyn TcpTransport>,
    ) -> Box<dyn RgbController> {
        let addr = format!("{}:{}", ep.host, ep.port);
        let name = if ep.name.is_empty() {
            format!("HA MQTT ({})", ep.command_topic)
        } else {
            ep.name.clone()
        };
        Box::new(HaMqttController {
            addr: addr.clone(),
            username: ep.username.clone(),
            password: ep.password.clone(),
            command_topic: ep.command_topic.clone(),
            transport,
            info: DeviceInfo {
                driver: "ha-mqtt".into(),
                firmware: String::new(),
                name,
                vendor: "Home Assistant".into(),
                description: format!("HA MQTT light on {} ({})", addr, ep.command_topic),
                serial: format!("hamqtt-{}-{}", addr, ep.command_topic),
                location: format!("mqtt://{addr}/{}", ep.command_topic),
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
            leds: vec![Rgb::BLACK],
        })
    }
}

pub struct HaMqttController {
    addr: String,
    username: String,
    password: String,
    command_topic: String,
    transport: Arc<dyn TcpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl HaMqttController {
    fn publish_color(&self, c: Rgb) -> Result<()> {
        let payload = if c.r == 0 && c.g == 0 && c.b == 0 {
            r#"{"state":"OFF"}"#.to_string()
        } else {
            let bri = c.r.max(c.g).max(c.b);
            format!(
                r#"{{"state":"ON","brightness":{bri},"color":{{"r":{},"g":{},"b":{}}}}}"#,
                c.r, c.g, c.b
            )
        };
        let mut stream = self.transport.connect(&self.addr, 1500)?;
        stream.write_all(&build_mqtt_connect(
            "argbfy",
            &self.username,
            &self.password,
        ))?;
        // The broker discards the PUBLISH packet when it refuses the login.
        let mut connack = [0u8; 4];
        stream.read_exact(&mut connack)?;
        check_connack(&connack)?;
        stream.write_all(&build_mqtt_publish(&self.command_topic, payload.as_bytes()))?;
        stream.write_all(&[0xE0, 0x00])?; // DISCONNECT
        Ok(())
    }
}

impl RgbController for HaMqttController {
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
        self.publish_color(c)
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

    #[test]
    fn ha_mqtt_publishes_connect_publish_disconnect() {
        let mock = Arc::new(MockTcpTransport::new());
        let stream = MockTcpStream::new();
        stream.push_read_bytes(vec![0x20, 0x02, 0x00, 0x00]);
        mock.add_endpoint("192.168.1.10:1883", stream.clone());
        let ep = HaMqttEndpoint {
            host: "192.168.1.10".into(),
            port: 1883,
            username: "argbfy".into(),
            password: "pw".into(),
            command_topic: "homeassistant/light/matter_strip/set".into(),
            name: "Matter Strip".into(),
        };
        let mut ctrl = HaMqttDriver::connect(&ep, mock);
        ctrl.set_all_leds(&[Rgb::new(10, 200, 50)]).unwrap();
        let pkts = stream.written_packets();
        assert_eq!(pkts.len(), 3);
        assert_eq!(pkts[0][0], 0x10); // CONNECT
        assert_eq!(pkts[1][0], 0x30); // PUBLISH
        let pub_str = String::from_utf8_lossy(&pkts[1]);
        assert!(pub_str.contains("homeassistant/light/matter_strip/set"));
        assert!(pub_str.contains(r#""r":10,"g":200,"b":50"#));
        assert_eq!(pkts[2], vec![0xE0, 0x00]); // DISCONNECT
    }

    #[test]
    fn ha_mqtt_reports_a_refused_login() {
        for (reply, text) in [
            (vec![0x20, 0x02, 0x00, 0x05], "code 5 (not authorized)"),
            (vec![0x20, 0x02, 0x00, 0x04], "code 4 (bad user name"),
            (vec![0x30, 0x02, 0x00, 0x00], "CONNACK"),
            (vec![], "EOF"),
        ] {
            let mock = Arc::new(MockTcpTransport::new());
            let stream = MockTcpStream::new();
            if !reply.is_empty() {
                stream.push_read_bytes(reply);
            }
            mock.add_endpoint("192.168.1.10:1883", stream.clone());
            let ep = HaMqttEndpoint {
                host: "192.168.1.10".into(),
                port: 1883,
                username: "argbfy".into(),
                password: "SECRETPW".into(),
                command_topic: "light/set".into(),
                name: String::new(),
            };
            let mut ctrl = HaMqttDriver::connect(&ep, mock);
            let err = ctrl
                .set_zone_leds(0, &[Rgb::new(10, 200, 50)])
                .unwrap_err()
                .to_string();
            assert!(err.contains(text), "{err}");
            assert!(!err.contains("SECRETPW"));
            // The driver does not publish after a refused login.
            assert_eq!(stream.written_packets().len(), 1);
        }
    }
}
