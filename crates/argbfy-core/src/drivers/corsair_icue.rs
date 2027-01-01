//! Corsair iCUE LINK System Hub (1B1C:0C3F) USB HID driver.
//!
//! Reference: OpenRGB `Controllers/CorsairICueLinkController/`
//! (https://gitlab.com/CalcProgrammer1/OpenRGB).
//!
//! The hub accepts colors in software mode only. Each frame has the colors of all
//! connected devices, one after the other.

use crate::color::Rgb;
use crate::controller::{DeviceInfo, DeviceType, Mode, Result, RgbController, Zone};
use crate::drivers::hid_common::{
    check_zone, device_info, drain_input, fill, find_supported, lock, mode_at, not_identified,
    resize, usage_is, usb, zone, Keepalive,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const WRITE_LEN: usize = 513;
const READ_LEN: usize = 512;
/// Position of the command in a write report.
const COMMAND: usize = 3;
const MAX_CHUNK: usize = 508;
const REPLY_TIMEOUT_MS: i32 = 1000;
const LIST_ATTEMPTS: usize = 5;
/// The hub returns to hardware mode when no command arrives for some seconds.
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(5);

const CMD_FIRMWARE: &[u8] = &[0x02, 0x13];
const CMD_SOFTWARE_MODE: &[u8] = &[0x01, 0x03, 0x00, 0x02];
const CMD_HARDWARE_MODE: &[u8] = &[0x01, 0x03, 0x00, 0x01];
const CMD_READ: &[u8] = &[0x08, 0x01];
const OPEN_DEVICES: &[u8] = &[0x0D, 0x01, 0x36];
const CLOSE_DEVICES: &[u8] = &[0x05, 0x01, 0x01, 0x36];
const OPEN_COLORS: &[u8] = &[0x0D, 0x00, 0x22];
const CLOSE_COLORS: &[u8] = &[0x05, 0x01, 0x01, 0x22];
const CMD_WRITE_FIRST: [u8; 2] = [0x06, 0x00];
const CMD_WRITE_NEXT: [u8; 2] = [0x07, 0x00];
const DATA_TYPE_DEVICES: u8 = 0x21;
const DATA_TYPE_COLORS: [u8; 2] = [0x12, 0x00];
const TYPE_PUMP_LCD: u8 = 0x06;

const SUPPORTED: &[SupportedDevice] = &[usb(
    "Corsair",
    "Corsair iCUE Link System Hub",
    0x1B1C,
    0x0C3F,
)];

/// Name and LED count of a connected device. Devices without LEDs are not here.
fn link_device(kind: u8, model: u8) -> Option<(&'static str, usize)> {
    Some(match (kind, model) {
        (0x01, 0x00) => ("QX RGB", 34),
        (0x02, 0x00) => ("LX RGB", 18),
        (0x03, 0x00) => ("RX RGB MAX", 8),
        (0x05, 0x01) => ("9000D RGB AIRFLOW", 22),
        (0x05, 0x02) => ("5000T RGB", 160),
        (TYPE_PUMP_LCD, 0x00) => ("Cooler Pump LCD", 24),
        (0x07, 0x00 | 0x04) => ("H100i RGB", 20),
        (0x07, 0x01) => ("H115i RGB", 20),
        (0x07, 0x02 | 0x05) => ("H150i RGB", 20),
        (0x07, 0x03) => ("H170i RGB", 20),
        (0x09, 0x00) => ("XC7 ELITE", 24),
        (0x0C, 0x00) => ("XD5 ELITE", 22),
        (0x0D, 0x00) => ("XG7 RGB", 16),
        (0x0F, 0x00) => ("RX RGB", 8),
        (0x11, 0x00 | 0x04) => ("TITAN 240", 20),
        (0x11, 0x01) => ("TITAN 280", 20),
        (0x11, 0x02 | 0x05) => ("TITAN 360", 20),
        (0x11, 0x03) => ("TITAN 420", 20),
        (0x19, 0x00) => ("XD6 ELITE", 22),
        _ => return None,
    })
}

/// Reads the device records. A record has 8 bytes and then an ID text. Byte 7 is the
/// length of the text. A length of 0 is an empty channel.
fn parse_devices(reply: &[u8]) -> Vec<(u8, &'static str, usize)> {
    let count = usize::from(reply.get(6).copied().unwrap_or(0));
    let mut rest = reply.get(7..).unwrap_or_default();
    let mut found: Vec<(u8, &'static str, usize)> = Vec::new();
    for _ in 0..count {
        let Some((record, tail)) = rest.split_at_checked(8) else {
            break;
        };
        let Some((_, next)) = tail.split_at_checked(usize::from(record[7])) else {
            break;
        };
        rest = next;
        if record[7] == 0 {
            continue;
        }
        if let Some((name, leds)) = link_device(record[2], record[3]) {
            found.push((record[2], name, leds));
        }
    }
    // The LCD ring comes directly after its pump in the color data. The hub can
    // list the ring first.
    if let Some(ring) = found.iter().position(|d| d.0 == TYPE_PUMP_LCD) {
        let ring = found.remove(ring);
        let pump = found.iter().position(|d| matches!(d.0, 0x07 | 0x11));
        found.insert(pump.map_or(found.len(), |pos| pos + 1), ring);
    }
    found
}

pub struct CorsairIcueLinkDriver;

impl HidDriverPlugin for CorsairIcueLinkDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "corsair-icue-link",
            vendor: "Corsair",
            protocol: "Corsair iCUE LINK HID (0xFF42)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        find_supported(SUPPORTED, dev).is_some()
            && dev.interface_number == 0
            && usage_is(dev, 0xFF42, 0x01)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(CorsairIcueLinkController::new(dev, handle)?))
    }
}

