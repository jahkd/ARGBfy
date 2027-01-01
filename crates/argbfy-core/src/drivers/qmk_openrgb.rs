//! QMK keyboard USB HID driver (usage page 0xFF60, usage 0x61).
//!
//! The driver supports two lighting protocols on the QMK raw HID interface:
//!
//! * OpenRGB-QMK revisions 9, B, C, D, and E. 64-byte reports.
//! * The Keychron RGB protocol of the stock Keychron firmware. 32-byte reports.
//!
//! Stock VIA firmware uses the same interface. The driver sends only read
//! commands until the keyboard gives a valid reply for one of the protocols.

use crate::color::Rgb;
use crate::controller::{ControllerError, DeviceType, Mode, Result, RgbController, ZoneType};
use crate::drivers::peripheral::{
    device_info, dimmable_effect, drain_input, fixed_zone, PeripheralController, Protocol,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

const KEYCHRON_VID: u16 = 0x3434;
const USAGE_PAGE: u16 = 0xFF60;
const USAGE: u16 = 0x0061;

/// Keychron product IDs and models.
#[rustfmt::skip]
const KEYCHRON: &[(u16, &str)] = &[
    (0x0106, "Keychron Q1V2 Ansi 0106"),
    (0x0107, "Keychron Q1V2 Ansi 0107"),
    (0x0108, "Keychron Q1V2 Iso 0108"),
    (0x0109, "Keychron Q1V2 Iso 0109"),
    (0x010A, "Keychron Q1V2 Jis 010A"),
    (0x010B, "Keychron Q1V2 Jis 010B"),
    (0x0110, "Keychron Q2 Ansi 0110"),
    (0x0111, "Keychron Q2 Ansi 0111"),
    (0x0112, "Keychron Q2 Iso 0112"),
    (0x0113, "Keychron Q2 Iso 0113"),
    (0x0120, "Keychron Q3 Ansi 0120"),
    (0x0121, "Keychron Q3 Ansi 0121"),
    (0x0122, "Keychron Q3 Iso 0122"),
    (0x0123, "Keychron Q3 Iso 0123"),
    (0x0130, "Keychron Q0"),
    (0x0131, "Keychron Q0 Plus"),
    (0x0140, "Keychron Q4 Ansi"),
    (0x0142, "Keychron Q4 Iso"),
    (0x0150, "Keychron Q5 Ansi 0150"),
    (0x0151, "Keychron Q5 Ansi 0151"),
    (0x0152, "Keychron Q5 Iso 0152"),
    (0x0153, "Keychron Q5 Iso 0153"),
    (0x0160, "Keychron Q6 Ansi 0160"),
    (0x0161, "Keychron Q6 Ansi 0161"),
    (0x0162, "Keychron Q6 Iso"),
    (0x0163, "Keychron Q6 Ansi 0163"),
    (0x0170, "Keychron Q7 Ansi"),
    (0x0172, "Keychron Q7 Iso"),
    (0x0180, "Keychron Q8 Ansi 0180"),
    (0x0181, "Keychron Q8 Ansi 0181"),
    (0x0182, "Keychron Q8 Iso 0182"),
    (0x0183, "Keychron Q8 Iso 0183"),
    (0x01A1, "Keychron Q10 Ansi"),
    (0x01A3, "Keychron Q10 Iso"),
    (0x01B1, "Keychron Q65 Ansi"),
    (0x01C0, "Keychron Q60 Ansi"),
    (0x01D1, "Keychron Q12 Ansi"),
    (0x01D3, "Keychron Q12 Iso"),
    (0x0211, "Keychron K1 Pro Iso Rgb"),
    (0x0220, "Keychron K2 Pro Rgb"),
    (0x0230, "Keychron K3 Pro 0230"),
    (0x0231, "Keychron K3 Pro 0231"),
    (0x0240, "Keychron K4 Pro Ansi Rgb"),
    (0x0250, "Keychron K5 Pro Ansi Rgb"),
    (0x0251, "Keychron K5 Pro Iso Rgb"),
    (0x0260, "Keychron K6 Pro Rgb"),
    (0x0261, "Keychron K6 Pro Iso Rgb"),
    (0x0270, "Keychron K7 Pro Rgb"),
    (0x0271, "Keychron K7 Pro Iso Rgb"),
    (0x0280, "Keychron K8 Pro Rgb"),
    (0x0282, "Keychron K8 Pro Jis Rgb"),
    (0x02A0, "Keychron K10 Pro Ansi Rgb"),
    (0x02A1, "Keychron K10 Pro Iso Rgb"),
    (0x02A2, "Keychron K10 Pro Jis Rgb"),
    (0x0310, "Keychron V1 Ansi 0310"),
    (0x0311, "Keychron V1 Ansi 0311"),
    (0x0312, "Keychron V1 Iso 0312"),
    (0x0313, "Keychron V1 Iso 0313"),
    (0x0317, "Keychron V1 Br"),
    (0x0320, "Keychron V2 Ansi 0320"),
    (0x0321, "Keychron V2 Ansi 0321"),
    (0x0323, "Keychron V2 Iso"),
    (0x0327, "Keychron V2 Br"),
    (0x0330, "Keychron V3 Ansi 0330"),
    (0x0331, "Keychron V3 Ansi 0331"),
    (0x0332, "Keychron V3 Iso 0332"),
    (0x0333, "Keychron V3 Iso 0333"),
    (0x0337, "Keychron V3 Br"),
    (0x0340, "Keychron V4 Ansi"),
    (0x0342, "Keychron V4 Iso"),
    (0x0350, "Keychron V5 Ansi 0350"),
    (0x0351, "Keychron V5 Ansi 0351"),
    (0x0352, "Keychron V5 Iso 0352"),
    (0x0353, "Keychron V5 Iso 0353"),
    (0x0360, "Keychron V6 Ansi 0360"),
    (0x0361, "Keychron V6 Ansi 0361"),
    (0x0362, "Keychron V6 Iso 0362"),
    (0x0363, "Keychron V6 Iso 0363"),
    (0x0367, "Keychron V6 Br"),
    (0x0370, "Keychron V7 Ansi"),
    (0x0372, "Keychron V7 Iso"),
    (0x0381, "Keychron V8 Ansi"),
    (0x03A1, "Keychron V10 Ansi"),
    (0x03A3, "Keychron V10 Iso"),
    (0x0402, "Keychron P1 He Dayz"),
    (0x0403, "Keychron P1 He Dayz Iso"),
    (0x0405, "Keychron J1"),
    (0x0406, "Keychron J2"),
    (0x0408, "Keychron J4"),
    (0x0409, "Keychron J5"),
    (0x040A, "Keychron Z6 Ultra"),
    (0x040C, "Keychron J3 He Ansi"),
    (0x040D, "Keychron P6 Ultra 8K"),
    (0x0412, "Keychron J9"),
    (0x0413, "Keychron J9 Iso"),
    (0x0414, "Keychron J9 Jis"),
    (0x0416, "Keychron J2 He 8K Ansi"),
    (0x0417, "Keychron J8 He 8K Ansi"),
    (0x0418, "Keychron J8 He 8K Iso"),
    (0x0419, "Keychron J8 He 8K Jis"),
    (0x041A, "Keychron Keycheron J7"),
    (0x041B, "Keychron J14 He"),
    (0x041C, "Keychron J12 He"),
    (0x041D, "Keychron Z6 75 Ultra 8K Rgb"),
    (0x041E, "Keychron J5 He Ansi"),
    (0x041F, "Keychron J4 He Ansi"),
    (0x0420, "Keychron P6 Ultra 8K Iso"),
    (0x0429, "Keychron J15 He Rgb"),
    (0x042A, "Keychron X3 Ansi Rgb"),
    (0x042B, "Keychron J9 Ultra 8K Ansi"),
    (0x042D, "Keychron J3 Se"),
    (0x042E, "Keychron Z5 98 Ultra 8K Ansi"),
    (0x042F, "Keychron V1 He Ansi"),
    (0x0437, "Keychron C3 Pro 8K Ansi 0437"),
    (0x043A, "Keychron C3 Max Ansi"),
    (0x0441, "Keychron V6 He Ansi"),
    (0x0442, "Keychron Z11 Ultra L"),
    (0x0443, "Keychron Z11 Ultra R"),
    (0x0445, "Keychron J5 Tmr Ansi 0445"),
    (0x0446, "Keychron J5 He 8K Iso"),
    (0x0447, "Keychron J2 Ultra 8K Ansi"),
    (0x0448, "Keychron J5 Ultra 8K"),
    (0x0449, "Keychron J2 Tmr"),
    (0x044B, "Keychron J5 Tmr Ansi 044B"),
    (0x044C, "Keychron J11 Ultra 8K 044C"),
    (0x044D, "Keychron Z5 75 Ultra 8K Ansi"),
    (0x044E, "Keychron J3 Ultra 8K Ansi"),
    (0x044F, "Keychron J11 Ultra 8K 044F"),
    (0x0451, "Keychron J10 Ultra 8K Ansi 0451"),
    (0x0452, "Keychron J10 Ultra 8K Ansi 0452"),
    (0x0453, "Keychron J5 Ansi"),
    (0x0456, "Keychron J2 Ansi"),
    (0x0457, "Keychron J4 Ansi Rgb"),
    (0x0458, "Keychron J6 Ansi"),
    (0x045A, "Keychron Ex75 He 8K Ansi"),
    (0x045B, "Keychron Ex67 He 8K Ansi"),
    (0x045C, "Keychron Ex99 He 8K Ansi"),
    (0x045E, "Keychron Keychroon J3 Tmr 045E"),
    (0x045F, "Keychron Keychroon J3 Tmr 045F"),
    (0x0460, "Keychron C75 Tmr 8K Jis"),
    (0x0461, "Keychron J6 Ultra 8K Ansi"),
    (0x0462, "Keychron Z6 87 Ultra 8K"),
    (0x0463, "Keychron Cm2 H1 Ansi"),
    (0x0464, "Keychron F4 He 8K"),
    (0x0467, "Keychron J6 Full Size 8K"),
    (0x0468, "Keychron J2 Tkl 8K"),
    (0x0469, "Keychron J5 Ultra 8K Iso"),
    (0x046B, "Keychron J8"),
    (0x046C, "Keychron F4 Pro 8K"),
    (0x0472, "Keychron Carbon 68 He 8K"),
    (0x0476, "Keychron F6 He 8K"),
    (0x0478, "Keychron J6 Full Size 8K Iso"),
    (0x0479, "Keychron Z7 Max Ansi Rgb"),
    (0x051D, "Keychron C1 Pro 8K Iso Rgb"),
    (0x051E, "Keychron C1 Pro 8K Jis Rgb"),
    (0x0521, "Keychron C1 Pro 8K Ansi Rgb"),
    (0x0522, "Keychron C2 Pro 8K Ansi Rgb"),
    (0x052D, "Keychron C2 Pro 8K Iso Rgb"),
    (0x0530, "Keychron C3 Pro 8K Ansi 0530"),
    (0x0531, "Keychron C3 Pro 8K Iso Rgb"),
    (0x0532, "Keychron C3 Pro 8K Jis"),
    (0x0536, "Keychron C3 Pro 8K Abtn2"),
    (0x0542, "Keychron C4 Pro Jis Rgb"),
    (0x0610, "Keychron Q1 Pro Ansi"),
    (0x0611, "Keychron Q1 Pro Iso"),
    (0x0620, "Keychron Q2 Pro Ansi"),
    (0x0621, "Keychron Q2 Pro Iso"),
    (0x0630, "Keychron Q3 Pro"),
    (0x0633, "Keychron Q3 Pro Ansi"),
    (0x0634, "Keychron Q3 Pro Iso"),
    (0x0640, "Keychron Q4 Pro Ansi Rgb"),
    (0x0650, "Keychron Q5 Pro Ansi"),
    (0x0651, "Keychron Q5 Pro Iso"),
    (0x0660, "Keychron Q6 Pro Ansi"),
    (0x0661, "Keychron Q6 Pro Iso"),
    (0x0680, "Keychron Q8 Pro Ansi"),
    (0x06A0, "Keychron Q10 Pro Ansi"),
    (0x0800, "Keychron Q0 Max"),
    (0x0810, "Keychron Q1 Max Ansi"),
    (0x0811, "Keychron Q1 Max Iso"),
    (0x0812, "Keychron Q1 Max Jis"),
    (0x0820, "Keychron Q2 Max Ansi"),
    (0x0821, "Keychron Q2 Max Iso"),
    (0x0830, "Keychron Q3 Max Ansi"),
    (0x0831, "Keychron Q3 Max Iso"),
    (0x0850, "Keychron Q5 Max Ansi"),
    (0x0851, "Keychron Q5 Max Iso"),
    (0x0852, "Keychron Q5 Max Jis"),
    (0x0860, "Keychron Q6 Max Ansi"),
    (0x0861, "Keychron Q6 Max Iso"),
    (0x0880, "Keychron Q8 Max Ansi"),
    (0x08A0, "Keychron Q10 Max Ansi"),
    (0x08A1, "Keychron Q10 Max Iso"),
    (0x08B0, "Keychron Q65 Max Ansi"),
    (0x08BA, "Keychron Q11 Ultra 8K R"),
    (0x08C0, "Keychron Q60 Max"),
    (0x08C3, "Keychron Q12 Max Ansi"),
    (0x08C4, "Keychron Q12 Max Iso"),
    (0x08D0, "Keychron Q13 Max Ansi"),
    (0x08D2, "Keychron Q13 Max Jis"),
    (0x08E0, "Keychron Q14 Max Ansi"),
    (0x08F0, "Keychron Q15 Max Ansi"),
    (0x0913, "Keychron V1 Max Ansi"),
    (0x0914, "Keychron V2 Ultra Iso"),
    (0x0915, "Keychron V1 Max Jis"),
    (0x0920, "Keychron V2 Max Ansi"),
    (0x0921, "Keychron V2 Max Iso"),
    (0x0922, "Keychron V2 Max Jis"),
    (0x0933, "Keychron V3 Max Ansi"),
    (0x0934, "Keychron V3 Max Iso"),
    (0x0935, "Keychron V3 Max Jis"),
    (0x0940, "Keychron V4 Max Ansi"),
    (0x0950, "Keychron V5 Max Ansi"),
    (0x0951, "Keychron V5 Max Iso"),
    (0x0952, "Keychron V5 Max Jis"),
    (0x0960, "Keychron V6 Max Ansi"),
    (0x0961, "Keychron V6 Max Iso"),
    (0x0962, "Keychron V6 Max Jis"),
    (0x0980, "Keychron V8 Max Ansi"),
    (0x09A0, "Keychron V10 Max Ansi"),
    (0x09A1, "Keychron V10 Max Iso"),
    (0x0A00, "Keychron K17 Max Ansi Rgb"),
    (0x0A01, "Keychron K17 Max Iso Rgb"),
    (0x0A06, "Keychron K0 Max Rgb"),
    (0x0A07, "Keychron K17 Max Jis Rgb"),
    (0x0A09, "Keychron K0 Max"),
    (0x0A10, "Keychron K1 Max Ansi Rgb"),
    (0x0A11, "Keychron K1 Max Iso Rgb"),
    (0x0A12, "Keychron K1 Max Jis Rgb 0A12"),
    (0x0A16, "Keychron K1 Max Jis Rgb 0A16"),
    (0x0A20, "Keychron K2 Max Ansi Rgb"),
    (0x0A21, "Keychron K2 Max Iso Rgb"),
    (0x0A22, "Keychron K2 Max Jis Rgb"),
    (0x0A30, "Keychron K3 Max Ansi Rgb 0A30"),
    (0x0A31, "Keychron K3 Max Iso Rgb"),
    (0x0A32, "Keychron K3 Max Jis Rgb 0A32"),
    (0x0A39, "Keychron K3 Max Jis Rgb 0A39"),
    (0x0A3B, "Keychron K3 Max Jis Rgb 0A3B"),
    (0x0A3F, "Keychron K3 Max Ansi Rgb 0A3F"),
    (0x0A40, "Keychron K4 Max Ansi Rgb"),
    (0x0A41, "Keychron K4 Max Iso Rgb"),
    (0x0A42, "Keychron K4 Max Jis Rgb"),
    (0x0A50, "Keychron K5 Max Ansi Rgb"),
    (0x0A51, "Keychron K5 Max Iso Rgb"),
    (0x0A52, "Keychron K5 Max Jis Rgb 0A52"),
    (0x0A58, "Keychron K5 Max Jis Rgb 0A58"),
    (0x0A70, "Keychron K7 Max Ansi Rgb"),
    (0x0A71, "Keychron K7 Max Iso Rgb"),
    (0x0A76, "Keychron K7 Max V2 Jis Rgb"),
    (0x0A80, "Keychron K8 Max Ansi Rgb"),
    (0x0A81, "Keychron K8 Max Iso Rgb"),
    (0x0A90, "Keychron K9 Max Ansi Rgb"),
    (0x0AA0, "Keychron K10 Max Ansi Rgb"),
    (0x0AA1, "Keychron K10 Max Iso Rgb"),
    (0x0AA2, "Keychron K10 Max Jis Rgb"),
    (0x0AAC, "Keychron K10 Max Us V2 Rgb"),
    (0x0AB3, "Keychron K11 Max Ansi Rgb"),
    (0x0AB4, "Keychron K11 Max Iso Rgb"),
    (0x0AB5, "Keychron K11 Max Jis Rgb"),
    (0x0AD0, "Keychron K13 Max Ansi Rgb"),
    (0x0AD1, "Keychron K13 Max Iso Rgb"),
    (0x0AD2, "Keychron K13 Max Jis Rgb"),
    (0x0AF0, "Keychron K15 Max Ansi Rgb"),
    (0x0AF1, "Keychron K15 Max Iso Rgb"),
    (0x0AF2, "Keychron K15 Max Jis Rgb"),
    (0x0B00, "Keychron Q0 He"),
    (0x0B10, "Keychron Q1 He Ansi"),
    (0x0B11, "Keychron Q1 He Iso"),
    (0x0B12, "Keychron Q1 He Jis"),
    (0x0B14, "Keychron Q1 He"),
    (0x0B15, "Keychron Q1 He V2 Silent Ansi"),
    (0x0B20, "Keychron Q2 He Ansi"),
    (0x0B30, "Keychron Q3 He Ansi"),
    (0x0B31, "Keychron Q3 He Iso"),
    (0x0B32, "Keychron Q3 He Jis"),
    (0x0B40, "Keychron Q4 He Ansi"),
    (0x0B50, "Keychron Q5 He Ansi"),
    (0x0B51, "Keychron Q5 He Iso"),
    (0x0B52, "Keychron Q5 He Jis"),
    (0x0B60, "Keychron Q6 He Ansi 0B60"),
    (0x0B61, "Keychron Q6 He Iso"),
    (0x0B62, "Keychron Q6 He Jis"),
    (0x0B63, "Keychron Q6 He Ansi 0B63"),
    (0x0B64, "Keychron Q6 He V2 Silent Ansi"),
    (0x0BC0, "Keychron Q12 He Ansi"),
    (0x0BC1, "Keychron Q12 He Iso"),
    (0x0C00, "Keychron V0 Ultra 8K Ansi"),
    (0x0C10, "Keychron V1 Ultra 8K Ansi"),
    (0x0C11, "Keychron V1 Ultra 8K Iso"),
    (0x0C12, "Keychron V1 Ultra 8K Jis"),
    (0x0C13, "Keychron V1 Ultra Se Ansi"),
    (0x0C14, "Keychron V1 Ultra 8K"),
    (0x0C20, "Keychron V2 Ultra 8K"),
    (0x0C30, "Keychron V3 Ultra 8K Ansi"),
    (0x0C31, "Keychron V3 Ultra 8K Iso Rgb"),
    (0x0C32, "Keychron V3 Ultra 8K Jis"),
    (0x0C50, "Keychron V5 Ultra 8K Ansi"),
    (0x0C51, "Keychron V5 Ultra Iso"),
    (0x0C52, "Keychron V5 Ultra Jis"),
    (0x0C60, "Keychron V6 Ultra 8K Ansi"),
    (0x0C61, "Keychron V6 Ultra Iso"),
    (0x0C62, "Keychron V6 Ultra 8K Jis"),
    (0x0C63, "Keychron V6 Ultra Se Ansi"),
    (0x0CA0, "Keychron V10 Ultra 8K Ansi"),
    (0x0D10, "Keychron K1 V6 Ansi Rgb"),
    (0x0D11, "Keychron K1 V6 Iso Rgb"),
    (0x0D12, "Keychron K1 V6 Jis Rgb"),
    (0x0D20, "Keychron K2 V3 Ansi Rgb"),
    (0x0D21, "Keychron K2 V3 Iso Rgb"),
    (0x0D22, "Keychron K2 V3 Jis Rgb"),
    (0x0D30, "Keychron K3 V3 Ansi Rgb"),
    (0x0D31, "Keychron K3 V3 Iso Rgb"),
    (0x0D32, "Keychron K3 V3 Jis Rgb"),
    (0x0D3B, "Keychron K3 Max Se Rgb"),
    (0x0D40, "Keychron K4 V3 Ansi Rgb"),
    (0x0D41, "Keychron K4 V3 Iso Rgb"),
    (0x0D50, "Keychron K5 V2 Ansi Rgb"),
    (0x0D51, "Keychron K5 V2 Iso Rgb"),
    (0x0D52, "Keychron K5 V2 Jis Rgb"),
    (0x0D60, "Keychron K6X Us Rgb"),
    (0x0D80, "Keychron K8 V2 Ansi Rgb"),
    (0x0DA0, "Keychron K10 V2 Ansi Rgb"),
    (0x0E20, "Keychron K2 He Ansi Rgb"),
    (0x0E21, "Keychron K2 He Iso Rgb"),
    (0x0E22, "Keychron K2 He Jis Rgb"),
    (0x0E23, "Keychron K2 He Br Rgb"),
    (0x0E25, "Keychron K2 He V2 Silent Ansi"),
    (0x0E26, "Keychron K2 He V2 Iso"),
    (0x0E30, "Keychron K3 He"),
    (0x0E31, "Keychron K3 He Iso"),
    (0x0E32, "Keychron K3 He Jis"),
    (0x0E40, "Keychron K4 He Ansi"),
    (0x0E41, "Keychron K4 He Iso"),
    (0x0E42, "Keychron K4 He Jis"),
    (0x0E60, "Keychron K6 He Ansi"),
    (0x0E61, "Keychron K6 He Iso Rgb"),
    (0x0E80, "Keychron K8 He Ansi"),
    (0x0E81, "Keychron K8 He Iso Rgb"),
    (0x0E82, "Keychron K8 He Jis"),
    (0x0EA0, "Keychron K10 He Ansi"),
    (0x0EA1, "Keychron K10 He Iso 0Ea1"),
    (0x0EA2, "Keychron K10 He Jis"),
    (0x0EA3, "Keychron K10 He"),
    (0x0EA4, "Keychron K10 He Iso 0Ea4"),
    (0x0EA5, "Keychron K10 He Abnt2"),
    (0x0EA6, "Keychron K10 He V2 Ansi Rgb"),
    (0x0EA7, "Keychron K10 He V3 Ansi Rgb"),
    (0x0F10, "Keychron V1 8K Ansi"),
    (0x0F11, "Keychron V1 8K Iso"),
    (0x0F30, "Keychron V3 8K Ansi"),
    (0x0F31, "Keychron V3 8K Iso"),
    (0x0F50, "Keychron V5 8K Ansi 0F50"),
    (0x0F51, "Keychron V5 8K Iso"),
    (0x0F53, "Keychron V5 8K Ansi 0F53"),
    (0x0F60, "Keychron V6 8K Ansi"),
    (0x0F61, "Keychron V6 8K Iso"),
    (0x1005, "Keychron Q19 He 8K"),
    (0x1010, "Keychron Q1 He 8K Ansi 1010"),
    (0x1011, "Keychron Q1 He 8K Iso Rgb"),
    (0x1012, "Keychron Q1 He 8K Jis"),
    (0x1013, "Keychron Q1 He 8K Abnt2"),
    (0x1014, "Keychron Q1 He Marble 8K Ansi"),
    (0x1015, "Keychron Q1 Se 8K Ansi"),
    (0x1016, "Keychron Q1 He 8K Ansi 1016"),
    (0x1020, "Keychron Q2 He 8K"),
    (0x1030, "Keychron Q3 He 8K"),
    (0x1031, "Keychron Q3 He 8K Iso"),
    (0x1032, "Keychron Q3 He 8K Jis"),
    (0x1050, "Keychron Q5 He 8K"),
    (0x1060, "Keychron Q6 He 8K"),
    (0x1061, "Keychron Q6 He 8K Iso"),
    (0x1062, "Keychron Q6 He 8K Jis"),
    (0x10F3, "Keychron Q16 He 8K"),
    (0x10F4, "Keychron Q16 He 8K Iso"),
    (0x1210, "Keychron Q1 Ultra 8K Ansi 1210"),
    (0x1211, "Keychron Q1 Ultra 8K Iso"),
    (0x1212, "Keychron Q1 Ultra 8K Jis"),
    (0x1213, "Keychron Q1 Ultra 8K Ansi 1213"),
    (0x1230, "Keychron Q3 Ultra 8K Ansi"),
    (0x1231, "Keychron Q3 Ultra 8K Iso Rgb"),
    (0x1232, "Keychron Q3 Ultra 8K Jis Rgb"),
    (0x1250, "Keychron Q5 Ultra 8K"),
    (0x1251, "Keychron Q5 Ultra 8K Iso"),
    (0x1252, "Keychron Q5 Ultra 8K Jis"),
    (0x1253, "Keychron Q5 Ultra 8K Ansi"),
    (0x1260, "Keychron Q6 Ultra 8K Ansi"),
    (0x1261, "Keychron Q6 Ultra 8K Iso Rgb"),
    (0x1262, "Keychron Q6 Ultra 8K Jis Rgb"),
    (0x12D0, "Keychron Q13 Ultra 8K Rgb"),
    (0x1360, "Keychron K6 Ultra Zmk Ansi"),
    (0x1362, "Keychron K6 Ultra Zmk Jis"),
    (0x13A9, "Keychron K10 Pro Ss Zmk Rgb"),
    (0x13AA, "Keychron K10 Ultra Se Ansi"),
    (0x1430, "Keychron R3 Ansi Rgb 1430"),
    (0x1432, "Keychron R3 Jis Rgb"),
    (0x1433, "Keychron R3 Ansi Rgb 1433"),
    (0x1450, "Keychron R5 Ansi Rgb"),
    (0x1460, "Keychron R6 Ansi Rgb 1460"),
    (0x1463, "Keychron R6 Ansi Rgb 1463"),
    (0x1532, "Keychron C3 He 8K Jis"),
    (0x1540, "Keychron C4 He 8K Ansi 1540"),
    (0x1541, "Keychron C4 He 8K Ansi 1541"),
    (0x1610, "Keychron K1 Ultra 8K"),
    (0x1611, "Keychron K1 Ultra 8K Iso Rgb"),
    (0x1620, "Keychron K2 Ultra 8K Ansi"),
    (0x1621, "Keychron K2 Ultra 8K Iso"),
    (0x1622, "Keychron K2 Ultra 8K Jis"),
    (0x1630, "Keychron K3 Ultra 8K Ansi"),
    (0x1631, "Keychron K3 Ultra 8K Iso"),
    (0x1632, "Keychron K3 Ultra 8K Jis 1632"),
    (0x1634, "Keychron K3 Ultra 8K Jis 1634"),
    (0x1640, "Keychron K4 Ultra 8K Rgb"),
    (0x1641, "Keychron K4 Ultra 8K Iso 1641"),
    (0x1642, "Keychron K4 Ultra 8K Jis"),
    (0x1643, "Keychron K4 Ultra 8K Iso 1643"),
    (0x1650, "Keychron K5 Ultra 8K Ansi"),
    (0x1651, "Keychron K5 Ultra 8K Iso"),
    (0x1653, "Keychron K5 Ultra 8K Abnt2"),
    (0x1680, "Keychron K8 Ultra 8K Ansi"),
    (0x1681, "Keychron K8 Ultra 8K Iso"),
    (0x1682, "Keychron K8 Ultra 8K Jis"),
    (0x16A0, "Keychron K10 Ultra 8K Rgb"),
    (0x16A1, "Keychron K10 Ultra 8K Iso"),
    (0x16A2, "Keychron K10 Ultra 8K Jis"),
    (0x16A3, "Keychron K10 Ultra 8K Iso Rgb"),
    (0xD014, "Keychron Q12 He"),
];

/// OpenRGB-QMK command IDs (byte 1 of the request, byte 0 of the reply).
/// VIA uses command 0x01 for its protocol version also.
const CMD_GET_PROTOCOL_VERSION: u8 = 0x01;
const CMD_GET_DEVICE_INFO: u8 = 0x03;
const CMD_GET_LED_INFO: u8 = 0x05;
/// Revision 9: "is mode N enabled". Later revisions: list of enabled modes.
const CMD_GET_ENABLED_MODES: u8 = 0x06;
const CMD_SET_MODE: u8 = 0x07;
const CMD_DIRECT_MODE_SET_LEDS: u8 = 0x09;

const STATUS_FAILURE: u8 = 25;
const STATUS_SUCCESS: u8 = 50;
const LED_FLAG_UNDERGLOW: u8 = 2;

/// Mode IDs in the list of enabled modes.
const MODE_DIRECT: u8 = 1;
const MODE_SOLID_COLOR: u8 = 2;
const MODE_BREATHING: u8 = 6;
const MODE_CYCLE_ALL: u8 = 13;

/// OpenRGB-QMK protocol revisions that the driver supports.
/// A stock VIA reply to command 0x01 has a big-endian u16 version, so byte 1 is 0x00
/// and never matches this list.
const KNOWN_PROTOCOL_VERSIONS: &[u8] = &[0x09, 0x0B, 0x0C, 0x0D, 0x0E];

/// VIA command that changes a value in RAM. Channel 3 is the RGB matrix.
const VIA_SET_VALUE: u8 = 0x07;
const VIA_RGB_MATRIX: u8 = 0x03;
const VIA_BRIGHTNESS: u8 = 0x01;
const VIA_EFFECT: u8 = 0x02;
const VIA_SPEED: u8 = 0x03;
const VIA_COLOR: u8 = 0x04;

/// Keychron commands.
const KC_SUPPORT_FEATURE: u8 = 0xA2;
const KC_RGB: u8 = 0xA8;
const KC_RGB_PROTOCOL_VERSION: u8 = 0x01;
const KC_RGB_LED_COUNT: u8 = 0x05;
const KC_RGB_PER_KEY_TYPE: u8 = 0x08;
const KC_RGB_PER_KEY_COLOR: u8 = 0x0A;
const KC_FEATURE_RGB: u16 = 0x0080;
/// Number of the per-key effect in the Keychron firmware.
const KC_EFFECT_PER_KEY: u16 = 23;

const QMK_PACKET_LEN: usize = 65;
const KC_PACKET_LEN: usize = 33;
const QMK_TIMEOUT_MS: i32 = 250;
const KC_TIMEOUT_MS: i32 = 1000;
const SPEED: u8 = 127;

/// Send a command and wait for the reply that starts with the same `echo` bytes.
/// The function ignores other input reports.
fn command(
    handle: &mut dyn HidDeviceHandle,
    data: &[u8],
    echo: usize,
    packet_len: usize,
) -> Result<[u8; 64]> {
    let timeout = if packet_len == KC_PACKET_LEN {
        KC_TIMEOUT_MS
    } else {
        QMK_TIMEOUT_MS
    };
    drain_input(handle);
    let mut request = vec![0u8; packet_len];
    request[1..=data.len()].copy_from_slice(data);
    handle.write(&request)?;
    for _ in 0..8 {
        let mut reply = [0u8; 64];
        let n = handle.read_timeout(&mut reply, timeout)?;
        if n <= echo {
            break;
        }
        if reply[..echo] == data[..echo] {
            return Ok(reply);
        }
    }
    Err(ControllerError::Protocol(format!(
        "the keyboard gives no valid reply to command 0x{:02X}",
        data[0]
    )))
}

pub struct QmkOpenRgbDriver;

impl HidDriverPlugin for QmkOpenRgbDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "qmk-openrgb",
            vendor: "QMK / VIA",
            protocol: "OpenRGB-QMK and Keychron RGB raw HID (0xFF60:0x61)",
            devices: KEYCHRON
                .iter()
                .map(|&(product_id, model)| SupportedDevice {
                    vendor: "QMK / VIA",
                    model,
                    vendor_id: KEYCHRON_VID,
                    product_id,
                })
                .collect(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        dev.usage_page == USAGE_PAGE && dev.usage == USAGE
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let mut handle = transport.open_path(&dev.path)?;
        let keychron = dev.vendor_id == KEYCHRON_VID;
        // The stock Keychron firmware uses 32-byte reports.
        let probe_len = if keychron {
            KC_PACKET_LEN
        } else {
            QMK_PACKET_LEN
        };
        // VIA command 0x09 writes to the EEPROM, so the driver must identify
        // the firmware first. Command 0x01 only reads in both protocols.
        let version = command(handle.as_mut(), &[CMD_GET_PROTOCOL_VERSION], 1, probe_len);
        match version {
            Ok(reply) if KNOWN_PROTOCOL_VERSIONS.contains(&reply[1]) => {
                open_openrgb(dev, handle, reply[1])
            }
            _ if keychron => open_keychron(dev, handle),
            Ok(reply) => Err(ControllerError::Protocol(format!(
                "OpenRGB-QMK: protocol version 0x{:02X} is not known. \
                 The firmware is possibly stock VIA. ARGBfy does not control this device",
                reply[1]
            ))),
            Err(e) => Err(e),
        }
    }
}

