# Adding New RGB/ARGB Controllers to ARGBfy

This guide walks through adding a new USB HID or networked RGB/ARGB controller to \`argbfy-core\`.

## 1. Capture & Understand the Protocol

Before writing code, identify:
- **USB VID:PID** and **HID interface / usage_page / usage** (via \`lsusb -v\` or \`hidraw\` descriptor inspection). On multi-interface devices like ASUS \`0b05:19af\`, always match \`usage_page\` + \`usage\` so unrelated interfaces are ignored.
- **Report type & length:** Output report (\`handle.write\`) vs Feature report (\`handle.send_feature_report\`), report ID byte \`pkt[0]\`, and fixed packet length (typically 64, 65, 90, or 185 bytes).
- **Color byte order:** RGB, GRB (common on WS2812B/NZXT/Gigabyte), BGR (IT8297 static), or RBG (Lian Li).
- **Direct vs Hardware modes:** Direct mode streams per-LED RGB buffers (chunked per packet with an apply/commit bit on the final packet). Hardware modes execute firmware animations.

## 2. Implement \`HidDriverPlugin\` and \`RgbController\`

Create \`crates/argbfy-core/src/drivers/<vendor>.rs\`:

1. Define \`SUPPORTED: &[SupportedDevice]\` with vendor name, model name, \`vendor_id\`, and \`product_id\`.
2. Implement \`HidDriverPlugin\`:
   - \`descriptor()\` returns a \`DriverDescriptor\` (automatically used by \`argbfy drivers\`, \`argbfy udev\`, and the GUI About tab).
   - \`matches(dev: &HidDeviceInfo)\` filters by VID/PID and, when needed, \`usage_page\`/\`usage\` or \`interface_number\`.
   - \`open(dev, transport)\` opens \`transport.open_path(&dev.path)?\` and returns \`Box<dyn RgbController>\`.
3. Implement \`RgbController\`:
   - \`info()\`, \`zones()\`, \`modes()\`, \`active_mode()\`, \`resize_zone()\`.
   - \`set_mode(mode_idx, color, brightness_pct)\` — accurately set \`ModeCapabilities\` (\`mode_specific_color\`, \`hardware_brightness\`) so the CLI/GUI warn users when a hardware-animated mode cannot be dimmed.
   - \`set_zone_leds(zone_idx, colors)\` — guard \`colors.is_empty()\`, ensure the controller is in Direct mode if transitioning from a hardware effect, chunk LEDs cleanly (handling >255 LED offset overflow if applicable), and send the apply/commit packet.

## 3. Register the Driver

In \`crates/argbfy-core/src/drivers/mod.rs\`:
- Export \`pub mod <vendor>;\`
- Add \`Box::new(<vendor>::<Vendor>Driver)\` inside \`DriverRegistry::new()\`.

This automatically registers the controller for detection, \`argbfy drivers\`, and \`argbfy udev\` rule generation!

## 4. Write Mock Transport Tests

Use \`crate::transport::MockHidHandle\` to verify exact wire bytes without hardware:
- Interface filtering (\`matches()\` accepts the RGB interface and rejects auxiliary interfaces).
- Multi-zone \`set_all_leds\` / \`set_zone_leds\` channel addressing and apply bits.
- Chunking across packet boundaries (e.g., >20 LEDs and >255 LEDs).
- Transition from a hardware mode back to Direct mode.
- Empty \`colors\` slice guard and out-of-range zone error handling.

Run \`cargo test --workspace\` and \`cargo clippy --workspace --all-targets -- -D warnings\`.
