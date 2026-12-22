//! Comprehensive integration test suite for ARGBfy drivers, color math,
//! profiles, config persistence, Unix-socket IPC, and the built-in updater.

use argbfy_core::color::{LuminosityCurve, Rgb};
use argbfy_core::config::AppConfig;
use argbfy_core::controller::RgbController;
use argbfy_core::drivers::asus_aura::{AsusAuraController, AsusAuraDriver};
use argbfy_core::drivers::corsair::CorsairController;
use argbfy_core::drivers::gigabyte::GigabyteFusionController;
use argbfy_core::drivers::lianli::LianLiController;
use argbfy_core::drivers::nzxt::NzxtController;
use argbfy_core::drivers::{DriverRegistry, HidDriverPlugin};
#[cfg(unix)]
use argbfy_core::ipc::{send_request, DaemonRequest, DaemonResponse};
use argbfy_core::profile::{
    save_profile_to, validate_profile_name, Profile, ProfileCategory, ProfileEffect,
};
use argbfy_core::transport::{HidDeviceInfo, MockHidHandle};
use argbfy_core::updater::{
    evaluate_release, extract_and_install_binaries, sha256_hex, verify_sha256, GitHubRelease,
    ReleaseAsset, SemVer, UpdateCheckOutcome, UpdateError,
};
#[cfg(unix)]
use std::io::{BufRead, BufReader, Write};
#[cfg(unix)]
use std::os::unix::net::UnixListener;

fn dev_info(vid: u16, pid: u16, iface: i32, usage_page: u16, usage: u16) -> HidDeviceInfo {
    HidDeviceInfo {
        path: format!("/dev/hidraw-mock-{vid:04x}-{pid:04x}-i{iface}"),
        vendor_id: vid,
        product_id: pid,
        serial_number: "MOCK1234".into(),
        manufacturer: "MockVendor".into(),
        product: "MockController".into(),
        interface_number: iface,
        usage_page,
        usage,
    }
}

#[test]
fn asus_driver_ignores_auxiliary_interface_3() {
    let drv = AsusAuraDriver;
    let good = dev_info(0x0B05, 0x19AF, 2, 0xFF72, 0x00A1);
    let aux = dev_info(0x0B05, 0x19AF, 3, 0x0059, 0x0001);
    assert!(drv.matches(&good));
    assert!(!drv.matches(&aux));
}

#[test]
fn nzxt_breathing_and_spectrum_wave_have_distinct_opcodes_and_empty_guard() {
    let handle = MockHidHandle::new();
    let dev = dev_info(0x1E71, 0x2001, 0, 0, 0);
    // Firmware reply
    let mut reply = vec![0u8; 64];
    reply[..2].copy_from_slice(&[0x11, 0x01]);
    handle.push_read_response(reply);
    let mut ctrl = NzxtController::new(&dev, Box::new(handle.clone())).unwrap();

    let b_idx = ctrl.find_mode("Breathing").unwrap();
    let s_idx = ctrl.find_mode("Spectrum Wave").unwrap();
    assert_ne!(ctrl.modes()[b_idx].value, ctrl.modes()[s_idx].value);
    assert_eq!(ctrl.modes()[b_idx].value, 0x07);

    let before = handle.recorded_writes().len();
    ctrl.set_zone_leds(0, &[]).unwrap();
    assert_eq!(handle.recorded_writes().len(), before);
}

