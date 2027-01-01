//! ASUS ROG and TUF USB HID driver for keyboards, mice, monitors, mouse mats,
//! headset stands, the ROG Ally, and the ROG Strix LC cooler.
//!
//! Each model family has its own packet format. Keyboards, mice, mouse mats,
//! headset stands, and the cooler must reply to a query before the driver
//! writes a color. Monitors and the ROG Ally have no known query, so the
//! interface and the usage select them.
//!
//! The ROG Omni Receiver is not in this list. It is a standard HID LampArray
//! device, so the LampArray driver controls it.

use crate::color::Rgb;
use crate::controller::{ControllerError, DeviceType, Mode, Result, RgbController, Zone, ZoneType};
use crate::drivers::peripheral::{
    device_info, dimmable_effect, drain_input, fixed_zone, HidFilter as F, PeripheralController,
    Protocol,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};
use std::time::Duration;

const VID: u16 = 0x0B05;
const REPLY_TIMEOUT_MS: i32 = 500;

type MouseZones = &'static [(&'static str, u8)];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    /// LEDs of the ANSI layout, LEDs of the ISO layout, and effect speed.
    Keyboard(&'static [u8], &'static [u8], u8),
    /// Keyboard with five zones, and effect speed.
    ZoneKeyboard(u8),
    /// Zones, maximum brightness, and wave speed. Speed 0 means no wave.
    Mouse(MouseZones, u8, u8),
    /// ROG Spatha, first generation.
    Spatha,
    /// ROG Strix Evolve.
    Evolve,
    HeadsetStand,
    Mousemat,
    Monitor,
    Ally,
    StrixLc,
}

struct Model {
    pid: u16,
    name: &'static str,
    filters: &'static [F],
    family: Family,
}

const fn m(pid: u16, name: &'static str, filters: &'static [F], family: Family) -> Model {
    Model {
        pid,
        name,
        filters,
        family,
    }
}

const KEYS_IF1: &[F] = &[F::ip(1, 0xFF00)];
const MOUSE_IF0: &[F] = &[F::ip(0, 0xFF01)];
const MOUSE_IF2: &[F] = &[F::ip(2, 0xFF01)];

const LOGO: MouseZones = &[("Logo", 0)];
const LOGO_WHEEL: MouseZones = &[("Logo", 0), ("Scroll Wheel", 1)];
const LOGO_WHEEL_GLOW: MouseZones = &[("Logo", 0), ("Scroll Wheel", 1), ("Underglow", 2)];
const WHEEL_GLOW: MouseZones = &[("Scroll Wheel", 1), ("Underglow", 2)];
/// Zone number for all zones of a mouse.
const ALL_ZONES: u8 = 3;

const GLADIUS_II_PNK_LTD: u16 = 0x18CD;
const STRIX_IMPACT: u16 = 0x1847;
const SPATHA_WIRELESS: u16 = 0x1824;
const MONITOR_XG279Q: u16 = 0x1919;
const MONITORS_WITH_START_PACKETS: [u16; 3] = [0x19B9, 0x1968, 0x186E];

