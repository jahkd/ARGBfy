//! WLED network LED strip controller driver (HTTP JSON API).

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, ModeCapabilities, Result, RgbController, Zone,
    ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{HttpTransport, UreqHttpTransport};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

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

/// Most colors in one request. WLED has a limited JSON buffer.
const WLED_LEDS_PER_REQUEST: usize = 256;
/// Upper limit for the LED count that a WLED host reports.
const WLED_MAX_LEDS: usize = 16_384;

pub struct WledController {
    base_url: String,
    transport: Arc<dyn HttpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    brightness: u8,
}

impl WledController {
    pub fn connect(host_or_url: &str) -> Result<Self> {
        Self::connect_with_transport(host_or_url, Arc::new(UreqHttpTransport::new()))
    }

    pub fn connect_with_transport(
        host_or_url: &str,
        transport: Arc<dyn HttpTransport>,
    ) -> Result<Self> {
        let base_url = normalize_base_url(host_or_url);
        let info_url = format!("{base_url}/json/info");
        let resp = transport.get(&info_url, &[])?;
        let parsed: WledInfoResponse = serde_json::from_str(&resp.body)
            .map_err(|e| ControllerError::Network(format!("invalid WLED JSON: {e}")))?;

        // The configured URL can contain a user name and a password.
        let public_url = public_url(&base_url);

        let led_count = parsed.leds.count.clamp(1, WLED_MAX_LEDS);
        let mut direct = Mode::direct(0);
        direct.capabilities = ModeCapabilities {
            per_led: true,
            hardware_brightness: true,
            ..Default::default()
        };
        direct.brightness_max = 255;
        direct.brightness = 255;

        Ok(Self {
            base_url,
            transport,
            info: DeviceInfo {
                driver: "wled-http".to_string(),
                vendor: "WLED".to_string(),
                name: if parsed.name.is_empty() {
                    format!("WLED ({public_url})")
                } else {
                    parsed.name
                },
                description: format!("WLED network controller at {public_url}"),
                device_type: DeviceType::Network,
                vendor_id: 0,
                product_id: 0,
                firmware: parsed.ver,
                serial: parsed.mac,
                location: public_url,
            },
            zones: vec![Zone {
                name: "Strip".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: led_count,
                leds_min: 1,
                leds_max: led_count.max(1500),
            }],
            modes: vec![
                direct,
                Mode::hardware_effect("Static", 1, true),
                Mode::hardware_effect("Off", 2, false),
            ],
            active_mode: 0,
            brightness: 255,
        })
    }

    fn post_state(&self, payload: serde_json::Value) -> Result<()> {
        let url = format!("{}/json/state", self.base_url);
        self.transport.post_json(&url, &[], &payload)?;
        Ok(())
    }
}

pub fn normalize_base_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    }
}

