//! MSI Mystic Light USB Mainboard HID feature-report driver.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, ModeCapabilities, Result, RgbController, Zone,
    ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const MSI_VID_1: u16 = 0x1462;
pub const MSI_VID_2: u16 = 0x0DB0;
const REPORT_ID: u8 = 0x52;
const REPORT_LEN: usize = 185;

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-1720",
        vendor_id: MSI_VID_1,
        product_id: 0x1720,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-3EA4",
        vendor_id: MSI_VID_1,
        product_id: 0x3EA4,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-4459",
        vendor_id: MSI_VID_1,
        product_id: 0x4459,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7B10",
        vendor_id: MSI_VID_1,
        product_id: 0x7B10,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7B12",
        vendor_id: MSI_VID_1,
        product_id: 0x7B12,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7B16",
        vendor_id: MSI_VID_1,
        product_id: 0x7B16,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7B17",
        vendor_id: MSI_VID_1,
        product_id: 0x7B17,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7B18",
        vendor_id: MSI_VID_1,
        product_id: 0x7B18,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7B50",
        vendor_id: MSI_VID_1,
        product_id: 0x7B50,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7B85",
        vendor_id: MSI_VID_1,
        product_id: 0x7B85,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7B92",
        vendor_id: MSI_VID_1,
        product_id: 0x7B92,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7B93",
        vendor_id: MSI_VID_1,
        product_id: 0x7B93,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7B94",
        vendor_id: MSI_VID_1,
        product_id: 0x7B94,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7B96",
        vendor_id: MSI_VID_1,
        product_id: 0x7B96,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C02",
        vendor_id: MSI_VID_1,
        product_id: 0x7C02,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C34",
        vendor_id: MSI_VID_1,
        product_id: 0x7C34,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C35",
        vendor_id: MSI_VID_1,
        product_id: 0x7C35,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C36",
        vendor_id: MSI_VID_1,
        product_id: 0x7C36,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C37",
        vendor_id: MSI_VID_1,
        product_id: 0x7C37,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C42",
        vendor_id: MSI_VID_1,
        product_id: 0x7C42,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C56",
        vendor_id: MSI_VID_1,
        product_id: 0x7C56,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C59",
        vendor_id: MSI_VID_1,
        product_id: 0x7C59,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C60",
        vendor_id: MSI_VID_1,
        product_id: 0x7C60,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C67",
        vendor_id: MSI_VID_1,
        product_id: 0x7C67,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C70",
        vendor_id: MSI_VID_1,
        product_id: 0x7C70,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C71",
        vendor_id: MSI_VID_1,
        product_id: 0x7C71,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C73",
        vendor_id: MSI_VID_1,
        product_id: 0x7C73,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C75",
        vendor_id: MSI_VID_1,
        product_id: 0x7C75,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C76",
        vendor_id: MSI_VID_1,
        product_id: 0x7C76,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C77",
        vendor_id: MSI_VID_1,
        product_id: 0x7C77,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C79",
        vendor_id: MSI_VID_1,
        product_id: 0x7C79,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C80",
        vendor_id: MSI_VID_1,
        product_id: 0x7C80,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C81",
        vendor_id: MSI_VID_1,
        product_id: 0x7C81,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C82",
        vendor_id: MSI_VID_1,
        product_id: 0x7C82,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C83",
        vendor_id: MSI_VID_1,
        product_id: 0x7C83,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C84",
        vendor_id: MSI_VID_1,
        product_id: 0x7C84,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C85",
        vendor_id: MSI_VID_1,
        product_id: 0x7C85,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C86",
        vendor_id: MSI_VID_1,
        product_id: 0x7C86,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C87",
        vendor_id: MSI_VID_1,
        product_id: 0x7C87,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C88",
        vendor_id: MSI_VID_1,
        product_id: 0x7C88,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C89",
        vendor_id: MSI_VID_1,
        product_id: 0x7C89,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C90",
        vendor_id: MSI_VID_1,
        product_id: 0x7C90,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C91",
        vendor_id: MSI_VID_1,
        product_id: 0x7C91,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C92",
        vendor_id: MSI_VID_1,
        product_id: 0x7C92,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C94",
        vendor_id: MSI_VID_1,
        product_id: 0x7C94,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C95",
        vendor_id: MSI_VID_1,
        product_id: 0x7C95,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C96",
        vendor_id: MSI_VID_1,
        product_id: 0x7C96,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C98",
        vendor_id: MSI_VID_1,
        product_id: 0x7C98,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7C99",
        vendor_id: MSI_VID_1,
        product_id: 0x7C99,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D03",
        vendor_id: MSI_VID_1,
        product_id: 0x7D03,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D04",
        vendor_id: MSI_VID_1,
        product_id: 0x7D04,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D06",
        vendor_id: MSI_VID_1,
        product_id: 0x7D06,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D07",
        vendor_id: MSI_VID_1,
        product_id: 0x7D07,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D08",
        vendor_id: MSI_VID_1,
        product_id: 0x7D08,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D09",
        vendor_id: MSI_VID_1,
        product_id: 0x7D09,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D13",
        vendor_id: MSI_VID_1,
        product_id: 0x7D13,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D14",
        vendor_id: MSI_VID_1,
        product_id: 0x7D14,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D15",
        vendor_id: MSI_VID_1,
        product_id: 0x7D15,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D17",
        vendor_id: MSI_VID_1,
        product_id: 0x7D17,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D18",
        vendor_id: MSI_VID_1,
        product_id: 0x7D18,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D19",
        vendor_id: MSI_VID_1,
        product_id: 0x7D19,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D20",
        vendor_id: MSI_VID_1,
        product_id: 0x7D20,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D25",
        vendor_id: MSI_VID_1,
        product_id: 0x7D25,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D27",
        vendor_id: MSI_VID_1,
        product_id: 0x7D27,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D28",
        vendor_id: MSI_VID_1,
        product_id: 0x7D28,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D29",
        vendor_id: MSI_VID_1,
        product_id: 0x7D29,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D30",
        vendor_id: MSI_VID_1,
        product_id: 0x7D30,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D31",
        vendor_id: MSI_VID_1,
        product_id: 0x7D31,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D32",
        vendor_id: MSI_VID_1,
        product_id: 0x7D32,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D33",
        vendor_id: MSI_VID_1,
        product_id: 0x7D33,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D36",
        vendor_id: MSI_VID_1,
        product_id: 0x7D36,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D37",
        vendor_id: MSI_VID_1,
        product_id: 0x7D37,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D38",
        vendor_id: MSI_VID_1,
        product_id: 0x7D38,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D40",
        vendor_id: MSI_VID_1,
        product_id: 0x7D40,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D41",
        vendor_id: MSI_VID_1,
        product_id: 0x7D41,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D42",
        vendor_id: MSI_VID_1,
        product_id: 0x7D42,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D43",
        vendor_id: MSI_VID_1,
        product_id: 0x7D43,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D46",
        vendor_id: MSI_VID_1,
        product_id: 0x7D46,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D50",
        vendor_id: MSI_VID_1,
        product_id: 0x7D50,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D51",
        vendor_id: MSI_VID_1,
        product_id: 0x7D51,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D52",
        vendor_id: MSI_VID_1,
        product_id: 0x7D52,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D53",
        vendor_id: MSI_VID_1,
        product_id: 0x7D53,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D54",
        vendor_id: MSI_VID_1,
        product_id: 0x7D54,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D59",
        vendor_id: MSI_VID_1,
        product_id: 0x7D59,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D67",
        vendor_id: MSI_VID_1,
        product_id: 0x7D67,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D69",
        vendor_id: MSI_VID_1,
        product_id: 0x7D69,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D70",
        vendor_id: MSI_VID_1,
        product_id: 0x7D70,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D73",
        vendor_id: MSI_VID_1,
        product_id: 0x7D73,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D74",
        vendor_id: MSI_VID_1,
        product_id: 0x7D74,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D75",
        vendor_id: MSI_VID_1,
        product_id: 0x7D75,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D76",
        vendor_id: MSI_VID_1,
        product_id: 0x7D76,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D77",
        vendor_id: MSI_VID_1,
        product_id: 0x7D77,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D78",
        vendor_id: MSI_VID_1,
        product_id: 0x7D78,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D86",
        vendor_id: MSI_VID_1,
        product_id: 0x7D86,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D88",
        vendor_id: MSI_VID_1,
        product_id: 0x7D88,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D89",
        vendor_id: MSI_VID_1,
        product_id: 0x7D89,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D90",
        vendor_id: MSI_VID_1,
        product_id: 0x7D90,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D91",
        vendor_id: MSI_VID_1,
        product_id: 0x7D91,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D93",
        vendor_id: MSI_VID_1,
        product_id: 0x7D93,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D96",
        vendor_id: MSI_VID_1,
        product_id: 0x7D96,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D97",
        vendor_id: MSI_VID_1,
        product_id: 0x7D97,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D98",
        vendor_id: MSI_VID_1,
        product_id: 0x7D98,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7D99",
        vendor_id: MSI_VID_1,
        product_id: 0x7D99,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E01",
        vendor_id: MSI_VID_1,
        product_id: 0x7E01,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E03",
        vendor_id: MSI_VID_1,
        product_id: 0x7E03,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E06",
        vendor_id: MSI_VID_1,
        product_id: 0x7E06,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E07",
        vendor_id: MSI_VID_1,
        product_id: 0x7E07,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E09",
        vendor_id: MSI_VID_1,
        product_id: 0x7E09,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E10",
        vendor_id: MSI_VID_1,
        product_id: 0x7E10,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E20",
        vendor_id: MSI_VID_1,
        product_id: 0x7E20,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E30",
        vendor_id: MSI_VID_1,
        product_id: 0x7E30,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E32",
        vendor_id: MSI_VID_1,
        product_id: 0x7E32,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E34",
        vendor_id: MSI_VID_1,
        product_id: 0x7E34,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E59",
        vendor_id: MSI_VID_1,
        product_id: 0x7E59,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E66",
        vendor_id: MSI_VID_1,
        product_id: 0x7E66,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E70",
        vendor_id: MSI_VID_1,
        product_id: 0x7E70,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E76",
        vendor_id: MSI_VID_1,
        product_id: 0x7E76,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E80",
        vendor_id: MSI_VID_1,
        product_id: 0x7E80,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E81",
        vendor_id: MSI_VID_1,
        product_id: 0x7E81,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-7E86",
        vendor_id: MSI_VID_1,
        product_id: 0x7E86,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-905D",
        vendor_id: MSI_VID_1,
        product_id: 0x905D,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light MS-B926",
        vendor_id: MSI_VID_1,
        product_id: 0xB926,
    },
    SupportedDevice {
        vendor: "MSI",
        model: "Mystic Light Common / X870",
        vendor_id: MSI_VID_2,
        product_id: 0x0076,
    },
];

