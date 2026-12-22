//! Embedded icon assets and PNG -> RGBA / ARGB32 decoding.

#[cfg(target_os = "linux")]
use ksni::Icon;

#[cfg(target_os = "linux")]
pub const TRAY_PNGS: &[&[u8]] = &[
    include_bytes!("../../../assets/icons/argbfy-tray-16.png"),
    include_bytes!("../../../assets/icons/argbfy-tray-22.png"),
    include_bytes!("../../../assets/icons/argbfy-tray-24.png"),
    include_bytes!("../../../assets/icons/argbfy-tray-32.png"),
    include_bytes!("../../../assets/icons/argbfy-tray-48.png"),
];

pub const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/argbfy-256.png");

/// Decode a PNG into the ARGB32 (network byte order) pixmap format used by StatusNotifierItem.
#[cfg(target_os = "linux")]
pub fn decode_argb32(png_bytes: &[u8]) -> Option<Icon> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let px = &buf[..info.buffer_size()];
    let mut data = Vec::with_capacity((info.width * info.height * 4) as usize);
    match info.color_type {
        png::ColorType::Rgba => {
            for p in px.as_chunks::<4>().0 {
                data.extend_from_slice(&[p[3], p[0], p[1], p[2]]);
            }
        }
        png::ColorType::Rgb => {
            for p in px.as_chunks::<3>().0 {
                data.extend_from_slice(&[255, p[0], p[1], p[2]]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for p in px.as_chunks::<2>().0 {
                data.extend_from_slice(&[p[1], p[0], p[0], p[0]]);
            }
        }
        png::ColorType::Grayscale => {
            for &g in px {
                data.extend_from_slice(&[255, g, g, g]);
            }
        }
        png::ColorType::Indexed => return None,
    }
    Some(Icon {
        width: info.width as i32,
        height: info.height as i32,
        data,
    })
}

#[cfg(target_os = "linux")]
pub fn tray_pixmaps() -> Vec<Icon> {
    static ICONS: std::sync::LazyLock<Vec<Icon>> =
        std::sync::LazyLock::new(|| TRAY_PNGS.iter().filter_map(|p| decode_argb32(p)).collect());
    ICONS.clone()
}

/// RGBA pixels of the 256x256 app icon for the window icon.
pub fn window_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(APP_ICON_PNG));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    Some((buf[..info.buffer_size()].to_vec(), info.width, info.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_icon_decodes_rgba() {
        let (rgba, w, h) = window_icon_rgba().expect("app icon decodes");
        assert_eq!(w, 256);
        assert_eq!(h, 256);
        assert_eq!(rgba.len(), (w * h * 4) as usize);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tray_icons_decode_to_argb32() {
        let icons = tray_pixmaps();
        assert_eq!(icons.len(), TRAY_PNGS.len());
        for ic in icons {
            assert_eq!(ic.data.len(), (ic.width * ic.height * 4) as usize);
            assert!(
                ic.data.as_chunks::<4>().0.iter().any(|p| p[0] > 0),
                "icon has visible pixels"
            );
        }
    }
}
