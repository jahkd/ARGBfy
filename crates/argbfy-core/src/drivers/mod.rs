//! Multi-vendor RGB/ARGB driver registry and udev rule generator.

pub mod asus_aura;
pub mod coolermaster;
pub mod corsair;
pub mod gigabyte;
pub mod lianli;
pub mod msi;
pub mod nzxt;
pub mod razer;
pub mod wled;

use crate::config::AppConfig;
use crate::controller::{Result, RgbController};
use crate::transport::{HidDeviceInfo, HidTransport};
use serde::{Deserialize, Serialize};

/// Supported USB VID/PID entry advertised by a driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupportedDevice {
    pub vendor: &'static str,
    pub model: &'static str,
    pub vendor_id: u16,
    pub product_id: u16,
}

/// Metadata for a registered driver plugin.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriverDescriptor {
    pub id: &'static str,
    pub vendor: &'static str,
    pub protocol: &'static str,
    pub devices: Vec<SupportedDevice>,
}

/// Trait implemented by every HID-based vendor driver.
pub trait HidDriverPlugin: Send + Sync {
    fn descriptor(&self) -> DriverDescriptor;
    fn matches(&self, dev: &HidDeviceInfo) -> bool;
    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>>;
}

/// Central registry of all built-in controller drivers.
pub struct DriverRegistry {
    hid_plugins: Vec<Box<dyn HidDriverPlugin>>,
}

impl Default for DriverRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl DriverRegistry {
    pub fn new() -> Self {
        Self {
            hid_plugins: vec![
                Box::new(asus_aura::AsusAuraDriver),
                Box::new(corsair::CorsairDriver),
                Box::new(nzxt::NzxtDriver),
                Box::new(msi::MsiMysticLightDriver),
                Box::new(gigabyte::GigabyteFusionDriver),
                Box::new(lianli::LianLiDriver),
                Box::new(coolermaster::CoolerMasterDriver),
                Box::new(razer::RazerChromaDriver),
            ],
        }
    }

    pub fn descriptors(&self) -> Vec<DriverDescriptor> {
        let mut list: Vec<DriverDescriptor> =
            self.hid_plugins.iter().map(|p| p.descriptor()).collect();
        list.push(wled::descriptor());
        list
    }

    pub fn detect_all(
        &self,
        transport: &dyn HidTransport,
        config: &AppConfig,
    ) -> Vec<Box<dyn RgbController>> {
        let mut found: Vec<Box<dyn RgbController>> = Vec::new();
        if let Ok(hid_devices) = transport.enumerate() {
            for dev in &hid_devices {
                for plugin in &self.hid_plugins {
                    if plugin.matches(dev) {
                        match plugin.open(dev, transport) {
                            Ok(mut ctrl) => {
                                apply_saved_zone_sizes(ctrl.as_mut(), config);
                                found.push(ctrl);
                            }
                            Err(e) => {
                                eprintln!(
                                    "[argbfy] skipped {:04x}:{:04x} ({}): {e}",
                                    dev.vendor_id, dev.product_id, dev.path
                                );
                            }
                        }
                        break;
                    }
                }
            }
        }

        for endpoint in &config.wled_endpoints {
            match wled::WledController::connect(endpoint) {
                Ok(ctrl) => found.push(Box::new(ctrl)),
                Err(e) => eprintln!("[argbfy] WLED endpoint '{endpoint}' unreachable: {e}"),
            }
        }

        found
    }

    pub fn generate_udev_rules(&self) -> String {
        let mut out = String::from(
            "# ARGBfy udev rules - install to /etc/udev/rules.d/60-argbfy.rules\n\
             # Reload with: sudo udevadm control --reload-rules && sudo udevadm trigger\n\n",
        );
        for desc in self.descriptors() {
            if desc.devices.is_empty() {
                continue;
            }
            out.push_str(&format!("# {} ({})\n", desc.vendor, desc.protocol));
            for dev in &desc.devices {
                out.push_str(&format!(
                    "SUBSYSTEM==\"hidraw\", ATTRS{{idVendor}}==\"{:04x}\", ATTRS{{idProduct}}==\"{:04x}\", MODE=\"0660\", TAG+=\"uaccess\" # {}\n",
                    dev.vendor_id, dev.product_id, dev.model
                ));
            }
            out.push('\n');
        }
        out
    }
}

fn apply_saved_zone_sizes(ctrl: &mut dyn RgbController, config: &AppConfig) {
    let key = ctrl.info().config_key();
    if let Some(sizes) = config.zone_sizes.get(&key) {
        for (zi, &size) in sizes.iter().enumerate() {
            if zi < ctrl.zones().len() && ctrl.zones()[zi].is_resizable() {
                let _ = ctrl.resize_zone(zi, size);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockHidHandle, MockHidTransport};

    #[test]
    fn registry_detects_multiple_vendors_and_generates_udev() {
        let registry = DriverRegistry::new();
        let rules = registry.generate_udev_rules();
        assert!(rules.contains(r#"idVendor}=="0b05", ATTRS{idProduct}=="19af""#));
        assert!(rules.contains(r#"idVendor}=="1b1c", ATTRS{idProduct}=="0c0b""#));
        assert!(rules.contains(r#"idVendor}=="1532", ATTRS{idProduct}=="0f1f""#));

        let mut transport = MockHidTransport::new();
        let asus_handle = MockHidHandle::new();
        let mut fw = vec![0u8; 65];
        fw[0] = 0xEC;
        fw[1] = 0x02;
        fw[2..17].copy_from_slice(b"AULA3-AR32-0309");
        asus_handle.push_read_response(fw);
        let mut cfg = vec![0u8; 65];
        cfg[0] = 0xEC;
        cfg[1] = 0x30;
        cfg[4 + 0x02] = 3;
        cfg[4 + 0x1B] = 1;
        asus_handle.push_read_response(cfg);

        transport.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw4".into(),
                vendor_id: 0x0B05,
                product_id: 0x19AF,
                serial_number: "9876543210".into(),
                manufacturer: "AsusTek Computer Inc.".into(),
                product: "AURA LED Controller".into(),
                interface_number: 2,
                usage_page: 0xFF72,
                usage: 0x00A1,
            },
            asus_handle,
        );
        // Interface 3 must NOT be matched
        transport.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw5".into(),
                vendor_id: 0x0B05,
                product_id: 0x19AF,
                serial_number: "9876543210".into(),
                manufacturer: "AsusTek Computer Inc.".into(),
                product: "AURA LED Controller".into(),
                interface_number: 3,
                usage_page: 0x0059,
                usage: 0x0001,
            },
            MockHidHandle::new(),
        );
        transport.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw9".into(),
                vendor_id: 0x1532,
                product_id: 0x0F1F,
                serial_number: "RZ0001".into(),
                manufacturer: "Razer".into(),
                product: "Razer Chroma Addressable RGB Controller".into(),
                interface_number: 0,
                usage_page: 0,
                usage: 0,
            },
            MockHidHandle::new(),
        );

        let found = registry.detect_all(&transport, &AppConfig::default());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].info().driver, "asus-aura-usb");
        assert_eq!(found[0].info().firmware, "AULA3-AR32-0309");
        assert_eq!(found[1].info().driver, "razer-chroma");
    }
}