fn model_name(dev: &HidDeviceInfo) -> String {
    let known = KEYCHRON
        .iter()
        .find(|(pid, _)| dev.vendor_id == KEYCHRON_VID && *pid == dev.product_id);
    match known {
        Some((_, name)) => (*name).to_string(),
        None if !dev.product.is_empty() => dev.product.clone(),
        None => format!(
            "QMK Keyboard ({:04x}:{:04x})",
            dev.vendor_id, dev.product_id
        ),
    }
}

fn keyboard_controller(
    dev: &HidDeviceInfo,
    description: &str,
    firmware: String,
    leds: usize,
    modes: Vec<Mode>,
    protocol: Box<dyn Protocol>,
) -> Box<dyn RgbController> {
    let vendor = if dev.manufacturer.is_empty() {
        "QMK / VIA"
    } else {
        &dev.manufacturer
    };
    let mut info = device_info(
        "qmk-openrgb",
        vendor,
        &model_name(dev),
        description,
        DeviceType::Peripheral,
        dev,
    );
    info.firmware = firmware;
    let zones = vec![fixed_zone("Keyboard", ZoneType::Matrix, leds)];
    Box::new(PeripheralController::new(info, zones, modes, protocol))
}

fn open_openrgb(
    dev: &HidDeviceInfo,
    mut handle: Box<dyn HidDeviceHandle>,
    version: u8,
) -> Result<Box<dyn RgbController>> {
    let h = handle.as_mut();
    let info = command(h, &[CMD_GET_DEVICE_INFO], 1, QMK_PACKET_LEN)?;
    // Byte 2 counts the matrix positions without an LED also.
    let (count, positions) = (info[1], info[1].max(info[2]));
    let leds = if version >= 0x0D {
        Leds::Numbered(read_led_numbers(h, positions)?)
    } else {
        Leds::Sequential(usize::from(count))
    };
    if leds.len() == 0 {
        return Err(ControllerError::Protocol(
            "OpenRGB-QMK: the keyboard reports 0 LEDs".into(),
        ));
    }
    let (direct, mut effects) = read_modes(h, version)?;
    let mut modes = vec![Mode::direct(direct)];
    modes.append(&mut effects);
    let count = leds.len();
    Ok(keyboard_controller(
        dev,
        &format!("OpenRGB-QMK HID protocol rev 0x{version:02X}"),
        format!("0x{version:02X}"),
        count,
        modes,
        Box::new(OpenRgbProtocol {
            handle,
            leds,
            direct: direct as u8,
            direct_active: false,
        }),
    ))
}