#[test]
fn gigabyte_zones_0_and_1_use_direct_and_zone_2_uses_static_header() {
    let handle = MockHidHandle::new();
    let dev = dev_info(0x048D, 0x5702, 0, 0, 0);
    // Information report
    let mut report = vec![0u8; 64];
    report[..2].copy_from_slice(&[0xCC, 0x01]);
    handle.push_feature_response(report);
    let mut ctrl = GigabyteFusionController::new(&dev, Box::new(handle.clone())).unwrap();

    ctrl.set_zone_leds(0, &[Rgb::new(10, 20, 30)]).unwrap();
    ctrl.set_zone_leds(1, &[Rgb::new(40, 50, 60)]).unwrap();
    ctrl.set_zone_leds(2, &[Rgb::new(70, 80, 90)]).unwrap();

    let features = handle.recorded_feature_writes();
    assert!(features.iter().any(|p| p[1] == 0x58));
    assert!(features.iter().any(|p| p[1] == 0x59));
    // Zone 2 should use static header 0x20 (hdr 0) + 0x28 apply
    assert!(features.iter().any(|p| p[1] == 0x20 && p[11] == 0x01));
    assert!(features.iter().any(|p| p[1] == 0x28));
}

#[test]
fn lianli_sends_one_color_report_for_more_than_20_leds() {
    let handle = MockHidHandle::new();
    let dev = dev_info(0x0CF2, 0xA103, 1, 0, 0);
    let mut ctrl = LianLiController::new(&dev, Box::new(handle.clone())).unwrap();

    let before = handle.recorded_writes().len();
    ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3); 45]).unwrap();
    let writes = &handle.recorded_writes()[before..];
    // Start action, one report with all colors, commit
    assert_eq!(writes.len(), 3);
    assert_eq!(writes[1][2..137], [1, 3, 2].repeat(45));
}

#[test]
fn corsair_empty_colors_guard_and_hardware_mode_without_color() {
    let handle = MockHidHandle::new();
    let dev = dev_info(0x1B1C, 0x0C0B, 0, 0, 0);
    // Firmware reply
    handle.push_read_response(vec![0u8; 16]);
    let mut ctrl = CorsairController::new(&dev, Box::new(handle.clone())).unwrap();

    let before = handle.recorded_writes().len();
    ctrl.set_zone_leds(0, &[]).unwrap();
    assert_eq!(handle.recorded_writes().len(), before);

    let rw_idx = ctrl.find_mode("Rainbow Wave").unwrap();
    ctrl.set_mode(rw_idx, None, None).unwrap();
    assert!(handle.recorded_writes().len() > before);
}

#[test]
fn profile_name_sanitization_rejects_traversal() {
    for bad in ["", "   ", "../evil", "a/b", "a\\b", "..", ".", "bad\0name"] {
        assert!(validate_profile_name(bad).is_err(), "should reject {bad:?}");
    }
    assert_eq!(
        validate_profile_name("  My Profile 1 ").unwrap(),
        "My Profile 1"
    );

    let tmp = std::env::temp_dir().join(format!("argbfy-prof-test-{}", std::process::id()));
    let bad_prof = Profile {
        name: "../escape".into(),
        category: ProfileCategory::Custom,
        description: String::new(),
        effect: ProfileEffect::Solid { color: Rgb::WHITE },
        luminosity: 100,
    };
    assert!(save_profile_to(&tmp, &bad_prof).is_err());
}

#[test]
fn config_toml_roundtrip() {
    let mut cfg = AppConfig {
        default_luminosity: 42,
        luminosity_curve: LuminosityCurve::Linear,
        startup_profile: Some("cyberpunk".into()),
        wled_endpoints: vec!["192.168.1.99".into()],
        ..Default::default()
    };
    cfg.set_zone_size("0b05:19af:9876543210", 1, &[1, 120, 120, 120], 80);

    let raw = toml::to_string_pretty(&cfg).unwrap();
    let parsed: AppConfig = toml::from_str(&raw).unwrap();
    assert_eq!(parsed.default_luminosity, 42);
    assert_eq!(parsed.luminosity_curve, LuminosityCurve::Linear);
    assert_eq!(parsed.startup_profile.as_deref(), Some("cyberpunk"));
    assert_eq!(parsed.wled_endpoints, vec!["192.168.1.99"]);
    assert_eq!(
        parsed.zone_sizes.get("0b05:19af:9876543210").unwrap()[1],
        80
    );
}

