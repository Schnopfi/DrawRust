use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use image::imageops::FilterType;
use image::{ImageFormat, RgbaImage};

const MAX_ASSET_DIM: u32 = 4096;

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Returns `<workspace_root>/.assets`. Automatically hidden from `Workspace::refresh()`.
pub fn assets_dir(workspace_root: &Path) -> PathBuf {
    workspace_root.join(".assets")
}

/// Resolves an `asset_id` inside `.assets/`, rejecting path separators or traversal components.
pub fn asset_path(workspace_root: &Path, asset_id: &str) -> Result<PathBuf, String> {
    if asset_id.is_empty()
        || asset_id.contains('/')
        || asset_id.contains('\\')
        || asset_id.contains("..")
        || asset_id.starts_with('.')
    {
        return Err(format!("Ungültige Asset-ID: '{asset_id}'"));
    }
    Ok(assets_dir(workspace_root).join(asset_id))
}

/// Stores an image file (PNG/JPEG/WebP) into `<workspace_root>/.assets/<hash>.png`.
pub fn store_image_file(
    workspace_root: &Path,
    src_path: &Path,
) -> Result<(String, u32, u32), String> {
    let raw = fs::read(src_path).map_err(|e| {
        format!(
            "Bild konnte nicht gelesen werden ({}): {e}",
            src_path.display()
        )
    })?;
    store_image_bytes(workspace_root, &raw)
}

/// Stores raw encoded image bytes (PNG/JPEG/WebP) into `.assets/<hash>.png`, deduplicating by content hash.
pub fn store_image_bytes(
    workspace_root: &Path,
    raw_bytes: &[u8],
) -> Result<(String, u32, u32), String> {
    let decoded = image::load_from_memory(raw_bytes)
        .map_err(|e| format!("Bildformat konnte nicht dekodiert werden: {e}"))?;
    let (w, h) = (decoded.width(), decoded.height());
    if w == 0 || h == 0 {
        return Err("Bild hat ungültige Abmessungen (0 px).".to_string());
    }

    let is_png = raw_bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]);
    if is_png && w <= MAX_ASSET_DIM && h <= MAX_ASSET_DIM {
        let asset_id = write_png_asset(workspace_root, raw_bytes)?;
        return Ok((asset_id, w, h));
    }

    let img = if w > MAX_ASSET_DIM || h > MAX_ASSET_DIM {
        decoded.resize(MAX_ASSET_DIM, MAX_ASSET_DIM, FilterType::Triangle)
    } else {
        decoded
    };
    let (out_w, out_h) = (img.width(), img.height());
    let mut png_bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .map_err(|e| format!("PNG-Kodierung fehlgeschlagen: {e}"))?;
    let asset_id = write_png_asset(workspace_root, &png_bytes)?;
    Ok((asset_id, out_w, out_h))
}

/// Stores an RGBA8 image buffer (e.g. from OS clipboard) into `.assets/<hash>.png`.
pub fn store_rgba_image(
    workspace_root: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(String, u32, u32), String> {
    let Some(buf) = RgbaImage::from_raw(width, height, rgba.to_vec()) else {
        return Err("Zwischenablage-Bild hat ungültige RGBA-Daten.".to_string());
    };
    let dyn_img = image::DynamicImage::ImageRgba8(buf);
    let img = if width > MAX_ASSET_DIM || height > MAX_ASSET_DIM {
        dyn_img.resize(MAX_ASSET_DIM, MAX_ASSET_DIM, FilterType::Triangle)
    } else {
        dyn_img
    };
    let (out_w, out_h) = (img.width(), img.height());
    let mut png_bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .map_err(|e| format!("PNG-Kodierung fehlgeschlagen: {e}"))?;
    let asset_id = write_png_asset(workspace_root, &png_bytes)?;
    Ok((asset_id, out_w, out_h))
}

/// Loads and decodes `<workspace_root>/.assets/<asset_id>` to RGBA8 pixels.
pub fn load_asset_rgba(workspace_root: &Path, asset_id: &str) -> Result<DecodedImage, String> {
    let path = asset_path(workspace_root, asset_id)?;
    let bytes = fs::read(&path).map_err(|e| format!("Bild-Asset fehlt ({asset_id}): {e}"))?;
    let img = image::load_from_memory(&bytes)
        .map_err(|e| format!("Bild-Asset beschädigt ({asset_id}): {e}"))?
        .to_rgba8();
    let (width, height) = img.dimensions();
    Ok(DecodedImage {
        width,
        height,
        rgba: img.into_raw(),
    })
}

fn write_png_asset(workspace_root: &Path, png_bytes: &[u8]) -> Result<String, String> {
    let dir = assets_dir(workspace_root);
    fs::create_dir_all(&dir)
        .map_err(|e| format!(".assets-Ordner konnte nicht erstellt werden: {e}"))?;

    let asset_id = format!("{}.png", content_hash_128_hex(png_bytes));
    let target = dir.join(&asset_id);
    if target.exists() {
        return Ok(asset_id);
    }

    let tmp = dir.join(format!("{asset_id}.tmp"));
    {
        let mut f =
            File::create(&tmp).map_err(|e| format!("Asset-Temp-Datei fehlgeschlagen: {e}"))?;
        f.write_all(png_bytes)
            .map_err(|e| format!("Asset-Schreiben fehlgeschlagen: {e}"))?;
        f.sync_all()
            .map_err(|e| format!("Asset-Sync fehlgeschlagen: {e}"))?;
    }
    if let Err(e) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Asset-Umbenennen fehlgeschlagen: {e}"));
    }
    Ok(asset_id)
}

/// Fast deterministic 128-bit content hash (two independent seeded FNV-1a passes + length mix).
fn content_hash_128_hex(data: &[u8]) -> String {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4 ^ (data.len() as u64).rotate_left(17);
    for (i, &b) in data.iter().enumerate() {
        h1 ^= b as u64;
        h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        h2 ^= (b as u64).wrapping_add(i as u64);
        h2 = h2.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    format!("{h1:016x}{h2:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_dedup_load_and_traversal_guard() {
        let root = std::env::temp_dir().join(format!("drawrust_assets_{}", uuid::Uuid::new_v4()));
        let rgba = vec![
            255u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 128,
        ];

        let (id1, w1, h1) = store_rgba_image(&root, 2, 2, &rgba).expect("store 1");
        let (id2, w2, h2) = store_rgba_image(&root, 2, 2, &rgba).expect("store 2");
        assert_eq!(id1, id2); // deduplicated
        assert_eq!((w1, h1), (2, 2));
        assert_eq!((w2, h2), (2, 2));

        let loaded = load_asset_rgba(&root, &id1).expect("load");
        assert_eq!((loaded.width, loaded.height), (2, 2));
        assert_eq!(loaded.rgba, rgba);

        assert!(asset_path(&root, "../secret.png").is_err());
        assert!(asset_path(&root, "sub/img.png").is_err());
        assert!(asset_path(&root, "").is_err());

        let _ = fs::remove_dir_all(&root);
    }
}
