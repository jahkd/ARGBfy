//! QMK / VIA / OpenRGB-QMK keyboard USB HID driver (Usage Page 0xFF60, Usage 0x61).

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1V2 Ansi 0106",
        vendor_id: 0x3434,
        product_id: 0x0106,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1V2 Ansi 0107",
        vendor_id: 0x3434,
        product_id: 0x0107,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1V2 Iso 0108",
        vendor_id: 0x3434,
        product_id: 0x0108,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1V2 Iso 0109",
        vendor_id: 0x3434,
        product_id: 0x0109,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1V2 Jis 010A",
        vendor_id: 0x3434,
        product_id: 0x010A,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1V2 Jis 010B",
        vendor_id: 0x3434,
        product_id: 0x010B,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q2 Ansi 0110",
        vendor_id: 0x3434,
        product_id: 0x0110,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q2 Ansi 0111",
        vendor_id: 0x3434,
        product_id: 0x0111,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q2 Iso 0112",
        vendor_id: 0x3434,
        product_id: 0x0112,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q2 Iso 0113",
        vendor_id: 0x3434,
        product_id: 0x0113,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 Ansi 0120",
        vendor_id: 0x3434,
        product_id: 0x0120,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 Ansi 0121",
        vendor_id: 0x3434,
        product_id: 0x0121,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 Iso 0122",
        vendor_id: 0x3434,
        product_id: 0x0122,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 Iso 0123",
        vendor_id: 0x3434,
        product_id: 0x0123,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q0",
        vendor_id: 0x3434,
        product_id: 0x0130,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q0 Plus",
        vendor_id: 0x3434,
        product_id: 0x0131,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q4 Ansi",
        vendor_id: 0x3434,
        product_id: 0x0140,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q4 Iso",
        vendor_id: 0x3434,
        product_id: 0x0142,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 Ansi 0150",
        vendor_id: 0x3434,
        product_id: 0x0150,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 Ansi 0151",
        vendor_id: 0x3434,
        product_id: 0x0151,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 Iso 0152",
        vendor_id: 0x3434,
        product_id: 0x0152,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 Iso 0153",
        vendor_id: 0x3434,
        product_id: 0x0153,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 Ansi 0160",
        vendor_id: 0x3434,
        product_id: 0x0160,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 Ansi 0161",
        vendor_id: 0x3434,
        product_id: 0x0161,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 Iso",
        vendor_id: 0x3434,
        product_id: 0x0162,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 Ansi 0163",
        vendor_id: 0x3434,
        product_id: 0x0163,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q7 Ansi",
        vendor_id: 0x3434,
        product_id: 0x0170,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q7 Iso",
        vendor_id: 0x3434,
        product_id: 0x0172,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q8 Ansi 0180",
        vendor_id: 0x3434,
        product_id: 0x0180,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q8 Ansi 0181",
        vendor_id: 0x3434,
        product_id: 0x0181,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q8 Iso 0182",
        vendor_id: 0x3434,
        product_id: 0x0182,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q8 Iso 0183",
        vendor_id: 0x3434,
        product_id: 0x0183,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q10 Ansi",
        vendor_id: 0x3434,
        product_id: 0x01A1,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q10 Iso",
        vendor_id: 0x3434,
        product_id: 0x01A3,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q65 Ansi",
        vendor_id: 0x3434,
        product_id: 0x01B1,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q60 Ansi",
        vendor_id: 0x3434,
        product_id: 0x01C0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q12 Ansi",
        vendor_id: 0x3434,
        product_id: 0x01D1,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q12 Iso",
        vendor_id: 0x3434,
        product_id: 0x01D3,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K1 Pro Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0211,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 Pro Rgb",
        vendor_id: 0x3434,
        product_id: 0x0220,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 Pro 0230",
        vendor_id: 0x3434,
        product_id: 0x0230,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 Pro 0231",
        vendor_id: 0x3434,
        product_id: 0x0231,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K4 Pro Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0240,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K5 Pro Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0250,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K5 Pro Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0251,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K6 Pro Rgb",
        vendor_id: 0x3434,
        product_id: 0x0260,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K6 Pro Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0261,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K7 Pro Rgb",
        vendor_id: 0x3434,
        product_id: 0x0270,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K7 Pro Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0271,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K8 Pro Rgb",
        vendor_id: 0x3434,
        product_id: 0x0280,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K8 Pro Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0282,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 Pro Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x02A0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 Pro Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x02A1,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 Pro Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x02A2,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 Ansi 0310",
        vendor_id: 0x3434,
        product_id: 0x0310,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 Ansi 0311",
        vendor_id: 0x3434,
        product_id: 0x0311,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 Iso 0312",
        vendor_id: 0x3434,
        product_id: 0x0312,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 Iso 0313",
        vendor_id: 0x3434,
        product_id: 0x0313,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 Br",
        vendor_id: 0x3434,
        product_id: 0x0317,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V2 Ansi 0320",
        vendor_id: 0x3434,
        product_id: 0x0320,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V2 Ansi 0321",
        vendor_id: 0x3434,
        product_id: 0x0321,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V2 Iso",
        vendor_id: 0x3434,
        product_id: 0x0323,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V2 Br",
        vendor_id: 0x3434,
        product_id: 0x0327,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V3 Ansi 0330",
        vendor_id: 0x3434,
        product_id: 0x0330,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V3 Ansi 0331",
        vendor_id: 0x3434,
        product_id: 0x0331,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V3 Iso 0332",
        vendor_id: 0x3434,
        product_id: 0x0332,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V3 Iso 0333",
        vendor_id: 0x3434,
        product_id: 0x0333,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V3 Br",
        vendor_id: 0x3434,
        product_id: 0x0337,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V4 Ansi",
        vendor_id: 0x3434,
        product_id: 0x0340,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V4 Iso",
        vendor_id: 0x3434,
        product_id: 0x0342,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V5 Ansi 0350",
        vendor_id: 0x3434,
        product_id: 0x0350,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V5 Ansi 0351",
        vendor_id: 0x3434,
        product_id: 0x0351,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V5 Iso 0352",
        vendor_id: 0x3434,
        product_id: 0x0352,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V5 Iso 0353",
        vendor_id: 0x3434,
        product_id: 0x0353,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 Ansi 0360",
        vendor_id: 0x3434,
        product_id: 0x0360,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 Ansi 0361",
        vendor_id: 0x3434,
        product_id: 0x0361,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 Iso 0362",
        vendor_id: 0x3434,
        product_id: 0x0362,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 Iso 0363",
        vendor_id: 0x3434,
        product_id: 0x0363,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 Br",
        vendor_id: 0x3434,
        product_id: 0x0367,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V7 Ansi",
        vendor_id: 0x3434,
        product_id: 0x0370,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V7 Iso",
        vendor_id: 0x3434,
        product_id: 0x0372,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V8 Ansi",
        vendor_id: 0x3434,
        product_id: 0x0381,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V10 Ansi",
        vendor_id: 0x3434,
        product_id: 0x03A1,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V10 Iso",
        vendor_id: 0x3434,
        product_id: 0x03A3,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron P1 He Dayz",
        vendor_id: 0x3434,
        product_id: 0x0402,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron P1 He Dayz Iso",
        vendor_id: 0x3434,
        product_id: 0x0403,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J1",
        vendor_id: 0x3434,
        product_id: 0x0405,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J2",
        vendor_id: 0x3434,
        product_id: 0x0406,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J4",
        vendor_id: 0x3434,
        product_id: 0x0408,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J5",
        vendor_id: 0x3434,
        product_id: 0x0409,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Z6 Ultra",
        vendor_id: 0x3434,
        product_id: 0x040A,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J3 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x040C,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron P6 Ultra 8K",
        vendor_id: 0x3434,
        product_id: 0x040D,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J9",
        vendor_id: 0x3434,
        product_id: 0x0412,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J9 Iso",
        vendor_id: 0x3434,
        product_id: 0x0413,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J9 Jis",
        vendor_id: 0x3434,
        product_id: 0x0414,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J2 He 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x0416,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J8 He 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x0417,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J8 He 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x0418,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J8 He 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x0419,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Keycheron J7",
        vendor_id: 0x3434,
        product_id: 0x041A,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J14 He",
        vendor_id: 0x3434,
        product_id: 0x041B,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J12 He",
        vendor_id: 0x3434,
        product_id: 0x041C,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Z6 75 Ultra 8K Rgb",
        vendor_id: 0x3434,
        product_id: 0x041D,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J5 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x041E,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J4 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x041F,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron P6 Ultra 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x0420,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J15 He Rgb",
        vendor_id: 0x3434,
        product_id: 0x0429,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron X3 Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x042A,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J9 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x042B,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J3 Se",
        vendor_id: 0x3434,
        product_id: 0x042D,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Z5 98 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x042E,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x042F,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C3 Pro 8K Ansi 0437",
        vendor_id: 0x3434,
        product_id: 0x0437,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C3 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x043A,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x0441,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Z11 Ultra L",
        vendor_id: 0x3434,
        product_id: 0x0442,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Z11 Ultra R",
        vendor_id: 0x3434,
        product_id: 0x0443,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J5 Tmr Ansi 0445",
        vendor_id: 0x3434,
        product_id: 0x0445,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J5 He 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x0446,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J2 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x0447,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J5 Ultra 8K",
        vendor_id: 0x3434,
        product_id: 0x0448,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J2 Tmr",
        vendor_id: 0x3434,
        product_id: 0x0449,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J5 Tmr Ansi 044B",
        vendor_id: 0x3434,
        product_id: 0x044B,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J11 Ultra 8K 044C",
        vendor_id: 0x3434,
        product_id: 0x044C,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Z5 75 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x044D,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J3 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x044E,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J11 Ultra 8K 044F",
        vendor_id: 0x3434,
        product_id: 0x044F,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J10 Ultra 8K Ansi 0451",
        vendor_id: 0x3434,
        product_id: 0x0451,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J10 Ultra 8K Ansi 0452",
        vendor_id: 0x3434,
        product_id: 0x0452,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J5 Ansi",
        vendor_id: 0x3434,
        product_id: 0x0453,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J2 Ansi",
        vendor_id: 0x3434,
        product_id: 0x0456,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J4 Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0457,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J6 Ansi",
        vendor_id: 0x3434,
        product_id: 0x0458,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Ex75 He 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x045A,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Ex67 He 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x045B,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Ex99 He 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x045C,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Keychroon J3 Tmr 045E",
        vendor_id: 0x3434,
        product_id: 0x045E,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Keychroon J3 Tmr 045F",
        vendor_id: 0x3434,
        product_id: 0x045F,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C75 Tmr 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x0460,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J6 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x0461,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Z6 87 Ultra 8K",
        vendor_id: 0x3434,
        product_id: 0x0462,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Cm2 H1 Ansi",
        vendor_id: 0x3434,
        product_id: 0x0463,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron F4 He 8K",
        vendor_id: 0x3434,
        product_id: 0x0464,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J6 Full Size 8K",
        vendor_id: 0x3434,
        product_id: 0x0467,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J2 Tkl 8K",
        vendor_id: 0x3434,
        product_id: 0x0468,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J5 Ultra 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x0469,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J8",
        vendor_id: 0x3434,
        product_id: 0x046B,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron F4 Pro 8K",
        vendor_id: 0x3434,
        product_id: 0x046C,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Carbon 68 He 8K",
        vendor_id: 0x3434,
        product_id: 0x0472,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron F6 He 8K",
        vendor_id: 0x3434,
        product_id: 0x0476,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron J6 Full Size 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x0478,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Z7 Max Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0479,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C1 Pro 8K Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x051D,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C1 Pro 8K Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x051E,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C1 Pro 8K Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0521,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C2 Pro 8K Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0522,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C2 Pro 8K Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x052D,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C3 Pro 8K Ansi 0530",
        vendor_id: 0x3434,
        product_id: 0x0530,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C3 Pro 8K Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0531,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C3 Pro 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x0532,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C3 Pro 8K Abtn2",
        vendor_id: 0x3434,
        product_id: 0x0536,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C4 Pro Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0542,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 Pro Ansi",
        vendor_id: 0x3434,
        product_id: 0x0610,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 Pro Iso",
        vendor_id: 0x3434,
        product_id: 0x0611,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q2 Pro Ansi",
        vendor_id: 0x3434,
        product_id: 0x0620,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q2 Pro Iso",
        vendor_id: 0x3434,
        product_id: 0x0621,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 Pro",
        vendor_id: 0x3434,
        product_id: 0x0630,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 Pro Ansi",
        vendor_id: 0x3434,
        product_id: 0x0633,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 Pro Iso",
        vendor_id: 0x3434,
        product_id: 0x0634,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q4 Pro Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0640,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 Pro Ansi",
        vendor_id: 0x3434,
        product_id: 0x0650,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 Pro Iso",
        vendor_id: 0x3434,
        product_id: 0x0651,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 Pro Ansi",
        vendor_id: 0x3434,
        product_id: 0x0660,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 Pro Iso",
        vendor_id: 0x3434,
        product_id: 0x0661,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q8 Pro Ansi",
        vendor_id: 0x3434,
        product_id: 0x0680,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q10 Pro Ansi",
        vendor_id: 0x3434,
        product_id: 0x06A0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q0 Max",
        vendor_id: 0x3434,
        product_id: 0x0800,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x0810,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 Max Iso",
        vendor_id: 0x3434,
        product_id: 0x0811,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 Max Jis",
        vendor_id: 0x3434,
        product_id: 0x0812,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q2 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x0820,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q2 Max Iso",
        vendor_id: 0x3434,
        product_id: 0x0821,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x0830,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 Max Iso",
        vendor_id: 0x3434,
        product_id: 0x0831,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x0850,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 Max Iso",
        vendor_id: 0x3434,
        product_id: 0x0851,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 Max Jis",
        vendor_id: 0x3434,
        product_id: 0x0852,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x0860,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 Max Iso",
        vendor_id: 0x3434,
        product_id: 0x0861,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q8 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x0880,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q10 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x08A0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q10 Max Iso",
        vendor_id: 0x3434,
        product_id: 0x08A1,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q65 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x08B0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q11 Ultra 8K R",
        vendor_id: 0x3434,
        product_id: 0x08BA,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q60 Max",
        vendor_id: 0x3434,
        product_id: 0x08C0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q12 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x08C3,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q12 Max Iso",
        vendor_id: 0x3434,
        product_id: 0x08C4,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q13 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x08D0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q13 Max Jis",
        vendor_id: 0x3434,
        product_id: 0x08D2,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q14 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x08E0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q15 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x08F0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x0913,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V2 Ultra Iso",
        vendor_id: 0x3434,
        product_id: 0x0914,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 Max Jis",
        vendor_id: 0x3434,
        product_id: 0x0915,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V2 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x0920,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V2 Max Iso",
        vendor_id: 0x3434,
        product_id: 0x0921,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V2 Max Jis",
        vendor_id: 0x3434,
        product_id: 0x0922,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V3 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x0933,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V3 Max Iso",
        vendor_id: 0x3434,
        product_id: 0x0934,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V3 Max Jis",
        vendor_id: 0x3434,
        product_id: 0x0935,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V4 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x0940,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V5 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x0950,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V5 Max Iso",
        vendor_id: 0x3434,
        product_id: 0x0951,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V5 Max Jis",
        vendor_id: 0x3434,
        product_id: 0x0952,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x0960,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 Max Iso",
        vendor_id: 0x3434,
        product_id: 0x0961,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 Max Jis",
        vendor_id: 0x3434,
        product_id: 0x0962,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V8 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x0980,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V10 Max Ansi",
        vendor_id: 0x3434,
        product_id: 0x09A0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V10 Max Iso",
        vendor_id: 0x3434,
        product_id: 0x09A1,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K17 Max Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A00,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K17 Max Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A01,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K0 Max Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A06,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K17 Max Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A07,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K0 Max",
        vendor_id: 0x3434,
        product_id: 0x0A09,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K1 Max Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A10,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K1 Max Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A11,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K1 Max Jis Rgb 0A12",
        vendor_id: 0x3434,
        product_id: 0x0A12,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K1 Max Jis Rgb 0A16",
        vendor_id: 0x3434,
        product_id: 0x0A16,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 Max Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A20,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 Max Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A21,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 Max Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A22,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 Max Ansi Rgb 0A30",
        vendor_id: 0x3434,
        product_id: 0x0A30,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 Max Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A31,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 Max Jis Rgb 0A32",
        vendor_id: 0x3434,
        product_id: 0x0A32,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 Max Jis Rgb 0A39",
        vendor_id: 0x3434,
        product_id: 0x0A39,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 Max Jis Rgb 0A3B",
        vendor_id: 0x3434,
        product_id: 0x0A3B,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 Max Ansi Rgb 0A3F",
        vendor_id: 0x3434,
        product_id: 0x0A3F,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K4 Max Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A40,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K4 Max Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A41,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K4 Max Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A42,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K5 Max Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A50,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K5 Max Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A51,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K5 Max Jis Rgb 0A52",
        vendor_id: 0x3434,
        product_id: 0x0A52,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K5 Max Jis Rgb 0A58",
        vendor_id: 0x3434,
        product_id: 0x0A58,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K7 Max Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A70,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K7 Max Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A71,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K7 Max V2 Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A76,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K8 Max Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A80,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K8 Max Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A81,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K9 Max Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0A90,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 Max Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0AA0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 Max Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0AA1,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 Max Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0AA2,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 Max Us V2 Rgb",
        vendor_id: 0x3434,
        product_id: 0x0AAC,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K11 Max Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0AB3,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K11 Max Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0AB4,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K11 Max Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0AB5,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K13 Max Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0AD0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K13 Max Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0AD1,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K13 Max Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0AD2,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K15 Max Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0AF0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K15 Max Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0AF1,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K15 Max Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0AF2,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q0 He",
        vendor_id: 0x3434,
        product_id: 0x0B00,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x0B10,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 He Iso",
        vendor_id: 0x3434,
        product_id: 0x0B11,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 He Jis",
        vendor_id: 0x3434,
        product_id: 0x0B12,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 He",
        vendor_id: 0x3434,
        product_id: 0x0B14,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 He V2 Silent Ansi",
        vendor_id: 0x3434,
        product_id: 0x0B15,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q2 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x0B20,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x0B30,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 He Iso",
        vendor_id: 0x3434,
        product_id: 0x0B31,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 He Jis",
        vendor_id: 0x3434,
        product_id: 0x0B32,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q4 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x0B40,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x0B50,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 He Iso",
        vendor_id: 0x3434,
        product_id: 0x0B51,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 He Jis",
        vendor_id: 0x3434,
        product_id: 0x0B52,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 He Ansi 0B60",
        vendor_id: 0x3434,
        product_id: 0x0B60,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 He Iso",
        vendor_id: 0x3434,
        product_id: 0x0B61,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 He Jis",
        vendor_id: 0x3434,
        product_id: 0x0B62,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 He Ansi 0B63",
        vendor_id: 0x3434,
        product_id: 0x0B63,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 He V2 Silent Ansi",
        vendor_id: 0x3434,
        product_id: 0x0B64,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q12 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x0BC0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q12 He Iso",
        vendor_id: 0x3434,
        product_id: 0x0BC1,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V0 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x0C00,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x0C10,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 Ultra 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x0C11,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 Ultra 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x0C12,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 Ultra Se Ansi",
        vendor_id: 0x3434,
        product_id: 0x0C13,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 Ultra 8K",
        vendor_id: 0x3434,
        product_id: 0x0C14,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V2 Ultra 8K",
        vendor_id: 0x3434,
        product_id: 0x0C20,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V3 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x0C30,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V3 Ultra 8K Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0C31,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V3 Ultra 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x0C32,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V5 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x0C50,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V5 Ultra Iso",
        vendor_id: 0x3434,
        product_id: 0x0C51,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V5 Ultra Jis",
        vendor_id: 0x3434,
        product_id: 0x0C52,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x0C60,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 Ultra Iso",
        vendor_id: 0x3434,
        product_id: 0x0C61,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 Ultra 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x0C62,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 Ultra Se Ansi",
        vendor_id: 0x3434,
        product_id: 0x0C63,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V10 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x0CA0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K1 V6 Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D10,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K1 V6 Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D11,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K1 V6 Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D12,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 V3 Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D20,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 V3 Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D21,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 V3 Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D22,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 V3 Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D30,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 V3 Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D31,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 V3 Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D32,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 Max Se Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D3B,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K4 V3 Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D40,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K4 V3 Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D41,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K5 V2 Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D50,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K5 V2 Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D51,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K5 V2 Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D52,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K6X Us Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D60,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K8 V2 Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0D80,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 V2 Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0DA0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 He Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0E20,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 He Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0E21,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 He Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x0E22,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 He Br Rgb",
        vendor_id: 0x3434,
        product_id: 0x0E23,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 He V2 Silent Ansi",
        vendor_id: 0x3434,
        product_id: 0x0E25,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 He V2 Iso",
        vendor_id: 0x3434,
        product_id: 0x0E26,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 He",
        vendor_id: 0x3434,
        product_id: 0x0E30,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 He Iso",
        vendor_id: 0x3434,
        product_id: 0x0E31,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 He Jis",
        vendor_id: 0x3434,
        product_id: 0x0E32,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K4 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x0E40,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K4 He Iso",
        vendor_id: 0x3434,
        product_id: 0x0E41,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K4 He Jis",
        vendor_id: 0x3434,
        product_id: 0x0E42,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K6 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x0E60,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K6 He Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0E61,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K8 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x0E80,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K8 He Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x0E81,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K8 He Jis",
        vendor_id: 0x3434,
        product_id: 0x0E82,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 He Ansi",
        vendor_id: 0x3434,
        product_id: 0x0EA0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 He Iso 0Ea1",
        vendor_id: 0x3434,
        product_id: 0x0EA1,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 He Jis",
        vendor_id: 0x3434,
        product_id: 0x0EA2,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 He",
        vendor_id: 0x3434,
        product_id: 0x0EA3,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 He Iso 0Ea4",
        vendor_id: 0x3434,
        product_id: 0x0EA4,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 He Abnt2",
        vendor_id: 0x3434,
        product_id: 0x0EA5,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 He V2 Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0EA6,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 He V3 Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x0EA7,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x0F10,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V1 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x0F11,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V3 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x0F30,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V3 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x0F31,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V5 8K Ansi 0F50",
        vendor_id: 0x3434,
        product_id: 0x0F50,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V5 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x0F51,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V5 8K Ansi 0F53",
        vendor_id: 0x3434,
        product_id: 0x0F53,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x0F60,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron V6 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x0F61,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q19 He 8K",
        vendor_id: 0x3434,
        product_id: 0x1005,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 He 8K Ansi 1010",
        vendor_id: 0x3434,
        product_id: 0x1010,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 He 8K Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x1011,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 He 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x1012,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 He 8K Abnt2",
        vendor_id: 0x3434,
        product_id: 0x1013,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 He Marble 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x1014,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 Se 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x1015,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 He 8K Ansi 1016",
        vendor_id: 0x3434,
        product_id: 0x1016,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q2 He 8K",
        vendor_id: 0x3434,
        product_id: 0x1020,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 He 8K",
        vendor_id: 0x3434,
        product_id: 0x1030,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 He 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x1031,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 He 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x1032,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 He 8K",
        vendor_id: 0x3434,
        product_id: 0x1050,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 He 8K",
        vendor_id: 0x3434,
        product_id: 0x1060,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 He 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x1061,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 He 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x1062,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q16 He 8K",
        vendor_id: 0x3434,
        product_id: 0x10F3,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q16 He 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x10F4,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 Ultra 8K Ansi 1210",
        vendor_id: 0x3434,
        product_id: 0x1210,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 Ultra 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x1211,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 Ultra 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x1212,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q1 Ultra 8K Ansi 1213",
        vendor_id: 0x3434,
        product_id: 0x1213,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x1230,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 Ultra 8K Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x1231,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q3 Ultra 8K Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x1232,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 Ultra 8K",
        vendor_id: 0x3434,
        product_id: 0x1250,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 Ultra 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x1251,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 Ultra 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x1252,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q5 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x1253,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x1260,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 Ultra 8K Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x1261,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q6 Ultra 8K Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x1262,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q13 Ultra 8K Rgb",
        vendor_id: 0x3434,
        product_id: 0x12D0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K6 Ultra Zmk Ansi",
        vendor_id: 0x3434,
        product_id: 0x1360,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K6 Ultra Zmk Jis",
        vendor_id: 0x3434,
        product_id: 0x1362,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 Pro Ss Zmk Rgb",
        vendor_id: 0x3434,
        product_id: 0x13A9,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 Ultra Se Ansi",
        vendor_id: 0x3434,
        product_id: 0x13AA,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron R3 Ansi Rgb 1430",
        vendor_id: 0x3434,
        product_id: 0x1430,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron R3 Jis Rgb",
        vendor_id: 0x3434,
        product_id: 0x1432,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron R3 Ansi Rgb 1433",
        vendor_id: 0x3434,
        product_id: 0x1433,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron R5 Ansi Rgb",
        vendor_id: 0x3434,
        product_id: 0x1450,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron R6 Ansi Rgb 1460",
        vendor_id: 0x3434,
        product_id: 0x1460,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron R6 Ansi Rgb 1463",
        vendor_id: 0x3434,
        product_id: 0x1463,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C3 He 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x1532,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C4 He 8K Ansi 1540",
        vendor_id: 0x3434,
        product_id: 0x1540,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron C4 He 8K Ansi 1541",
        vendor_id: 0x3434,
        product_id: 0x1541,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K1 Ultra 8K",
        vendor_id: 0x3434,
        product_id: 0x1610,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K1 Ultra 8K Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x1611,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x1620,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 Ultra 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x1621,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K2 Ultra 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x1622,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x1630,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 Ultra 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x1631,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 Ultra 8K Jis 1632",
        vendor_id: 0x3434,
        product_id: 0x1632,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K3 Ultra 8K Jis 1634",
        vendor_id: 0x3434,
        product_id: 0x1634,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K4 Ultra 8K Rgb",
        vendor_id: 0x3434,
        product_id: 0x1640,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K4 Ultra 8K Iso 1641",
        vendor_id: 0x3434,
        product_id: 0x1641,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K4 Ultra 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x1642,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K4 Ultra 8K Iso 1643",
        vendor_id: 0x3434,
        product_id: 0x1643,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K5 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x1650,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K5 Ultra 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x1651,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K5 Ultra 8K Abnt2",
        vendor_id: 0x3434,
        product_id: 0x1653,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K8 Ultra 8K Ansi",
        vendor_id: 0x3434,
        product_id: 0x1680,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K8 Ultra 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x1681,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K8 Ultra 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x1682,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 Ultra 8K Rgb",
        vendor_id: 0x3434,
        product_id: 0x16A0,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 Ultra 8K Iso",
        vendor_id: 0x3434,
        product_id: 0x16A1,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 Ultra 8K Jis",
        vendor_id: 0x3434,
        product_id: 0x16A2,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron K10 Ultra 8K Iso Rgb",
        vendor_id: 0x3434,
        product_id: 0x16A3,
    },
    SupportedDevice {
        vendor: "QMK / VIA",
        model: "Keychron Q12 He",
        vendor_id: 0x3434,
        product_id: 0xD014,
    },
];