#[cfg(unix)]
#[test]
fn unix_socket_ipc_roundtrip() {
    let sock = std::env::temp_dir().join(format!("argbfy-ipc-test-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock).unwrap();

    let srv = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut line = String::new();
            let mut reader = BufReader::new(&stream);
            reader.read_line(&mut line).unwrap();
            let req: DaemonRequest = serde_json::from_str(&line).unwrap();
            let resp = match req {
                DaemonRequest::Ping => DaemonResponse::Pong {
                    version: "0.1.0".into(),
                    devices: 1,
                },
                _ => DaemonResponse::Error {
                    message: "unexpected".into(),
                },
            };
            let out = serde_json::to_string(&resp).unwrap();
            stream.write_all(out.as_bytes()).unwrap();
            stream.write_all(b"\n").unwrap();
        }
    });

    let resp = send_request(&sock, &DaemonRequest::Ping).unwrap();
    assert!(matches!(resp, DaemonResponse::Pong { devices: 1, .. }));
    srv.join().unwrap();
    let _ = std::fs::remove_file(&sock);
}

#[test]
fn driver_registry_generates_udev_rules_for_all_hid_vendors() {
    let reg = DriverRegistry::new();
    assert!(reg.descriptors().len() >= 9);
    let rules = reg.generate_udev_rules();
    assert!(rules.contains("0b05"));
    assert!(rules.contains("19af"));
    assert!(rules.contains("TAG+=\"uaccess\""));
}

#[test]
fn updater_rejects_path_traversal_and_checksum_mismatch() {
    let mut tar_buf = Vec::new();
    {
        let enc = flate2::write::GzEncoder::new(&mut tar_buf, flate2::Compression::default());
        let mut builder = tar::Builder::new(enc);
        let body = b"evil";
        let mut hdr = tar::Header::new_gnu();
        hdr.set_size(body.len() as u64);
        hdr.set_mode(0o755);
        // Set raw path with parent dir traversal
        hdr.as_gnu_mut().unwrap().name[..9].copy_from_slice(b"../argbfy");
        hdr.set_cksum();
        builder.append(&hdr, &body[..]).unwrap();
        builder.into_inner().unwrap().finish().unwrap();
    }
    let dir = std::env::temp_dir().join(format!("argbfy-evil-tar-{}", std::process::id()));
    let err = extract_and_install_binaries(&tar_buf, &dir).unwrap_err();
    assert!(matches!(err, UpdateError::UnsafeArchivePath(_)));

    let rel = GitHubRelease {
        tag_name: "v0.3.0".into(),
        name: "v0.3.0".into(),
        body: "Notes".into(),
        html_url: String::new(),
        assets: vec![ReleaseAsset {
            name: "argbfy-v0.3.0-x86_64-unknown-linux-gnu.tar.gz".into(),
            browser_download_url: "https://example.invalid/x.tar.gz".into(),
            size: 10,
        }],
    };
    let out = evaluate_release(&SemVer::parse("0.1.0").unwrap(), rel, "linux", "x86_64").unwrap();
    assert!(matches!(out, UpdateCheckOutcome::UpdateAvailable(_)));

    let h = sha256_hex(b"hello");
    assert!(verify_sha256(b"hello", &format!("{h}  foo.tar.gz\n"), "foo.tar.gz").is_ok());
    assert!(verify_sha256(b"tampered", &format!("{h}  foo.tar.gz\n"), "foo.tar.gz").is_err());

    // Sanity check ASUS controller instantiation with mock handle
    let handle = MockHidHandle::new();
    let dev = dev_info(0x0B05, 0x19AF, 2, 0xFF72, 0x00A1);
    let ctrl = AsusAuraController::new(&dev, Box::new(handle)).unwrap();
    assert_eq!(ctrl.zones().len(), 4);
}

