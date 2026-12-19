//! Yeelight LAN TCP JSON-RPC driver (port 55443).

use crate::color::Rgb;
use crate::config::YeelightEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::TcpTransport;
use std::sync::Arc;

pub struct YeelightDriver;

impl YeelightDriver {
    pub fn descriptor() -> DriverDescriptor {
        DriverDescriptor {
            id: "yeelight",
            vendor: "Yeelight",
            protocol: "Yeelight TCP JSON-RPC (port 55443)",
            devices: Vec::new(),
        }
    }

    pub fn connect(
        ep: &YeelightEndpoint,
        transport: Arc<dyn TcpTransport>,
    ) -> Box<dyn RgbController> {
        let addr = format!("{}:{}", ep.host, ep.port);
        let name = if ep.name.is_empty() {
            format!("Yeelight ({})", ep.host)
        } else {
            ep.name.clone()
        };
        Box::new(YeelightController {
            addr: addr.clone(),
            transport,
            next_id: 1,
            info: DeviceInfo {
                driver: "yeelight".into(),
                firmware: String::new(),
                name,
                vendor: "Yeelight".into(),
                description: format!("Yeelight LAN light at {addr}"),
                serial: format!("yeelight-{addr}"),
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
            leds: vec![Rgb::BLACK],
        })
    }
}

pub struct YeelightController {
    addr: String,
    transport: Arc<dyn TcpTransport>,
    next_id: u32,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl YeelightController {
    fn send_color(&mut self, c: Rgb) -> Result<()> {
        let mut stream = self.transport.connect(&self.addr, 1500)?;
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        if c.r == 0 && c.g == 0 && c.b == 0 {
            let cmd = format!(r#"{{"id":{id},"method":"set_power","params":["off","sudden",0]}}"#);
            stream.write_all(format!("{cmd}\r\n").as_bytes())?;
        } else {
            let rgb_val = ((c.r as u32) << 16) | ((c.g as u32) << 8) | (c.b as u32);
            let bright = ((c.r.max(c.g).max(c.b) as u32 * 100) / 255).clamp(1, 100);
            let cmds = format!(
                "{{\"id\":{id},\"method\":\"set_power\",\"params\":[\"on\",\"sudden\",0]}}\r\n\
                 {{\"id\":{},\"method\":\"set_rgb\",\"params\":[{rgb_val},\"sudden\",0]}}\r\n\
                 {{\"id\":{},\"method\":\"set_bright\",\"params\":[{bright},\"sudden\",0]}}\r\n",
                id + 1,
                id + 2
            );
            stream.write_all(cmds.as_bytes())?;
        }
        Ok(())
    }
}

impl RgbController for YeelightController {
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

    #[test]
    fn yeelight_sends_json_rpc_over_tcp() {
        let mock = Arc::new(MockTcpTransport::new());
        let stream = MockTcpStream::new();
        mock.add_endpoint("192.168.1.40:55443", stream.clone());
        let ep = YeelightEndpoint {
            host: "192.168.1.40".into(),
            port: 55443,
            name: "Ceiling Strip".into(),
        };
        let mut ctrl = YeelightDriver::connect(&ep, mock);
        ctrl.set_all_leds(&[Rgb::new(0x12, 0x34, 0x56)]).unwrap();
        let out = String::from_utf8(stream.written_bytes()).unwrap();
        assert!(out.contains(r#""method":"set_rgb""#));
        assert!(out.contains("1193046")); // 0x123456
    }
}