/// OpenRGB-QMK command IDs (byte 1 of the request, byte 0 of the reply).
const CMD_GET_PROTOCOL_VERSION: u8 = 0x01;
const CMD_GET_DEVICE_INFO: u8 = 0x03;
const CMD_DIRECT_MODE_SET_LEDS: u8 = 0x09;

/// OpenRGB-QMK protocol revisions that OpenRGB itself detects (rev 9, B, C, D, E).
/// A stock VIA reply to command 0x01 has a big-endian u16 version, so byte 1 is 0x00
/// and never matches this list.
const KNOWN_PROTOCOL_VERSIONS: &[u8] = &[0x09, 0x0B, 0x0C, 0x0D, 0x0E];

const READ_TIMEOUT_MS: i32 = 250;

/// Send a read-only query and return the reply. The reply must echo `cmd` in byte 0.
fn query(handle: &mut dyn HidDeviceHandle, cmd: u8) -> Result<[u8; 65]> {
    let mut req = [0u8; 65];
    req[1] = cmd;
    handle.write(&req)?;
    let mut resp = [0u8; 65];
    let n = handle.read_timeout(&mut resp, READ_TIMEOUT_MS)?;
    if n < 2 {
        return Err(ControllerError::Protocol(format!(
            "OpenRGB-QMK: no reply to command 0x{cmd:02X}."
        )));
    }
    if resp[0] != cmd {
        return Err(ControllerError::Protocol(format!(
            "OpenRGB-QMK: reply to command 0x{cmd:02X} has command byte 0x{:02X}.",
            resp[0]
        )));
    }
    Ok(resp)
}