/// Read the LED table of revisions D and E. The result holds the LED numbers in
/// zone order: first the key LEDs, then the underglow LEDs.
fn read_led_numbers(handle: &mut dyn HidDeviceHandle, positions: u8) -> Result<Vec<u8>> {
    let (mut keys, mut underglow) = (Vec::new(), Vec::new());
    let mut start = 0;
    while start < positions {
        let count = (positions - start).min(8);
        let request = [CMD_GET_LED_INFO, start, count];
        let reply = command(handle, &request, 1, QMK_PACKET_LEN)?;
        // Seven bytes for each LED: x, y, flags, red, green, blue, key code.
        for led in reply[1..]
            .as_chunks::<7>()
            .0
            .iter()
            .take(usize::from(count))
        {
            let flags = led[2];
            let number = (keys.len() + underglow.len()) as u8;
            if flags == STATUS_FAILURE {
                continue;
            }
            if flags & LED_FLAG_UNDERGLOW != 0 {
                underglow.push(number);
            } else {
                keys.push(number);
            }
        }
        start += count;
    }
    keys.append(&mut underglow);
    Ok(keys)
}

/// Return the number of the direct mode and the hardware effects.
///
/// The firmware numbers only the modes that it contains. Revision 9 starts with
/// the direct mode. Later revisions put the direct mode at the end.
fn read_modes(handle: &mut dyn HidDeviceHandle, version: u8) -> Result<(u16, Vec<Mode>)> {
    let no_direct = || {
        ControllerError::Protocol(
            "OpenRGB-QMK: the firmware does not contain the direct mode".to_string(),
        )
    };
    if version < 0x0B {
        let mut enabled = |mode| {
            let request = [CMD_GET_ENABLED_MODES, mode];
            command(handle, &request, 1, QMK_PACKET_LEN).map(|r| r[1] == STATUS_SUCCESS)
        };
        if !enabled(MODE_DIRECT)? {
            return Err(no_direct());
        }
        let mut modes = Vec::new();
        if enabled(MODE_SOLID_COLOR)? {
            modes.push(Mode::hardware_effect("Static", 2, true));
        }
        return Ok((1, modes));
    }
    let reply = command(handle, &[CMD_GET_ENABLED_MODES], 1, QMK_PACKET_LEN)?;
    let list = reply[1..].split(|&m| m == 0).next().unwrap_or_default();
    if !list.contains(&MODE_DIRECT) {
        return Err(no_direct());
    }
    let number = |id: u8| 1 + list.iter().filter(|&&m| m != MODE_DIRECT && m < id).count();
    let modes = [
        ("Static", MODE_SOLID_COLOR, true),
        ("Breathing", MODE_BREATHING, true),
        ("Spectrum Cycle", MODE_CYCLE_ALL, false),
    ]
    .into_iter()
    .filter(|(_, id, _)| list.contains(id))
    .map(|(name, id, color)| {
        if color {
            Mode::hardware_effect(name, number(id) as u16, true)
        } else {
            dimmable_effect(name, number(id) as u16, false)
        }
    })
    .collect();
    Ok((list.len() as u16, modes))
}