#[test]
fn grouped_catalog_covers_every_profile_once() {
    use argbfy_core::profile::{builtin_profiles, group_profiles};
    let all = builtin_profiles();
    let groups = group_profiles(&all);
    let total: usize = groups.iter().map(|(_, items)| items.len()).sum();
    assert_eq!(total, all.len());
    assert!(all.len() >= 30);
    let mut names: Vec<String> = groups
        .iter()
        .flat_map(|(_, items)| items.iter().map(|p| p.name.to_lowercase()))
        .collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), all.len());
    for (cat, items) in &groups {
        assert!(items.iter().all(|p| p.category == *cat));
    }
}

#[test]
fn verified_vid_pid_fixes_and_no_duplicates() {
    let reg = DriverRegistry::new();
    let descs = reg.descriptors();
    assert_eq!(
        descs.len(),
        52,
        "expected 52 built-in drivers across 7 transports"
    );

    let all: Vec<_> = descs.iter().flat_map(|d| d.devices.iter()).collect();
    // Each ID of these drivers has a packet format from a reference.
    for (id, count) in [
        ("razer-chroma", 192),
        ("drgb-hid", 33),
        ("qmk-openrgb", 426),
        ("logitech-hidpp", 55),
        ("steelseries", 75),
        ("hyperx", 26),
        ("wooting", 35),
        ("asus-rog-peripherals", 86),
    ] {
        let desc = descs.iter().find(|d| d.id == id).unwrap();
        assert_eq!(desc.devices.len(), count, "{id}");
    }
    // Cooler Master: only the ARGB Controller has a protocol here
    let cooler_master: Vec<u16> = all
        .iter()
        .filter(|d| d.vendor_id == 0x2516)
        .map(|d| d.product_id)
        .collect();
    assert_eq!(cooler_master, [0x1011]);

    // Number of USB IDs for each driver that has a protocol for each model
    for (id, count) in [
        ("msi-mystic-light", 90),
        ("gigabyte-rgb-fusion2", 5),
        ("asrock-polychrome-usb", 2),
        ("lianli-uni-hub", 6),
        ("nzxt-hue2", 21),
        ("nollie-hid", 16),
        ("corsair-lighting-node", 7),
        ("corsair-icue-link", 1),
        ("thermaltake-riing", 17),
    ] {
        let desc = descs.iter().find(|d| d.id == id).unwrap();
        assert_eq!(desc.devices.len(), count, "{id}");
    }
    // These models use protocols that ARGBfy does not have
    for (vid, pid) in [
        (0x0CF2, 0xA200),
        (0x0416, 0x7373),
        (0x1E71, 0x3014),
        (0x264A, 0x2260),
        (0x264A, 0x2135),
        (0x3842, 0x2608),
        (0x1462, 0x7B10),
        (0x1462, 0x7E70),
    ] {
        assert!(
            !all.iter()
                .any(|d| d.vendor_id == vid && d.product_id == pid),
            "{vid:04x}:{pid:04x}"
        );
    }

    // Corsair: 0x0C22 is Hydro H150i Pro XT; 0x0C23 is LT100
    let c22 = all
        .iter()
        .find(|d| d.vendor_id == 0x1B1C && d.product_id == 0x0C22)
        .unwrap();
    assert!(c22.model.contains("H150i Pro XT"));
    let c23 = all
        .iter()
        .find(|d| d.vendor_id == 0x1B1C && d.product_id == 0x0C23)
        .unwrap();
    assert!(c23.model.contains("LT100"));

    // MSI: 0x7B93 is under 0x1462, not 0x0DB0
    assert!(!all
        .iter()
        .any(|d| d.vendor_id == 0x0DB0 && d.product_id == 0x7B93));
    assert!(all
        .iter()
        .any(|d| d.vendor_id == 0x1462 && d.product_id == 0x7B93));

    // Lian Li 0xA105 and NZXT 0x200B names
    let ll = all
        .iter()
        .find(|d| d.vendor_id == 0x0CF2 && d.product_id == 0xA105)
        .unwrap();
    assert!(ll.model.contains("SL V2 v0.5"));
    let nz = all
        .iter()
        .find(|d| d.vendor_id == 0x1E71 && d.product_id == 0x200B)
        .unwrap();
    assert!(nz.model.contains("Hue 2 Motherboard"));
}

