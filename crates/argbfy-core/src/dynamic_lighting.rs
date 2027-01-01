//! Control of Windows Dynamic Lighting for the controllers that ARGBfy uses.
//!
//! Windows 11 controls each HID LampArray device. A mainboard can have a LampArray
//! interface and a vendor interface for the same LEDs (for example ASUS `0b05:19af`).
//! Then Windows and ARGBfy write to the same LEDs, and Windows wins. Armoury Crate
//! also uses Dynamic Lighting to control such a mainboard.
//!
//! ARGBfy cannot use the LampArray interface for these mainboards. It can show the
//! full mainboard with all its headers as one lamp, so it cannot show a gradient.
//! For this reason, ARGBfy sets the Windows option "Use Dynamic Lighting on this
//! device" to off, only for the devices that it controls. It writes the previous
//! values to a file first, so that [`DynamicLighting::release`] can restore them.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

/// USB vendor ID and product ID.
pub type UsbId = (u16, u16);

/// Access to the Dynamic Lighting settings of the user. Tests use a memory store.
pub trait LightingStore: Send {
    /// Names of the device keys, for example `HID#VID_0B05&PID_19AF&MI_03#...`.
    fn devices(&self) -> io::Result<Vec<String>>;
    /// The switch of one device, or the main switch when `device` is `None`.
    fn switch(&self, device: Option<&str>) -> io::Result<Option<u32>>;
    /// Change the switch of one device. `None` removes the value.
    fn set_switch(&self, device: &str, value: Option<u32>) -> io::Result<()>;
}

/// Values of the devices before ARGBfy changed them.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    devices: BTreeMap<String, Option<u32>>,
}

/// State of one device, for a status display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSwitch {
    pub device: String,
    /// Dynamic Lighting controls the device.
    pub on: bool,
    /// ARGBfy changed the switch of the device.
    pub taken: bool,
}

pub struct DynamicLighting {
    store: Box<dyn LightingStore>,
    record_path: PathBuf,
}

/// Read the USB IDs from the name of a device key.
fn usb_id(device: &str) -> Option<UsbId> {
    let upper = device.to_ascii_uppercase();
    let hex = |tag: &str| {
        let start = upper.find(tag)? + tag.len();
        u16::from_str_radix(upper.get(start..start + 4)?, 16).ok()
    };
    Some((hex("VID_")?, hex("PID_")?))
}

impl DynamicLighting {
    pub fn new(store: Box<dyn LightingStore>, record_path: PathBuf) -> Self {
        Self { store, record_path }
    }

    /// Settings of the current user. `None` on a system without Dynamic Lighting.
    pub fn system() -> Option<Self> {
        #[cfg(windows)]
        {
            let path = crate::ipc::token_path().with_file_name("dynamic-lighting.json");
            Some(Self::new(Box::new(registry::UserRegistry), path))
        }
        #[cfg(not(windows))]
        None
    }

    fn load_record(&self) -> io::Result<Record> {
        match std::fs::read(&self.record_path) {
            Ok(raw) => serde_json::from_slice(&raw).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("cannot read {}: {e}", self.record_path.display()),
                )
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Record::default()),
            Err(e) => Err(e),
        }
    }

    fn save_record(&self, record: &Record) -> io::Result<()> {
        if record.devices.is_empty() {
            return match std::fs::remove_file(&self.record_path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        if let Some(parent) = self.record_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self
            .record_path
            .with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&tmp, serde_json::to_vec_pretty(record)?)?;
        std::fs::rename(&tmp, &self.record_path)
    }

    /// Devices with these USB IDs that Dynamic Lighting controls now.
    pub fn active(&self, held: &[UsbId]) -> io::Result<Vec<String>> {
        // Windows uses "on" when the value is absent.
        let main = self.store.switch(None)?.unwrap_or(1);
        if main == 0 || held.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for device in self.store.devices()? {
            if usb_id(&device).is_some_and(|id| held.contains(&id))
                && self.store.switch(Some(&device))?.unwrap_or(main) != 0
            {
                out.push(device);
            }
        }
        Ok(out)
    }

    /// All devices that Dynamic Lighting knows.
    pub fn switches(&self) -> io::Result<Vec<DeviceSwitch>> {
        let main = self.store.switch(None)?.unwrap_or(1);
        let record = self.load_record()?;
        self.store
            .devices()?
            .into_iter()
            .map(|device| {
                let value = self.store.switch(Some(&device))?.unwrap_or(main);
                Ok(DeviceSwitch {
                    on: main != 0 && value != 0,
                    taken: record.devices.contains_key(&device),
                    device,
                })
            })
            .collect()
    }

    /// Devices that ARGBfy changed and did not release.
    pub fn taken(&self) -> io::Result<Vec<String>> {
        Ok(self.load_record()?.devices.into_keys().collect())
    }

    /// Set Dynamic Lighting to off for these devices. A device that fails does not
    /// stop the others. The result is then the first error.
    pub fn take(&self, devices: &[String]) -> io::Result<()> {
        if devices.is_empty() {
            return Ok(());
        }
        let mut record = self.load_record()?;
        let before = record.devices.clone();
        for device in devices {
            let value = self.store.switch(Some(device))?;
            record.devices.entry(device.clone()).or_insert(value);
        }
        // Save first. If ARGBfy stops now, a release can still restore the values.
        self.save_record(&record)?;
        let mut result = Ok(());
        for device in devices {
            if let Err(e) = self.store.set_switch(device, Some(0)) {
                if !before.contains_key(device) {
                    record.devices.remove(device);
                }
                result = result.and(Err(e));
            }
        }
        if result.is_err() {
            self.save_record(&record)?;
        }
        result
    }

    /// Give the devices back to Dynamic Lighting. Returns their number.
    pub fn release(&self) -> io::Result<usize> {
        let mut record = self.load_record()?;
        let present = self.store.devices()?;
        let mut count = 0;
        for (device, value) in std::mem::take(&mut record.devices) {
            // Keep a value that the user changed after ARGBfy.
            if present.contains(&device) && self.store.switch(Some(&device))? == Some(0) {
                self.store.set_switch(&device, value)?;
                count += 1;
            }
        }
        self.save_record(&record)?;
        Ok(count)
    }
}

