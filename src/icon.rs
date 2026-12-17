//! Box icons (a client favicon or logo shown before the box title).
//!
//! A chosen image is shrunk to at most `ICON_PX` on its longest side and kept
//! inside the box itself as a base64 PNG, so it travels with the box to every
//! Mac sharing the data folder and never depends on the original file.

use base64::Engine as _;
use eframe::egui;
use std::hash::{Hash, Hasher};
use std::path::Path;

/// Longest side of a stored icon, in pixels (sharp at 2x for an ~20pt slot, even zoomed in).
pub const ICON_PX: u32 = 64;

/// File extensions offered in the "Choose Image" dialog.
pub const ICON_EXTENSIONS: [&str; 9] = [
    "png", "jpg", "jpeg", "ico", "svg", "svgz", "gif", "webp", "bmp",
];

/// Reads an image file and returns it as a small base64 PNG ready to store on a box.
pub fn load_icon_file(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Couldn't read the image: {e}"))?;
    encode_icon(&bytes)
}

/// Decodes any supported image, fits it inside `ICON_PX` and re-encodes it as base64 PNG.
pub fn encode_icon(bytes: &[u8]) -> Result<String, String> {
    let b64 = |png: Vec<u8>| base64::engine::general_purpose::STANDARD.encode(png);
    let Ok(img) = image::load_from_memory(bytes) else {
        // Not a raster image: SVG is the remaining supported format
        return render_svg(bytes).map(b64).ok_or_else(|| {
            "That file isn't a supported image (PNG, JPG, ICO, SVG, GIF, WebP, BMP)".to_string()
        });
    };
    let img = if img.width() > ICON_PX || img.height() > ICON_PX {
        img.resize(ICON_PX, ICON_PX, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let mut png = Vec::new();
    img.to_rgba8()
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| format!("Couldn't save the icon: {e}"))?;
    Ok(b64(png))
}

/// Rasterizes an SVG (plain or gzipped) to a PNG fitted inside `ICON_PX`.
/// Vector art is always drawn at full icon size, whatever its nominal size.
fn render_svg(bytes: &[u8]) -> Option<Vec<u8>> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let longest = size.width().max(size.height());
    if !(longest.is_finite() && longest > 0.0) {
        return None;
    }
    let scale = ICON_PX as f32 / longest;
    let w = ((size.width() * scale).round() as u32).clamp(1, ICON_PX);
    let h = ((size.height() * scale).round() as u32).clamp(1, ICON_PX);
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().ok()
}

fn decode_icon(b64: &str) -> Option<egui::ColorImage> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    if size[0] == 0 || size[1] == 0 {
        return None;
    }
    Some(egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
}

/// GPU texture for a stored icon, decoded once and cached for the session.
/// Returns `None` when the stored data can't be decoded.
pub fn icon_texture(ctx: &egui::Context, b64: &str) -> Option<egui::TextureHandle> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    b64.hash(&mut hasher);
    let key = hasher.finish();
    let id = egui::Id::new(("box_icon_texture", key));

    if let Some(cached) = ctx.data(|d| d.get_temp::<Option<egui::TextureHandle>>(id)) {
        return cached;
    }
    let tex = decode_icon(b64).map(|img| {
        ctx.load_texture(format!("box_icon_{key:x}"), img, egui::TextureOptions::LINEAR)
    });
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}

/// Paints a stored icon fitted inside `slot` (aspect preserved, softly rounded).
/// Returns `false` when there was nothing drawable.
pub fn paint_icon(ui: &egui::Ui, b64: &str, slot: egui::Rect, tint: egui::Color32) -> bool {
    let Some(tex) = icon_texture(ui.ctx(), b64) else {
        return false;
    };
    let size = tex.size_vec2();
    let scale = (slot.width() / size.x).min(slot.height() / size.y);
    let rect = egui::Rect::from_center_size(slot.center(), size * scale);
    egui::Image::new(&tex)
        .corner_radius(egui::CornerRadius::same((rect.width() * 0.2).clamp(1.0, 8.0) as u8))
        .tint(tint)
        .paint_at(ui, rect);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 40, 40, 255]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn large_images_are_shrunk_keeping_aspect() {
        let b64 = encode_icon(&png_bytes(400, 200)).unwrap();
        let img = decode_icon(&b64).unwrap();
        assert_eq!(img.size, [64, 32]);
    }

    #[test]
    fn small_images_are_kept_as_is() {
        let b64 = encode_icon(&png_bytes(16, 16)).unwrap();
        assert_eq!(decode_icon(&b64).unwrap().size, [16, 16]);
    }

    #[test]
    fn svg_is_rendered_at_icon_size() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 8">
            <rect width="16" height="8" fill="#ff0000"/></svg>"##;
        let img = decode_icon(&encode_icon(svg).unwrap()).unwrap();
        assert_eq!(img.size, [64, 32]);
        assert_eq!(img.pixels[0], egui::Color32::from_rgb(255, 0, 0));
    }

    #[test]
    fn non_images_are_rejected() {
        assert!(encode_icon(b"definitely not an image").is_err());
        assert!(decode_icon("%%%").is_none());
    }
}
