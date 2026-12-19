//! WLED ESP8266 / ESP32 Wi-Fi ARGB controller driver via HTTP JSON API.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, ModeCapabilities, Result, RgbController, Zone,
    ZoneType,
};
use crate::drivers::DriverDescriptor;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

pub fn descriptor() -> DriverDescriptor {
    DriverDescriptor {
        id: "wled-http",
        vendor: "WLED",
        protocol: "HTTP JSON API (/json/info, /json/state)",
        devices: Vec::new(),
    }
}

#[derive(Debug, Deserialize)]
struct WledInfoResponse {
    #[serde(default)]
    name: String,
    #[serde(default)]
    ver: String,
    #[serde(default)]
    mac: String,
    #[serde(default)]
    leds: WledLedsInfo,
}

#[derive(Debug, Default, Deserialize)]
struct WledLedsInfo {
    #[serde(default)]
    count: usize,
}

pub struct WledController {
    base_url: String,
    agent: ureq::Agent,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    brightness: u8,
}

impl WledController {
    pub fn connect(host_or_url: &str) -> Result<Self> {
        let base_url = normalize_base_url(host_or_url);
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(2))
            .timeout(Duration::from_secs(3))
            .build();

        let info_url = format!("{base_url}/json/info");
        let resp: WledInfoResponse = agent
            .get(&info_url)
            .call()
            .map_err(|e| ControllerError::Network(format!("GET {info_url}: {e}")))?
            .into_json()
            .map_err(|e| ControllerError::Network(format!("invalid WLED JSON: {e}")))?;

        let led_count = resp.leds.count.max(1);
        let mut direct = Mode::direct(0);
        direct.capabilities = ModeCapabilities {
            per_led: true,
            hardware_brightness: true,
            ..Default::default()
        };
        direct.brightness_max = 255;
        direct.brightness = 255;

        Ok(Self {
            base_url: base_url.clone(),
            agent,
            info: DeviceInfo {
                driver: "wled-http".to_string(),
                vendor: "WLED".to_string(),
                name: if resp.name.is_empty() {
                    format!("WLED ({base_url})")
                } else {
                    resp.name
                },
                description: "WLED Network ARGB Controller".to_string(),
                device_type: DeviceType::Network,
                vendor_id: 0,
                product_id: 0,
                firmware: resp.ver,
                serial: resp.mac,
                location: base_url,
            },
            zones: vec![Zone {
                name: "Segment 0".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: led_count,
                leds_min: 1,
                leds_max: led_count.max(1500),
            }],
            modes: vec![
                direct,
                Mode::hardware_effect("Off", 0xFF, false),
                Mode::hardware_effect("Static", 0, true),
                Mode::hardware_effect("Breathing", 2, true),
                Mode::hardware_effect("Rainbow", 9, false),
                Mode::hardware_effect("Spectrum Cycle", 8, false),
            ],
            active_mode: 0,
            brightness: 255,
        })
    }

    fn post_state(&self, payload: serde_json::Value) -> Result<()> {
        let url = format!("{}/json/state", self.base_url);
        self.agent
            .post(&url)
            .send_json(payload)
            .map_err(|e| ControllerError::Network(format!("POST {url}: {e}")))?;
        Ok(())
    }
}

pub fn normalize_base_url(host_or_url: &str) -> String {
    let trimmed = host_or_url.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    }
}

impl RgbController for WledController {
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
        let zone = self
            .zones
            .get_mut(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, len))?;
        if new_size < zone.leds_min || new_size > zone.leds_max {
            return Err(ControllerError::InvalidZoneSize {
                zone: zone.name.clone(),
                size: new_size,
                min: zone.leds_min,
                max: zone.leds_max,
            });
        }
        zone.leds_count = new_size;
        Ok(())
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        brightness_pct: Option<u8>,
    ) -> Result<()> {
        let mode = self.modes.get(mode_idx).cloned().ok_or_else(|| {
            ControllerError::UnsupportedMode(mode_idx.to_string(), self.info.name.clone())
        })?;
        self.active_mode = mode_idx;
        if let Some(pct) = brightness_pct {
            self.brightness = ((u16::from(pct.min(100)) * 255) / 100) as u8;
        }
        if mode.name == "Off" {
            return self.post_state(json!({ "on": false }));
        }
        let c = color.unwrap_or(Rgb::WHITE);
        self.post_state(json!({
            "on": true,
            "bri": self.brightness,
            "seg": [{
                "id": 0,
                "fx": mode.value,
                "col": [[c.r, c.g, c.b]]
            }]
        }))
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx >= self.zones.len() {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        let all_black = colors.iter().all(|c| *c == Rgb::BLACK);
        if all_black {
            return self.post_state(json!({ "on": false }));
        }
        let hex_leds: Vec<String> = colors
            .iter()
            .take(256)
            .map(|c| format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b))
            .collect();
        self.active_mode = 0;
        self.post_state(json!({
            "on": true,
            "bri": self.brightness,
            "seg": [{ "id": 0, "i": hex_leds }]
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_wled_urls() {
        assert_eq!(normalize_base_url("192.168.1.50"), "http://192.168.1.50");
        assert_eq!(
            normalize_base_url("http://wled.local/"),
            "http://wled.local"
        );
    }
}
