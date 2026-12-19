//! Persistent configuration (~/.config/argbfy/config.toml).

use crate::color::LuminosityCurve;
use crate::controller::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct E131Endpoint {
    pub host: String,
    #[serde(default = "default_e131_port")]
    pub port: u16,
    #[serde(default = "default_universe")]
    pub universe: u16,
    #[serde(default = "default_start_channel")]
    pub start_channel: u16,
    #[serde(default = "default_led_count")]
    pub led_count: usize,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DdpEndpoint {
    pub host: String,
    #[serde(default = "default_ddp_port")]
    pub port: u16,
    #[serde(default = "default_led_count")]
    pub led_count: usize,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtNetEndpoint {
    pub host: String,
    #[serde(default = "default_artnet_port")]
    pub port: u16,
    #[serde(default)]
    pub universe: u16,
    #[serde(default = "default_led_count")]
    pub led_count: usize,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoveeEndpoint {
    pub host: String,
    #[serde(default = "default_govee_port")]
    pub port: u16,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WizEndpoint {
    pub host: String,
    #[serde(default = "default_wiz_port")]
    pub port: u16,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwinklyEndpoint {
    pub host: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SerialStripProtocol {
    Adalight,
    Tpm2,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerialStripConfig {
    pub port: String,
    pub protocol: SerialStripProtocol,
    #[serde(default = "default_baud_rate")]
    pub baud_rate: u32,
    #[serde(default = "default_led_count")]
    pub led_count: usize,
    #[serde(default)]
    pub name: String,
}

fn default_luminosity() -> u8 {
    100
}

fn default_e131_port() -> u16 {
    5568
}

fn default_ddp_port() -> u16 {
    4048
}

fn default_artnet_port() -> u16 {
    6454
}

fn default_govee_port() -> u16 {
    4003
}

fn default_wiz_port() -> u16 {
    38899
}

fn default_universe() -> u16 {
    1
}

fn default_start_channel() -> u16 {
    1
}

fn default_led_count() -> usize {
    60
}

fn default_baud_rate() -> u32 {
    115_200
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// Default luminosity percentage (0..=100) when applying profiles or colors.
    #[serde(default = "default_luminosity")]
    pub default_luminosity: u8,
    /// Luminosity scaling curve (perceptual gamma 2.2 or linear).
    #[serde(default)]
    pub luminosity_curve: LuminosityCurve,
    /// Saved LED counts per zone, keyed by DeviceInfo::config_key().
    #[serde(default)]
    pub zone_sizes: BTreeMap<String, Vec<usize>>,
    /// Optional WLED HTTP endpoints (e.g. ["192.168.1.42", "http://wled.local"]).
    #[serde(default)]
    pub wled_endpoints: Vec<String>,
    /// Optional E1.31 (sACN) UDP endpoints.
    #[serde(default)]
    pub e131_endpoints: Vec<E131Endpoint>,
    /// Optional DDP (Distributed Display Protocol) UDP endpoints.
    #[serde(default)]
    pub ddp_endpoints: Vec<DdpEndpoint>,
    /// Optional Art-Net 4 (ArtDMX) UDP endpoints.
    #[serde(default)]
    pub artnet_endpoints: Vec<ArtNetEndpoint>,
    /// Optional Govee LAN UDP endpoints.
    #[serde(default)]
    pub govee_endpoints: Vec<GoveeEndpoint>,
    /// Optional Philips WiZ LAN UDP endpoints.
    #[serde(default)]
    pub wiz_endpoints: Vec<WizEndpoint>,
    /// Optional Twinkly HTTP+UDP endpoints.
    #[serde(default)]
    pub twinkly_endpoints: Vec<TwinklyEndpoint>,
    /// Optional USB-serial LED strips (Adalight, TPM2).
    #[serde(default)]
    pub serial_strips: Vec<SerialStripConfig>,
    /// Opt-in Linux SMBus/I2C probing for DRAM (ENE/Corsair/Crucial/Kingston) and GPUs.
    /// Defaults to false so SMBus/I2C buses are never touched without explicit user consent.
    #[serde(default)]
    pub smbus_enabled: bool,
    /// Profile applied by 'argbfy daemon' at startup when no --profile flag is given.
    #[serde(default)]
    pub startup_profile: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            default_luminosity: 100,
            luminosity_curve: LuminosityCurve::Perceptual,
            zone_sizes: BTreeMap::new(),
            wled_endpoints: Vec::new(),
            e131_endpoints: Vec::new(),
            ddp_endpoints: Vec::new(),
            artnet_endpoints: Vec::new(),
            govee_endpoints: Vec::new(),
            wiz_endpoints: Vec::new(),
            twinkly_endpoints: Vec::new(),
            serial_strips: Vec::new(),
            smbus_enabled: false,
            startup_profile: None,
        }
    }
}

impl AppConfig {
    pub fn config_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from(".config"))
            .join("argbfy")
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    pub fn profiles_dir() -> PathBuf {
        Self::config_dir().join("profiles")
    }

    pub fn default_socket_path() -> PathBuf {
        if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
            if !runtime.is_empty() {
                return PathBuf::from(runtime).join("argbfy.sock");
            }
        }
        PathBuf::from("/tmp/argbfy.sock")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(raw) => toml::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::config_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let encoded = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(path, encoded)?;
        Ok(())
    }

    pub fn set_zone_size(
        &mut self,
        device_key: &str,
        zone_idx: usize,
        zone_count: usize,
        size: usize,
    ) {
        let entry = self
            .zone_sizes
            .entry(device_key.to_string())
            .or_insert_with(|| vec![0; zone_count]);
        if entry.len() < zone_count {
            entry.resize(zone_count, 0);
        }
        entry[zone_idx] = size;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrips_toml() {
        let mut cfg = AppConfig {
            default_luminosity: 65,
            smbus_enabled: true,
            ..Default::default()
        };
        cfg.wled_endpoints.push("192.168.1.50".into());
        cfg.artnet_endpoints.push(ArtNetEndpoint {
            host: "192.168.1.60".into(),
            port: 6454,
            universe: 0,
            led_count: 120,
            name: "Desk Strip".into(),
        });
        cfg.serial_strips.push(SerialStripConfig {
            port: "/dev/ttyUSB0".into(),
            protocol: SerialStripProtocol::Adalight,
            baud_rate: 115_200,
            led_count: 60,
            name: "Ambient Strip".into(),
        });
        cfg.set_zone_size("0b05:19af:9876543210", 1, 4, 120);

        let raw = toml::to_string_pretty(&cfg).unwrap();
        let decoded: AppConfig = toml::from_str(&raw).unwrap();
        assert_eq!(decoded.default_luminosity, 65);
        assert!(decoded.smbus_enabled);
        assert_eq!(decoded.wled_endpoints, vec!["192.168.1.50"]);
        assert_eq!(decoded.artnet_endpoints.len(), 1);
        assert_eq!(decoded.serial_strips.len(), 1);
        assert_eq!(decoded.zone_sizes["0b05:19af:9876543210"][1], 120);
    }
}
