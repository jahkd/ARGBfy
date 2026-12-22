//! Thermaltake Riing (264A:1FA5 to 264A:1FB5) USB HID fan controller driver.
//!
//! Reference: OpenRGB `Controllers/ThermaltakeRiingController/ThermaltakeRiingController/`
//! (https://gitlab.com/CalcProgrammer1/OpenRGB).
//!
//! The Riing Quad and Riing Trio controllers use other packets and need a
//! keepalive. EVGA mice and keyboards use other protocols. This driver does not
//! claim them.

use crate::color::Rgb;
use crate::controller::{DeviceInfo, DeviceType, Mode, Result, RgbController, Zone};
use crate::drivers::hid_common::{
    check_zone, device_info, drain_input, fill, find_supported, mode_at, not_identified, resize,
    usb, zone, DEFAULT_EFFECT_COLOR,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

const THERMALTAKE_VID: u16 = 0x264A;
const PACKET_LEN: usize = 65;
const PORT_COUNT: usize = 5;
const MAX_LEDS_PER_PORT: usize = 20;
const REPLY_TIMEOUT_MS: i32 = 100;
const MODE_PER_LED: u8 = 0x18;
const SPEED_NORMAL: u8 = 0x02;

const fn riing(model: &'static str, product_id: u16) -> SupportedDevice {
    usb("Thermaltake", model, THERMALTAKE_VID, product_id)
}

const SUPPORTED: &[SupportedDevice] = &[
    riing("Riing (PID 0x1FA5)", 0x1FA5),
    riing("Riing (PID 0x1FA6)", 0x1FA6),
    riing("Riing (PID 0x1FA7)", 0x1FA7),
    riing("Riing (PID 0x1FA8)", 0x1FA8),
    riing("Riing (PID 0x1FA9)", 0x1FA9),
    riing("Riing (PID 0x1FAA)", 0x1FAA),
    riing("Riing (PID 0x1FAB)", 0x1FAB),
    riing("Riing (PID 0x1FAC)", 0x1FAC),
    riing("Riing (PID 0x1FAD)", 0x1FAD),
    riing("Riing (PID 0x1FAE)", 0x1FAE),
    riing("Riing (PID 0x1FAF)", 0x1FAF),
    riing("Riing (PID 0x1FB0)", 0x1FB0),
    riing("Riing (PID 0x1FB1)", 0x1FB1),
    riing("Riing (PID 0x1FB2)", 0x1FB2),
    riing("Riing (PID 0x1FB3)", 0x1FB3),
    riing("Riing (PID 0x1FB4)", 0x1FB4),
    riing("Riing (PID 0x1FB5)", 0x1FB5),
];

pub struct ThermaltakeEvgaDriver;

impl HidDriverPlugin for ThermaltakeEvgaDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "thermaltake-riing",
            vendor: "Thermaltake",
            protocol: "Thermaltake Riing 65-byte GRB HID reports (0x32 0x52)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        find_supported(SUPPORTED, dev).is_some()
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(ThermaltakeRiingController::new(dev, handle)?))
    }
}

pub struct ThermaltakeRiingController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl ThermaltakeRiingController {
    /// Sends the init packet. Fails when the controller does not reply.
    pub fn new(dev: &HidDeviceInfo, mut handle: Box<dyn HidDeviceHandle>) -> Result<Self> {
        drain_input(handle.as_mut());
        let mut init = [0u8; PACKET_LEN];
        init[1] = 0xFE;
        init[2] = 0x33;
        handle.write(&init)?;
        let mut reply = [0u8; PACKET_LEN];
        if handle.read_timeout(&mut reply, REPLY_TIMEOUT_MS)? == 0 {
            return Err(not_identified(
                "Thermaltake Riing",
                "no reply to the init packet",
            ));
        }

        let model = find_supported(SUPPORTED, dev).map_or("Riing", |d| d.model);
        Ok(Self {
            handle,
            info: device_info(
                dev,
                "thermaltake-riing",
                "Thermaltake",
                format!("Thermaltake {model}"),
                "Thermaltake Riing USB fan controller",
                DeviceType::FanHub,
                String::new(),
            ),
            zones: (1..=PORT_COUNT)
                .map(|port| zone(format!("Fan Port {port}"), 12, 0, MAX_LEDS_PER_PORT))
                .collect(),
            modes: vec![
                Mode::direct(u16::from(MODE_PER_LED)),
                Mode::hardware_effect("Flow", 0x00, false),
                Mode::hardware_effect("Spectrum", 0x04, false),
                Mode::hardware_effect("Ripple", 0x08, true),
                Mode::hardware_effect("Blink", 0x0C, true),
                Mode::hardware_effect("Pulse", 0x10, true),
                Mode::hardware_effect("Wave", 0x14, true),
            ],
            active_mode: 0,
        })
    }

