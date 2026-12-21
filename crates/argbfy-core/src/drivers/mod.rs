//! Multi-vendor RGB/ARGB driver registry and udev rule generator.

pub mod artnet;
pub mod asrock;
pub mod asus_aura;
pub mod asus_rog_peripherals;
pub mod coolermaster;
pub mod corsair;
pub mod corsair_hydro_platinum;
pub mod corsair_icue;
pub mod ddp;
pub mod dram_smbus;
pub mod drgb;
pub mod e131;
pub mod elgato;
pub mod ene_smbus;
pub mod gigabyte;
pub mod govee;
pub mod gpu_i2c;
pub mod ha_mqtt;
pub mod hid_lamparray;
pub mod hyperx;
pub mod kasa;
pub mod lianli;
pub mod lifx;
pub mod logitech;
pub mod msi;
pub mod nanoleaf;
pub mod nollie;
pub mod nzxt;
pub mod nzxt_kraken2;
pub mod nzxt_smart_device_v1;
pub mod philips_hue;
pub mod qmk_openrgb;
pub mod razer;
pub mod serial_strip;
pub mod steelseries;
pub mod sysfs_leds;
pub mod thermaltake_evga;
pub mod twinkly;
pub mod wiz;
pub mod wled;
pub mod wooting;
pub mod yeelight;

