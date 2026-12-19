//! Razer Chroma Addressable RGB Controller (0x1532:0x0F1F) USB HID driver.
//!
//! Uses Razer's 90-byte feature report protocol with XOR CRC at byte 88.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, ModeCapabilities, Result, RgbController, Zone,
    ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const RAZER_VID: u16 = 0x1532;
pub const RAZER_CHROMA_ARGB_PID: u16 = 0x0F1F;
const RAZER_REPORT_LEN: usize = 91; // 1 report ID + 90-byte Razer report
const TX_ID: u8 = 0x1F;

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "Razer",
        model: "Mouse Dock Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x007E,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Strider Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0C05,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Goliathus Chroma 3XL",
        vendor_id: RAZER_VID,
        product_id: 0x0C06,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Chroma Mug Holder",
        vendor_id: RAZER_VID,
        product_id: 0x0F07,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Base Station Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F08,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Chroma HDK",
        vendor_id: RAZER_VID,
        product_id: 0x0F09,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Laptop Stand Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F0D,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Chroma PC Case Lighting Kit",
        vendor_id: RAZER_VID,
        product_id: 0x0F0E,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Mouse Bungee V3 Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F1D,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Chroma Addressable RGB Controller",
        vendor_id: RAZER_VID,
        product_id: RAZER_CHROMA_ARGB_PID,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Base Station V2 Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F20,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Thunderbolt 4 Dock Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F21,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Charging Pad Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F26,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Laptop Stand Chroma V2",
        vendor_id: RAZER_VID,
        product_id: 0x0F2B,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Hanbo Chroma AIO",
        vendor_id: RAZER_VID,
        product_id: 0x0F35,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Thunderbolt 5 Dock Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F52,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow 2019",
        vendor_id: 0x1532,
        product_id: 0x0241,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow Chroma",
        vendor_id: 0x1532,
        product_id: 0x0203,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow Chroma Tournament Edition",
        vendor_id: 0x1532,
        product_id: 0x0209,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow Chroma V2",
        vendor_id: 0x1532,
        product_id: 0x0221,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow Elite",
        vendor_id: 0x1532,
        product_id: 0x0228,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow Overwatch",
        vendor_id: 0x1532,
        product_id: 0x0211,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V3",
        vendor_id: 0x1532,
        product_id: 0x024E,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V3 Pro (Wired)",
        vendor_id: 0x1532,
        product_id: 0x025A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V3 Pro (Bluetooth)",
        vendor_id: 0x1532,
        product_id: 0x025B,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V3 Pro (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x025C,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V3 TKL",
        vendor_id: 0x1532,
        product_id: 0x0A24,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V3 Mini (Wired)",
        vendor_id: 0x1532,
        product_id: 0x0258,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V3 Mini (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x0271,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V4 Pro 75% (Wired)",
        vendor_id: 0x1532,
        product_id: 0x02B3,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V4 Pro 75% (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x02B4,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V4 75% (Wired)",
        vendor_id: 0x1532,
        product_id: 0x02A5,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V4 X",
        vendor_id: 0x1532,
        product_id: 0x0293,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V4 TKL (Wired)",
        vendor_id: 0x1532,
        product_id: 0x02D7,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V4 TKL (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x02D5,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V4 Low Profile TKL (Wired)",
        vendor_id: 0x1532,
        product_id: 0x02D4,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow V4 Low Profile TKL (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x02D2,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow X Chroma",
        vendor_id: 0x1532,
        product_id: 0x0216,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blackwidow X Chroma Tournament Edition",
        vendor_id: 0x1532,
        product_id: 0x021A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Cynosa Chroma",
        vendor_id: 0x1532,
        product_id: 0x022A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Cynosa Chroma V2",
        vendor_id: 0x1532,
        product_id: 0x025E,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Cynosa Lite",
        vendor_id: 0x1532,
        product_id: 0x023F,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathstalker Chroma",
        vendor_id: 0x1532,
        product_id: 0x0204,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathstalker V2",
        vendor_id: 0x1532,
        product_id: 0x0295,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathstalker V2 Pro TKL (Wired)",
        vendor_id: 0x1532,
        product_id: 0x0298,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathstalker V2 Pro TKL (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x0296,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathstalker V2 Pro (Wired)",
        vendor_id: 0x1532,
        product_id: 0x0292,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathstalker V2 Pro (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x0290,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Huntsman",
        vendor_id: 0x1532,
        product_id: 0x0227,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Huntsman Elite",
        vendor_id: 0x1532,
        product_id: 0x0226,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Huntsman Mini",
        vendor_id: 0x1532,
        product_id: 0x0257,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Huntsman Mini Analog",
        vendor_id: 0x1532,
        product_id: 0x0282,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Huntsman Tournament Edition",
        vendor_id: 0x1532,
        product_id: 0x0243,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Huntsman V2 Analog",
        vendor_id: 0x1532,
        product_id: 0x0266,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Huntsman V2 TKL",
        vendor_id: 0x1532,
        product_id: 0x026B,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Huntsman V2",
        vendor_id: 0x1532,
        product_id: 0x026C,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Huntsman V3 Pro",
        vendor_id: 0x1532,
        product_id: 0x02A6,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Huntsman V3 Pro TKL White",
        vendor_id: 0x1532,
        product_id: 0x02A7,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Huntsman V3 HE Magnetic Mini",
        vendor_id: 0x1532,
        product_id: 0x02E4,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Ornata Chroma",
        vendor_id: 0x1532,
        product_id: 0x021E,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Ornata Chroma V2",
        vendor_id: 0x1532,
        product_id: 0x025D,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Ornata V3",
        vendor_id: 0x1532,
        product_id: 0x028F,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Ornata V3 Rev2",
        vendor_id: 0x1532,
        product_id: 0x02A1,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Ornata V3 TKL",
        vendor_id: 0x1532,
        product_id: 0x02A3,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Ornata V3 X",
        vendor_id: 0x1532,
        product_id: 0x0294,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Ornata V3 X Rev2",
        vendor_id: 0x1532,
        product_id: 0x02A2,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade (2016)",
        vendor_id: 0x1532,
        product_id: 0x020F,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade (Late 2016)",
        vendor_id: 0x1532,
        product_id: 0x0224,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 14 (2021)",
        vendor_id: 0x1532,
        product_id: 0x0270,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 14 (2022)",
        vendor_id: 0x1532,
        product_id: 0x028C,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 14 (2023)",
        vendor_id: 0x1532,
        product_id: 0x029D,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (2022)",
        vendor_id: 0x1532,
        product_id: 0x028A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (2018 Advanced)",
        vendor_id: 0x1532,
        product_id: 0x0233,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (2018 Base)",
        vendor_id: 0x1532,
        product_id: 0x023B,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (2018 Mercury)",
        vendor_id: 0x1532,
        product_id: 0x0240,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (2019 Advanced)",
        vendor_id: 0x1532,
        product_id: 0x023A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (2019 Base)",
        vendor_id: 0x1532,
        product_id: 0x0246,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (2019 Mercury)",
        vendor_id: 0x1532,
        product_id: 0x0245,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (2019 Studio)",
        vendor_id: 0x1532,
        product_id: 0x024D,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (2020 Advanced)",
        vendor_id: 0x1532,
        product_id: 0x0253,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (2020 Base)",
        vendor_id: 0x1532,
        product_id: 0x0255,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (Late 2020)",
        vendor_id: 0x1532,
        product_id: 0x0268,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (2021 Advanced)",
        vendor_id: 0x1532,
        product_id: 0x026D,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (Late 2021 Advanced)",
        vendor_id: 0x1532,
        product_id: 0x0276,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (2021 Base)",
        vendor_id: 0x1532,
        product_id: 0x026F,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade 15 (2021 Base)",
        vendor_id: 0x1532,
        product_id: 0x027A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Pro (2016)",
        vendor_id: 0x1532,
        product_id: 0x0210,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Pro (2017)",
        vendor_id: 0x1532,
        product_id: 0x0225,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Pro (2017 FullHD)",
        vendor_id: 0x1532,
        product_id: 0x022F,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Pro (2019)",
        vendor_id: 0x1532,
        product_id: 0x0234,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Pro (Late 2019)",
        vendor_id: 0x1532,
        product_id: 0x024C,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Pro 17 (2020)",
        vendor_id: 0x1532,
        product_id: 0x0256,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Pro 17 (2021)",
        vendor_id: 0x1532,
        product_id: 0x0279,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Stealth (2016)",
        vendor_id: 0x1532,
        product_id: 0x0205,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Stealth (Late 2016)",
        vendor_id: 0x1532,
        product_id: 0x0220,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Stealth (2017)",
        vendor_id: 0x1532,
        product_id: 0x022D,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Stealth (Late 2017)",
        vendor_id: 0x1532,
        product_id: 0x0232,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Stealth (2019)",
        vendor_id: 0x1532,
        product_id: 0x0239,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Stealth (Late 2019)",
        vendor_id: 0x1532,
        product_id: 0x024A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Stealth (2020)",
        vendor_id: 0x1532,
        product_id: 0x0252,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Blade Stealth (Late 2020)",
        vendor_id: 0x1532,
        product_id: 0x0259,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Book 13 (2020)",
        vendor_id: 0x1532,
        product_id: 0x026A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Abyssus Elite D.Va Edition",
        vendor_id: 0x1532,
        product_id: 0x006A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Abyssus Essential",
        vendor_id: 0x1532,
        product_id: 0x006B,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk",
        vendor_id: 0x1532,
        product_id: 0x0064,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk Essential",
        vendor_id: 0x1532,
        product_id: 0x0065,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk Ultimate (Wired)",
        vendor_id: 0x1532,
        product_id: 0x0086,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk Ultimate (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x0088,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V2",
        vendor_id: 0x1532,
        product_id: 0x0085,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V3",
        vendor_id: 0x1532,
        product_id: 0x0099,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V3 35K",
        vendor_id: 0x1532,
        product_id: 0x00CB,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V3 Pro (Wired)",
        vendor_id: 0x1532,
        product_id: 0x00AA,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V3 Pro (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x00AB,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V3 Pro 35K (Wired)",
        vendor_id: 0x1532,
        product_id: 0x00CC,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V3 Pro 35K (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x00CD,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V3 Pro (Bluetooth)",
        vendor_id: 0x1532,
        product_id: 0x00AC,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V3 Pro 35K Phantom Green (Wired)",
        vendor_id: 0x1532,
        product_id: 0x00D6,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V3 Pro 35K Phantom Green (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x00D7,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V3 Pro 35K Phantom Green (Bluetooth)",
        vendor_id: 0x068E,
        product_id: 0x00D8,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V3 X HyperSpeed",
        vendor_id: 0x1532,
        product_id: 0x00B9,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V4 Pro (Wired)",
        vendor_id: 0x1532,
        product_id: 0x00E2,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Basilisk V4 Pro (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x00E3,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Cobra",
        vendor_id: 0x1532,
        product_id: 0x00A3,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Cobra Pro (Wired)",
        vendor_id: 0x1532,
        product_id: 0x00AF,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Cobra Pro (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x00B0,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathadder Chroma",
        vendor_id: 0x1532,
        product_id: 0x0043,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathadder Elite",
        vendor_id: 0x1532,
        product_id: 0x005C,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathadder Essential",
        vendor_id: 0x1532,
        product_id: 0x006E,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathadder Essential V2",
        vendor_id: 0x1532,
        product_id: 0x0098,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathadder Essential White Edition",
        vendor_id: 0x1532,
        product_id: 0x0071,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathadder V2",
        vendor_id: 0x1532,
        product_id: 0x0084,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathadder V2 Mini",
        vendor_id: 0x1532,
        product_id: 0x008C,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathadder V2 Pro (Wired)",
        vendor_id: 0x1532,
        product_id: 0x007C,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Deathadder V2 Pro (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x007D,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Diamondback",
        vendor_id: 0x1532,
        product_id: 0x004C,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Lancehead 2017 (Wired)",
        vendor_id: 0x1532,
        product_id: 0x0059,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Lancehead 2017 (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x005A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Lancehead 2019 (Wired)",
        vendor_id: 0x1532,
        product_id: 0x0070,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Lancehead 2019 (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x006F,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Lancehead Tournament Edition",
        vendor_id: 0x1532,
        product_id: 0x0060,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Mamba 2012 (Wired)",
        vendor_id: 0x1532,
        product_id: 0x0024,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Mamba 2012 (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x0025,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Mamba 2015 (Wired)",
        vendor_id: 0x1532,
        product_id: 0x0044,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Mamba 2015 (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x0045,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Mamba 2018 (Wired)",
        vendor_id: 0x1532,
        product_id: 0x0073,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Mamba 2018 (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x0072,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Mamba Elite",
        vendor_id: 0x1532,
        product_id: 0x006C,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Mamba Hyperflux (Wired)",
        vendor_id: 0x1532,
        product_id: 0x0069,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Mamba Tournament Edition",
        vendor_id: 0x1532,
        product_id: 0x0046,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Naga Chroma",
        vendor_id: 0x1532,
        product_id: 0x0053,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Naga Classic",
        vendor_id: 0x1532,
        product_id: 0x0093,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Naga Epic Chroma",
        vendor_id: 0x1532,
        product_id: 0x003E,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Naga Left Handed",
        vendor_id: 0x1532,
        product_id: 0x008D,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Naga Hex V2",
        vendor_id: 0x1532,
        product_id: 0x0050,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Naga Trinity",
        vendor_id: 0x1532,
        product_id: 0x0067,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Naga Pro (Wired)",
        vendor_id: 0x1532,
        product_id: 0x008F,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Naga Pro (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x0090,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Naga Pro V2 (Wired)",
        vendor_id: 0x1532,
        product_id: 0x00A7,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Naga Pro V2 (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x00A8,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Naga Pro V3 (Wired)",
        vendor_id: 0x1532,
        product_id: 0x00E7,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Naga Pro V3 (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x00E8,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Viper",
        vendor_id: 0x1532,
        product_id: 0x0078,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Viper 8kHz",
        vendor_id: 0x1532,
        product_id: 0x0091,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Viper Mini",
        vendor_id: 0x1532,
        product_id: 0x008A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Viper Ultimate (Wired)",
        vendor_id: 0x1532,
        product_id: 0x007A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Viper Ultimate (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x007B,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Orbweaver Chroma",
        vendor_id: 0x1532,
        product_id: 0x0207,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Tartarus Chroma",
        vendor_id: 0x1532,
        product_id: 0x0208,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Tartarus Pro",
        vendor_id: 0x1532,
        product_id: 0x0244,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Tartarus V2",
        vendor_id: 0x1532,
        product_id: 0x022B,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken 7.1",
        vendor_id: 0x1532,
        product_id: 0x0501,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken 7.1",
        vendor_id: 0x1532,
        product_id: 0x0506,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken 7.1 Chroma",
        vendor_id: 0x1532,
        product_id: 0x0504,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken 7.1 V2",
        vendor_id: 0x1532,
        product_id: 0x0510,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken Kitty Edition",
        vendor_id: 0x1532,
        product_id: 0x0F19,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken Kitty Black Edition V2",
        vendor_id: 0x1532,
        product_id: 0x0560,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken Ultimate",
        vendor_id: 0x1532,
        product_id: 0x0527,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken V3 HyperSense",
        vendor_id: 0x1532,
        product_id: 0x0533,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken V3 X",
        vendor_id: 0x1532,
        product_id: 0x0537,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken V3",
        vendor_id: 0x1532,
        product_id: 0x0549,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken Kitty V2 Pro",
        vendor_id: 0x1532,
        product_id: 0x0554,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken V4 (Wired)",
        vendor_id: 0x1532,
        product_id: 0x056B,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken V4 (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x056C,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken Kitty V3 Pro (Wired)",
        vendor_id: 0x1532,
        product_id: 0x0587,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Kraken Kitty V3 Pro (Wireless)",
        vendor_id: 0x1532,
        product_id: 0x0588,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Tiamat 7.1 V2",
        vendor_id: 0x1532,
        product_id: 0x0F03,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Firefly",
        vendor_id: 0x1532,
        product_id: 0x0C00,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Firefly V2",
        vendor_id: 0x1532,
        product_id: 0x0C04,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Firefly V2 Pro",
        vendor_id: 0x1532,
        product_id: 0x0C08,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Firefly Hyperflux",
        vendor_id: 0x1532,
        product_id: 0x0068,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Goliathus",
        vendor_id: 0x1532,
        product_id: 0x0C01,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Goliathus Extended",
        vendor_id: 0x1532,
        product_id: 0x0C02,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Core",
        vendor_id: 0x1532,
        product_id: 0x0215,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Core X",
        vendor_id: 0x1532,
        product_id: 0x0F1A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Leviathan V2",
        vendor_id: 0x1532,
        product_id: 0x0532,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Leviathan V2 X",
        vendor_id: 0x1532,
        product_id: 0x054A,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Mouse Dock Pro",
        vendor_id: 0x1532,
        product_id: 0x00A4,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Mouse Dock V2 Pro",
        vendor_id: 0x1532,
        product_id: 0x00F1,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Lian Li O11 Dynamic - Razer Edition",
        vendor_id: 0x1532,
        product_id: 0x0F13,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Raptor 27 (165 Hz)",
        vendor_id: 0x1532,
        product_id: 0x0F28,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Seiren Emote",
        vendor_id: 0x1532,
        product_id: 0x0F1B,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Nommo Chroma",
        vendor_id: 0x1532,
        product_id: 0x0517,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Razer Nommo Pro",
        vendor_id: 0x1532,
        product_id: 0x0518,
    },
];

pub struct RazerChromaDriver;

impl HidDriverPlugin for RazerChromaDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "razer-chroma",
            vendor: "Razer",
            protocol: "Razer 90-byte HID Feature Report with XOR CRC",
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
        Ok(Box::new(RazerChromaController::new(dev, handle)))
    }
}

/// Build a 91-byte HID feature report (leading 0x00 report ID + 90-byte Razer packet)
/// with the standard XOR checksum over bytes [2..88] of the Razer packet.
pub fn build_razer_report(
    command_class: u8,
    command_id: u8,
    args: &[u8],
) -> [u8; RAZER_REPORT_LEN] {
    let mut pkt = [0u8; RAZER_REPORT_LEN];
    // pkt[0] = 0x00 (HID report ID)
    // Razer report begins at pkt[1]:
    pkt[1] = 0x00; // status: new command
    pkt[2] = TX_ID; // transaction id
    pkt[3] = 0x00; // remaining packets hi
    pkt[4] = 0x00; // remaining packets lo
    pkt[5] = 0x00; // protocol type
    let data_size = args.len().min(80);
    pkt[6] = data_size as u8;
    pkt[7] = command_class;
    pkt[8] = command_id;
    pkt[9..9 + data_size].copy_from_slice(&args[..data_size]);

    let mut crc = 0u8;
    for &b in &pkt[3..89] {
        crc ^= b;
    }
    pkt[89] = crc;
    pkt[90] = 0x00; // reserved
    pkt
}

pub struct RazerChromaController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl RazerChromaController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Self {
        let zones = (1..=6)
            .map(|ch| Zone {
                name: format!("Channel {ch}"),
                zone_type: ZoneType::Linear,
                leds_count: 40,
                leds_min: 0,
                leds_max: 80,
            })
            .collect();
        let mut direct = Mode::direct(0x08);
        direct.capabilities = ModeCapabilities {
            per_led: true,
            hardware_brightness: true,
            ..Default::default()
        };
        direct.brightness_max = 255;
        direct.brightness = 255;

        Self {
            handle,
            info: DeviceInfo {
                driver: "razer-chroma".to_string(),
                vendor: "Razer".to_string(),
                name: "Razer Chroma Addressable RGB Controller".to_string(),
                description: "Razer 6-Channel USB ARGB Hub".to_string(),
                device_type: DeviceType::LedStrip,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones,
            modes: vec![
                direct,
                Mode::hardware_effect("Off", 0x00, false),
                Mode::hardware_effect("Static", 0x01, true),
                Mode::hardware_effect("Breathing", 0x02, true),
                Mode::hardware_effect("Spectrum Cycle", 0x03, false),
                Mode::hardware_effect("Wave", 0x04, false),
            ],
            active_mode: 0,
        }
    }

    fn set_hardware_brightness(&mut self, pct: u8) -> Result<()> {
        let val = ((u16::from(pct.min(100)) * 255) / 100) as u8;
        let report = build_razer_report(0x0F, 0x04, &[0x01, 0x05, val]);
        self.handle.send_feature_report(&report)
    }
}

impl RgbController for RazerChromaController {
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
            self.set_hardware_brightness(pct)?;
        }
        let c = color.unwrap_or(Rgb::new(0, 255, 100));
        let args = [
            0x01,
            0x05,
            mode.value as u8,
            0x00,
            0x00,
            0x01,
            c.r,
            c.g,
            c.b,
        ];
        let report = build_razer_report(0x0F, 0x02, &args);
        self.handle.send_feature_report(&report)
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx >= self.zones.len() {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        let mut offset = 0usize;
        while offset < colors.len() {
            let chunk = (colors.len() - offset).min(24);
            let mut args = Vec::with_capacity(5 + chunk * 3);
            args.push(0x00); // varstore
            args.push(0x1A + zone_idx as u8); // channel LED ID
            args.push(zone_idx as u8); // row
            args.push(offset as u8); // start col
            args.push((offset + chunk - 1) as u8); // stop col
            for c in &colors[offset..offset + chunk] {
                args.push(c.r);
                args.push(c.g);
                args.push(c.b);
            }
            let report = build_razer_report(0x0F, 0x03, &args);
            self.handle.send_feature_report(&report)?;
            offset += chunk;
        }
        self.active_mode = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockHidHandle;

    #[test]
    fn razer_report_computes_xor_crc() {
        let r = build_razer_report(
            0x0F,
            0x03,
            &[0x00, 0x1A, 0x00, 0x00, 0x00, 0xFF, 0x00, 0xAA],
        );
        assert_eq!(r.len(), RAZER_REPORT_LEN);
        let mut expected_crc = 0u8;
        for &b in &r[3..89] {
            expected_crc ^= b;
        }
        assert_eq!(r[89], expected_crc);

        let handle = MockHidHandle::new();
        let dev = HidDeviceInfo {
            path: "/dev/hidraw11".into(),
            vendor_id: RAZER_VID,
            product_id: RAZER_CHROMA_ARGB_PID,
            serial_number: "RZ01".into(),
            manufacturer: "Razer".into(),
            product: "Razer Chroma ARGB".into(),
            interface_number: 0,
            usage_page: 0,
            usage: 0,
        };
        let mut ctrl = RazerChromaController::new(&dev, Box::new(handle.clone()));
        ctrl.set_zone_leds(0, &[Rgb::new(255, 0, 128)]).unwrap();
        assert_eq!(handle.recorded_feature_writes().len(), 1);
    }
}
