//! Persistent configuration (~/.config/argbfy/config.toml).

use crate::color::LuminosityCurve;
use crate::controller::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct E131Endpoint {
    pub host: String,
    #[serde(default = "default_e131_port")]
    pub port: u16,
    #[serde(default = "default_universe")]
    pub universe: u16,
    #[serde(default = "default_start_channel")]
    pub start_channel: u16,
    #[serde(default = "default_led_count")]
    pub led_count: usize,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DdpEndpoint {
    pub host: String,
    #[serde(default = "default_ddp_port")]
    pub port: u16,
    #[serde(default = "default_led_count")]
    pub led_count: usize,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtNetEndpoint {
    pub host: String,
    #[serde(default = "default_artnet_port")]
    pub port: u16,
    #[serde(default)]
    pub universe: u16,
    #[serde(default = "default_led_count")]
    pub led_count: usize,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoveeEndpoint {
    pub host: String,
    #[serde(default = "default_govee_port")]
    pub port: u16,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WizEndpoint {
    pub host: String,
    #[serde(default = "default_wiz_port")]
    pub port: u16,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwinklyEndpoint {
    pub host: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HueEndpoint {
    pub host: String,
    pub api_key: String,
    #[serde(default = "default_hue_light_id")]
    pub light_id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NanoleafEndpoint {
    pub host: String,
    #[serde(default = "default_nanoleaf_port")]
    pub port: u16,
    pub auth_token: String,
    #[serde(default = "default_nanoleaf_leds")]
    pub led_count: usize,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LifxEndpoint {
    pub host: String,
    #[serde(default = "default_lifx_port")]
    pub port: u16,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YeelightEndpoint {
    pub host: String,
    #[serde(default = "default_yeelight_port")]
    pub port: u16,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KasaEndpoint {
    pub host: String,
    #[serde(default = "default_kasa_port")]
    pub port: u16,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElgatoEndpoint {
    pub host: String,
    #[serde(default = "default_elgato_port")]
    pub port: u16,
    #[serde(default)]
    pub is_strip: bool,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HaMqttEndpoint {
    pub host: String,
    #[serde(default = "default_mqtt_port")]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    pub command_topic: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenRgbBridgeEndpoint {
    pub host: String,
    #[serde(default = "default_openrgb_port")]
    pub port: u16,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SerialStripProtocol {
    Adalight,
    Tpm2,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerialStripConfig {
    pub port: String,
    pub protocol: SerialStripProtocol,
    #[serde(default = "default_baud_rate")]
    pub baud_rate: u32,
    #[serde(default = "default_led_count")]
    pub led_count: usize,
    #[serde(default)]
    pub name: String,
}

fn default_luminosity() -> u8 {
    100
}
fn default_e131_port() -> u16 {
    5568
}
fn default_ddp_port() -> u16 {
    4048
}
fn default_artnet_port() -> u16 {
    6454
}
fn default_govee_port() -> u16 {
    4003
}
fn default_wiz_port() -> u16 {
    38899
}
fn default_hue_light_id() -> String {
    "1".into()
}
fn default_nanoleaf_port() -> u16 {
    16021
}
fn default_nanoleaf_leds() -> usize {
    10
}
fn default_lifx_port() -> u16 {
    56700
}
fn default_yeelight_port() -> u16 {
    55443
}
fn default_kasa_port() -> u16 {
    9999
}
fn default_elgato_port() -> u16 {
    9123
}
fn default_mqtt_port() -> u16 {
    1883
}
fn default_openrgb_port() -> u16 {
    6742
}
fn default_universe() -> u16 {
    1
}
fn default_start_channel() -> u16 {
    1
}
fn default_led_count() -> usize {
    60
}
fn default_baud_rate() -> u32 {
    115_200
}
fn default_true() -> bool {
    true
}
fn is_true(value: &bool) -> bool {
    *value
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// Default luminosity percentage (0..=100) when applying profiles or colors.
    #[serde(default = "default_luminosity")]
    pub default_luminosity: u8,
    /// Luminosity scaling curve (perceptual gamma 2.2 or linear).
    #[serde(default)]
    pub luminosity_curve: LuminosityCurve,
    /// Saved LED counts per zone, keyed by DeviceInfo::config_key().
    #[serde(default)]
    pub zone_sizes: BTreeMap<String, Vec<usize>>,
    /// Optional WLED HTTP endpoints (e.g. ["192.168.1.42", "http://wled.local"]).
    #[serde(default)]
    pub wled_endpoints: Vec<String>,
    /// Optional E1.31 (sACN) UDP endpoints.
    #[serde(default)]
    pub e131_endpoints: Vec<E131Endpoint>,
    /// Optional DDP (Distributed Display Protocol) UDP endpoints.
    #[serde(default)]
    pub ddp_endpoints: Vec<DdpEndpoint>,
    /// Optional Art-Net 4 (ArtDMX) UDP endpoints.
    #[serde(default)]
    pub artnet_endpoints: Vec<ArtNetEndpoint>,
    /// Optional Govee LAN UDP endpoints.
    #[serde(default)]
    pub govee_endpoints: Vec<GoveeEndpoint>,
    /// Optional Philips WiZ LAN UDP endpoints.
    #[serde(default)]
    pub wiz_endpoints: Vec<WizEndpoint>,
    /// Optional Twinkly HTTP+UDP endpoints.
    #[serde(default)]
    pub twinkly_endpoints: Vec<TwinklyEndpoint>,
    /// Optional Philips Hue Bridge HTTP REST endpoints.
    #[serde(default)]
    pub hue_endpoints: Vec<HueEndpoint>,
    /// Optional Nanoleaf OpenAPI HTTP endpoints.
    #[serde(default)]
    pub nanoleaf_endpoints: Vec<NanoleafEndpoint>,
    /// Optional LIFX LAN UDP endpoints.
    #[serde(default)]
    pub lifx_endpoints: Vec<LifxEndpoint>,
    /// Optional Yeelight TCP JSON-RPC endpoints.
    #[serde(default)]
    pub yeelight_endpoints: Vec<YeelightEndpoint>,
    /// Optional TP-Link Kasa TCP endpoints.
    #[serde(default)]
    pub kasa_endpoints: Vec<KasaEndpoint>,
    /// Optional Elgato Key Light / Light Strip HTTP endpoints.
    #[serde(default)]
    pub elgato_endpoints: Vec<ElgatoEndpoint>,
    /// Optional Home Assistant MQTT Discovery RGB light endpoints (Matter/Thread/Zigbee).
    #[serde(default)]
    pub ha_mqtt_endpoints: Vec<HaMqttEndpoint>,
    /// Optional OpenRGB SDK v6 bridge client endpoints (default empty).
    #[serde(default)]
    pub openrgb_bridge_endpoints: Vec<OpenRgbBridgeEndpoint>,
    /// Optional USB-serial LED strips (Adalight, TPM2).
    #[serde(default)]
    pub serial_strips: Vec<SerialStripConfig>,
    /// Enable Linux /sys/class/leds multicolor/RGB LED discovery (default true).
    #[serde(default = "default_true")]
    pub sysfs_leds_enabled: bool,
    /// Opt-in SMBus/I2C probing (Linux only, /dev/i2c-*) for DRAM, GPUs, and boards.
    /// Defaults to false so SMBus/I2C buses are never touched without explicit user consent.
    #[serde(default)]
    pub smbus_enabled: bool,
    /// Enable optional OpenRGB SDK v6 TCP server inside the daemon (127.0.0.1:6742, default false).
    #[serde(default)]
    pub openrgb_sdk_server: bool,
    /// Port for the optional OpenRGB SDK v6 server (default 6742).
    #[serde(default = "default_openrgb_port")]
    pub openrgb_sdk_port: u16,
    /// Profile applied by 'argbfy daemon' at startup when no --profile flag is given.
    #[serde(default)]
    pub startup_profile: Option<String>,
    /// Windows only: take the control of the devices that ARGBfy uses from Windows
    /// Dynamic Lighting (default true). The file contains this setting only when it is false.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub take_dynamic_lighting: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            default_luminosity: 100,
            luminosity_curve: LuminosityCurve::Perceptual,
            zone_sizes: BTreeMap::new(),
            wled_endpoints: Vec::new(),
            e131_endpoints: Vec::new(),
            ddp_endpoints: Vec::new(),
            artnet_endpoints: Vec::new(),
            govee_endpoints: Vec::new(),
            wiz_endpoints: Vec::new(),
            twinkly_endpoints: Vec::new(),
            hue_endpoints: Vec::new(),
            nanoleaf_endpoints: Vec::new(),
            lifx_endpoints: Vec::new(),
            yeelight_endpoints: Vec::new(),
            kasa_endpoints: Vec::new(),
            elgato_endpoints: Vec::new(),
            ha_mqtt_endpoints: Vec::new(),
            openrgb_bridge_endpoints: Vec::new(),
            serial_strips: Vec::new(),
            sysfs_leds_enabled: true,
            smbus_enabled: false,
            openrgb_sdk_server: false,
            openrgb_sdk_port: default_openrgb_port(),
            startup_profile: None,
            take_dynamic_lighting: true,
        }
    }
}

impl AppConfig {
    pub fn config_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from(".config"))
            .join("argbfy")
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    pub fn profiles_dir() -> PathBuf {
        Self::config_dir().join("profiles")
    }

    /// Folder for the daemon, tray and window sockets of the current user.
    ///
    /// The order is `XDG_RUNTIME_DIR`, `/run/user/<uid>`, `/tmp/argbfy-<uid>`,
    /// and a `run` folder in the configuration folder. ARGBfy uses a folder
    /// other than `XDG_RUNTIME_DIR` only when the current user owns it.
    pub fn runtime_dir() -> PathBuf {
        #[cfg(target_os = "linux")]
        {
            // SAFETY: geteuid has no preconditions and always succeeds.
            let uid = unsafe { libc::geteuid() };
            resolve_runtime_dir(
                std::env::var_os("XDG_RUNTIME_DIR"),
                uid,
                Path::new("/run/user"),
                Path::new("/tmp"),
                &Self::config_dir().join("run"),
            )
        }
        #[cfg(not(target_os = "linux"))]
        {
            std::env::temp_dir()
        }
    }

    pub fn default_socket_path() -> PathBuf {
        Self::runtime_dir().join("argbfy.sock")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let problem = match std::fs::read_to_string(path) {
            Ok(raw) => match toml::from_str(&raw) {
                Ok(cfg) => return cfg,
                Err(e) => e.to_string(),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            // For example, the file is not valid UTF-8 or is not readable.
            Err(e) => e.to_string(),
        };
        // Keep the user's file, because the next save writes over it.
        let backup = path.with_extension("toml.bak");
        match std::fs::copy(path, &backup) {
            Ok(_) => eprintln!(
                "warning: ARGBfy cannot use {} ({problem}). It uses the default settings. The original file is in {}.",
                path.display(),
                backup.display()
            ),
            // `save_to` does not replace a file that it cannot read.
            Err(e) => eprintln!(
                "warning: ARGBfy cannot use {} ({problem}). It uses the default settings. The backup failed: {e}.",
                path.display()
            ),
        }
        Self::default()
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::config_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // `load_from` returned defaults for a file that is not readable, and no
        // backup exists. Do not replace the settings of the user.
        match std::fs::File::open(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(std::io::Error::new(
                    e.kind(),
                    format!(
                        "cannot read {} ({e}). ARGBfy did not replace the file",
                        path.display()
                    ),
                )
                .into());
            }
            _ => {}
        }
        let encoded = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        // Atomic replace so a crash never leaves a truncated config, and 0600 on
        // Unix because the file can hold Hue API keys and MQTT passwords.
        // Unique per process: the GUI and the daemon can save at the same time.
        let tmp = path.with_extension(format!("toml.{}.tmp", std::process::id()));
        {
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts.open(&tmp)?;
            std::io::Write::write_all(&mut f, encoded.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Persist one zone's LED count. `current_sizes` are the controller's present
    /// zone sizes; they seed a new entry so other zones keep their LED counts
    /// instead of being saved as 0 (which blanked those headers after a restart).
    pub fn set_zone_size(
        &mut self,
        device_key: &str,
        zone_idx: usize,
        current_sizes: &[usize],
        size: usize,
    ) {
        let zone_count = current_sizes.len().max(zone_idx + 1);
        let entry = self
            .zone_sizes
            .entry(device_key.to_string())
            .or_insert_with(|| current_sizes.to_vec());
        if entry.len() < zone_count {
            let start = entry.len();
            entry.extend((start..zone_count).map(|i| current_sizes.get(i).copied().unwrap_or(0)));
        }
        entry[zone_idx] = size;
    }
}

/// Pick the runtime folder. The arguments let the tests use temporary folders.
#[cfg(target_os = "linux")]
fn resolve_runtime_dir(
    xdg: Option<std::ffi::OsString>,
    uid: u32,
    run_user: &Path,
    tmp: &Path,
    fallback: &Path,
) -> PathBuf {
    if let Some(dir) = xdg.map(PathBuf::from).filter(|d| d.is_absolute()) {
        return dir;
    }
    let run = run_user.join(uid.to_string());
    if is_private_dir(&run, uid) {
        return run;
    }
    let shared = tmp.join(format!("argbfy-{uid}"));
    create_private_dir(&shared);
    if is_private_dir(&shared, uid) {
        return shared;
    }
    // A different user made the folder in /tmp first.
    create_private_dir(fallback);
    fallback.to_path_buf()
}

#[cfg(target_os = "linux")]
fn create_private_dir(dir: &Path) {
    use std::os::unix::fs::DirBuilderExt;
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir);
}

/// True for a real folder (not a link) that only `uid` can use.
#[cfg(target_os = "linux")]
fn is_private_dir(dir: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(dir)
        .is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_lighting_setting_is_in_the_file_only_when_it_is_off() {
        let mut cfg = AppConfig::default();
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(!text.contains("take_dynamic_lighting"));
        assert!(
            toml::from_str::<AppConfig>(&text)
                .unwrap()
                .take_dynamic_lighting
        );
        cfg.take_dynamic_lighting = false;
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(
            !toml::from_str::<AppConfig>(&text)
                .unwrap()
                .take_dynamic_lighting
        );
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("argbfy-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn config_that_is_not_utf8_is_backed_up() {
        let dir = temp_dir("cfg-latin1");
        let path = dir.join("config.toml");
        let raw = b"default_luminosity = 33 # caf\xe9\n";
        std::fs::write(&path, raw).unwrap();
        let cfg = AppConfig::load_from(&path);
        assert_eq!(cfg.default_luminosity, 100);
        cfg.save_to(&path).unwrap();
        assert_eq!(std::fs::read(dir.join("config.toml.bak")).unwrap(), raw);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn save_does_not_replace_a_config_that_is_not_readable() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return; // root can read all files
        }
        let dir = temp_dir("cfg-denied");
        let path = dir.join("config.toml");
        std::fs::write(&path, "default_luminosity = 33\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let cfg = AppConfig::load_from(&path);
        assert!(cfg.save_to(&path).is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(AppConfig::load_from(&path).default_luminosity, 33);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn runtime_dir_is_private_to_the_user() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let root = temp_dir("runtime");
        let (run, tmp, fallback) = (root.join("run"), root.join("tmp"), root.join("cfg/run"));
        std::fs::create_dir_all(&run).unwrap();
        std::fs::create_dir_all(&tmp).unwrap();
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        let pick = |xdg: Option<&str>| {
            resolve_runtime_dir(xdg.map(Into::into), uid, &run, &tmp, &fallback)
        };
        assert_eq!(pick(Some("/run/x")), PathBuf::from("/run/x"));

        // An empty variable gives a private folder in /tmp.
        let shared = tmp.join(format!("argbfy-{uid}"));
        assert_eq!(pick(Some("")), shared);
        let mode = std::fs::metadata(&shared).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);

        // ARGBfy does not use a link that is in place of the folder.
        std::fs::remove_dir(&shared).unwrap();
        symlink(&run, &shared).unwrap();
        assert_eq!(pick(None), fallback);

        let own = run.join(uid.to_string());
        create_private_dir(&own);
        assert_eq!(pick(None), own);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn resizing_one_zone_keeps_other_zone_sizes() {
        let mut cfg = AppConfig::default();
        cfg.set_zone_size("0b05:19af:X", 2, &[1, 120, 120, 120], 60);
        assert_eq!(cfg.zone_sizes["0b05:19af:X"], vec![1, 120, 60, 120]);
    }

    #[test]
    fn corrupt_config_is_backed_up_not_lost() {
        let dir = std::env::temp_dir().join(format!("argbfy-cfg-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "default_luminosity = \"oops\"\n").unwrap();
        let cfg = AppConfig::load_from(&path);
        assert_eq!(
            cfg.default_luminosity,
            AppConfig::default().default_luminosity
        );
        assert!(dir.join("config.toml.bak").exists());
        cfg.save_to(&path).unwrap();
        assert!(AppConfig::load_from(&path).default_luminosity <= 100);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_roundtrips_toml() {
        let mut cfg = AppConfig {
            default_luminosity: 65,
            smbus_enabled: true,
            openrgb_sdk_server: true,
            ..Default::default()
        };
        cfg.wled_endpoints.push("192.168.1.50".into());
        cfg.artnet_endpoints.push(ArtNetEndpoint {
            host: "192.168.1.60".into(),
            port: 6454,
            universe: 0,
            led_count: 120,
            name: "Desk Strip".into(),
        });
        cfg.ha_mqtt_endpoints.push(HaMqttEndpoint {
            host: "192.168.1.10".into(),
            port: 1883,
            username: "argbfy".into(),
            password: "secret".into(),
            command_topic: "homeassistant/light/desk/set".into(),
            name: "HA Desk Matter Strip".into(),
        });
        cfg.openrgb_bridge_endpoints.push(OpenRgbBridgeEndpoint {
            host: "127.0.0.1".into(),
            port: 6742,
            name: "Legacy Bridge".into(),
        });
        cfg.serial_strips.push(SerialStripConfig {
            port: "/dev/ttyUSB0".into(),
            protocol: SerialStripProtocol::Adalight,
            baud_rate: 115_200,
            led_count: 60,
            name: "Ambient Strip".into(),
        });
        cfg.set_zone_size("0b05:19af:9876543210", 1, &[1, 60, 60, 60], 120);

        let raw = toml::to_string_pretty(&cfg).unwrap();
        let decoded: AppConfig = toml::from_str(&raw).unwrap();
        assert_eq!(decoded.default_luminosity, 65);
        assert!(decoded.smbus_enabled);
        assert!(decoded.openrgb_sdk_server);
        assert_eq!(decoded.openrgb_sdk_port, 6742);
        assert_eq!(decoded.wled_endpoints, vec!["192.168.1.50"]);
        assert_eq!(decoded.artnet_endpoints.len(), 1);
        assert_eq!(decoded.ha_mqtt_endpoints.len(), 1);
        assert_eq!(decoded.openrgb_bridge_endpoints.len(), 1);
        assert_eq!(decoded.serial_strips.len(), 1);
        assert_eq!(decoded.zone_sizes["0b05:19af:9876543210"][1], 120);
    }
}
