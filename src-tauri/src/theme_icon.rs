use std::sync::LazyLock;
use tauri::image::Image;
use tauri::{AppHandle, Manager};

struct BaseIconRgba {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

static BASE_ICON: LazyLock<Option<BaseIconRgba>> = LazyLock::new(|| {
    let bytes = include_bytes!("../icons/128x128.png");
    let img = Image::from_bytes(bytes).ok()?;
    Some(BaseIconRgba {
        width: img.width(),
        height: img.height(),
        rgba: img.rgba().to_vec(),
    })
});

pub fn palette_gradient_colors(color_theme: &str, is_dark: bool) -> ([u8; 3], [u8; 3]) {
    match (color_theme.trim().to_ascii_lowercase().as_str(), is_dark) {
        ("emerald", false) => ([5, 150, 105], [13, 148, 136]),
        ("emerald", true) => ([16, 185, 129], [20, 184, 166]),
        ("violet", false) => ([124, 58, 237], [99, 102, 241]),
        ("violet", true) => ([139, 92, 246], [167, 139, 250]),
        ("amber", false) => ([217, 119, 6], [234, 88, 12]),
        ("amber", true) => ([245, 158, 11], [251, 146, 60]),
        ("rose", false) => ([225, 29, 72], [236, 72, 153]),
        ("rose", true) => ([244, 63, 94], [251, 113, 133]),
        ("slate", false) => ([51, 65, 85], [15, 23, 42]),
        ("slate", true) => ([100, 116, 139], [148, 163, 184]),
        (_, false) => ([37, 99, 235], [99, 102, 241]),
        (_, true) => ([59, 130, 246], [129, 140, 248]),
    }
}

pub fn recolor_icon_rgba(
    src_rgba: &[u8],
    width: u32,
    height: u32,
    c1: [u8; 3],
    c2: [u8; 3],
) -> Vec<u8> {
    let mut out = vec![0u8; src_rgba.len()];
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;

    for y in 0..height {
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            let r = src_rgba[i];
            let g = src_rgba[i + 1];
            let b = src_rgba[i + 2];
            let a = src_rgba[i + 3];
            if a == 0 {
                continue;
            }

            // Preserve the warm yellow sparkle and its anti-aliased edges
            if r > b.saturating_add(12) && r > 150 {
                out[i] = r;
                out[i + 1] = g;
                out[i + 2] = b;
                out[i + 3] = a;
                continue;
            }

            let t = ((x as f32 / w) * 0.5 + (y as f32 / h) * 0.5).clamp(0.0, 1.0);
            let tr = c1[0] as f32 + (c2[0] as f32 - c1[0] as f32) * t;
            let tg = c1[1] as f32 + (c2[1] as f32 - c1[1] as f32) * t;
            let tb = c1[2] as f32 + (c2[2] as f32 - c1[2] as f32) * t;

            // Reference cobalt->indigo gradient in base 128x128.png
            let or = 37.0 + (99.0 - 37.0) * t;
            let ob = 235.0 + (241.0 - 235.0) * t;

            let chroma = ((b as f32 - r as f32) / (ob - or).max(1.0)).clamp(0.0, 1.0);
            let (nr, ng, nb) = if chroma > 0.62 {
                let gloss = ((r as f32 - or) / (255.0 - or).max(1.0)).clamp(0.0, 0.35);
                let shade = (b as f32 / ob.max(1.0)).clamp(0.45, 1.0);
                (
                    tr * shade + (255.0 - tr * shade) * gloss,
                    tg * shade + (255.0 - tg * shade) * gloss,
                    tb * shade + (255.0 - tb * shade) * gloss,
                )
            } else {
                let neutral = 0.3 * r as f32 + 0.59 * g as f32 + 0.11 * b as f32;
                (
                    neutral * (1.0 - chroma) + tr * chroma,
                    neutral * (1.0 - chroma) + tg * chroma,
                    neutral * (1.0 - chroma) + tb * chroma,
                )
            };

            out[i] = nr.round().clamp(0.0, 255.0) as u8;
            out[i + 1] = ng.round().clamp(0.0, 255.0) as u8;
            out[i + 2] = nb.round().clamp(0.0, 255.0) as u8;
            out[i + 3] = a;
        }
    }
    out
}

pub fn build_themed_icon(color_theme: &str, is_dark: bool) -> Option<Image<'static>> {
    let base = BASE_ICON.as_ref()?;
    let (c1, c2) = palette_gradient_colors(color_theme, is_dark);
    let rgba = recolor_icon_rgba(&base.rgba, base.width, base.height, c1, c2);
    Some(Image::new_owned(rgba, base.width, base.height))
}

pub fn apply_app_icon(app: &AppHandle, color_theme: &str, is_dark: bool) {
    let Some(icon) = build_themed_icon(color_theme, is_dark) else {
        return;
    };
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.set_icon(icon.clone());
    }
    if let Some(tray) = app.tray_by_id("main-tray") {
        let _ = tray.set_icon(Some(icon));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_themed_icon_recolors_all_palettes() {
        for palette in ["cobalt", "emerald", "violet", "amber", "rose", "slate"] {
            for dark in [false, true] {
                let img = build_themed_icon(palette, dark).expect("base icon should decode");
                assert_eq!(img.width(), 128);
                assert_eq!(img.height(), 128);
                // Top-left corner of squircle (25, 25) should have full alpha
                let idx = ((25 * 128 + 25) * 4) as usize;
                assert_eq!(img.rgba()[idx + 3], 255);
                // Sparkle pixel (90, 32) should remain warm yellow (R > B)
                let sp = ((32 * 128 + 90) * 4) as usize;
                assert!(img.rgba()[sp] > img.rgba()[sp + 2] + 30);
            }
        }
    }
}