/// The handle and the last color frame. The keepalive thread also uses them.
struct Link {
    handle: Box<dyn HidDeviceHandle>,
    frame: Vec<u8>,
}

impl Link {
    fn command(&mut self, parts: &[u8]) -> Result<([u8; READ_LEN], usize)> {
        let mut pkt = [0u8; WRITE_LEN];
        pkt[2] = 0x01;
        pkt[COMMAND..COMMAND + parts.len()].copy_from_slice(parts);
        self.handle.write(&pkt)?;
        self.reply()
    }

    fn reply(&mut self) -> Result<([u8; READ_LEN], usize)> {
        let mut buf = [0u8; READ_LEN];
        let len = self.handle.read_timeout(&mut buf, REPLY_TIMEOUT_MS)?;
        Ok((buf, len))
    }

    fn read_devices(&mut self) -> Result<Vec<(u8, &'static str, usize)>> {
        self.command(CLOSE_DEVICES)?;
        self.command(OPEN_DEVICES)?;
        let (mut reply, _) = self.command(CMD_READ)?;
        for _ in 0..LIST_ATTEMPTS {
            if reply[4] == DATA_TYPE_DEVICES {
                break;
            }
            (reply, _) = self.reply()?;
        }
        self.command(CLOSE_DEVICES)?;
        if reply[4] == DATA_TYPE_DEVICES {
            Ok(parse_devices(&reply))
        } else {
            Err(not_identified(
                "Corsair iCUE LINK System Hub",
                "no device list",
            ))
        }
    }

    fn send_frame(&mut self) -> Result<()> {
        self.command(CLOSE_COLORS)?;
        self.command(OPEN_COLORS)?;
        let frame = std::mem::take(&mut self.frame);
        let mut result = Ok(());
        for (idx, chunk) in frame.chunks(MAX_CHUNK).enumerate() {
            let command = if idx == 0 {
                CMD_WRITE_FIRST
            } else {
                CMD_WRITE_NEXT
            };
            result = self
                .command(&[&command[..], chunk].concat())
                .map(|_| ())
                .and(result);
        }
        self.frame = frame;
        result?;
        self.command(CLOSE_COLORS)?;
        Ok(())
    }
}