enum Leds {
    /// Revisions 9, B, and C: the packet has the number of the first LED.
    Sequential(usize),
    /// Revisions D and E: the packet has the number of each LED.
    Numbered(Vec<u8>),
}

impl Leds {
    fn len(&self) -> usize {
        match self {
            Self::Sequential(count) => *count,
            Self::Numbered(numbers) => numbers.len(),
        }
    }
}

struct OpenRgbProtocol {
    handle: Box<dyn HidDeviceHandle>,
    leds: Leds,
    /// Number of the direct mode.
    direct: u8,
    direct_active: bool,
}

impl OpenRgbProtocol {
    fn set_mode(&mut self, mode: u8, hsv: [u8; 3]) -> Result<()> {
        // The last byte is 0: the firmware does not write the mode to the EEPROM.
        let [h, s, v] = hsv;
        let request = [CMD_SET_MODE, h, s, v, mode, SPEED, 0];
        command(self.handle.as_mut(), &request, 1, QMK_PACKET_LEN).map(|_| ())
    }
}

impl Protocol for OpenRgbProtocol {
    fn reacquire(&mut self) -> Result<()> {
        self.direct_active = false;
        Ok(())
    }

    fn write_frame(&mut self, colors: &[Rgb]) -> Result<()> {
        if !self.direct_active {
            self.set_mode(self.direct, [0, 255, 255])?;
            self.direct_active = true;
        }
        let mut packets = Vec::new();
        match &self.leds {
            Leds::Sequential(_) => {
                for (i, chunk) in colors.chunks(20).enumerate() {
                    let mut p = vec![0, CMD_DIRECT_MODE_SET_LEDS, i as u8 * 20, chunk.len() as u8];
                    p.extend(chunk.iter().flat_map(|c| [c.r, c.g, c.b]));
                    packets.push(p);
                }
            }
            Leds::Numbered(numbers) => {
                for (chunk, leds) in colors.chunks(15).zip(numbers.chunks(15)) {
                    let mut p = vec![0, CMD_DIRECT_MODE_SET_LEDS, chunk.len() as u8];
                    p.extend(
                        leds.iter()
                            .zip(chunk)
                            .flat_map(|(&n, c)| [n, c.r, c.g, c.b]),
                    );
                    packets.push(p);
                }
            }
        }
        for mut packet in packets {
            packet.resize(QMK_PACKET_LEN, 0);
            self.handle.write(&packet)?;
        }
        Ok(())
    }