#[test]
fn luminosity_scaling_across_all_new_transports() {
    use argbfy_core::config::{
        ArtNetEndpoint, DdpEndpoint, E131Endpoint, GoveeEndpoint, SerialStripConfig,
        SerialStripProtocol, WizEndpoint,
    };
    use argbfy_core::drivers::artnet::ArtNetController;
    use argbfy_core::drivers::ddp::DdpController;
    use argbfy_core::drivers::e131::E131Controller;
    use argbfy_core::drivers::ene_smbus::{probe_ene, EneSmbusController};
    use argbfy_core::drivers::govee::GoveeController;
    use argbfy_core::drivers::nollie::NollieController;
    use argbfy_core::drivers::serial_strip::SerialStripController;
    use argbfy_core::drivers::wiz::WizController;
    use argbfy_core::transport::{
        MockSerialHandle, MockSerialTransport, MockSmbusBus, MockUdpTransport, SmbusBusInfo,
    };
    use std::sync::Arc;

    let udp = Arc::new(MockUdpTransport::new());
    let mut controllers: Vec<Box<dyn RgbController>> = vec![
        Box::new(E131Controller::with_transport(
            E131Endpoint {
                host: "127.0.0.1".into(),
                port: 5568,
                universe: 1,
                start_channel: 1,
                led_count: 10,
                name: "E131".into(),
            },
            udp.clone(),
        )),
        Box::new(DdpController::with_transport(
            DdpEndpoint {
                host: "127.0.0.1".into(),
                port: 4048,
                led_count: 10,
                name: "DDP".into(),
            },
            udp.clone(),
        )),
        Box::new(ArtNetController::with_transport(
            ArtNetEndpoint {
                host: "127.0.0.1".into(),
                port: 6454,
                universe: 0,
                led_count: 10,
                name: "ArtNet".into(),
            },
            udp.clone(),
        )),
        Box::new(GoveeController::with_transport(
            GoveeEndpoint {
                host: "127.0.0.1".into(),
                port: 4003,
                name: "Govee".into(),
            },
            udp.clone(),
        )),
        Box::new(WizController::with_transport(
            WizEndpoint {
                host: "127.0.0.1".into(),
                port: 38899,
                name: "WiZ".into(),
            },
            udp.clone(),
        )),
        Box::new(NollieController::new(
            &dev_info(0x3061, 0x4716, 0, 0, 0),
            Box::new(MockHidHandle::new()),
        )),
    ];

    let mut serial = MockSerialTransport::new();
    serial.add_port("/dev/ttyUSB0", MockSerialHandle::new());
    controllers.push(Box::new(
        SerialStripController::open(
            &SerialStripConfig {
                port: "/dev/ttyUSB0".into(),
                protocol: SerialStripProtocol::Adalight,
                baud_rate: 115_200,
                led_count: 10,
                name: "Ada".into(),
            },
            &serial,
        )
        .unwrap(),
    ));

    let mut bus = MockSmbusBus::new(SmbusBusInfo {
        bus_id: 0,
        name: "SMBus PIIX4".into(),
        pci_vendor: 0x1022,
        pci_device: 0x790B,
        pci_subvendor: 0,
        pci_subdevice: 0,
    });
    for i in 0..16 {
        bus.set_byte(0x70, 0xA0 + i, i);
    }
    bus.set_paged_bytes(0x70, 0x1000, b"AUDA0-E6K5-0101\0");
    bus.set_paged_bytes(0x70, 0x1030, &[0; 6]);
    bus.set_paged_bytes(0x70, 0x1C02, &[8]);
    let ene = probe_ene(&mut bus).remove(0);
    controllers.push(Box::new(EneSmbusController::new(Box::new(bus), ene)));

    let base = Rgb::new(200, 100, 50);
    for ctrl in &mut controllers {
        for pct in [0u8, 10, 50, 100] {
            let scaled = base.scale_luminosity(pct, LuminosityCurve::Perceptual);
            ctrl.set_mode(0, Some(base), Some(pct)).unwrap();
            let count = ctrl.zones()[0].leds_count;
            ctrl.set_zone_leds(0, &vec![scaled; count]).unwrap();
        }
    }
}