#[rustfmt::skip]
const MODELS: &[Model] = &[
    m(0x18D9, "ASUS ROG Throne", &[F::i(0)], Family::HeadsetStand),
    m(0x18C5, "ASUS ROG Throne QI", &[F::i(0)], Family::HeadsetStand),
    m(0x1994, "ASUS ROG Throne QI GUNDAM", &[F::i(0)], Family::HeadsetStand),
    m(0x190C, "ASUS ROG Strix Scope TKL", KEYS_IF1, Family::Keyboard(SCOPE_TKL, SCOPE_TKL, 30)),
    m(0x1954, "ASUS ROG Strix Scope TKL PNK LTD", KEYS_IF1, Family::Keyboard(SCOPE_TKL, SCOPE_TKL, 30)),
    m(0x1A05, "ASUS ROG Strix Scope RX TKL Wireless Deluxe", KEYS_IF1, Family::Keyboard(SCOPE_TKL, SCOPE_TKL, 30)),
    m(0x19D0, "ASUS ROG Strix Scope NX TKL Moonlight White", KEYS_IF1, Family::Keyboard(SCOPE_TKL, SCOPE_TKL, 8)),
    m(0x1A83, "ASUS ROG Azoth USB", KEYS_IF1, Family::Keyboard(AZOTH_ANSI, AZOTH_ISO, 30)),
    m(0x1A85, "ASUS ROG Azoth 2.4GHz", KEYS_IF1, Family::Keyboard(AZOTH_ANSI, AZOTH_ISO, 30)),
    m(0x193C, "ASUS ROG Falchion (Wired)", KEYS_IF1, Family::Keyboard(FALCHION_ANSI, FALCHION_ISO, 30)),
    m(0x193E, "ASUS ROG Falchion (Wireless)", KEYS_IF1, Family::Keyboard(FALCHION_ANSI, FALCHION_ISO, 30)),
    m(0x1875, "ASUS ROG Strix Flare", KEYS_IF1, Family::Keyboard(FLARE_ANSI, FLARE_ISO, 8)),
    m(0x18CF, "ASUS ROG Strix Flare PNK LTD", KEYS_IF1, Family::Keyboard(FLARE_ANSI, FLARE_ISO, 8)),
    m(0x18AF, "ASUS ROG Strix Flare CoD Black Ops 4 Edition", KEYS_IF1, Family::Keyboard(FLARE_ANSI, FLARE_ISO, 8)),
    m(0x19FC, "ASUS ROG Strix Flare II Animate", KEYS_IF1, Family::Keyboard(ANIMATE_ANSI, ANIMATE_ISO, 30)),
    m(0x19FE, "ASUS ROG Strix Flare II", KEYS_IF1, Family::Keyboard(FLARE_II_ANSI, FLARE_II_ISO, 30)),
    m(0x18F8, "ASUS ROG Strix Scope", KEYS_IF1, Family::Keyboard(SCOPE_ANSI, SCOPE_ISO, 30)),
    m(0x1951, "ASUS ROG Strix Scope RX", KEYS_IF1, Family::Keyboard(SCOPE_ANSI, SCOPE_ISO, 30)),
    m(0x1B12, "ASUS ROG Strix Scope RX EVA-02 Edition", KEYS_IF1, Family::Keyboard(SCOPE_ANSI, SCOPE_ISO, 30)),
    m(0x19F6, "ASUS ROG Strix Scope NX Wireless Deluxe USB", KEYS_IF1, Family::Keyboard(SCOPE_ANSI, SCOPE_ISO, 30)),
    m(0x19F8, "ASUS ROG Strix Scope NX Wireless Deluxe 2.4GHz", KEYS_IF1, Family::Keyboard(SCOPE_ANSI, SCOPE_ISO, 30)),
    m(0x1AB3, "ASUS ROG Strix Scope II", KEYS_IF1, Family::Keyboard(SCOPE_II_ANSI, SCOPE_II_ISO, 30)),
    m(0x1AB5, "ASUS ROG Strix Scope II RX", KEYS_IF1, Family::Keyboard(SCOPE_II_ANSI, SCOPE_II_ISO, 30)),
    m(0x1AAE, "ASUS ROG Strix Scope II 96 Wireless USB", KEYS_IF1, Family::Keyboard(SCOPE_96_ANSI, SCOPE_96_ISO, 30)),
    m(0x1B78, "ASUS ROG Strix Scope II 96 RX Wireless USB", KEYS_IF1, Family::Keyboard(SCOPE_96_RX, SCOPE_96_RX, 30)),
    m(0x1945, "ASUS TUF Gaming K1", &[F::ip(2, 0xFF00)], Family::ZoneKeyboard(1)),
    m(0x194B, "ASUS TUF Gaming K3", KEYS_IF1, Family::Keyboard(K7_ANSI, K7_ISO, 8)),
    m(0x1B30, "ASUS TUF Gaming K3 GEN II", KEYS_IF1, Family::Keyboard(K3_GEN_II, K3_GEN_II, 8)),
    m(0x1899, "ASUS TUF Gaming K5", &[F::ip(2, 0xFF00)], Family::ZoneKeyboard(30)),
    m(0x18AA, "ASUS TUF Gaming K7", KEYS_IF1, Family::Keyboard(K7_ANSI, K7_ISO, 8)),
    m(0x1C5E, "ASUS TUF Gaming K3 GEN II MIKU EDITION", KEYS_IF1, Family::Keyboard(K3_GEN_II, K3_GEN_II, 8)),
    m(0x198C, "ASUS ROG Strix XG27AQ", &[F::pu(0xFFA0, 1)], Family::Monitor),
    m(0x19BB, "ASUS ROG Strix XG27AQM", &[F::pu(0xFFA0, 1)], Family::Monitor),
    m(0x1919, "ASUS ROG Strix XG279Q", &[F::pu(0xFFA0, 1)], Family::Monitor),
    m(0x1933, "ASUS ROG Strix XG27W", &[F::pu(0xFFA0, 1)], Family::Monitor),
    m(0x1968, "ASUS ROG Strix XG32VC", &[F::pu(0xFFA0, 1)], Family::Monitor),
    m(0x19B9, "ASUS ROG PG32UQ", &[F::pu(0xFFA0, 1)], Family::Monitor),
    m(0x186E, "ASUS ROG Strix XG32VQ", &[F::pu(0xFFA0, 1)], Family::Monitor),
    m(0x18DD, "ASUS ROG Gladius II Core", MOUSE_IF0, Family::Mouse(LOGO_WHEEL, 4, 0)),
    m(0x1845, "ASUS ROG Gladius II", MOUSE_IF2, Family::Mouse(LOGO_WHEEL_GLOW, 4, 128)),
    m(0x1877, "ASUS ROG Gladius II Origin", MOUSE_IF2, Family::Mouse(LOGO_WHEEL_GLOW, 4, 128)),
    m(0x18CD, "ASUS ROG Gladius II Origin PNK LTD", MOUSE_IF2, Family::Mouse(WHEEL_GLOW, 4, 128)),
    m(0x18B1, "ASUS ROG Gladius II Origin COD", MOUSE_IF2, Family::Mouse(LOGO_WHEEL_GLOW, 4, 128)),
    m(0x189E, "ASUS ROG Gladius II Wireless", &[F::ip(1, 0xFF13)], Family::Mouse(LOGO_WHEEL, 4, 0)),
    m(0x18A0, "ASUS ROG Gladius II Wireless", MOUSE_IF2, Family::Mouse(LOGO_WHEEL, 4, 0)),
    m(0x197B, "ASUS ROG Gladius III", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 100, 128)),
    m(0x1C8D, "ASUS ROG Gladius III Core", MOUSE_IF0, Family::Mouse(LOGO_WHEEL, 100, 0)),
    m(0x197D, "ASUS ROG Gladius III Wireless USB", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 100, 128)),
    m(0x197F, "ASUS ROG Gladius III Wireless 2.4Ghz", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 100, 128)),
    m(0x1981, "ASUS ROG Gladius III Wireless Bluetooth", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 100, 128)),
    m(0x1A70, "ASUS ROG Gladius III Wireless AimPoint USB", MOUSE_IF0, Family::Mouse(LOGO, 100, 0)),
    m(0x1A72, "ASUS ROG Gladius III Wireless AimPoint 2.4Ghz", MOUSE_IF0, Family::Mouse(LOGO, 100, 0)),
    m(0x18E5, "ASUS ROG Chakram (Wireless)", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 4, 8)),
    m(0x18E3, "ASUS ROG Chakram (Wired)", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 4, 8)),
    m(0x1958, "ASUS ROG Chakram Core", MOUSE_IF0, Family::Mouse(LOGO_WHEEL, 4, 0)),
    m(0x1A18, "ASUS ROG Chakram X USB", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 100, 8)),
    m(0x1A1A, "ASUS ROG Chakram X 2.4GHz", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 100, 8)),
    m(0x1977, "Asus ROG Spatha X USB", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 100, 8)),
    m(0x1979, "Asus ROG Spatha X 2.4GHz", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 100, 8)),
    m(0x1846, "ASUS ROG Pugio", MOUSE_IF2, Family::Mouse(LOGO_WHEEL_GLOW, 4, 128)),
    m(0x1906, "ASUS ROG Pugio II (Wired)", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 4, 8)),
    m(0x1908, "ASUS ROG Pugio II (Wireless)", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 4, 8)),
    m(0x1847, "ASUS ROG Strix Impact", MOUSE_IF2, Family::Mouse(LOGO, 4, 0)),
    m(0x18E1, "ASUS ROG Strix Impact II", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 4, 0)),
    m(0x1956, "ASUS ROG Strix Impact II Electro Punk", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 4, 0)),
    m(0x19D2, "ASUS ROG Strix Impact II Moonlight White", MOUSE_IF0, Family::Mouse(LOGO_WHEEL_GLOW, 4, 0)),
    m(0x1947, "ASUS ROG Strix Impact II Wireless USB", MOUSE_IF0, Family::Mouse(LOGO_WHEEL, 4, 0)),
    m(0x1949, "ASUS ROG Strix Impact II Wireless 2.4 Ghz", MOUSE_IF0, Family::Mouse(LOGO_WHEEL, 4, 0)),
    m(0x1A88, "ASUS ROG Strix Impact III", MOUSE_IF0, Family::Mouse(LOGO_WHEEL, 100, 0)),
    m(0x195C, "ASUS ROG Keris", MOUSE_IF0, Family::Mouse(LOGO_WHEEL, 4, 0)),
    m(0x195E, "ASUS ROG Keris Wireless USB", MOUSE_IF0, Family::Mouse(LOGO_WHEEL, 4, 0)),
    m(0x1960, "ASUS ROG Keris Wireless 2.4Ghz", MOUSE_IF0, Family::Mouse(LOGO_WHEEL, 4, 0)),
    m(0x1962, "ASUS ROG Keris Wireless Bluetooth", MOUSE_IF0, Family::Mouse(LOGO_WHEEL, 4, 0)),
    m(0x1A66, "ASUS ROG Keris Wireless AimPoint USB", MOUSE_IF0, Family::Mouse(LOGO, 100, 0)),
    m(0x1A68, "ASUS ROG Keris Wireless AimPoint 2.4Ghz", MOUSE_IF0, Family::Mouse(LOGO, 100, 0)),
    m(0x1910, "ASUS TUF Gaming M3", &[F::ip(1, 0xFF01)], Family::Mouse(LOGO, 4, 0)),
    m(0x1A9B, "ASUS TUF Gaming M3 Gen II", MOUSE_IF2, Family::Mouse(LOGO, 100, 0)),
    m(0x1898, "ASUS TUF Gaming M5", MOUSE_IF2, Family::Mouse(LOGO, 4, 0)),
    m(0x185B, "ASUS ROG Strix Evolve", &[F::ip(1, 0x0008)], Family::Evolve),
    m(0x181C, "ASUS ROG Spatha Wired", &[F::ip(1, 0x0008)], Family::Spatha),
    m(0x1824, "ASUS ROG Spatha Wireless", &[F::ip(1, 0x0008)], Family::Spatha),
    m(0x1891, "ASUS ROG Balteus", &[F::pu(0xFF06, 1)], Family::Mousemat),
    m(0x1890, "ASUS ROG Balteus Qi", &[F::pu(0xFF06, 1)], Family::Mousemat),
    m(0x1ABE, "ASUS ROG Ally", &[F::ipu(2, 0xFF31, 0x76)], Family::Ally),
    m(0x1B4C, "ASUS ROG Ally X", &[F::ipu(2, 0xFF31, 0x76)], Family::Ally),
    m(0x879E, "ASUS ROG Strix LC", &[F::pu(0x00FF, 1)], Family::StrixLc),
];