    fn set_effect(&mut self, mode: &Mode, color: Rgb, brightness: u8) -> Result<()> {
        let hsv = if mode.capabilities.mode_specific_color {
            hsv(color, 255.0 / 359.0)
        } else {
            [0, 255, percent(brightness)]
        };
        self.direct_active = false;
        self.set_mode(mode.value as u8, hsv)
    }
}

/// Hue, saturation, and value as bytes. `hue_scale` changes degrees to hue units.
fn hsv(color: Rgb, hue_scale: f64) -> [u8; 3] {
    let hsv = color.to_hsv();
    [
        (hsv.h * hue_scale) as u8,
        (hsv.s * 255.0).round() as u8,
        (hsv.v * 255.0).round() as u8,
    ]
}

/// Change a percentage to a value from 0 to 255.
fn percent(value: u8) -> u8 {
    (u16::from(value) * 255 / 100) as u8
}

fn open_keychron(
    dev: &HidDeviceInfo,
    mut handle: Box<dyn HidDeviceHandle>,
) -> Result<Box<dyn RgbController>> {
    let h = handle.as_mut();
    // The QMK firmware puts one zero byte before the feature bits. The ZMK
    // firmware does not. Some keyboards do not set the RGB feature bit, but
    // they reply to the RGB protocol version command.
    let features = command(h, &[KC_SUPPORT_FEATURE], 1, KC_PACKET_LEN).map_or(0, |r| {
        if r[1] == 0 {
            u16::from_le_bytes([r[2], r[3]])
        } else {
            u16::from_le_bytes([r[1], r[2]])
        }
    });
    let version = command(h, &[KC_RGB, KC_RGB_PROTOCOL_VERSION], 2, KC_PACKET_LEN)
        .map_or(0, |r| u16::from_be_bytes([r[2], r[3]]));
    if features & KC_FEATURE_RGB == 0 && version == 0 {
        return Err(ControllerError::Protocol(
            "the Keychron firmware has no RGB protocol. Install firmware with this protocol".into(),
        ));
    }
    let reply = command(h, &[KC_RGB, KC_RGB_LED_COUNT], 2, KC_PACKET_LEN)?;
    // The color command has an 8-bit LED number.
    let leds = usize::from(u16::from_be_bytes([reply[2], reply[3]]).min(255));
    if leds == 0 {
        return Err(ControllerError::Protocol(
            "the Keychron keyboard reports 0 LEDs".into(),
        ));
    }
    Ok(keyboard_controller(
        dev,
        &format!("Keychron RGB HID protocol version {version}"),
        String::new(),
        leds,
        vec![
            Mode::direct(KC_EFFECT_PER_KEY),
            Mode::hardware_effect("Static", 1, true),
            Mode::hardware_effect("Breathing", 2, true),
            dimmable_effect("Spectrum Cycle", 4, false),
            dimmable_effect("Wave", 5, false),
        ],
        Box::new(KeychronProtocol {
            handle,
            per_key_active: false,
        }),
    ))
}

