//! Core controller abstractions: devices, zones, modes, capabilities, and traits.

use crate::color::Rgb;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ControllerError {
    #[error("HID transport error: {0}")]
    Hid(String),
    #[error("network transport error: {0}")]
    Network(String),
    #[error("serial transport error: {0}")]
    Serial(String),
    #[error("SMBus/I2C transport error: {0}")]
    Smbus(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("unsupported mode '{0}' for device '{1}'")]
    UnsupportedMode(String, String),
    #[error("invalid zone index {0} (device has {1} zones)")]
    InvalidZone(usize, usize),
    #[error("invalid zone size {size} for zone '{zone}' (allowed {min}..={max})")]
    InvalidZoneSize {
        zone: String,
        size: usize,
        min: usize,
        max: usize,
    },
    #[error("invalid device index {0}")]
    InvalidDevice(usize),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, ControllerError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceType {
    Motherboard,
    LedStrip,
    FanHub,
    Cooler,
    Peripheral,
    Network,
    Memory,
    Gpu,
    Storage,
    Case,
    PowerSupply,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoneType {
    Single,
    Linear,
    Matrix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorMode {
    None,
    PerLed,
    ModeSpecific,
    Random,
}

/// Capabilities supported by a given hardware mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ModeCapabilities {
    pub per_led: bool,
    pub mode_specific_color: bool,
    pub hardware_brightness: bool,
    pub speed: bool,
    pub direction: bool,
    pub random_color: bool,
}

/// Hardware or software lighting mode exposed by a controller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mode {
    pub name: String,
    pub value: u16,
    pub color_mode: ColorMode,
    pub capabilities: ModeCapabilities,
    pub speed_min: u32,
    pub speed_max: u32,
    pub speed: u32,
    pub brightness_min: u32,
    pub brightness_max: u32,
    pub brightness: u32,
    pub colors: Vec<Rgb>,
}

impl Mode {
    pub fn direct(value: u16) -> Self {
        Self {
            name: "Direct".to_string(),
            value,
            color_mode: ColorMode::PerLed,
            capabilities: ModeCapabilities {
                per_led: true,
                ..Default::default()
            },
            speed_min: 0,
            speed_max: 0,
            speed: 0,
            brightness_min: 0,
            brightness_max: 0,
            brightness: 0,
            colors: Vec::new(),
        }
    }

    pub fn hardware_effect(name: impl Into<String>, value: u16, mode_color: bool) -> Self {
        Self {
            name: name.into(),
            value,
            color_mode: if mode_color {
                ColorMode::ModeSpecific
            } else {
                ColorMode::None
            },
            capabilities: ModeCapabilities {
                mode_specific_color: mode_color,
                ..Default::default()
            },
            speed_min: 0,
            speed_max: 0,
            speed: 0,
            brightness_min: 0,
            brightness_max: 0,
            brightness: 0,
            colors: Vec::new(),
        }
    }
}

/// A logical RGB zone (fixed header, ARGB channel, fan port, etc.).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zone {
    pub name: String,
    pub zone_type: ZoneType,
    pub leds_count: usize,
    pub leds_min: usize,
    pub leds_max: usize,
}

impl Zone {
    pub fn is_resizable(&self) -> bool {
        self.leds_min != self.leds_max
    }
}

/// Identifying metadata for a detected RGB controller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub driver: String,
    pub vendor: String,
    pub name: String,
    pub description: String,
    pub device_type: DeviceType,
    pub vendor_id: u16,
    pub product_id: u16,
    pub firmware: String,
    pub serial: String,
    pub location: String,
}

impl DeviceInfo {
    /// Stable config key used for persisting zone sizes across restarts.
    pub fn config_key(&self) -> String {
        // Version 1.3.0 changed the zone list of these drivers. An older saved
        // size would go to a different header, so the key is different too.
        let layout = match self.driver.as_str() {
            "msi-mystic-light" | "gigabyte-rgb-fusion2" => ":zones-2",
            _ => "",
        };
        format!("{}{layout}", self.device_key())
    }

    fn device_key(&self) -> String {
        if !self.serial.is_empty() {
            format!(
                "{:04x}:{:04x}:{}",
                self.vendor_id, self.product_id, self.serial
            )
        } else if is_unstable_node(&self.location) {
            // /dev/hidrawN numbering changes between boots; without a serial
            // the VID:PID is the most stable key available.
            format!("{:04x}:{:04x}", self.vendor_id, self.product_id)
        } else {
            format!(
                "{:04x}:{:04x}:{}",
                self.vendor_id, self.product_id, self.location
            )
        }
    }
}

fn is_unstable_node(location: &str) -> bool {
    location.starts_with("/dev/hidraw") || location.starts_with("/dev/usb/hiddev")
}