// Keyboard layouts. Each byte is one LED column, and each bit is one row.
// The LED number is column * 8 + row.

/// 104 LEDs.
const K7_ANSI: &[u8] = &[
    0x3F, 0x20, 0x3E, 0x1F, 0x1F, 0x1F, 0x3F, 0x1E, 0x1F, 0x3F, 0x1F, 0x3F, 0x2F, 0x07, 0x01, 0x3F,
    0x27, 0x37, 0x27, 0x3E, 0x1E, 0x3E, 0x16,
];
/// 105 LEDs.
const K7_ISO: &[u8] = &[
    0x3F, 0x30, 0x3E, 0x1F, 0x1F, 0x1F, 0x3F, 0x1E, 0x1F, 0x3F, 0x1F, 0x3F, 0x2F, 0x0F, 0x01, 0x3B,
    0x27, 0x37, 0x27, 0x3E, 0x1E, 0x3E, 0x16,
];
/// 81 LEDs.
const AZOTH_ANSI: &[u8] = &[
    0x3F, 0x2F, 0x3F, 0x1F, 0x1F, 0x1F, 0x3F, 0x1F, 0x1F, 0x1F, 0x3F, 0x3F, 0x37, 0x2E, 0x30, 0x3E,
];
/// 82 LEDs.
const AZOTH_ISO: &[u8] = &[
    0x3F, 0x3F, 0x3F, 0x1F, 0x1F, 0x1F, 0x3F, 0x1F, 0x1F, 0x1F, 0x3F, 0x3F, 0x37, 0x2E, 0x30, 0x3E,
];
/// 106 LEDs.
const SCOPE_ANSI: &[u8] = &[
    0x3F, 0x00, 0x3E, 0x3F, 0x1F, 0x1F, 0x3F, 0x1E, 0x1F, 0x3F, 0x1F, 0x3F, 0x2F, 0x07, 0x01, 0x3F,
    0x27, 0x37, 0x27, 0x3E, 0x1E, 0x3F, 0x17,
];
/// 107 LEDs.
const SCOPE_ISO: &[u8] = &[
    0x3F, 0x10, 0x3E, 0x3F, 0x1F, 0x1F, 0x3F, 0x1E, 0x1F, 0x3F, 0x1F, 0x3F, 0x2F, 0x0F, 0x01, 0x3B,
    0x27, 0x37, 0x27, 0x3E, 0x1E, 0x3F, 0x17,
];
/// 107 LEDs.
const SCOPE_II_ANSI: &[u8] = &[
    0x3F, 0x20, 0x3E, 0x1F, 0x1F, 0x3F, 0x3F, 0x3E, 0x1F, 0x3F, 0x1F, 0x3F, 0x2F, 0x07, 0x01, 0x3F,
    0x27, 0x37, 0x27, 0x3E, 0x1F, 0x3E, 0x16,
];
/// 108 LEDs.
const SCOPE_II_ISO: &[u8] = &[
    0x3F, 0x30, 0x3E, 0x1F, 0x1F, 0x3F, 0x3F, 0x3E, 0x1F, 0x3F, 0x1F, 0x3F, 0x2F, 0x0F, 0x01, 0x3B,
    0x27, 0x37, 0x27, 0x3E, 0x1F, 0x3E, 0x16,
];
/// 101 LEDs.
const SCOPE_96_ANSI: &[u8] = &[
    0x3F, 0x2F, 0x3F, 0x1F, 0x1F, 0x3F, 0x3F, 0x3F, 0x1F, 0x1F, 0x3F, 0x3F, 0x37, 0x2F, 0x31, 0x3F,
    0x3F, 0x3F, 0x16,
];
/// 102 LEDs.
const SCOPE_96_ISO: &[u8] = &[
    0x3F, 0x3F, 0x3F, 0x1F, 0x1F, 0x3F, 0x3F, 0x3F, 0x1F, 0x1F, 0x3F, 0x3F, 0x3F, 0x2B, 0x31, 0x3F,
    0x3F, 0x3F, 0x16,
];
/// 107 LEDs.
const FLARE_ANSI: &[u8] = &[
    0x3F, 0x20, 0x3E, 0x1F, 0x1F, 0x1F, 0x3F, 0x1E, 0x1F, 0x3F, 0x1F, 0x3F, 0x2F, 0x07, 0x01, 0x3F,
    0x27, 0x37, 0x27, 0x3E, 0x1E, 0x3E, 0x16, 0x07,
];
/// 108 LEDs.
const FLARE_ISO: &[u8] = &[
    0x3F, 0x30, 0x3E, 0x1F, 0x1F, 0x1F, 0x3F, 0x1E, 0x1F, 0x3F, 0x1F, 0x3F, 0x2F, 0x0F, 0x01, 0x3B,
    0x27, 0x37, 0x27, 0x3E, 0x1E, 0x3E, 0x16, 0x07,
];
/// 106 LEDs.
const FLARE_II_ANSI: &[u8] = &[
    0x3F, 0x00, 0x3E, 0x3F, 0x1F, 0x1F, 0x3F, 0x1E, 0x1F, 0x3F, 0x1F, 0x3F, 0x2F, 0x07, 0x01, 0x3F,
    0x27, 0x37, 0x27, 0x3E, 0x1E, 0x3F, 0x17,
];
/// 107 LEDs.
const FLARE_II_ISO: &[u8] = &[
    0x3F, 0x10, 0x3E, 0x3F, 0x1F, 0x1F, 0x3F, 0x1E, 0x1F, 0x3F, 0x1F, 0x3F, 0x2F, 0x0F, 0x01, 0x3B,
    0x27, 0x37, 0x27, 0x3E, 0x1E, 0x3F, 0x17,
];
/// 134 LEDs.
const ANIMATE_ANSI: &[u8] = &[
    0x7F, 0x40, 0x7E, 0x7F, 0x5F, 0x5F, 0x7F, 0x5E, 0x5F, 0x7F, 0x5F, 0x7F, 0x6F, 0x47, 0x41, 0x7F,
    0x67, 0x77, 0x67, 0x7E, 0x5E, 0x7E, 0x56, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40,
];
/// 135 LEDs.
const ANIMATE_ISO: &[u8] = &[
    0x7F, 0x50, 0x7E, 0x7F, 0x5F, 0x5F, 0x7F, 0x5E, 0x5F, 0x7F, 0x5F, 0x7F, 0x6F, 0x4F, 0x41, 0x7B,
    0x67, 0x77, 0x67, 0x7E, 0x5E, 0x7E, 0x56, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40,
];
/// 68 LEDs.
const FALCHION_ANSI: &[u8] = &[
    0x1F, 0x17, 0x1F, 0x0F, 0x0F, 0x0F, 0x1F, 0x0F, 0x0F, 0x1F, 0x1F, 0x1F, 0x1B, 0x1F, 0x1F,
];
/// 69 LEDs.
const FALCHION_ISO: &[u8] = &[
    0x1F, 0x1F, 0x1F, 0x0F, 0x0F, 0x0F, 0x1F, 0x0F, 0x0F, 0x1F, 0x1F, 0x1F, 0x1F, 0x1D, 0x1F,
];
/// 104 LEDs.
const SCOPE_96_RX: &[u8] = &[
    0x3F, 0x3F, 0x3F, 0x1F, 0x3F, 0x3F, 0x3F, 0x3F, 0x3F, 0x1F, 0x3F, 0x3F, 0x3F, 0x2B, 0x31, 0x3F,
    0x3F, 0x3F, 0x16,
];
/// 97 LEDs.
const K3_GEN_II: &[u8] = &[
    0x3F, 0x2E, 0x3F, 0x1F, 0x1F, 0x1F, 0x3F, 0x1F, 0x1F, 0x1F, 0x3E, 0x3F, 0x07, 0x31, 0x3F, 0x3F,
    0x3F, 0x3F, 0x17,
];
/// 110 LEDs.
const SCOPE_TKL: &[u8] = &[
    0x7F, 0x50, 0x5E, 0x5F, 0x5F, 0x5F, 0x7F, 0x5E, 0x5F, 0x73, 0x5F, 0x7F, 0x6F, 0x4F, 0x41, 0x7F,
    0x67, 0x76, 0x67, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40,
];