struct KeychronProtocol {
    handle: Box<dyn HidDeviceHandle>,
    per_key_active: bool,
}

impl KeychronProtocol {
    fn set_value(&mut self, id: u8, values: &[u8]) -> Result<()> {
        let mut request = vec![VIA_SET_VALUE, VIA_RGB_MATRIX, id];
        request.extend(values);
        command(self.handle.as_mut(), &request, 1, KC_PACKET_LEN).map(|_| ())
    }

    fn rgb_command(&mut self, id: u8, data: &[u8]) -> Result<()> {
        let mut request = vec![KC_RGB, id];
        request.extend(data);
        command(self.handle.as_mut(), &request, 2, KC_PACKET_LEN).map(|_| ())
    }
}

impl Protocol for KeychronProtocol {
    fn reacquire(&mut self) -> Result<()> {
        self.per_key_active = false;
        Ok(())
    }

    fn write_frame(&mut self, colors: &[Rgb]) -> Result<()> {
        if !self.per_key_active {
            self.set_value(VIA_EFFECT, &[KC_EFFECT_PER_KEY as u8])?;
            // Type 0 shows a constant color on each key.
            self.rgb_command(KC_RGB_PER_KEY_TYPE, &[0])?;
            self.per_key_active = true;
        }
        for (i, chunk) in colors.chunks(9).enumerate() {
            let mut data = vec![i as u8 * 9, chunk.len() as u8];
            data.extend(chunk.iter().flat_map(|&c| hsv(c, 256.0 / 360.0)));
            self.rgb_command(KC_RGB_PER_KEY_COLOR, &data)?;
        }
        Ok(())
    }