/// The base URL without the user name and the password. Use it in all shown text.
pub(crate) fn public_url(raw: &str) -> String {
    let url = normalize_base_url(raw);
    let (scheme, rest) = url.split_once("://").unwrap_or(("http", &url));
    let end = rest.find('/').unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let host = authority.rsplit('@').next().unwrap_or_default();
    format!("{scheme}://{host}{path}")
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
        if let Some(pct) = brightness_pct {
            self.brightness = ((pct.min(100) as u16 * 255) / 100) as u8;
        }
        let name = self.modes[mode_idx].name.as_str();
        if name == "Off" || self.brightness == 0 {
            return self.post_state(json!({ "on": false }));
        }
        let c = color.unwrap_or(Rgb::WHITE);
        self.post_state(json!({
            "on": true,
            "bri": self.brightness,
            "seg": [{ "id": 0, "fx": 0, "frz": false, "col": [[c.r, c.g, c.b]] }]
        }))
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        if colors.is_empty() {
            return Ok(());
        }
        let all_same = colors.iter().all(|c| *c == colors[0]);
        if all_same {
            let c = colors[0];
            if c == Rgb::BLACK {
                return self.post_state(json!({ "on": false }));
            }
            return self.post_state(json!({
                "on": true,
                "bri": 255,
                "seg": [{ "id": 0, "fx": 0, "frz": false, "col": [[c.r, c.g, c.b]] }]
            }));
        }

        // The first request for individual LEDs freezes the segment and clears it.
        // The later requests start at an index and keep the LEDs before it.
        for (n, chunk) in colors.chunks(WLED_LEDS_PER_REQUEST).enumerate() {
            let mut items: Vec<serde_json::Value> = Vec::with_capacity(chunk.len() + 1);
            if n > 0 {
                items.push(json!(n * WLED_LEDS_PER_REQUEST));
            }
            items.extend(
                chunk
                    .iter()
                    .map(|c| json!(format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b))),
            );
            self.post_state(json!({
                "on": true,
                "bri": 255,
                "seg": [{ "id": 0, "i": items }]
            }))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockHttpTransport;

    #[test]
    fn normalizes_wled_urls() {
        assert_eq!(normalize_base_url("192.168.1.42"), "http://192.168.1.42");
        assert_eq!(
            normalize_base_url("http://wled.local/"),
            "http://wled.local"
        );
        assert_eq!(normalize_base_url("https://led.lan/"), "https://led.lan");
    }

    #[test]
    fn wled_queries_info_and_posts_per_led_and_solid_json() {
        let http = Arc::new(MockHttpTransport::new());
        http.push_response(
            200,
            r#"{"name":"Desk WLED","ver":"0.14.4","mac":"aabbccddeeff","leds":{"count":60}}"#,
        );
        let mut ctrl =
            WledController::connect_with_transport("192.168.1.42", http.clone()).unwrap();
        assert_eq!(ctrl.info().name, "Desk WLED");
        assert_eq!(ctrl.info().firmware, "0.14.4");
        assert_eq!(ctrl.zones()[0].leds_count, 60);

        ctrl.set_zone_leds(0, &[Rgb::new(255, 0, 128), Rgb::new(0, 255, 64)])
            .unwrap();
        ctrl.set_zone_leds(0, &[Rgb::BLACK; 4]).unwrap();

        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 3);
        assert_eq!(reqs[0].url, "http://192.168.1.42/json/info");
        assert_eq!(reqs[1].url, "http://192.168.1.42/json/state");
        assert_eq!(reqs[1].body.as_ref().unwrap()["seg"][0]["i"][0], "FF0080");
        assert_eq!(reqs[1].body.as_ref().unwrap()["seg"][0]["i"][1], "00FF40");
        assert_eq!(reqs[2].body.as_ref().unwrap()["on"], false);
    }

    fn strip(count: usize) -> (WledController, Arc<MockHttpTransport>) {
        let http = Arc::new(MockHttpTransport::new());
        http.push_response(200, format!(r#"{{"leds":{{"count":{count}}}}}"#));
        let ctrl = WledController::connect_with_transport("10.0.0.9", http.clone()).unwrap();
        (ctrl, http)
    }

    #[test]
    fn wled_solid_color_unfreezes_the_segment() {
        let (mut ctrl, http) = strip(2);
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3), Rgb::new(4, 5, 6)])
            .unwrap();
        ctrl.set_zone_leds(0, &[Rgb::new(9, 8, 7); 2]).unwrap();
        ctrl.set_mode(1, Some(Rgb::new(9, 8, 7)), None).unwrap();
        let reqs = http.recorded_requests();
        assert_eq!(
            reqs[1].body.as_ref().unwrap(),
            &json!({"on":true,"bri":255,"seg":[{"id":0,"i":["010203","040506"]}]})
        );
        let solid = json!({"on":true,"bri":255,
            "seg":[{"id":0,"fx":0,"frz":false,"col":[[9,8,7]]}]});
        assert_eq!(reqs[2].body.as_ref().unwrap(), &solid);
        assert_eq!(reqs[3].body.as_ref().unwrap(), &solid);
    }

    #[test]
    fn wled_sends_all_leds_of_a_long_strip() {
        let (mut ctrl, http) = strip(600);
        let colors: Vec<Rgb> = (0..600)
            .map(|i| Rgb::new((i >> 8) as u8, i as u8, 0))
            .collect();
        ctrl.set_zone_leds(0, &colors).unwrap();
        let reqs = http.recorded_requests();
        let lists: Vec<&Vec<serde_json::Value>> = reqs[1..]
            .iter()
            .map(|r| r.body.as_ref().unwrap()["seg"][0]["i"].as_array().unwrap())
            .collect();
        assert_eq!(lists.len(), 3);
        assert_eq!(lists[0].len(), 256);
        assert_eq!(lists[0][0], "000000");
        assert_eq!(lists[1].len(), 257);
        assert_eq!(lists[1][0], 256);
        assert_eq!(lists[1][1], "010000");
        assert_eq!(lists[2].len(), 89);
        assert_eq!(lists[2][0], 512);
        assert_eq!(lists[2][88], "025700");
    }

    #[test]
    fn wled_limits_the_reported_led_count() {
        let (ctrl, _) = strip(4_000_000_000);
        assert_eq!(ctrl.zones()[0].leds_count, WLED_MAX_LEDS);
        assert_eq!(ctrl.zones()[0].leds_max, WLED_MAX_LEDS);
    }

    #[test]
    fn wled_password_is_not_in_the_snapshot() {
        let http = Arc::new(MockHttpTransport::new());
        http.push_response(200, "{}");
        let ctrl =
            WledController::connect_with_transport("http://u:SECRETPW@wled.lan/x", http.clone())
                .unwrap();
        assert_eq!(ctrl.info().location, "http://wled.lan/x");
        assert!(!serde_json::to_string(&ctrl.snapshot(0))
            .unwrap()
            .contains("SECRETPW"));
        assert_eq!(
            http.recorded_requests()[0].url,
            "http://u:SECRETPW@wled.lan/x/json/info"
        );
    }
}