fn query_protocol_version(handle: &mut dyn HidDeviceHandle) -> Result<u8> {
    let resp = query(handle, CMD_GET_PROTOCOL_VERSION)?;
    let ver = resp[1];
    if !KNOWN_PROTOCOL_VERSIONS.contains(&ver) {
        return Err(ControllerError::Protocol(format!(
            "OpenRGB-QMK: protocol version 0x{ver:02X} is not known. \
             The firmware is possibly stock VIA. ARGBfy does not control this device."
        )));
    }
    Ok(ver)
}

fn query_led_count(handle: &mut dyn HidDeviceHandle) -> Result<usize> {
    let resp = query(handle, CMD_GET_DEVICE_INFO)?;
    match resp[1] {
        0 => Err(ControllerError::Protocol(
            "OpenRGB-QMK: the device reports 0 LEDs.".into(),
        )),
        n => Ok(n as usize),
    }
}

pub struct QmkOpenRgbDriver;

impl HidDriverPlugin for QmkOpenRgbDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "qmk-openrgb",
            vendor: "QMK / VIA",
            protocol: "OpenRGB-QMK Raw HID (0xFF60:0x61)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        (dev.usage_page == 0xFF60 && dev.usage == 0x0061)
            || (SUPPORTED
                .iter()
                .any(|s| s.vendor_id == dev.vendor_id && s.product_id == dev.product_id)
                && (dev.usage_page == 0 || dev.usage_page == 0xFF60))
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let mut handle = transport.open_path(&dev.path)?;
        // Stock VIA firmware shares this Raw HID interface. VIA command 0x09 is
        // id_custom_save (an EEPROM write), so the driver must prove that the
        // firmware speaks OpenRGB-QMK before it sends any write command.
        // Commands 0x01 and 0x03 are read-only on both protocols.
        let proto_ver = query_protocol_version(handle.as_mut())?;
        let led_count = query_led_count(handle.as_mut())?;
        let model = SUPPORTED
            .iter()
            .find(|s| s.vendor_id == dev.vendor_id && s.product_id == dev.product_id)
            .map(|s| s.model.to_string())
            .or_else(|| (!dev.product.is_empty()).then(|| dev.product.clone()))
            .unwrap_or_else(|| {
                format!(
                    "QMK Keyboard ({:04x}:{:04x})",
                    dev.vendor_id, dev.product_id
                )
            });
        Ok(Box::new(QmkOpenRgbController {
            handle,
            info: DeviceInfo {
                driver: "qmk-openrgb".into(),
                vendor: if dev.manufacturer.is_empty() {
                    "QMK / VIA".into()
                } else {
                    dev.manufacturer.clone()
                },
                name: model,
                description: format!("OpenRGB-QMK HID protocol rev 0x{proto_ver:02X}"),
                device_type: DeviceType::Peripheral,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: format!("0x{proto_ver:02X}"),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones: vec![Zone {
                name: "Keyboard".into(),
                zone_type: ZoneType::Matrix,
                leds_count: led_count,
                leds_min: 1,
                leds_max: 255,
            }],
            modes: vec![Mode::direct(1), Mode::hardware_effect("Static", 2, true)],
            active_mode: 0,
            leds: vec![Rgb::BLACK; led_count],
        }))
    }
}