    fn set_effect(&mut self, mode: &Mode, color: Rgb, brightness: u8) -> Result<()> {
        let [h, s, v] = if mode.capabilities.mode_specific_color {
            hsv(color, 256.0 / 360.0)
        } else {
            [0, 255, percent(brightness)]
        };
        self.per_key_active = false;
        self.set_value(VIA_EFFECT, &[mode.value as u8])?;
        self.set_value(VIA_COLOR, &[h, s])?;
        self.set_value(VIA_BRIGHTNESS, &[v])?;
        self.set_value(VIA_SPEED, &[SPEED])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::peripheral::test_util::{
        assert_reacquire_sends_the_mode_again, hid_info, padded,
    };
    use crate::transport::{MockHidHandle, MockHidTransport};

    const C: Rgb = Rgb::new(0x11, 0x22, 0x33);

    fn open(
        ids: (u16, u16),
        replies: &[&[u8]],
        len: usize,
    ) -> (Result<Box<dyn RgbController>>, MockHidHandle) {
        let dev = hid_info("/dev/hidraw9", ids, 1, 0xFF60, 0x61);
        assert!(QmkOpenRgbDriver.matches(&dev));
        let handle = MockHidHandle::new();
        for r in replies {
            handle.push_read_response(padded(r, len));
        }
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle.clone());
        (QmkOpenRgbDriver.open(&dev, &tr), handle)
    }

    fn assert_writes(handle: &MockHidHandle, expected: &[&[u8]], len: usize) {
        let expected: Vec<_> = expected.iter().map(|p| padded(p, len)).collect();
        assert_eq!(handle.recorded_writes(), expected);
    }

    #[test]
    fn rev_b_sends_a_start_index_and_20_leds() {
        let (ctrl, handle) = open(
            (0x1209, 1),
            &[&[1, 0x0B], &[3, 25, 25], &[6, 2, 6, 13, 1], &[7]],
            64,
        );
        let mut ctrl = ctrl.unwrap();
        assert_eq!(ctrl.total_leds(), 25);
        ctrl.set_all_leds(&[C; 25]).unwrap();
        ctrl.set_all_leds(&[C; 25]).unwrap();
        let mut first = vec![0, 9, 0, 20];
        first.extend([0x11, 0x22, 0x33].repeat(20));
        let mut second = vec![0, 9, 20, 5];
        second.extend([0x11, 0x22, 0x33].repeat(5));
        assert_writes(
            &handle,
            &[
                &[0, 1],
                &[0, 3],
                &[0, 6],
                // The direct mode is the last one of the four enabled modes.
                &[0, 7, 0, 255, 255, 4, 127, 0],
                &first,
                &second,
                &first,
                &second,
            ],
            65,
        );
        let names: Vec<_> = ctrl.modes().iter().map(|m| (&*m.name, m.value)).collect();
        assert_eq!(
            names,
            [
                ("Direct", 4),
                ("Static", 1),
                ("Breathing", 2),
                ("Spectrum Cycle", 3)
            ]
        );
    }

