# Add a Controller

This guide tells you how to add a USB HID controller to `argbfy-core`.

## 1. Identify the Protocol

Find this data before you write code:

- **USB VID:PID, interface, usage page, and usage.** Use `lsusb -v` or read the hidraw report descriptor. If the device has more than one interface (for example ASUS `0b05:19af`), match `usage_page` and `usage`. Do not open the other interfaces.
- **Report type and length.** Find whether the device uses output reports (`handle.write`) or feature reports (`handle.send_feature_report`). Find the report ID in `pkt[0]` and the packet length (usually 64, 65, 90, or 185 bytes).
- **Color byte order.** Examples: RGB, GRB (WS2812B, NZXT, Gigabyte), BGR, RBG (Lian Li).
- **Direct mode and hardware modes.** Direct mode sends one color for each LED. Hardware modes run animations in the firmware.
- **Identification.** Find a read-only query that identifies the device. Your driver must not write to the device until this query gives a valid reply. If the protocol has no query, match the exact VID:PID, interface, and usage.

Use a public reference, for example the OpenRGB source (`Controllers/` on gitlab.com/CalcProgrammer1/OpenRGB) or the liquidctl documentation. Put the reference in a doc comment at the top of the driver file. Do not copy code from a GPL project, because ARGBfy uses the MIT license. Do not add a model whose packet format you did not find in a reference.

## 2. Write the Driver

Use the shared helpers when they fit: `peripheral.rs` for keyboards, mice, and headsets, and `hid_common.rs` for hubs and motherboards.

Create `crates/argbfy-core/src/drivers/<vendor>.rs`:

1. Define `SUPPORTED: &[SupportedDevice]` with the vendor, model, `vendor_id`, and `product_id`.
2. Implement `HidDriverPlugin`:
   - `descriptor()` returns a `DriverDescriptor`. `argbfy drivers`, `argbfy udev`, and the About tab use it.
   - `matches(dev)` filters by VID:PID. If necessary, it also filters by `usage_page`, `usage`, or `interface_number`.
   - `open(dev, transport)` calls `transport.open_path(&dev.path)`, identifies the device, and returns `Box<dyn RgbController>`.
3. Implement `RgbController`:
   - `info()`, `zones()`, `modes()`, `active_mode()`, and `resize_zone()`.
   - `set_mode(mode_idx, color, brightness_pct)`. Set `ModeCapabilities` correctly. The daemon uses `hardware_brightness` and `mode_specific_color` to decide when to dim a mode in software.
   - `set_zone_leds(zone_idx, colors)`. Return early when `colors` is empty. Switch to Direct mode when a hardware mode is active. Split the LEDs into packets. Set the apply bit on the last packet.
4. Before a request-reply query, discard old input reports (see `drain_input` in `asus_aura.rs`).

## 3. Register the Driver

In `crates/argbfy-core/src/drivers/mod.rs`:

1. Add `pub mod <vendor>;`.
2. Add `Box::new(<vendor>::<Vendor>Driver)` to `DriverRegistry::new()`.

Detection, `argbfy drivers`, `argbfy udev`, and the hotplug watcher then use the driver. Then change the number of USB IDs in the test in `mod.rs` and in `README.md`.

## 4. Write Tests

Use `crate::transport::MockHidHandle` to check the exact packet bytes without hardware. Test these items:

- `matches()` accepts the RGB interface and rejects the other interfaces.
- `open()` returns an error when the identification reply is wrong or missing. It sends no write before the check passes.
- `set_all_leds` and `set_zone_leds` use the correct channel numbers and apply bits.
- LEDs split correctly across packet boundaries (for example more than 20 LEDs and more than 255 LEDs).
- The driver goes back to Direct mode after a hardware mode.
- An empty color slice and a zone index out of range do not cause a panic.

Then run `./scripts/check.sh --quick`.