    fn send_port(&mut self, zone_idx: usize, mode: u8, colors: &[Rgb]) -> Result<()> {
        let mut pkt = [0u8; PACKET_LEN];
        pkt[1] = 0x32;
        pkt[2] = 0x52;
        pkt[3] = zone_idx as u8 + 1;
        pkt[4] = mode;
        for (dst, c) in pkt[5..].as_chunks_mut::<3>().0.iter_mut().zip(colors) {
            dst.copy_from_slice(&[c.g, c.r, c.b]);
        }
        self.handle.write(&pkt)?;
        let mut reply = [0u8; PACKET_LEN];
        self.handle.read_timeout(&mut reply, REPLY_TIMEOUT_MS)?;
        Ok(())
    }
}

impl RgbController for ThermaltakeRiingController {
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
        let mode = mode_at(&self.modes, mode_idx, &self.info.name)?;
        if mode.capabilities.per_led {
            self.active_mode = mode_idx;
            return color.map_or(Ok(()), |c| fill(self, c));
        }
        let color = color.unwrap_or(DEFAULT_EFFECT_COLOR);
        for zone_idx in 0..self.zones.len() {
            let count = self.zones[zone_idx].leds_count;
            if count > 0 {
                let value = mode.value as u8 + SPEED_NORMAL;
                self.send_port(zone_idx, value, &vec![color; count])?;
            }
        }
        self.active_mode = mode_idx;
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        check_zone(&self.zones, zone_idx)?;
        if colors.is_empty() {
            return Ok(());
        }
        self.send_port(zone_idx, MODE_PER_LED, colors)?;
        self.active_mode = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Golden packets: OpenRGB ThermaltakeRiingController.cpp, SendInit and SendRGB.
    use super::*;
    use crate::drivers::hid_common::{packet, test_device};
    use crate::transport::MockHidHandle;

    fn open() -> (ThermaltakeRiingController, MockHidHandle) {
        let handle = MockHidHandle::new();
        handle.push_read_response(vec![0xFC; 64]);
        let dev = test_device(THERMALTAKE_VID, 0x1FA5, 0, 0, 0);
        let ctrl = ThermaltakeRiingController::new(&dev, Box::new(handle.clone())).unwrap();
        (ctrl, handle)
    }

    #[test]
    fn init_packet_is_sent_and_a_reply_is_required() {
        let (ctrl, handle) = open();
        assert_eq!(ctrl.zones().len(), 5);
        assert_eq!(
            handle.recorded_writes(),
            vec![packet(65, &[(1, &[0xFE, 0x33])])]
        );
        let dev = test_device(THERMALTAKE_VID, 0x1FA5, 0, 0, 0);
        let silent = MockHidHandle::new();
        assert!(ThermaltakeRiingController::new(&dev, Box::new(silent.clone())).is_err());
        assert_eq!(silent.recorded_writes().len(), 1);
    }

    #[test]
    fn direct_uses_the_port_number_and_grb_order() {
        let (mut ctrl, handle) = open();
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3)]).unwrap();
        ctrl.set_zone_leds(4, &[Rgb::new(0x10, 0x20, 0x30), Rgb::new(4, 5, 6)])
            .unwrap();
        assert_eq!(
            handle.recorded_writes()[1..],
            [
                packet(65, &[(1, &[0x32, 0x52, 0x01, 0x18, 2, 1, 3])]),
                packet(
                    65,
                    &[(1, &[0x32, 0x52, 0x05, 0x18, 0x20, 0x10, 0x30, 5, 4, 6])]
                ),
            ]
        );
    }

    #[test]
    fn twenty_leds_fill_the_packet() {
        let (mut ctrl, handle) = open();
        ctrl.resize_zone(0, 20).unwrap();
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3); 25]).unwrap();
        let pkt = &handle.recorded_writes()[1];
        assert_eq!(pkt[5..], [2, 1, 3].repeat(20));
        assert!(ctrl.resize_zone(0, 21).is_err());
    }

    #[test]
    fn effects_add_the_speed_to_the_mode_on_all_ports() {
        let (mut ctrl, handle) = open();
        let pulse = ctrl.find_mode("Pulse").unwrap();
        ctrl.set_mode(pulse, Some(Rgb::new(1, 2, 3)), Some(100))
            .unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 6);
        for (i, pkt) in writes[1..].iter().enumerate() {
            assert_eq!(pkt[1..8], [0x32, 0x52, i as u8 + 1, 0x12, 2, 1, 3]);
        }
    }

    #[test]
    fn only_riing_ids_match() {
        for (vid, pid, want) in [
            (0x264A, 0x1FB5, true),
            (0x264A, 0x2260, false),
            (0x264A, 0x2135, false),
            (0x3842, 0x2608, false),
        ] {
            let dev = test_device(vid, pid, 0, 0, 0);
            assert_eq!(ThermaltakeEvgaDriver.matches(&dev), want, "{pid:04X}");
        }
    }
}