pub struct MsiMysticLightDriver;

impl HidDriverPlugin for MsiMysticLightDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "msi-mystic-light",
            vendor: "MSI",
            protocol: "MSI Mystic Light HID Feature Report (0x52, 185 bytes)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        SUPPORTED
            .iter()
            .any(|d| d.vendor_id == dev.vendor_id && d.product_id == dev.product_id)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(MsiMysticLightController::new(dev, handle)))
    }
}

pub struct MsiMysticLightController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    zone_colors: Vec<Rgb>,
    brightness: u8,
}

impl MsiMysticLightController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Self {
        let zones = vec![
            Zone {
                name: "JRGB1".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            },
            Zone {
                name: "JRAINBOW1".into(),
                zone_type: ZoneType::Linear,
                leds_count: 60,
                leds_min: 0,
                leds_max: 120,
            },
            Zone {
                name: "JRAINBOW2".into(),
                zone_type: ZoneType::Linear,
                leds_count: 60,
                leds_min: 0,
                leds_max: 120,
            },
            Zone {
                name: "Onboard LEDs".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            },
        ];
        let mut static_mode = Mode::hardware_effect("Static", 0x01, true);
        static_mode.capabilities = ModeCapabilities {
            mode_specific_color: true,
            hardware_brightness: true,
            ..Default::default()
        };
        static_mode.brightness_max = 100;
        static_mode.brightness = 100;