fn color_frame(leds: &[Vec<Rgb>]) -> Vec<u8> {
    let data: Vec<u8> = leds
        .iter()
        .flatten()
        .flat_map(|c| [c.r, c.g, c.b])
        .collect();
    let mut frame = ((data.len() + DATA_TYPE_COLORS.len()) as u16)
        .to_le_bytes()
        .to_vec();
    frame.extend([0x00, 0x00]);
    frame.extend(DATA_TYPE_COLORS);
    frame.extend(data);
    frame
}

pub struct CorsairIcueLinkController {
    keepalive: Option<Keepalive>,
    link: Arc<Mutex<Link>>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Vec<Rgb>>,
}

impl CorsairIcueLinkController {
    /// Reads the firmware and the connected devices. Fails when the hub does not
    /// reply or when no connected device has LEDs.
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Result<Self> {
        let name = "Corsair iCUE LINK System Hub";
        let mut link = Link {
            handle,
            frame: Vec::new(),
        };
        drain_input(link.handle.as_mut());
        let (fw, len) = link.command(CMD_FIRMWARE)?;
        if len < 8 {
            return Err(not_identified(name, "no reply to the firmware request"));
        }
        link.command(CMD_SOFTWARE_MODE)?;
        let devices = link.read_devices().and_then(|devices| {
            if devices.is_empty() {
                Err(not_identified(name, "no connected device has known LEDs"))
            } else {
                Ok(devices)
            }
        });
        let devices = match devices {
            Ok(devices) => devices,
            Err(e) => {
                let _ = link.command(CMD_HARDWARE_MODE);
                return Err(e);
            }
        };

        Ok(Self {
            keepalive: None,
            link: Arc::new(Mutex::new(link)),
            info: device_info(
                dev,
                "corsair-icue-link",
                "Corsair",
                name.into(),
                name,
                DeviceType::FanHub,
                format!("{}.{}.{}", fw[4], fw[5], u16::from_le_bytes([fw[6], fw[7]])),
            ),
            zones: devices
                .iter()
                .enumerate()
                .map(|(i, (_, name, leds))| zone(format!("{} {name}", i + 1), *leds, *leds, *leds))
                .collect(),
            modes: vec![Mode::direct(0)],
            active_mode: 0,
            leds: devices
                .iter()
                .map(|(_, _, leds)| vec![Rgb::BLACK; *leds])
                .collect(),
        })
    }

    fn store(&mut self, zone_idx: usize, colors: &[Rgb]) {
        for (dst, src) in self.leds[zone_idx].iter_mut().zip(colors) {
            *dst = *src;
        }
    }

    fn flush(&mut self) -> Result<()> {
        {
            let mut link = lock(&self.link);
            link.frame = color_frame(&self.leds);
            link.send_frame()?;
        }
        if self.keepalive.is_none() {
            let link = Arc::clone(&self.link);
            let mut first = true;
            self.keepalive = Some(Keepalive::spawn(move || {
                if !std::mem::take(&mut first) {
                    let _ = lock(&link).send_frame();
                }
                KEEPALIVE_INTERVAL
            }));
        }
        Ok(())
    }
}

impl Drop for CorsairIcueLinkController {
    /// Stops the keepalive. Then gives control back to the hub.
    fn drop(&mut self) {
        self.keepalive = None;
        let _ = lock(&self.link).command(CMD_HARDWARE_MODE);
    }
}