#[test]
fn tcp_sysfs_and_openrgb_bridge_detect_cleanly() {
    use argbfy_core::config::{AppConfig, HaMqttEndpoint, KasaEndpoint, YeelightEndpoint};
    use argbfy_core::transport::{
        MockHidTransport, MockHttpTransport, MockSerialTransport, MockSmbusTransport,
        MockSysfsTransport, MockTcpStream, MockTcpTransport, MockUdpTransport, SysfsLedDevice,
    };
    use std::sync::Arc;

    let reg = DriverRegistry::new();
    let hid = MockHidTransport::new();
    let http = Arc::new(MockHttpTransport::new());
    let udp = Arc::new(MockUdpTransport::new());
    let tcp = Arc::new(MockTcpTransport::new());
    // These drivers read a reply from the device.
    let yeelight = MockTcpStream::new();
    yeelight.push_read_bytes(b"{\"id\":1,\"result\":[\"ok\"]}\r\n".to_vec());
    let kasa = MockTcpStream::new();
    for reply in [
        r#"{"system":{"get_sysinfo":{"err_code":0}}}"#,
        r#"{"smartlife.iot.smartbulb.lightingservice":{"transition_light_state":{"err_code":0}}}"#,
    ] {
        kasa.push_read_bytes(argbfy_core::drivers::kasa::kasa_encrypt(reply.as_bytes()));
    }
    let mqtt = MockTcpStream::new();
    mqtt.push_read_bytes(vec![0x20, 0x02, 0x00, 0x00]);
    tcp.add_endpoint("10.0.0.10:55443", yeelight);
    tcp.add_endpoint("10.0.0.11:9999", kasa);
    tcp.add_endpoint("10.0.0.12:1883", mqtt);
    let serial = MockSerialTransport::new();
    let sysfs = Arc::new(MockSysfsTransport::new());
    sysfs.add_device(SysfsLedDevice {
        name: "thinkpad::kbd_rgb".into(),
        path: "/sys/class/leds/thinkpad::kbd_rgb".into(),
        max_brightness: 255,
        multi_index: vec!["red".into(), "green".into(), "blue".into()],
    });
    let smbus = MockSmbusTransport::new();

    let mut cfg = AppConfig::default();
    cfg.yeelight_endpoints.push(YeelightEndpoint {
        host: "10.0.0.10".into(),
        port: 55443,
        name: "Yeelight Desk".into(),
    });
    cfg.kasa_endpoints.push(KasaEndpoint {
        host: "10.0.0.11".into(),
        port: 9999,
        name: "Kasa Lamp".into(),
    });
    cfg.ha_mqtt_endpoints.push(HaMqttEndpoint {
        host: "10.0.0.12".into(),
        port: 1883,
        username: String::new(),
        password: String::new(),
        command_topic: "homeassistant/light/room/set".into(),
        name: "HA Matter Bulb".into(),
    });

    let mut ctrls =
        reg.detect_with_all_transports(&hid, http, udp, tcp, &serial, sysfs, &smbus, &cfg);
    assert_eq!(ctrls.len(), 4);
    for c in &mut ctrls {
        c.set_all_leds(&[argbfy_core::color::Rgb::new(0x10, 0x40, 0x80)])
            .unwrap();
    }
}
