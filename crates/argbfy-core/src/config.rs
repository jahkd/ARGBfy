//! Persistent configuration (~/.config/argbfy/config.toml).

use crate::color::LuminosityCurve;
use crate::controller::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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
    /// Profile applied by 'argbfy daemon' at startup when no --profile flag is given.
    #[serde(default)]
    pub startup_profile: Option<String>,
}

fn default_luminosity() -> u8 {
    100
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            default_luminosity: 100,
            luminosity_curve: LuminosityCurve::Perceptual,
            zone_sizes: BTreeMap::new(),
            wled_endpoints: Vec::new(),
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
            ..Default::default()
        };
        cfg.wled_endpoints.push("192.168.1.50".into());
        cfg.set_zone_size("0b05:19af:9876543210", 1, 4, 120);

        let raw = toml::to_string_pretty(&cfg).unwrap();
        let decoded: AppConfig = toml::from_str(&raw).unwrap();
        assert_eq!(decoded.default_luminosity, 65);
        assert_eq!(decoded.wled_endpoints, vec!["192.168.1.50"]);
        assert_eq!(decoded.zone_sizes["0b05:19af:9876543210"][1], 120);
    }
}