impl RgbController for CorsairIcueLinkController {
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
        resize(&mut self.zones, zone_idx, new_size)
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        _brightness_pct: Option<u8>,
    ) -> Result<()> {
        mode_at(&self.modes, mode_idx, &self.info.name)?;
        self.active_mode = mode_idx;
        color.map_or(Ok(()), |c| fill(self, c))
    }

    fn reacquire(&mut self) -> Result<()> {
        lock(&self.link).command(CMD_SOFTWARE_MODE).map(|_| ())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        check_zone(&self.zones, zone_idx)?;
        if colors.is_empty() {
            return Ok(());
        }
        self.store(zone_idx, colors);
        self.flush()
    }

    /// Sends the zones in one update.
    fn set_zones(&mut self, zones: &[(usize, Vec<Rgb>)]) -> Result<()> {
        for (zone_idx, _) in zones {
            check_zone(&self.zones, *zone_idx)?;
        }
        let mut stored = false;
        for (zone_idx, colors) in zones.iter().filter(|(_, c)| !c.is_empty()) {
            self.store(*zone_idx, colors);
            stored = true;
        }
        if stored {
            self.flush()?;
        }
        Ok(())
    }

    /// Sends all zones in one frame.
    fn set_all_leds(&mut self, colors: &[Rgb]) -> Result<()> {
        let mut rest = colors;
        for zone_idx in 0..self.leds.len() {
            let count = self.leds[zone_idx].len();
            let (now, later) = rest.split_at(count.min(rest.len()));
            rest = later;
            let mut slice = now.to_vec();
            slice.resize(count, now.last().copied().unwrap_or(Rgb::BLACK));
            self.store(zone_idx, &slice);
        }
        self.flush()
    }
}

#[cfg(test)]
mod tests {
    // Golden packets: OpenRGB CorsairICueLinkController.cpp and
    // CorsairICueLinkProtocol.h.
    use super::*;
    use crate::drivers::hid_common::{packet, test_device};
    use crate::transport::MockHidHandle;

    fn pkt(parts: &[u8]) -> Vec<u8> {
        packet(WRITE_LEN, &[(2, &[0x01]), (3, parts)])
    }

    fn list(count: u8, records: &[&[u8]]) -> Vec<u8> {
        packet(
            READ_LEN,
            &[(4, &[0x21, 0x00, count]), (7, &records.concat())],
        )
    }

    /// Two QX fans, an empty channel, a pump, an unknown device, and an LCD ring.
    fn devices() -> Vec<u8> {
        list(
            6,
            &[
                &[0, 0, 0x01, 0x00, 0, 0, 0, 3, b'a', b'b', b'c'],
                &[0, 0, 0, 0, 0, 0, 0, 0],
                &[0, 0, 0x07, 0x02, 0, 0, 0, 2, b'p', b'p'],
                &[0, 0, 0x01, 0x00, 0, 0, 0, 1, b'd'],
                &[0, 0, 0x77, 0x00, 0, 0, 0, 1, b'x'],
                &[0, 0, 0x06, 0x00, 0, 0, 0, 1, b'l'],
            ],
        )
    }

    fn open(list: Vec<u8>) -> (Result<CorsairIcueLinkController>, MockHidHandle) {
        let handle = MockHidHandle::new();
        let ack = vec![0u8; READ_LEN];
        handle.push_read_response(packet(READ_LEN, &[(4, &[2, 4, 0x2C, 0x01])]));
        for reply in [&ack, &ack, &ack, &ack, &list, &ack] {
            handle.push_read_response(reply.clone());
        }
        let dev = test_device(0x1B1C, 0x0C3F, 0, 0xFF42, 1);
        assert!(CorsairIcueLinkDriver.matches(&dev));
        let ctrl = CorsairIcueLinkController::new(&dev, Box::new(handle.clone()));
        (ctrl, handle)
    }