const BREATHING: u16 = 1;
const SPECTRUM: u16 = 2;
const WAVE: u16 = 3;

/// LED numbers of a keyboard layout, column by column.
fn layout_leds(columns: &[u8]) -> Vec<u8> {
    (0u8..)
        .zip(columns)
        .flat_map(|(column, rows)| {
            (0..8)
                .filter(move |row| rows & (1 << row) != 0)
                .map(move |row| column * 8 + row)
        })
        .collect()
}

fn find_model(dev: &HidDeviceInfo) -> Option<&'static Model> {
    MODELS.iter().find(|m| {
        dev.vendor_id == VID && m.pid == dev.product_id && m.filters.iter().any(|f| f.matches(dev))
    })
}

pub struct AsusRogPeripheralDriver;

impl HidDriverPlugin for AsusRogPeripheralDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "asus-rog-peripherals",
            vendor: "ASUS ROG",
            protocol: "ASUS ROG Aura Peripheral HID (one packet format for each model family)",
            devices: MODELS
                .iter()
                .map(|m| SupportedDevice {
                    vendor: "ASUS ROG",
                    model: m.name,
                    vendor_id: VID,
                    product_id: m.pid,
                })
                .collect(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        find_model(dev).is_some()
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let model = find_model(dev).ok_or_else(|| {
            ControllerError::Protocol("this interface is not an ASUS lighting interface".into())
        })?;
        let mut handle = transport.open_path(&dev.path)?;
        let leds = identify(handle.as_mut(), model)?;
        let info = device_info(
            "asus-rog-peripherals",
            "ASUS ROG",
            model.name,
            "ASUS ROG Aura USB device",
            if model.family == Family::StrixLc {
                DeviceType::Cooler
            } else {
                DeviceType::Peripheral
            },
            dev,
        );
        let zones = zones(model.family, leds.len());
        let protocol = AsusProtocol {
            handle,
            pid: model.pid,
            family: model.family,
            leds,
            initialized: false,
            direct: false,
        };
        Ok(Box::new(PeripheralController::new(
            info,
            zones,
            modes(model.family),
            Box::new(protocol),
        )))
    }
}

/// Send the query of the family and check the reply. Keyboards return the LED
/// numbers of their layout.
fn identify(handle: &mut dyn HidDeviceHandle, model: &Model) -> Result<Vec<u8>> {
    let mut query = [0u8; 65];
    let mut leds = Vec::new();
    let valid = match model.family {
        Family::Monitor | Family::Ally => true,
        Family::Spatha | Family::Evolve => {
            let wireless = model.pid == SPATHA_WIRELESS;
            let query = [
                0x0C,
                0xC4,
                0x08,
                if wireless { 2 } else { 0 },
                0,
                0,
                0,
                0,
                0,
            ];
            handle.send_feature_report(&query)?;
            let mut reply = [0u8; 9];
            reply[0] = 0x0C;
            handle.get_feature_report(&mut reply)? > 3
        }
        Family::StrixLc => {
            query[0] = 0xEC;
            query[1] = 0xB0;
            ask(handle, &query)?.is_some_and(|r| r[1] == 0x30)
        }
        Family::Mousemat => {
            query[0] = 0xEE;
            query[1] = 0x12;
            ask(handle, &query)?.is_some()
        }
        Family::Mouse(..) | Family::HeadsetStand | Family::ZoneKeyboard(_) => {
            query[1] = 0x12;
            ask(handle, &query)?.is_some()
        }
        Family::Keyboard(ansi, iso, _) => {
            query[1] = 0x12;
            query[2] = 0x12;
            // Byte 4 is the layout type and byte 5 is the country.
            let reply = ask(handle, &query)?;
            if let Some(r) = &reply {
                let is_iso = r[5] == 4 || (r[4] == 2 && r[5] != 17);
                leds = layout_leds(if is_iso { iso } else { ansi });
            }
            reply.is_some()
        }
    };
    if valid {
        Ok(leds)
    } else {
        Err(ControllerError::Protocol(
            "the device gives no valid reply to the ASUS query".into(),
        ))
    }
}