use crate::config::AppConfig;
use crate::controller::{Result, RgbController};
use crate::openrgb_sdk::OpenRgbBridgeDriver;
use crate::transport::{
    default_smbus_transport, HidDeviceInfo, HidTransport, HttpTransport, LinuxSysfsTransport,
    OsSerialTransport, SerialTransport, SmbusTransport, StdTcpTransport, StdUdpTransport,
    SysfsTransport, TcpTransport, UdpTransport, UreqHttpTransport,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;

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

/// Central registry of all built-in controller drivers across HID, HTTP, UDP, Serial, and SMBus/I2C.
pub struct DriverRegistry {
    hid_plugins: Vec<Box<dyn HidDriverPlugin>>,
    lamparray_plugin: hid_lamparray::HidLampArrayDriver,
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
                Box::new(nollie::NollieDriver),
                Box::new(drgb::DrgbDriver),
                Box::new(qmk_openrgb::QmkOpenRgbDriver),
                Box::new(logitech::LogitechDriver),
                Box::new(steelseries::SteelSeriesDriver),
                Box::new(hyperx::HyperXDriver),
                Box::new(wooting::WootingDriver),
                Box::new(corsair_icue::CorsairIcueLinkDriver),
                Box::new(asrock::AsrockUsbDriver),
                Box::new(thermaltake_evga::ThermaltakeEvgaDriver),
                Box::new(asus_rog_peripherals::AsusRogPeripheralDriver),
                Box::new(corsair_hydro_platinum::CorsairHydroPlatinumDriver),
                Box::new(nzxt_kraken2::NzxtKraken2Driver),
                Box::new(nzxt_smart_device_v1::NzxtSmartDeviceV1Driver),
            ],
            lamparray_plugin: hid_lamparray::HidLampArrayDriver,
        }
    }

    pub fn descriptors(&self) -> Vec<DriverDescriptor> {
        let mut list: Vec<DriverDescriptor> =
            self.hid_plugins.iter().map(|p| p.descriptor()).collect();
        list.push(self.lamparray_plugin.descriptor());
        // Network drivers (HTTP + UDP)
        list.push(wled::descriptor());
        list.push(e131::descriptor());
        list.push(ddp::descriptor());
        list.push(artnet::descriptor());
        list.push(govee::descriptor());
        list.push(wiz::descriptor());
        list.push(twinkly::descriptor());
        list.push(philips_hue::PhilipsHueDriver::descriptor());
        list.push(nanoleaf::NanoleafDriver::descriptor());
        list.push(lifx::LifxDriver::descriptor());
        list.push(yeelight::YeelightDriver::descriptor());
        list.push(kasa::KasaDriver::descriptor());
        list.push(elgato::ElgatoDriver::descriptor());
        list.push(ha_mqtt::HaMqttDriver::descriptor());
        list.push(OpenRgbBridgeDriver::descriptor());
        // Serial LED strip drivers
        list.push(serial_strip::descriptor_adalight());
        list.push(serial_strip::descriptor_tpm2());
        // Linux /sys/class/leds multicolor RGB driver
        list.push(sysfs_leds::SysfsLedsDriver::descriptor());
        // SMBus / I2C drivers (opt-in via smbus_enabled)
        list.push(ene_smbus::descriptor());
        list.push(dram_smbus::descriptor_corsair_dram());
        list.push(dram_smbus::descriptor_crucial_dram());
        list.push(dram_smbus::descriptor_kingston_fury());
        list.push(asrock::descriptor_asrock_smbus());
        list.push(gpu_i2c::descriptor_asus_gpu());
        list.push(gpu_i2c::descriptor_gigabyte_gpu());
        list.push(gpu_i2c::descriptor_msi_gpu());
        list.push(gpu_i2c::descriptor_evga_gpu());
        list.push(gpu_i2c::descriptor_sapphire_gpu());
        list.push(gpu_i2c::descriptor_palit_gpu());
        list.push(gpu_i2c::descriptor_zotac_gpu());
        list
    }

    /// HID interfaces that a driver would claim, without opening any of them.
    ///
    /// Used by the daemon's hotplug/permission watcher to notice controllers that
    /// appear later (USB re-enumeration after resume, or a `uaccess` ACL granted
    /// only once the user's seat session becomes active after login).
    pub fn hid_candidates(&self, hid: &dyn HidTransport) -> Vec<HidDeviceInfo> {
        let Ok(devices) = hid.enumerate() else {
            return Vec::new();
        };
        let dedicated = self.dedicated_vid_pids();
        devices
            .into_iter()
            .filter(|dev| {
                self.hid_plugins.iter().any(|p| p.matches(dev))
                    || (!dedicated.contains(&(dev.vendor_id, dev.product_id))
                        && self.lamparray_plugin.matches(dev))
            })
            .collect()
    }

    fn dedicated_vid_pids(&self) -> HashSet<(u16, u16)> {
        self.hid_plugins
            .iter()
            .flat_map(|p| p.descriptor().devices)
            .map(|d| (d.vendor_id, d.product_id))
            .collect()
    }

    pub fn detect_all(
        &self,
        transport: &dyn HidTransport,
        config: &AppConfig,
    ) -> Vec<Box<dyn RgbController>> {
        let http: Arc<dyn HttpTransport> = Arc::new(UreqHttpTransport::new());
        let udp: Arc<dyn UdpTransport> = Arc::new(StdUdpTransport::new());
        let tcp: Arc<dyn TcpTransport> = Arc::new(StdTcpTransport::new());
        let sysfs: Arc<dyn SysfsTransport> = Arc::new(LinuxSysfsTransport::new());
        let serial = OsSerialTransport::new();
        let smbus = default_smbus_transport();
        self.detect_with_all_transports(
            transport,
            http,
            udp,
            tcp,
            &serial,
            sysfs,
            smbus.as_ref(),
            config,
        )
    }

    pub fn detect_with_transports(
        &self,
        hid: &dyn HidTransport,
        http: Arc<dyn HttpTransport>,
        udp: Arc<dyn UdpTransport>,
        serial: &dyn SerialTransport,
        smbus: &dyn SmbusTransport,
        config: &AppConfig,
    ) -> Vec<Box<dyn RgbController>> {
        let tcp: Arc<dyn TcpTransport> = Arc::new(StdTcpTransport::new());
        let sysfs: Arc<dyn SysfsTransport> = Arc::new(LinuxSysfsTransport::new());
        self.detect_with_all_transports(hid, http, udp, tcp, serial, sysfs, smbus, config)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn detect_with_all_transports(
        &self,
        hid: &dyn HidTransport,
        http: Arc<dyn HttpTransport>,
        udp: Arc<dyn UdpTransport>,
        tcp: Arc<dyn TcpTransport>,
        serial: &dyn SerialTransport,
        sysfs: Arc<dyn SysfsTransport>,
        smbus: &dyn SmbusTransport,
        config: &AppConfig,
    ) -> Vec<Box<dyn RgbController>> {
        let mut found: Vec<Box<dyn RgbController>> = Vec::new();

        // Collect all VID:PIDs owned by dedicated vendor HID drivers so HID LampArray
        // never double-claims an auxiliary interface (e.g. ASUS 0b05:19af interface 3).
        let dedicated_vid_pids = self.dedicated_vid_pids();

        // hidapi on Linux reports one entry per top-level usage, all with the same
        // hidraw path. Open each path at most once so a controller never appears
        // twice (two handles racing on one device).
        let mut opened_paths: HashSet<String> = HashSet::new();
        if let Ok(hid_devices) = hid.enumerate() {
            for dev in &hid_devices {
                if opened_paths.contains(&dev.path) {
                    continue;
                }
                let mut matched_vendor = false;
                for plugin in &self.hid_plugins {
                    if plugin.matches(dev) {
                        matched_vendor = true;
                        match plugin.open(dev, hid) {
                            Ok(mut ctrl) => {
                                apply_saved_zone_sizes(ctrl.as_mut(), config);
                                opened_paths.insert(dev.path.clone());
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
                if !matched_vendor
                    && !dedicated_vid_pids.contains(&(dev.vendor_id, dev.product_id))
                    && self.lamparray_plugin.matches(dev)
                {
                    match self.lamparray_plugin.open(dev, hid) {
                        Ok(mut ctrl) => {
                            apply_saved_zone_sizes(ctrl.as_mut(), config);
                            opened_paths.insert(dev.path.clone());
                            found.push(ctrl);
                        }
                        Err(e) => {
                            eprintln!(
                                "[argbfy] skipped LampArray {:04x}:{:04x} ({}): {e}",
                                dev.vendor_id, dev.product_id, dev.path
                            );
                        }
                    }
                }
            }
        }

        // Network controllers
        for endpoint in &config.wled_endpoints {
            match wled::WledController::connect_with_transport(endpoint, http.clone()) {
                Ok(ctrl) => found.push(Box::new(ctrl)),
                Err(e) => eprintln!("[argbfy] WLED endpoint '{endpoint}' unreachable: {e}"),
            }
        }
        for ep in &config.e131_endpoints {
            found.push(Box::new(e131::E131Controller::with_transport(
                ep.clone(),
                udp.clone(),
            )));
        }
        for ep in &config.ddp_endpoints {
            found.push(Box::new(ddp::DdpController::with_transport(
                ep.clone(),
                udp.clone(),
            )));
        }
        for ep in &config.artnet_endpoints {
            found.push(Box::new(artnet::ArtNetController::with_transport(
                ep.clone(),
                udp.clone(),
            )));
        }
        for ep in &config.govee_endpoints {
            found.push(Box::new(govee::GoveeController::with_transport(
                ep.clone(),
                udp.clone(),
            )));
        }
        for ep in &config.wiz_endpoints {
            found.push(Box::new(wiz::WizController::with_transport(
                ep.clone(),
                udp.clone(),
            )));
        }
        for ep in &config.twinkly_endpoints {
            match twinkly::TwinklyController::connect_with_transports(ep, http.clone(), udp.clone())
            {
                Ok(ctrl) => found.push(Box::new(ctrl)),
                Err(e) => eprintln!("[argbfy] Twinkly endpoint '{}' unreachable: {e}", ep.host),
            }
        }

        for ep in &config.hue_endpoints {
            found.push(philips_hue::PhilipsHueDriver::connect(ep, http.clone()));
        }
        for ep in &config.nanoleaf_endpoints {
            found.push(nanoleaf::NanoleafDriver::connect(ep, http.clone()));
        }
        for ep in &config.lifx_endpoints {
            found.push(lifx::LifxDriver::connect(ep, udp.clone()));
        }
        for ep in &config.yeelight_endpoints {
            found.push(yeelight::YeelightDriver::connect(ep, tcp.clone()));
        }
        for ep in &config.kasa_endpoints {
            found.push(kasa::KasaDriver::connect(ep, tcp.clone()));
        }
        for ep in &config.elgato_endpoints {
            found.push(elgato::ElgatoDriver::connect(ep, http.clone()));
        }
        for ep in &config.ha_mqtt_endpoints {
            found.push(ha_mqtt::HaMqttDriver::connect(ep, tcp.clone()));
        }
        for ep in &config.openrgb_bridge_endpoints {
            match OpenRgbBridgeDriver::connect(ep, tcp.clone()) {
                Ok(mut bridged) => found.append(&mut bridged),
                Err(e) => eprintln!(
                    "[argbfy] OpenRGB bridge '{}:{}' unreachable: {e}",
                    ep.host, ep.port
                ),
            }
        }

        // Linux /sys/class/leds multicolor/RGB LEDs
        if config.sysfs_leds_enabled {
            if let Ok(mut leds) = sysfs_leds::SysfsLedsDriver::detect(sysfs) {
                found.append(&mut leds);
            }
        }

        // Serial LED strips
        for strip in &config.serial_strips {
            match serial_strip::SerialStripController::open(strip, serial) {
                Ok(ctrl) => found.push(Box::new(ctrl)),
                Err(e) => eprintln!("[argbfy] serial strip '{}' unavailable: {e}", strip.port),
            }
        }

        // SMBus / I2C controllers (strictly opt-in via config.smbus_enabled)
        if config.smbus_enabled {
            if let Ok(buses) = smbus.enumerate_buses() {
                for bus_info in buses {
                    let Ok(mut probe_bus) = smbus.open_bus(bus_info.bus_id) else {
                        continue;
                    };
                    for (addr, dev_name, is_v2) in
                        ene_smbus::probe_ene_addresses(probe_bus.as_mut())
                    {
                        if let Ok(bus) = smbus.open_bus(bus_info.bus_id) {
                            found.push(Box::new(ene_smbus::EneSmbusController::new(
                                bus, addr, dev_name, is_v2,
                            )));
                        }
                    }
                    for addr in dram_smbus::probe_corsair_dram(probe_bus.as_mut()) {
                        if let Ok(bus) = smbus.open_bus(bus_info.bus_id) {
                            found.push(Box::new(dram_smbus::CorsairDramController::new(bus, addr)));
                        }
                    }
                    for addr in dram_smbus::probe_crucial_dram(probe_bus.as_mut()) {
                        if let Ok(bus) = smbus.open_bus(bus_info.bus_id) {
                            found.push(Box::new(dram_smbus::CrucialDramController::new(bus, addr)));
                        }
                    }
                    for (addr, is_ddr5) in dram_smbus::probe_kingston_fury(probe_bus.as_mut()) {
                        if let Ok(bus) = smbus.open_bus(bus_info.bus_id) {
                            found.push(Box::new(dram_smbus::KingstonFuryController::new(
                                bus, addr, is_ddr5,
                            )));
                        }
                    }
                    if let Some(addr) = gpu_i2c::probe_asus_gpu(probe_bus.as_mut()) {
                        if let Ok(bus) = smbus.open_bus(bus_info.bus_id) {
                            found.push(Box::new(gpu_i2c::AsusGpuI2cController::new(bus, addr)));
                        }
                    }
                    if let Some(addr) = gpu_i2c::probe_gigabyte_gpu(probe_bus.as_mut()) {
                        if let Ok(bus) = smbus.open_bus(bus_info.bus_id) {
                            found.push(Box::new(gpu_i2c::GigabyteGpuI2cController::new(bus, addr)));
                        }
                    }
                    if let Some(addr) = gpu_i2c::probe_msi_gpu(probe_bus.as_mut()) {
                        if let Ok(bus) = smbus.open_bus(bus_info.bus_id) {
                            found.push(Box::new(gpu_i2c::MsiGpuI2cController::new(bus, addr)));
                        }
                    }
                    if let Some((maj, min)) = asrock::probe_asrock_smbus(probe_bus.as_mut()) {
                        if let Ok(bus) = smbus.open_bus(bus_info.bus_id) {
                            found.push(Box::new(asrock::AsrockSmbusController::new(bus, maj, min)));
                        }
                    }
                    if let Some(addr) = gpu_i2c::probe_evga_gpu(probe_bus.as_mut()) {
                        if let Ok(bus) = smbus.open_bus(bus_info.bus_id) {
                            found.push(Box::new(gpu_i2c::EvgaGpuI2cController::new(bus, addr)));
                        }
                    }
                    if let Some(addr) = gpu_i2c::probe_sapphire_gpu(probe_bus.as_mut()) {
                        if let Ok(bus) = smbus.open_bus(bus_info.bus_id) {
                            found.push(Box::new(gpu_i2c::SapphireGpuI2cController::new(bus, addr)));
                        }
                    }
                    if let Some(addr) = gpu_i2c::probe_palit_gpu(probe_bus.as_mut()) {
                        if let Ok(bus) = smbus.open_bus(bus_info.bus_id) {
                            found.push(Box::new(gpu_i2c::PalitGpuI2cController::new(bus, addr)));
                        }
                    }
                    if let Some(addr) = gpu_i2c::probe_zotac_gpu(probe_bus.as_mut()) {
                        if let Ok(bus) = smbus.open_bus(bus_info.bus_id) {
                            found.push(Box::new(gpu_i2c::ZotacGpuI2cController::new(bus, addr)));
                        }
                    }
                }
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
                    "# {}\nSUBSYSTEM==\"hidraw\", ATTRS{{idVendor}}==\"{:04x}\", ATTRS{{idProduct}}==\"{:04x}\", MODE=\"0660\", TAG+=\"uaccess\"\n",
                    dev.model, dev.vendor_id, dev.product_id
                ));
            }
            out.push('\n');
        }
        out.push_str(
            "# Optional Linux SMBus/I2C access for DRAM and GPU controllers (requires smbus_enabled = true)\n\
             SUBSYSTEM==\"i2c-dev\", GROUP=\"i2c\", MODE=\"0660\", TAG+=\"uaccess\"\n",
        );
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
    use crate::transport::{
        MockHidHandle, MockHidTransport, MockHttpTransport, MockSerialHandle, MockSerialTransport,
        MockSmbusBus, MockSmbusTransport, MockUdpTransport, SmbusBusInfo,
    };

    #[test]
    fn same_hidraw_path_listed_per_usage_is_opened_once() {
        let mut hid = MockHidTransport::new();
        for usage in [(0xFF00u16, 0x0001u16), (0x0001, 0x0006)] {
            hid.add_device(
                HidDeviceInfo {
                    path: "/dev/hidraw9".into(),
                    vendor_id: 0x1B1C,
                    product_id: 0x0C0B,
                    serial_number: "X".into(),
                    manufacturer: "Corsair".into(),
                    product: "Lighting Node Pro".into(),
                    interface_number: 0,
                    usage_page: usage.0,
                    usage: usage.1,
                },
                MockHidHandle::new(),
            );
        }
        let cfg = AppConfig {
            sysfs_leds_enabled: false,
            ..AppConfig::default()
        };
        let found = DriverRegistry::new().detect_with_transports(
            &hid,
            Arc::new(MockHttpTransport::new()),
            Arc::new(MockUdpTransport::new()),
            &MockSerialTransport::new(),
            &MockSmbusTransport::new(),
            &cfg,
        );
        let n = found
            .iter()
            .filter(|c| c.info().location == "/dev/hidraw9")
            .count();
        assert_eq!(n, 1, "one controller per hidraw path");
    }

    #[test]
    fn registry_detects_multiple_vendors_and_generates_udev() {
        let registry = DriverRegistry::new();
        let rules = registry.generate_udev_rules();
        assert!(rules.contains(r#"idVendor}=="0b05", ATTRS{idProduct}=="19af""#));
        assert!(rules.contains(r#"idVendor}=="1b1c", ATTRS{idProduct}=="0c0b""#));
        assert!(rules.contains(r#"idVendor}=="1532", ATTRS{idProduct}=="0f1f""#));
        assert!(rules.contains(r#"idVendor}=="3061", ATTRS{idProduct}=="4714""#));
        assert!(rules.contains(r#"idVendor}=="2486", ATTRS{idProduct}=="3204""#));
        assert!(rules.contains(r#"SUBSYSTEM=="i2c-dev""#));
        let mut rule_lines = 0usize;
        for (idx, line) in rules.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            assert!(
                !trimmed.contains('#'),
                "udev rule on line {} contains inline comment: {line}",
                idx + 1
            );
            rule_lines += 1;
        }
        assert!(
            rule_lines >= 1200,
            "expected at least 1200 udev rule lines, got {rule_lines}"
        );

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
        // Interface 3 (LampArray) of ASUS 0b05:19af must NOT be double-matched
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

    #[test]
    fn no_duplicate_vid_pids_across_all_drivers() {
        let registry = DriverRegistry::new();
        let mut seen = HashSet::new();
        let mut total = 0usize;
        for desc in registry.descriptors() {
            for dev in desc.devices {
                let key = (dev.vendor_id, dev.product_id);
                assert!(
                    seen.insert(key),
                    "Duplicate USB VID:PID {:04x}:{:04x} in driver {} ({})",
                    dev.vendor_id,
                    dev.product_id,
                    desc.id,
                    dev.model
                );
                total += 1;
            }
        }
        assert!(
            total >= 250,
            "expected >= 250 verified USB IDs, got {total}"
        );
    }

    #[test]
    fn registry_detects_all_five_transports_and_respects_smbus_opt_in() {
        let registry = DriverRegistry::new();
        let mut hid = MockHidTransport::new();
        let lamp = MockHidHandle::new();
        let mut attr = vec![0u8; 23];
        attr[0] = 1;
        attr[1..3].copy_from_slice(&8u16.to_le_bytes());
        lamp.push_feature_response(attr);
        hid.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw-lamp".into(),
                vendor_id: 0x045E,
                product_id: 0x0999,
                serial_number: "L1".into(),
                manufacturer: "Generic".into(),
                product: "LampArray".into(),
                interface_number: 0,
                usage_page: 0x0059,
                usage: 0x0001,
            },
            lamp,
        );

        let http = Arc::new(MockHttpTransport::new());
        http.push_response(
            200,
            r#"{"name":"WLED","ver":"0.14","mac":"aa","leds":{"count":30}}"#,
        );
        let udp = Arc::new(MockUdpTransport::new());
        let mut serial = MockSerialTransport::new();
        serial.add_port("/dev/ttyUSB0", MockSerialHandle::new());

        let mut smbus = MockSmbusTransport::new();
        let bus = MockSmbusBus::new(SmbusBusInfo {
            bus_id: 0,
            name: "SMBus PIIX4".into(),
            pci_vendor: 0x1022,
            pci_device: 0x790B,
            pci_subvendor: 0,
            pci_subdevice: 0,
        });
        bus.set_paged_bytes(0x70, 0x1000, b"AUDA0-E6K5-0101\0");
        smbus.add_bus(bus);

        let mut cfg = AppConfig::default();
        cfg.wled_endpoints.push("192.168.1.42".into());
        cfg.artnet_endpoints.push(crate::config::ArtNetEndpoint {
            host: "192.168.1.80".into(),
            port: 6454,
            universe: 0,
            led_count: 60,
            name: "ArtNet".into(),
        });
        cfg.serial_strips.push(crate::config::SerialStripConfig {
            port: "/dev/ttyUSB0".into(),
            protocol: crate::config::SerialStripProtocol::Adalight,
            baud_rate: 115_200,
            led_count: 30,
            name: "Ada".into(),
        });

        // With smbus_enabled = false (default), SMBus must NOT be probed
        let found_no_smbus =
            registry.detect_with_transports(&hid, http.clone(), udp.clone(), &serial, &smbus, &cfg);
        assert_eq!(found_no_smbus.len(), 4);
        assert!(!found_no_smbus
            .iter()
            .any(|c| c.info().driver == "ene-smbus"));

        // With smbus_enabled = true, SMBus ENE DRAM is detected
        http.push_response(
            200,
            r#"{"name":"WLED","ver":"0.14","mac":"aa","leds":{"count":30}}"#,
        );
        cfg.smbus_enabled = true;
        let found_with_smbus =
            registry.detect_with_transports(&hid, http, udp, &serial, &smbus, &cfg);
        assert_eq!(found_with_smbus.len(), 5);
        assert!(found_with_smbus
            .iter()
            .any(|c| c.info().driver == "ene-smbus"));
    }

    #[test]
    fn conformance_zero_duplicate_vid_pids_across_all_hid_drivers() {
        let registry = DriverRegistry::new();
        let mut seen: std::collections::HashMap<(u16, u16), &'static str> =
            std::collections::HashMap::new();
        let mut total_ids = 0usize;
        for desc in registry.descriptors() {
            for dev in &desc.devices {
                total_ids += 1;
                if let Some(prev) = seen.insert((dev.vendor_id, dev.product_id), desc.id) {
                    panic!(
                        "Duplicate VID:PID {:04x}:{:04x} ({}) in driver '{}' (already owned by '{}')",
                        dev.vendor_id, dev.product_id, dev.model, desc.id, prev
                    );
                }
            }
        }
        assert!(
            total_ids >= 1000,
            "expected >= 1000 verified USB VID:PIDs, got {total_ids}"
        );
        assert!(
            registry.descriptors().len() >= 45,
            "expected >= 45 drivers, got {}",
            registry.descriptors().len()
        );
    }
}