    #[test]
    fn rev_e_sends_the_number_of_each_led() {
        // Position 1 has no LED. Position 2 is an underglow LED. 16 are key LEDs.
        let mut tables = Vec::new();
        for start in [0u8, 8, 16] {
            let mut reply = vec![5];
            for i in start..(start + 8).min(18) {
                let flags = match i {
                    1 => 25,
                    2 => 2,
                    _ => 4,
                };
                reply.extend([i, 0, flags, 0, 0, 0, 4]);
            }
            tables.push(reply);
        }
        let mut replies: Vec<&[u8]> = vec![&[1, 0x0E], &[3, 17, 18]];
        replies.extend(tables.iter().map(Vec::as_slice));
        replies.extend([&[6u8, 2, 1][..], &[7]]);
        let (ctrl, handle) = open((0x1209, 1), &replies, 64);
        let mut ctrl = ctrl.unwrap();
        assert_eq!(ctrl.total_leds(), 17);
        ctrl.set_all_leds(&[C; 17]).unwrap();
        // LED number 1 is the underglow LED, so it is the last one in the zone.
        let mut first = vec![0, 9, 15];
        for n in [0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15] {
            first.extend([n, 0x11, 0x22, 0x33]);
        }
        assert_writes(
            &handle,
            &[
                &[0, 1],
                &[0, 3],
                &[0, 5, 0, 8],
                &[0, 5, 8, 8],
                &[0, 5, 16, 2],
                &[0, 6],
                &[0, 7, 0, 255, 255, 2, 127, 0],
                &first,
                &[0, 9, 2, 16, 0x11, 0x22, 0x33, 1, 0x11, 0x22, 0x33],
            ],
            65,
        );
    }

    #[test]
    fn rev_9_has_the_direct_mode_first() {
        let (ctrl, handle) = open(
            (0x1209, 1),
            &[&[1, 9], &[3, 1], &[6, 50], &[6, 50], &[7], &[7]],
            64,
        );
        let mut ctrl = ctrl.unwrap();
        ctrl.set_all_leds(&[C]).unwrap();
        ctrl.set_mode(1, Some(Rgb::new(0, 0, 255)), None).unwrap();
        assert_writes(
            &handle,
            &[
                &[0, 1],
                &[0, 3],
                &[0, 6, 1],
                &[0, 6, 2],
                &[0, 7, 0, 255, 255, 1, 127, 0],
                &[0, 9, 0, 1, 0x11, 0x22, 0x33],
                // 240 degrees * 255 / 359 = 170
                &[0, 7, 170, 255, 255, 2, 127, 0],
            ],
            65,
        );
    }

    #[test]
    fn firmware_without_the_direct_mode_is_rejected() {
        let (ctrl, _) = open((0x1209, 1), &[&[1, 0x0C], &[3, 5], &[6, 2, 6]], 64);
        assert!(ctrl.is_err());
    }

    #[test]
    fn keychron_uses_the_stock_protocol() {
        let (ctrl, handle) = open(
            (0x3434, 0x0106),
            &[
                &[1, 0, 0x0C],
                &[0xA2, 0, 0x80, 0],
                &[0xA8, 1, 0, 1],
                &[0xA8, 5, 0, 10],
                &[7],
                &[0xA8, 8],
                &[0xA8, 0x0A],
                &[0xA8, 0x0A],
                &[7],
                &[7],
                &[7],
                &[7],
            ],
            32,
        );
        let mut ctrl = ctrl.unwrap();
        assert_eq!(ctrl.info().name, "Keychron Q1V2 Ansi 0106");
        assert_eq!(ctrl.total_leds(), 10);
        ctrl.set_all_leds(&[Rgb::new(0, 255, 0); 10]).unwrap();
        ctrl.set_mode(3, None, Some(50)).unwrap();
        // 120 degrees * 256 / 360 = 85
        let mut first = vec![0, 0xA8, 0x0A, 0, 9];
        first.extend([85, 255, 255].repeat(9));
        assert_writes(
            &handle,
            &[
                &[0, 1],
                &[0, 0xA2],
                &[0, 0xA8, 1],
                &[0, 0xA8, 5],
                &[0, 7, 3, 2, 23],
                &[0, 0xA8, 8, 0],
                &first,
                &[0, 0xA8, 0x0A, 9, 1, 85, 255, 255],
                &[0, 7, 3, 2, 4],
                &[0, 7, 3, 4, 0, 255],
                &[0, 7, 3, 1, 127],
                &[0, 7, 3, 3, 127],
            ],
            33,
        );
    }

    #[test]
    fn keychron_without_rgb_support_is_rejected() {
        // Stock VIA firmware replies 0xFF to a command that it does not know.
        let (ctrl, handle) = open((0x3434, 0x0106), &[&[1, 0, 0x0C], &[0xFF], &[0xFF]], 32);
        assert!(ctrl.is_err());
        assert_writes(&handle, &[&[0, 1], &[0, 0xA2], &[0, 0xA8, 1]], 33);
    }

    #[test]
    fn stock_via_and_unknown_replies_are_rejected() {
        for reply in [&[1, 0, 0x0C][..], &[0xFF, 0x0B], &[1, 0x42]] {
            let (ctrl, handle) = open((0x1234, 0x5678), &[reply], 64);
            assert!(ctrl.is_err());
            assert_writes(&handle, &[&[0, 1]], 65);
        }
        let (ctrl, handle) = open((0x1234, 0x5678), &[], 64);
        assert!(ctrl.is_err());
        assert_writes(&handle, &[&[0, 1]], 65);
    }

    #[test]
    fn zero_leds_are_rejected() {
        let (ctrl, handle) = open((0x1234, 0x5678), &[&[1, 0x0B], &[3, 0]], 64);
        assert!(ctrl.is_err());
        assert_writes(&handle, &[&[0, 1], &[0, 3]], 65);
    }

    #[test]
    fn other_collections_do_not_match() {
        for (page, usage) in [(0, 0), (0xFF60, 0), (1, 6)] {
            let dev = hid_info("a", (0x3434, 0x0106), 1, page, usage);
            assert!(!QmkOpenRgbDriver.matches(&dev));
        }
    }

    #[test]
    fn reacquire_sends_the_direct_mode_again() {
        let (ctrl, handle) = open(
            (0x1209, 1),
            &[&[1, 0x0B], &[3, 1, 1], &[6, 2, 6, 13, 1], &[7], &[7]],
            64,
        );
        let reports = || handle.recorded_writes();
        assert_reacquire_sends_the_mode_again(ctrl.unwrap().as_mut(), &reports);

        let replies: &[&[u8]] = &[
            &[1, 0, 0x0C],
            &[0xA2, 0, 0x80, 0],
            &[0xA8, 1, 0, 1],
            &[0xA8, 5, 0, 1],
            &[7],
            &[0xA8, 8],
            &[0xA8, 0x0A],
            &[0xA8, 0x0A],
            &[7],
            &[0xA8, 8],
            &[0xA8, 0x0A],
            &[0xA8, 0x0A],
        ];
        let (ctrl, handle) = open((0x3434, 0x0106), replies, 32);
        let reports = || handle.recorded_writes();
        assert_reacquire_sends_the_mode_again(ctrl.unwrap().as_mut(), &reports);
    }
}