    #[test]
    fn open_reads_the_connected_devices_in_software_mode() {
        let (ctrl, handle) = open(devices());
        let ctrl = ctrl.unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                pkt(&[0x02, 0x13]),
                pkt(&[0x01, 0x03, 0x00, 0x02]),
                pkt(&[0x05, 0x01, 0x01, 0x36]),
                pkt(&[0x0D, 0x01, 0x36]),
                pkt(&[0x08, 0x01]),
                pkt(&[0x05, 0x01, 0x01, 0x36]),
            ]
        );
        assert_eq!(ctrl.info().firmware, "2.4.300");
        let zones: Vec<(&str, usize)> = ctrl
            .zones()
            .iter()
            .map(|z| (z.name.as_str(), z.leds_count))
            .collect();
        assert_eq!(
            zones,
            [
                ("1 QX RGB", 34),
                ("2 H150i RGB", 20),
                ("3 Cooler Pump LCD", 24),
                ("4 QX RGB", 34)
            ]
        );
        drop(ctrl);
        assert_eq!(
            handle.recorded_writes().last().unwrap(),
            &pkt(&[0x01, 0x03, 0x00, 0x01])
        );
    }

    #[test]
    fn frame_has_all_devices() {
        let (ctrl, handle) = open(list(1, &[&[0, 0, 0x03, 0, 0, 0, 0, 1, b'a']]));
        let mut ctrl = ctrl.unwrap();
        ctrl.set_all_leds(&[Rgb::new(1, 2, 3); 8]).unwrap();
        let data = [&[26, 0, 0, 0, 0x12, 0][..], &[1, 2, 3].repeat(8)].concat();
        assert_eq!(
            handle.recorded_writes()[6..],
            [
                pkt(&[0x05, 0x01, 0x01, 0x22]),
                pkt(&[0x0D, 0x00, 0x22]),
                pkt(&[&[0x06, 0x00][..], &data].concat()),
                pkt(&[0x05, 0x01, 0x01, 0x22]),
            ]
        );
    }

    #[test]
    fn long_frames_continue_with_the_next_command() {
        let (ctrl, handle) = open(list(
            2,
            &[
                &[0, 0, 0x05, 0x02, 0, 0, 0, 1, b'a'],
                &[0, 0, 0x01, 0x00, 0, 0, 0, 1, b'b'],
            ],
        ));
        let mut ctrl = ctrl.unwrap();
        ctrl.set_zone_leds(1, &[Rgb::new(7, 8, 9); 34]).unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 11);
        // 194 LEDs use 582 bytes, and the data type uses 2 bytes.
        assert_eq!(writes[8][3..11], [0x06, 0x00, 0x48, 0x02, 0, 0, 0x12, 0x00]);
        // 588 bytes in total, so 80 bytes go into the second chunk.
        let tail = &[7, 8, 9].repeat(34)[22..];
        assert_eq!(writes[9], pkt(&[&[0x07, 0x00][..], tail].concat()));
    }

    #[test]
    fn a_hub_without_a_valid_list_goes_back_to_hardware_mode() {
        for bad in [
            vec![0u8; READ_LEN],
            list(0, &[]),
            list(200, &[&[0xFF; 505]]),
        ] {
            let (ctrl, handle) = open(bad);
            assert!(ctrl.is_err());
            assert_eq!(
                handle.recorded_writes().last().unwrap(),
                &pkt(&[0x01, 0x03, 0x00, 0x01])
            );
        }
        let silent = MockHidHandle::new();
        let dev = test_device(0x1B1C, 0x0C3F, 0, 0xFF42, 1);
        assert!(CorsairIcueLinkController::new(&dev, Box::new(silent.clone())).is_err());
        assert_eq!(silent.recorded_writes().len(), 1);
    }

    #[test]
    fn lcd_ring_follows_its_pump_when_the_hub_lists_it_first() {
        let types = |records: &[&[u8]]| -> Vec<u8> {
            let reply = list(records.len() as u8, records);
            parse_devices(&reply).iter().map(|d| d.0).collect()
        };
        let ring: &[u8] = &[0, 0, 0x06, 0x00, 0, 0, 0, 1, b'l'];
        let pump: &[u8] = &[0, 0, 0x07, 0x02, 0, 0, 0, 1, b'p'];
        let fan: &[u8] = &[0, 0, 0x01, 0x00, 0, 0, 0, 1, b'f'];
        assert_eq!(types(&[ring, fan, pump]), [0x01, 0x07, 0x06]);
        assert_eq!(types(&[pump, fan, ring]), [0x07, 0x06, 0x01]);
    }

    #[test]
    fn reacquire_starts_the_software_mode_again() {
        let (ctrl, handle) = open(devices());
        let mut ctrl = ctrl.unwrap();
        let before = handle.recorded_writes().len();
        ctrl.reacquire().unwrap();
        assert_eq!(
            handle.recorded_writes()[before..],
            [pkt(&[0x01, 0x03, 0x00, 0x02])]
        );
    }
}