/// Send a query. Return the reply unless it is an error code or too short.
fn ask(handle: &mut dyn HidDeviceHandle, query: &[u8]) -> Result<Option<[u8; 65]>> {
    drain_input(handle);
    handle.write(query)?;
    let mut reply = [0u8; 65];
    let n = handle.read_timeout(&mut reply, REPLY_TIMEOUT_MS)?;
    Ok((n >= 6 && reply[..2] != [0xFF, 0xAA]).then_some(reply))
}

fn zones(family: Family, leds: usize) -> Vec<Zone> {
    let single = |name| fixed_zone(name, ZoneType::Single, 1);
    let linear = |name, leds| fixed_zone(name, ZoneType::Linear, leds);
    match family {
        Family::Keyboard(..) => vec![fixed_zone("Keyboard", ZoneType::Matrix, leds)],
        Family::ZoneKeyboard(_) => vec![linear("Keyboard", 5)],
        Family::Mouse(zones, ..) => zones.iter().map(|z| single(z.0)).collect(),
        Family::Spatha => vec![single("Side"), single("Scroll Wheel"), single("Logo")],
        Family::Evolve => vec![single("Underglow")],
        Family::HeadsetStand => vec![linear("Underglow", 17), single("Logo")],
        Family::Mousemat => vec![linear("Mouse Mat", 15)],
        Family::Monitor => vec![linear("Backlight", 3)],
        Family::Ally => vec![linear("Left Stick", 2), linear("Right Stick", 2)],
        Family::StrixLc => vec![linear("Pump", 4)],
    }
}

fn modes(family: Family) -> Vec<Mode> {
    let mut modes = vec![Mode::direct(0)];
    match family {
        Family::Spatha | Family::Monitor => {}
        Family::StrixLc => modes.extend([
            Mode::hardware_effect("Breathing", BREATHING, true),
            Mode::hardware_effect("Spectrum Cycle", SPECTRUM, false),
            Mode::hardware_effect("Rainbow Wave", WAVE, false),
        ]),
        _ => {
            modes.push(dimmable_effect("Breathing", BREATHING, true));
            modes.push(dimmable_effect("Spectrum Cycle", SPECTRUM, false));
            let wave = match family {
                Family::Mouse(_, _, speed) => speed != 0,
                Family::HeadsetStand | Family::Ally => true,
                _ => false,
            };
            if wave {
                modes.push(dimmable_effect("Rainbow Wave", WAVE, false));
            }
        }
    }
    modes
}

struct AsusProtocol {
    handle: Box<dyn HidDeviceHandle>,
    pid: u16,
    family: Family,
    /// LED numbers of a keyboard.
    leds: Vec<u8>,
    initialized: bool,
    /// The device shows direct colors at full brightness.
    direct: bool,
}

/// Change a percentage to a value from 0 to `max`. Only 0% gives 0.
fn steps(percent: u8, max: u8) -> u8 {
    (u16::from(percent) * u16::from(max)).div_ceil(100) as u8
}

impl AsusProtocol {
    fn output(&mut self, head: &[u8]) -> Result<()> {
        let mut report = [0u8; 65];
        report[..head.len()].copy_from_slice(head);
        self.handle.write(&report).map(|_| ())
    }

    /// Send an output report and wait a short time for the reply.
    fn exchange(&mut self, head: &[u8], timeout_ms: i32) -> Result<()> {
        drain_input(self.handle.as_mut());
        self.output(head)?;
        let mut reply = [0u8; 65];
        self.handle.read_timeout(&mut reply, timeout_ms)?;
        Ok(())
    }

    fn feature(&mut self, head: &[u8], len: usize) -> Result<()> {
        let mut report = head.to_vec();
        report.resize(len, 0);
        self.handle.send_feature_report(&report).map(|_| ())
    }

    /// Lighting packet of one mouse zone.
    fn write_mouse(&mut self, zone: u8, mode: u8, brightness: u8, c: Rgb, speed: u8) -> Result<()> {
        let mut head = vec![0, 0x51, 0x28, zone, 0, mode, brightness];
        if self.pid == GLADIUS_II_PNK_LTD {
            // This model has a second color. Byte 7 enables it.
            head.extend([0, c.r, c.g, c.b, 0, 0, 0, 0, 0, speed]);
        } else {
            head.extend([c.r, c.g, c.b, 0, 0, speed]);
        }
        self.exchange(&head, 10)
    }

    /// Direct packets of a keyboard. Each packet has up to 15 LEDs.
    fn write_keys(&mut self, colors: &[Rgb]) -> Result<()> {
        // A keyboard with zones uses LED number 0 for all of its LEDs.
        let mut leds = self.leds.clone();
        leds.resize(colors.len(), 0);
        for (leds, colors) in leds.chunks(15).zip(colors.chunks(15)) {
            let mut head = vec![0, 0xC0, 0x81, leds.len() as u8, 0];
            for (led, c) in leds.iter().zip(colors) {
                head.extend([*led, c.r, c.g, c.b]);
            }
            self.exchange(&head, 20)?;
        }
        Ok(())
    }

    /// Set one lighting register of the ROG Strix Evolve.
    fn write_register(&mut self, key: u8, value: u8) -> Result<()> {
        self.feature(&[0x0C, 0xC4, 0x0F, 0, key, value], 9)?;
        let mut reply = [0u8; 9];
        reply[0] = 0x0C;
        self.handle.get_feature_report(&mut reply)?;
        std::thread::sleep(Duration::from_millis(15));
        Ok(())
    }

    fn write_evolve_color(&mut self, c: Rgb) -> Result<()> {
        self.write_register(0x1C, c.r)?;
        self.write_register(0x1D, c.g)?;
        self.write_register(0x1E, c.b)
    }

    /// Set one LED color component of a monitor.
    fn write_monitor(&mut self, address: u8, value: u8) -> Result<()> {
        self.feature(&[0x03, 0x02, 0xA1, 0x80, address, value], 8)
    }

    fn write_strix_lc(&mut self, mode: u8, c: Rgb) -> Result<()> {
        // Direction 0 and normal speed.
        self.output(&[0xEC, 0x3B, 0, mode, c.r, c.g, c.b, 0, 2])
    }

    fn initialize(&mut self) -> Result<()> {
        if !self.initialized && self.family == Family::Ally {
            self.feature(&[0x5D, 0xB9], 64)?;
            self.feature(b"\x5DASUS Tech.Inc.", 64)?;
        }
        self.initialized = true;
        Ok(())
    }