/// Snapshot of a controller's full state for serialization and CLI display.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceSnapshot {
    pub index: usize,
    pub info: DeviceInfo,
    pub zones: Vec<Zone>,
    pub modes: Vec<Mode>,
    pub active_mode: usize,
    pub total_leds: usize,
}

/// Core hardware controller trait implemented by every vendor driver.
pub trait RgbController: Send {
    fn info(&self) -> &DeviceInfo;
    fn zones(&self) -> &[Zone];
    fn modes(&self) -> &[Mode];
    fn active_mode(&self) -> usize;

    fn total_leds(&self) -> usize {
        self.zones().iter().map(|z| z.leds_count).sum()
    }

    fn resize_zone(&mut self, zone_idx: usize, new_size: usize) -> Result<()>;

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        brightness_pct: Option<u8>,
    ) -> Result<()>;

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()>;

    /// Forget the mode that this driver set before. The next update then sends the
    /// mode again. A driver that sends a mode one time only must override this
    /// function, because another program or the firmware can change the mode.
    fn reacquire(&mut self) -> Result<()> {
        Ok(())
    }

    /// Set the colors of some zones. A controller that sends all zones in one
    /// update must override this function, so it sends the update one time only.
    fn set_zones(&mut self, zones: &[(usize, Vec<Rgb>)]) -> Result<()> {
        for (zone_idx, colors) in zones {
            self.set_zone_leds(*zone_idx, colors)?;
        }
        Ok(())
    }

    fn set_all_leds(&mut self, colors: &[Rgb]) -> Result<()> {
        let mut offset = 0;
        let zone_counts: Vec<usize> = self.zones().iter().map(|z| z.leds_count).collect();
        for (zi, count) in zone_counts.into_iter().enumerate() {
            if count == 0 {
                continue;
            }
            let end = (offset + count).min(colors.len());
            let mut slice = if offset < colors.len() {
                colors[offset..end].to_vec()
            } else {
                Vec::new()
            };
            if slice.len() < count {
                let fill = slice.last().copied().unwrap_or(Rgb::BLACK);
                slice.resize(count, fill);
            }
            self.set_zone_leds(zi, &slice)?;
            offset += count;
        }
        Ok(())
    }

    fn find_mode(&self, name: &str) -> Option<usize> {
        let target = name.trim().to_ascii_lowercase();
        self.modes()
            .iter()
            .position(|m| m.name.to_ascii_lowercase() == target)
    }

    fn snapshot(&self, index: usize) -> DeviceSnapshot {
        DeviceSnapshot {
            index,
            info: self.info().clone(),
            zones: self.zones().to_vec(),
            modes: self.modes().to_vec(),
            active_mode: self.active_mode(),
            total_leds: self.total_leds(),
        }
    }
}

/// Calls [`RgbController::reacquire`] before a lighting command.
///
/// A slider sends many commands in a short time. The mode packets are slow on some
/// controllers, so they go out at most one time each second.
#[derive(Debug, Clone, Default)]
pub struct ModeKeeper {
    /// Time of the last `reacquire`.
    last: HashMap<usize, Instant>,
    /// Time of the last frame of a stream.
    frames: HashMap<usize, Instant>,
}

impl ModeKeeper {
    const INTERVAL: Duration = Duration::from_secs(1);

    /// `index` is the position of `ctrl` in the controller list.
    pub fn before_command(&mut self, index: usize, ctrl: &mut dyn RgbController, now: Instant) {
        let last = self.last.get(&index);
        if last.is_none_or(|t| now.duration_since(*t) >= Self::INTERVAL) {
            self.last.insert(index, now);
            // The next write reports an error, so ignore it here.
            let _ = ctrl.reacquire();
        }
    }

    /// Use this before each frame of a program that streams colors. The mode goes out
    /// only with the first frame after a pause, so a stream does not flicker.
    pub fn before_frame(&mut self, index: usize, ctrl: &mut dyn RgbController, now: Instant) {
        let last = self.frames.insert(index, now);
        if last.is_none_or(|t| now.duration_since(t) >= Self::INTERVAL) {
            self.before_command(index, ctrl, now);
        }
    }

    /// The controller list changed, so the positions are not valid.
    pub fn clear(&mut self) {
        self.last.clear();
        self.frames.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mainboards_with_a_new_zone_list_do_not_use_old_zone_sizes() {
        let key = |driver: &str| {
            DeviceInfo {
                driver: driver.into(),
                name: String::new(),
                description: String::new(),
                device_type: DeviceType::Motherboard,
                vendor: String::new(),
                vendor_id: 0x1462,
                product_id: 0x7D25,
                firmware: String::new(),
                serial: "s".into(),
                location: String::new(),
            }
            .config_key()
        };
        assert_eq!(key("asus-aura-usb"), "1462:7d25:s");
        assert_eq!(key("msi-mystic-light"), "1462:7d25:s:zones-2");
        assert_eq!(key("gigabyte-rgb-fusion2"), "1462:7d25:s:zones-2");
    }
}