        Self {
            handle,
            info: DeviceInfo {
                driver: "msi-mystic-light".to_string(),
                vendor: "MSI".to_string(),
                name: if dev.product.is_empty() {
                    format!("MSI Mystic Light ({:04X})", dev.product_id)
                } else {
                    dev.product.clone()
                },
                description: "MSI Mystic Light USB Mainboard Controller".to_string(),
                device_type: DeviceType::Motherboard,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zone_colors: vec![Rgb::BLACK; zones.len()],
            zones,
            modes: vec![
                Mode::direct(0x01),
                Mode::hardware_effect("Off", 0x00, false),
                static_mode,
                Mode::hardware_effect("Breathing", 0x02, true),
                Mode::hardware_effect("Flashing", 0x03, true),
                Mode::hardware_effect("Rainbow", 0x19, false),
            ],
            active_mode: 0,
            brightness: 100,
        }
    }

    fn flush_feature_report(&mut self, effect: u8) -> Result<()> {
        let mut report = [0u8; REPORT_LEN];
        report[0] = REPORT_ID;
        let bri_nibble = ((u16::from(self.brightness) * 10) / 100).min(10) as u8;
        for (idx, color) in self.zone_colors.iter().enumerate() {
            let off = 1 + idx * 10;
            if off + 9 >= REPORT_LEN {
                break;
            }
            report[off] = effect;
            report[off + 1] = color.r;
            report[off + 2] = color.g;
            report[off + 3] = color.b;
            report[off + 4] = (bri_nibble << 2) | 0x01;
            report[off + 5] = color.r;
            report[off + 6] = color.g;
            report[off + 7] = color.b;
            report[off + 8] = 0x80;
        }
        self.handle.send_feature_report(&report)
    }
}