    /// Packets before the first direct frame and after an effect.
    fn start_direct(&mut self) -> Result<()> {
        match self.family {
            Family::Evolve => {
                self.write_register(0x19, 0x01)?;
                self.write_register(0x1A, 0xFF)
            }
            Family::Ally => self.write_ally_brightness(3),
            Family::StrixLc => self.write_strix_lc(0xFF, Rgb::BLACK),
            _ => Ok(()),
        }
    }

    fn write_ally_brightness(&mut self, brightness: u8) -> Result<()> {
        self.feature(&[0x5A, 0xBA, 0xC5, 0xC4, brightness], 64)
    }

    fn write_colors(&mut self, colors: &[Rgb]) -> Result<()> {
        let rgb = colors.iter().flat_map(|c| [c.r, c.g, c.b]);
        match self.family {
            Family::Keyboard(..) | Family::ZoneKeyboard(_) => self.write_keys(colors),
            Family::Mouse(zones, brightness, _) => {
                for (&(_, zone), &c) in zones.iter().zip(colors) {
                    self.write_mouse(zone, 0, brightness, c, 0)?;
                }
                Ok(())
            }
            Family::Spatha => {
                let mut head = vec![0x10, 0, 0xF0, 0];
                head.extend(rgb);
                self.feature(&head, 33)
            }
            Family::Evolve => self.write_evolve_color(colors[0]),
            Family::HeadsetStand | Family::Mousemat => {
                let id = if self.family == Family::Mousemat {
                    0xEE
                } else {
                    0
                };
                for (i, chunk) in (0u8..).zip(colors.chunks(15)) {
                    let mut head = vec![id, 0xC0, 0x81, i, 0];
                    head.extend(chunk.iter().flat_map(|c| [0, c.r, c.g, c.b]));
                    self.output(&head)?;
                }
                Ok(())
            }
            Family::Monitor => {
                if MONITORS_WITH_START_PACKETS.contains(&self.pid) {
                    self.write_monitor(0x20, 0)?;
                    self.write_monitor(0x30, 0)?;
                }
                let first = if self.pid == MONITOR_XG279Q { 0 } else { 16 };
                // The component order is red, blue, green.
                for (address, value) in (first..).zip(colors.iter().flat_map(|c| [c.r, c.b, c.g])) {
                    self.write_monitor(address, value)?;
                }
                self.write_monitor(0xA0, 0x01)
            }
            Family::Ally => {
                let mut head = vec![0x5A, 0xD1, 0x08, 0x0C];
                head.extend(rgb);
                self.feature(&head, 64)
            }
            Family::StrixLc => {
                let mut head = vec![0xEC, 0x40, 0, 0xFF, colors.len() as u8];
                head.extend(rgb);
                head.extend([0x77, 0x10, 0xF3]);
                self.output(&head)
            }
        }
    }

    fn write_effect(&mut self, effect: u16, color: Rgb, brightness: u8) -> Result<()> {
        let mode = effect as u8;
        let c = if effect == BREATHING {
            color
        } else {
            Rgb::BLACK
        };
        match self.family {
            Family::Keyboard(_, _, speed) | Family::ZoneKeyboard(speed) => {
                let color_mode = if effect == BREATHING { 16 } else { 0 };
                let brightness = steps(brightness, 4) * 25;
                let mut head = vec![0, 0x51, 0x2C, mode, 0, speed, brightness, color_mode, 0];
                if matches!(self.family, Family::Keyboard(..)) {
                    head.push(2);
                }
                head.extend([c.r, c.g, c.b]);
                self.exchange(&head, 20)
            }
            Family::Mouse(zones, max, wave_speed) => {
                let brightness = steps(brightness, max);
                if effect == BREATHING {
                    for &(_, zone) in zones {
                        self.write_mouse(zone, mode, brightness, c, 0)?;
                    }
                    return Ok(());
                }
                let zone = if self.pid == STRIX_IMPACT {
                    0
                } else {
                    ALL_ZONES
                };
                let speed = if effect == WAVE { wave_speed } else { 0 };
                self.write_mouse(zone, mode, brightness, c, speed)
            }
            Family::Evolve => {
                let brightness = steps(brightness, 255);
                self.write_register(0x19, if effect == BREATHING { 2 } else { 3 })?;
                self.write_register(0x1A, brightness)?;
                if effect == BREATHING {
                    self.write_evolve_color(c)?;
                }
                Ok(())
            }
            Family::HeadsetStand => {
                let mode = match effect {
                    BREATHING => 2,
                    SPECTRUM => 4,
                    _ => 5,
                };
                let brightness = steps(brightness, 4);
                self.output(&[
                    0, 0x51, 0x28, 0, 0, mode, 127, brightness, 0, 0, c.r, c.g, c.b,
                ])
            }
            Family::Mousemat => {
                let pattern = if effect == BREATHING { 0 } else { 255 };
                let brightness = steps(brightness, 4);
                self.output(&[
                    0xEE, 0x51, 0x28, 0, 0, mode, 1, brightness, pattern, 0, c.r, c.g, c.b,
                ])
            }
            Family::Ally => {
                self.write_ally_brightness(steps(brightness, 3))?;
                self.feature(&[0x5A, 0xB3, 0, mode, c.r, c.g, c.b, 0xEB], 64)?;
                self.feature(&[0x5A, 0xB5], 64)
            }
            Family::StrixLc => {
                let mode = match effect {
                    BREATHING => 2,
                    SPECTRUM => 4,
                    _ => 5,
                };
                self.write_strix_lc(mode, c)
            }
            Family::Spatha | Family::Monitor => Err(ControllerError::Protocol(
                "the device has no hardware effects".into(),
            )),
        }
    }
}

impl Protocol for AsusProtocol {
    fn reacquire(&mut self) -> Result<()> {
        self.initialized = false;
        self.direct = false;
        Ok(())
    }

    fn write_frame(&mut self, colors: &[Rgb]) -> Result<()> {
        self.initialize()?;
        if !self.direct {
            self.start_direct()?;
        }
        self.write_colors(colors)?;
        self.direct = true;
        Ok(())
    }

    fn set_effect(&mut self, mode: &Mode, color: Rgb, brightness: u8) -> Result<()> {
        self.initialize()?;
        self.direct = false;
        self.write_effect(mode.value, color, brightness)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::peripheral::test_util::{
        assert_reacquire_sends_the_mode_again, hid_info, padded,
    };
    use crate::transport::{MockHidHandle, MockHidTransport};

    const C: Rgb = Rgb::new(1, 2, 3);
    const D: Rgb = Rgb::new(4, 5, 6);
    const US: [u8; 6] = [0x12, 0x12, 0, 0, 1, 17];

    fn try_open(pid: u16, reply: Option<&[u8]>) -> (Result<Box<dyn RgbController>>, MockHidHandle) {
        let model = MODELS.iter().find(|m| m.pid == pid).unwrap();
        let f = model.filters[0];
        let dev = hid_info(
            "/dev/hidraw1",
            (VID, pid),
            f.interface.unwrap_or(2),
            f.usage_page.unwrap_or(0xFF00),
            f.usage.unwrap_or(1),
        );
        let handle = MockHidHandle::new();
        if let Some(reply) = reply {
            if matches!(model.family, Family::Spatha | Family::Evolve) {
                handle.push_feature_response(reply.to_vec());
            } else {
                handle.push_read_response(reply.to_vec());
            }
        }
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle.clone());
        assert!(AsusRogPeripheralDriver.matches(&dev));
        (AsusRogPeripheralDriver.open(&dev, &tr), handle)
    }

