//! Elgato Key Light / Light Strip HTTP JSON driver (port 9123).

use crate::color::Rgb;
use crate::config::ElgatoEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::nanoleaf::rgb_to_hsv_deg_pct;
use crate::drivers::DriverDescriptor;
use crate::transport::HttpTransport;
use std::sync::Arc;

pub struct ElgatoDriver;

impl ElgatoDriver {
    pub fn descriptor() -> DriverDescriptor {
        DriverDescriptor {
            id: "elgato",
            vendor: "Elgato",
            protocol: "Elgato Key Light / Strip HTTP (port 9123)",
            devices: Vec::new(),
        }
    }

    pub fn connect(
        ep: &ElgatoEndpoint,
        transport: Arc<dyn HttpTransport>,
    ) -> Box<dyn RgbController> {
        let name = if ep.name.is_empty() {
            format!(
                "Elgato {} ({})",
                if ep.is_strip {
                    "Light Strip"
                } else {
                    "Key Light"
                },
                ep.host
            )
        } else {
            ep.name.clone()
        };
        Box::new(ElgatoController {
            host: ep.host.clone(),
            port: ep.port,
            is_strip: ep.is_strip,
            transport,
            info: DeviceInfo {
                driver: "elgato".into(),
                firmware: String::new(),
                name,
                vendor: "Elgato".into(),
                description: format!("Elgato HTTP light at {}:{}", ep.host, ep.port),
                serial: format!("elgato-{}:{}", ep.host, ep.port),
                location: format!("http://{}:{}/elgato/lights", ep.host, ep.port),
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

pub struct ElgatoController {
    host: String,
    port: u16,
    is_strip: bool,
    transport: Arc<dyn HttpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl ElgatoController {
    fn send_color(&self, c: Rgb) -> Result<()> {
        let url = format!("http://{}:{}/elgato/lights", self.host, self.port);
        let body = if c.r == 0 && c.g == 0 && c.b == 0 {
            r#"{"numberOfLights":1,"lights":[{"on":0}]}"#.to_string()
        } else if self.is_strip {
            let (h, s, v) = rgb_to_hsv_deg_pct(c);
            format!(
                r#"{{"numberOfLights":1,"lights":[{{"on":1,"hue":{h},"saturation":{s},"brightness":{v}}}]}}"#
            )
        } else {
            let bri = ((c.r.max(c.g).max(c.b) as u32 * 100) / 255).clamp(3, 100);
            format!(r#"{{"numberOfLights":1,"lights":[{{"on":1,"brightness":{bri}}}]}}"#)
        };
        let val: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        self.transport.put_json(&url, &[], &val)?;
        Ok(())
    }
}

impl RgbController for ElgatoController {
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
    use crate::transport::MockHttpTransport;

    #[test]
    fn elgato_strip_puts_hsv_json() {
        let mock = Arc::new(MockHttpTransport::new());
        mock.push_response(200, "{}");
        let ep = ElgatoEndpoint {
            host: "192.168.1.55".into(),
            port: 9123,
            is_strip: true,
            name: "Desk Strip".into(),
        };
        let mut ctrl = ElgatoDriver::connect(&ep, mock.clone());
        ctrl.set_all_leds(&[Rgb::new(0, 0, 255)]).unwrap();
        let reqs = mock.recorded_requests();
        assert_eq!(reqs.len(), 1);
        assert!(reqs[0].url.ends_with(":9123/elgato/lights"));
        assert!(reqs[0]
            .body
            .as_ref()
            .unwrap()
            .to_string()
            .contains(r#""hue":240"#));
    }
}