#[cfg(windows)]
mod registry {
    use super::LightingStore;
    use std::io;
    use windows_registry::{Key, CURRENT_USER};

    const ROOT: &str = r"Software\Microsoft\Lighting";
    const DEVICES: &str = r"Software\Microsoft\Lighting\Devices";
    const SWITCH: &str = "AmbientLightingEnabled";

    pub struct UserRegistry;

    /// Change "not found" to `None`.
    fn optional<T>(result: windows_registry::Result<T>) -> io::Result<Option<T>> {
        match result.map_err(io::Error::from) {
            Ok(value) => Ok(Some(value)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn open(path: &str) -> io::Result<Option<Key>> {
        optional(CURRENT_USER.open(path))
    }

    fn path(device: Option<&str>) -> String {
        device.map_or_else(|| ROOT.to_string(), |d| format!(r"{DEVICES}\{d}"))
    }

    impl LightingStore for UserRegistry {
        fn devices(&self) -> io::Result<Vec<String>> {
            match open(DEVICES)? {
                Some(key) => Ok(key.keys().map_err(io::Error::from)?.collect()),
                None => Ok(Vec::new()),
            }
        }

        fn switch(&self, device: Option<&str>) -> io::Result<Option<u32>> {
            match open(&path(device))? {
                Some(key) => optional(key.get_u32(SWITCH)),
                None => Ok(None),
            }
        }

        fn set_switch(&self, device: &str, value: Option<u32>) -> io::Result<()> {
            // Do not make a key. Windows makes it when it finds the device.
            let key = CURRENT_USER
                .options()
                .read()
                .write()
                .open(path(Some(device)))
                .map_err(io::Error::from)?;
            match value {
                Some(value) => key.set_u32(SWITCH, value).map_err(io::Error::from),
                None => optional(key.remove_value(SWITCH)).map(|_| ()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    const BOARD: &str =
        "HID#VID_0B05&PID_19AF&MI_03#a&606444e&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
    const MOUSE: &str = "HID#VID_046D&PID_C099&MI_02#8&1&0&0000#{4d1e55b2}";
    const BOARD_ID: UsbId = (0x0B05, 0x19AF);

    #[derive(Clone, Default)]
    struct Memory {
        main: Option<u32>,
        devices: Arc<Mutex<BTreeMap<String, Option<u32>>>>,
        /// Each write to this device fails.
        broken: Option<&'static str>,
    }

    impl Memory {
        fn with(devices: &[(&str, Option<u32>)]) -> Self {
            let map = devices.iter().map(|(d, v)| (d.to_string(), *v)).collect();
            Self {
                main: Some(1),
                devices: Arc::new(Mutex::new(map)),
                broken: None,
            }
        }

        fn value(&self, device: &str) -> Option<u32> {
            self.devices.lock().unwrap()[device]
        }
    }

    impl LightingStore for Memory {
        fn devices(&self) -> io::Result<Vec<String>> {
            Ok(self.devices.lock().unwrap().keys().cloned().collect())
        }
        fn switch(&self, device: Option<&str>) -> io::Result<Option<u32>> {
            Ok(match device {
                Some(d) => self.devices.lock().unwrap().get(d).copied().flatten(),
                None => self.main,
            })
        }
        fn set_switch(&self, device: &str, value: Option<u32>) -> io::Result<()> {
            if self.broken == Some(device) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            self.devices
                .lock()
                .unwrap()
                .insert(device.to_string(), value);
            Ok(())
        }
    }

    fn lighting(name: &str, store: &Memory) -> DynamicLighting {
        let path =
            std::env::temp_dir().join(format!("argbfy-dl-{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        DynamicLighting::new(Box::new(store.clone()), path)
    }

    #[test]
    fn usb_id_comes_from_the_device_key() {
        assert_eq!(usb_id(BOARD), Some(BOARD_ID));
        assert_eq!(usb_id("hid#vid_046d&pid_c099"), Some((0x046D, 0xC099)));
        assert_eq!(usb_id("HID#VID_0B05"), None);
        assert_eq!(usb_id("HID#VID_0B0"), None);
        assert_eq!(usb_id(""), None);
    }

    #[test]
    fn take_changes_only_the_held_device_and_release_restores_it() {
        let store = Memory::with(&[(BOARD, Some(1)), (MOUSE, Some(1))]);
        let dl = lighting("take", &store);
        let active = dl.active(&[BOARD_ID]).unwrap();
        assert_eq!(active, [BOARD]);
        dl.take(&active).unwrap();
        assert_eq!(store.value(BOARD), Some(0));
        assert_eq!(store.value(MOUSE), Some(1));
        let state: Vec<(bool, bool)> = dl
            .switches()
            .unwrap()
            .iter()
            .map(|d| (d.on, d.taken))
            .collect();
        assert_eq!(state, [(true, false), (false, true)]);
        assert!(dl.active(&[BOARD_ID]).unwrap().is_empty());
        assert_eq!(dl.release().unwrap(), 1);
        assert_eq!(store.value(BOARD), Some(1));
        assert!(!dl.record_path.exists());
        assert_eq!(dl.release().unwrap(), 0);
    }

    #[test]
    fn a_device_without_a_value_uses_the_main_switch() {
        let mut store = Memory::with(&[(BOARD, None)]);
        let dl = lighting("none", &store);
        let active = dl.active(&[BOARD_ID]).unwrap();
        assert_eq!(active, [BOARD]);
        dl.take(&active).unwrap();
        dl.release().unwrap();
        assert_eq!(store.value(BOARD), None, "release removes the value again");
        store.main = Some(0);
        assert!(lighting("none", &store)
            .active(&[BOARD_ID])
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_second_take_keeps_the_first_saved_value() {
        let store = Memory::with(&[(BOARD, None)]);
        let dl = lighting("twice", &store);
        let board = [BOARD.to_string()];
        assert!(dl.taken().unwrap().is_empty());
        dl.take(&board).unwrap();
        assert_eq!(dl.taken().unwrap(), board);
        dl.take(&board).unwrap();
        dl.release().unwrap();
        assert_eq!(store.value(BOARD), None);
    }

    #[test]
    fn release_keeps_a_value_that_the_user_changed() {
        let store = Memory::with(&[(BOARD, None)]);
        let dl = lighting("user", &store);
        dl.take(&[BOARD.to_string()]).unwrap();
        store.set_switch(BOARD, Some(1)).unwrap();
        assert_eq!(dl.release().unwrap(), 0);
        assert_eq!(store.value(BOARD), Some(1));
    }

    #[test]
    fn a_damaged_record_stops_the_change() {
        let store = Memory::with(&[(BOARD, Some(1))]);
        let dl = lighting("damaged", &store);
        std::fs::write(&dl.record_path, "{").unwrap();
        assert!(dl.take(&[BOARD.to_string()]).is_err());
        assert_eq!(store.value(BOARD), Some(1));
        let _ = std::fs::remove_file(&dl.record_path);
    }

    #[test]
    fn a_device_that_fails_does_not_stop_the_others() {
        let mut store = Memory::with(&[(BOARD, Some(1)), (MOUSE, Some(1))]);
        store.broken = Some(BOARD);
        let dl = lighting("partial", &store);
        assert!(dl.take(&[BOARD.to_string(), MOUSE.to_string()]).is_err());
        assert_eq!(store.value(MOUSE), Some(0));
        assert_eq!(
            dl.taken().unwrap(),
            [MOUSE],
            "ARGBfy can try the other again"
        );
    }
}