impl RgbController for MsiMysticLightController {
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
        if let Some(b) = brightness_pct {
            self.brightness = b.min(100);
        }
        if let Some(c) = color {
            self.zone_colors.fill(c);
        }
        self.flush_feature_report(mode.value as u8)
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx >= self.zones.len() {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        self.zone_colors[zone_idx] = colors.first().copied().unwrap_or(Rgb::BLACK);
        self.active_mode = 0;
        self.flush_feature_report(0x01)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockHidHandle;

    #[test]
    fn msi_sends_185_byte_feature_report() {
        let handle = MockHidHandle::new();
        let dev = HidDeviceInfo {
            path: "/dev/hidraw6".into(),
            vendor_id: MSI_VID_1,
            product_id: 0x7C91,
            serial_number: "MSI1".into(),
            manufacturer: "MSI".into(),
            product: "MYSTIC LIGHT".into(),
            interface_number: 0,
            usage_page: 0,
            usage: 0,
        };
        let mut ctrl = MsiMysticLightController::new(&dev, Box::new(handle.clone()));
        ctrl.set_mode(2, Some(Rgb::new(0xFF, 0x10, 0x20)), Some(50))
            .unwrap();
        let reports = handle.recorded_feature_writes();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].len(), REPORT_LEN);
        assert_eq!(reports[0][0], REPORT_ID);
        assert_eq!(reports[0][2], 0xFF);
        assert_eq!(reports[0][3], 0x10);
        assert_eq!(reports[0][4], 0x20);
    }
}