    /// Open a device. Return the reports after the identification.
    fn open(pid: u16) -> (Box<dyn RgbController>, impl Fn() -> Vec<Vec<u8>>) {
        let family = MODELS.iter().find(|m| m.pid == pid).unwrap().family;
        let reply: &[u8] = match family {
            Family::StrixLc => &[0xEC, 0x30, 0, 0, 0x1F, 0xFF],
            Family::Spatha | Family::Evolve => &[0x0C, 0xC4, 0x08, 5, 0, 0, 0, 0, 0],
            _ => &US,
        };
        let (ctrl, handle) = try_open(pid, Some(reply));
        let outputs = handle.recorded_writes().len();
        let features = handle.recorded_feature_writes().len();
        let reports = move || {
            let mut all = handle.recorded_feature_writes().split_off(features);
            all.extend(handle.recorded_writes().split_off(outputs));
            all
        };
        (ctrl.unwrap(), reports)
    }

    fn frame(pid: u16, colors: &[Rgb]) -> Vec<Vec<u8>> {
        let (mut ctrl, reports) = open(pid);
        ctrl.set_all_leds(colors).unwrap();
        reports()
    }

    fn effect(pid: u16, name: &str) -> Vec<Vec<u8>> {
        let (mut ctrl, reports) = open(pid);
        let mode = ctrl.modes().iter().position(|m| m.name == name).unwrap();
        ctrl.set_mode(mode, Some(C), None).unwrap();
        reports()
    }

    #[test]
    fn all_models_open_and_write_a_frame() {
        let mut pids = std::collections::HashSet::new();
        for m in MODELS {
            assert!(pids.insert(m.pid), "{:04X}", m.pid);
            let (mut ctrl, reports) = open(m.pid);
            ctrl.set_all_leds(&[C]).unwrap();
            assert!(!reports().is_empty(), "{}", m.name);
            for mode in 1..ctrl.modes().len() {
                ctrl.set_mode(mode, Some(C), None).unwrap();
            }
            let other = hid_info("b", (VID, m.pid), 9, 1, 6);
            assert!(!AsusRogPeripheralDriver.matches(&other), "{}", m.name);
        }
        assert_eq!(MODELS.len(), 86);
        // The LampArray driver controls the ROG Omni Receiver.
        assert!(!pids.contains(&0x1ACE));
    }

    #[test]
    fn a_device_without_a_valid_reply_gets_no_color() {
        for m in MODELS {
            if matches!(m.family, Family::Monitor | Family::Ally) {
                continue;
            }
            let (ctrl, handle) = try_open(m.pid, None);
            assert!(ctrl.is_err(), "{}", m.name);
            let sent = handle.recorded_writes().len() + handle.recorded_feature_writes().len();
            assert_eq!(sent, 1, "{}", m.name);
        }
        let error = [0xFF, 0xAA, 0, 0, 0, 0];
        assert!(try_open(0x18F8, Some(&error)).0.is_err());
        assert!(try_open(0x1845, Some(&error)).0.is_err());
        // The cooler must return its configuration table.
        assert!(try_open(0x879E, Some(&[0xEC, 0x02, 0, 0, 0, 0])).0.is_err());
    }

    #[test]
    fn identification_queries() {
        for (pid, query) in [
            (0x18F8, vec![0, 0x12, 0x12]),
            (0x1845, vec![0, 0x12]),
            (0x1891, vec![0xEE, 0x12]),
            (0x879E, vec![0xEC, 0xB0]),
        ] {
            let (_, handle) = try_open(pid, None);
            assert_eq!(handle.recorded_writes(), [padded(&query, 65)]);
        }
        let (_, handle) = try_open(0x1824, None);
        assert_eq!(
            handle.recorded_feature_writes(),
            [[0x0C, 0xC4, 0x08, 2, 0, 0, 0, 0, 0]]
        );
    }

    #[test]
    fn keyboard_layout_selects_the_leds() {
        for (reply, leds) in [
            ([1, 17], 106),
            ([2, 4], 107),
            ([2, 11], 107),
            ([3, 21], 106),
        ] {
            let (ctrl, _) = try_open(0x18F8, Some(&[0x12, 0x12, 0, 0, reply[0], reply[1]]));
            assert_eq!(ctrl.unwrap().zones()[0].leds_count, leds);
        }
        for (columns, leds) in [
            (K7_ANSI, 104),
            (K7_ISO, 105),
            (AZOTH_ANSI, 81),
            (AZOTH_ISO, 82),
            (SCOPE_II_ANSI, 107),
            (SCOPE_II_ISO, 108),
            (SCOPE_96_ANSI, 101),
            (SCOPE_96_ISO, 102),
            (SCOPE_96_RX, 104),
            (FLARE_ANSI, 107),
            (FLARE_ISO, 108),
            (FLARE_II_ANSI, 106),
            (FLARE_II_ISO, 107),
            (ANIMATE_ANSI, 134),
            (ANIMATE_ISO, 135),
            (FALCHION_ANSI, 68),
            (FALCHION_ISO, 69),
            (K3_GEN_II, 97),
            (SCOPE_TKL, 110),
        ] {
            assert_eq!(layout_leds(columns).len(), leds);
        }
        assert_eq!(
            layout_leds(SCOPE_ISO)[..10],
            [0, 1, 2, 3, 4, 5, 0x0C, 0x11, 0x12, 0x13]
        );
        assert!(!layout_leds(SCOPE_ANSI).contains(&0x0C));
        assert_eq!(layout_leds(SCOPE_ANSI).last(), Some(&0xB4));
    }

    #[test]
    fn keyboard_packets() {
        let mut colors = [C; 106];
        colors[7] = D;
        let w = frame(0x18F8, &colors);
        assert_eq!(w.len(), 8);
        let mut first = vec![0, 0xC0, 0x81, 15, 0];
        let leds = [
            0, 1, 2, 3, 4, 5, 0x11, 0x12, 0x13, 0x14, 0x15, 0x18, 0x19, 0x1A, 0x1B,
        ];
        for led in leds {
            first.extend(if led == 0x12 {
                [led, 4, 5, 6]
            } else {
                [led, 1, 2, 3]
            });
        }
        assert_eq!(w[0], first);
        assert_eq!(w[7], padded(&[0, 0xC0, 0x81, 1, 0, 0xB4, 1, 2, 3], 65));
        assert_eq!(
            effect(0x18F8, "Breathing"),
            [padded(
                &[0, 0x51, 0x2C, 1, 0, 30, 100, 16, 0, 2, 1, 2, 3],
                65
            )]
        );
        assert_eq!(
            effect(0x18AA, "Spectrum Cycle"),
            [padded(&[0, 0x51, 0x2C, 2, 0, 8, 100, 0, 0, 2], 65)]
        );
    }