pub struct QmkOpenRgbController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl QmkOpenRgbController {
    fn flush(&mut self) -> Result<()> {
        for (chunk_idx, chunk) in self.leds.chunks(20).enumerate() {
            let mut pkt = [0u8; 65];
            pkt[1] = CMD_DIRECT_MODE_SET_LEDS;
            pkt[2] = (chunk_idx * 20) as u8;
            pkt[3] = chunk.len() as u8;
            for (i, c) in chunk.iter().enumerate() {
                let off = 4 + i * 3;
                pkt[off] = c.r;
                pkt[off + 1] = c.g;
                pkt[off + 2] = c.b;
            }
            self.handle.write(&pkt)?;
        }
        Ok(())
    }
}

impl RgbController for QmkOpenRgbController {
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
        let zones_len = self.zones.len();
        let zone = self
            .zones
            .get_mut(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, zones_len))?;
        if !(zone.leds_min..=zone.leds_max).contains(&new_size) {
            return Err(ControllerError::InvalidZoneSize {
                zone: zone.name.clone(),
                size: new_size,
                min: zone.leds_min,
                max: zone.leds_max,
            });
        }
        zone.leds_count = new_size;
        self.leds.resize(new_size, Rgb::BLACK);
        Ok(())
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
            self.leds.fill(c);
            self.flush()?;
        }
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        for (dst, &src) in self.leds.iter_mut().zip(colors.iter()) {
            *dst = src;
        }
        self.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockHidHandle, MockHidTransport};
    #[test]
    fn qmk_chunks_direct_leds() {
        let mut tr = MockHidTransport::new();
        let handle = MockHidHandle::new();
        let mut ver = vec![0u8; 65];
        ver[0] = CMD_GET_PROTOCOL_VERSION;
        ver[1] = 0x0E;
        handle.push_read_response(ver);
        let mut info = vec![0u8; 65];
        info[0] = CMD_GET_DEVICE_INFO;
        info[1] = 25;
        handle.push_read_response(info);
        tr.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw9".into(),
                vendor_id: 0x3434,
                product_id: 0x0106,
                serial_number: "QMK1".into(),
                manufacturer: "Keychron".into(),
                product: "Keychron Q1 V2".into(),
                interface_number: 1,
                usage_page: 0xFF60,
                usage: 0x0061,
            },
            handle.clone(),
        );
        let devs = tr.enumerate().unwrap();
        assert!(QmkOpenRgbDriver.matches(&devs[0]));
        let mut ctrl = QmkOpenRgbDriver.open(&devs[0], &tr).unwrap();
        assert_eq!(ctrl.zones()[0].leds_count, 25);
        ctrl.set_all_leds(&[Rgb::new(0x11, 0x22, 0x33); 25])
            .unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 4);
        assert_eq!(writes[2][1], 0x09);
        assert_eq!(writes[2][3], 20);
        assert_eq!(writes[3][2], 20);
        assert_eq!(writes[3][3], 5);
    }

    fn via_device(handle: &MockHidHandle) -> MockHidTransport {
        let mut tr = MockHidTransport::new();
        tr.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw3".into(),
                vendor_id: 0x1234,
                product_id: 0x5678,
                serial_number: String::new(),
                manufacturer: "Some Vendor".into(),
                product: "VIA Board".into(),
                interface_number: 1,
                usage_page: 0xFF60,
                usage: 0x0061,
            },
            handle.clone(),
        );
        tr
    }

    fn assert_rejected_without_writes(handle: &MockHidHandle, tr: &MockHidTransport) {
        let devs = tr.enumerate().unwrap();
        assert!(QmkOpenRgbDriver.open(&devs[0], tr).is_err());
        let writes = handle.recorded_writes();
        // Only read-only queries (0x01, maybe 0x03). Never 0x09 or any other write.
        assert!(writes
            .iter()
            .all(|w| w[1] == CMD_GET_PROTOCOL_VERSION || w[1] == CMD_GET_DEVICE_INFO));
        assert!(writes.iter().all(|w| w[1] != CMD_DIRECT_MODE_SET_LEDS));
    }

    #[test]
    fn qmk_rejects_stock_via_firmware() {
        // VIA replies to 0x01 with a big-endian u16 protocol version (0x000C).
        let handle = MockHidHandle::new();
        let mut resp = vec![0u8; 65];
        resp[0] = 0x01;
        resp[1] = 0x00;
        resp[2] = 0x0C;
        handle.push_read_response(resp);
        let tr = via_device(&handle);
        assert_rejected_without_writes(&handle, &tr);
        assert_eq!(handle.recorded_writes().len(), 1);
    }

    #[test]
    fn qmk_rejects_no_reply() {
        let handle = MockHidHandle::new();
        let tr = via_device(&handle);
        assert_rejected_without_writes(&handle, &tr);
    }

    #[test]
    fn qmk_rejects_wrong_command_echo_and_unknown_version() {
        let handle = MockHidHandle::new();
        let mut resp = vec![0u8; 65];
        resp[0] = 0xFF;
        resp[1] = 0x0B;
        handle.push_read_response(resp);
        let tr = via_device(&handle);
        assert_rejected_without_writes(&handle, &tr);

        let handle = MockHidHandle::new();
        let mut resp = vec![0u8; 65];
        resp[0] = CMD_GET_PROTOCOL_VERSION;
        resp[1] = 0x42;
        handle.push_read_response(resp);
        let tr = via_device(&handle);
        assert_rejected_without_writes(&handle, &tr);
    }

    #[test]
    fn qmk_rejects_bad_device_info() {
        let handle = MockHidHandle::new();
        let mut ver = vec![0u8; 65];
        ver[0] = CMD_GET_PROTOCOL_VERSION;
        ver[1] = 0x0B;
        handle.push_read_response(ver);
        // Device info reply with zero LEDs.
        let mut info = vec![0u8; 65];
        info[0] = CMD_GET_DEVICE_INFO;
        handle.push_read_response(info);
        let tr = via_device(&handle);
        assert_rejected_without_writes(&handle, &tr);
        assert_eq!(handle.recorded_writes().len(), 2);
    }
}
