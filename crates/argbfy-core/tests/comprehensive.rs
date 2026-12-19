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
    let mut ctrl = NzxtController::new(&dev, Box::new(handle.clone()));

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
    let mut ctrl = GigabyteFusionController::new(&dev, Box::new(handle.clone()));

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
fn lianli_chunks_more_than_20_leds() {
    let handle = MockHidHandle::new();
    let dev = dev_info(0x0CF2, 0xA100, 0, 0, 0);
    let mut ctrl = LianLiController::new(&dev, Box::new(handle.clone()));

    let before = handle.recorded_writes().len();
    ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3); 45]).unwrap();
    let writes = &handle.recorded_writes()[before..];
    // 45 LEDs => 3 data packets (20 + 20 + 5) + 1 commit packet = 4 writes
    assert_eq!(writes.len(), 4);
}

#[test]
fn corsair_empty_colors_guard_and_hardware_mode_without_color() {
    let handle = MockHidHandle::new();
    let dev = dev_info(0x1B1C, 0x0C0B, 0, 0, 0);
    let mut ctrl = CorsairController::new(&dev, Box::new(handle.clone()));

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
    cfg.set_zone_size("0b05:19af:9876543210", 1, 4, 80);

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