    #[test]
    fn zone_keyboard_packets() {
        let mut color = vec![0, 0xC0, 0x81, 5, 0];
        color.extend([0, 1, 2, 3].repeat(5));
        assert_eq!(frame(0x1945, &[C; 5]), [padded(&color, 65)]);
        assert_eq!(
            effect(0x1899, "Breathing"),
            [padded(&[0, 0x51, 0x2C, 1, 0, 30, 100, 16, 0, 1, 2, 3], 65)]
        );
    }

    #[test]
    fn mouse_packets() {
        // Older models have brightness 0 to 4, newer models 0 to 100.
        for (pid, brightness) in [(0x1845, 4), (0x197B, 100)] {
            assert_eq!(
                frame(pid, &[C, D, C]),
                [
                    padded(&[0, 0x51, 0x28, 0, 0, 0, brightness, 1, 2, 3], 65),
                    padded(&[0, 0x51, 0x28, 1, 0, 0, brightness, 4, 5, 6], 65),
                    padded(&[0, 0x51, 0x28, 2, 0, 0, brightness, 1, 2, 3], 65),
                ]
            );
        }
        // The PNK LTD edition has no logo LED, and a different color position.
        assert_eq!(
            frame(0x18CD, &[C, D])[0],
            padded(&[0, 0x51, 0x28, 1, 0, 0, 4, 0, 1, 2, 3], 65)
        );
        assert_eq!(
            effect(0x1910, "Breathing"),
            [padded(&[0, 0x51, 0x28, 0, 0, 1, 4, 1, 2, 3], 65)]
        );
        assert_eq!(
            effect(0x1845, "Rainbow Wave"),
            [padded(&[0, 0x51, 0x28, 3, 0, 3, 4, 0, 0, 0, 0, 0, 128], 65)]
        );
        assert_eq!(
            effect(0x1847, "Spectrum Cycle"),
            [padded(&[0, 0x51, 0x28, 0, 0, 2, 4], 65)]
        );
    }

    #[test]
    fn first_generation_mouse_packets() {
        assert_eq!(
            frame(0x181C, &[C, D, C]),
            [padded(&[0x10, 0, 0xF0, 0, 1, 2, 3, 4, 5, 6, 1, 2, 3], 33)]
        );
        let register = |key, value| vec![0x0C, 0xC4, 0x0F, 0, key, value, 0, 0, 0];
        assert_eq!(
            frame(0x185B, &[C]),
            [
                register(0x19, 1),
                register(0x1A, 255),
                register(0x1C, 1),
                register(0x1D, 2),
                register(0x1E, 3)
            ]
        );
        assert_eq!(
            effect(0x185B, "Spectrum Cycle"),
            [register(0x19, 3), register(0x1A, 255)]
        );
    }

    #[test]
    fn headset_stand_and_mousemat_packets() {
        let mut colors = [C; 18];
        colors[17] = D;
        let mut first = vec![0, 0xC0, 0x81, 0, 0];
        first.extend([0, 1, 2, 3].repeat(15));
        assert_eq!(
            frame(0x18D9, &colors),
            [
                first.clone(),
                padded(
                    &[0, 0xC0, 0x81, 1, 0, 0, 1, 2, 3, 0, 1, 2, 3, 0, 4, 5, 6],
                    65
                )
            ]
        );
        assert_eq!(
            effect(0x18D9, "Rainbow Wave"),
            [padded(&[0, 0x51, 0x28, 0, 0, 5, 127, 4], 65)]
        );
        first[0] = 0xEE;
        assert_eq!(frame(0x1891, &[C; 15]), [first]);
        assert_eq!(
            effect(0x1891, "Breathing"),
            [padded(
                &[0xEE, 0x51, 0x28, 0, 0, 1, 1, 4, 0, 0, 1, 2, 3],
                65
            )]
        );
    }

    #[test]
    fn monitor_packets_use_red_blue_green() {
        let packet = |address, value| vec![3, 2, 0xA1, 0x80, address, value, 0, 0];
        let w = frame(0x198C, &[C, D, C]);
        assert_eq!(w.len(), 10);
        assert_eq!(
            w[..4],
            [packet(16, 1), packet(17, 3), packet(18, 2), packet(19, 4)]
        );
        assert_eq!(w[9], packet(0xA0, 1));
        assert_eq!(frame(0x1919, &[C])[0], packet(0, 1));
        let w = frame(0x19B9, &[C]);
        assert_eq!(w[..3], [packet(0x20, 0), packet(0x30, 0), packet(16, 1)]);
    }

    #[test]
    fn ally_packets() {
        let start = [
            padded(&[0x5D, 0xB9], 64),
            padded(
                b"\x5D\x41\x53\x55\x53\x20\x54\x65\x63\x68\x2E\x49\x6E\x63\x2E",
                64,
            ),
            padded(&[0x5A, 0xBA, 0xC5, 0xC4, 3], 64),
        ];
        let w = frame(0x1ABE, &[C, D, C, D]);
        assert_eq!(w[..3], start);
        assert_eq!(
            w[3],
            padded(
                &[0x5A, 0xD1, 8, 0x0C, 1, 2, 3, 4, 5, 6, 1, 2, 3, 4, 5, 6],
                64
            )
        );
        let w = effect(0x1ABE, "Breathing");
        assert_eq!(w[3], padded(&[0x5A, 0xB3, 0, 1, 1, 2, 3, 0xEB], 64));
        assert_eq!(w[4], padded(&[0x5A, 0xB5], 64));
    }

    #[test]
    fn strix_lc_packets() {
        assert_eq!(
            frame(0x879E, &[C, D, C, D]),
            [
                padded(&[0xEC, 0x3B, 0, 0xFF, 0, 0, 0, 0, 2], 65),
                padded(
                    &[
                        0xEC, 0x40, 0, 0xFF, 4, 1, 2, 3, 4, 5, 6, 1, 2, 3, 4, 5, 6, 0x77, 0x10,
                        0xF3
                    ],
                    65
                )
            ]
        );
        assert_eq!(
            effect(0x879E, "Breathing"),
            [padded(&[0xEC, 0x3B, 0, 2, 1, 2, 3, 0, 2], 65)]
        );
    }

    #[test]
    fn reacquire_sends_the_start_packets_again() {
        for family in [Family::Ally, Family::StrixLc, Family::Evolve] {
            let pid = MODELS.iter().find(|m| m.family == family).unwrap().pid;
            let (mut ctrl, reports) = open(pid);
            assert_reacquire_sends_the_mode_again(ctrl.as_mut(), &reports);
        }
    }
}
