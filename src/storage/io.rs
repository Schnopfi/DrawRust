use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::model::document::CURRENT_SCHEMA_VERSION;
use crate::model::Document;

fn temp_path_for(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "untitled.draw".into());
    name.push(".tmp");
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(name),
        _ => PathBuf::from(name),
    }
}

/// Atomically writes a `.draw` JSON file by writing to a sibling `.tmp` file,
/// syncing to disk, and renaming over the target path.
pub fn save_atomic(path: &Path, doc: &Document) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Ordner konnte nicht erstellt werden: {e}"))?;
        }
    }

    let tmp_path = temp_path_for(path);
    {
        let file = File::create(&tmp_path)
            .map_err(|e| format!("Temp-Datei konnte nicht erstellt werden: {e}"))?;
        let mut writer = BufWriter::with_capacity(64 * 1024, file);
        serde_json::to_writer(&mut writer, doc)
            .map_err(|e| format!("Serialisierung fehlgeschlagen: {e}"))?;
        writer
            .flush()
            .map_err(|e| format!("Schreiben fehlgeschlagen: {e}"))?;
        writer
            .into_inner()
            .map_err(|e| format!("Schreiben fehlgeschlagen: {e}"))?
            .sync_all()
            .map_err(|e| format!("Sync fehlgeschlagen: {e}"))?;
    }

    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Umbenennen fehlgeschlagen: {e}"));
    }

    Ok(())
}

/// Loads and validates a `.draw` JSON document from disk.
pub fn load_document(path: &Path) -> Result<Document, String> {
    let data = fs::read(path).map_err(|e| format!("Datei konnte nicht gelesen werden: {e}"))?;
    let doc: Document =
        serde_json::from_slice(&data).map_err(|e| format!("Ungültiges .draw-Format: {e}"))?;

    if doc.schema_version > CURRENT_SCHEMA_VERSION {
        return Err(format!(
            "Nicht unterstützte Schema-Version {} (erwartet <= {})",
            doc.schema_version, CURRENT_SCHEMA_VERSION
        ));
    }

    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::document::{BookViewMode, PageLayout};
    use crate::model::{BackgroundStyle, Stroke, StrokePoint};

    #[test]
    fn atomic_save_and_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("drawrust_test_{}", uuid::Uuid::new_v4()));
        let file = dir.join("note.draw");

        let mut doc = Document::new();
        doc.background = BackgroundStyle::Dots;
        doc.layout = PageLayout::FixedA4 {
            page_count: 2,
            view_mode: BookViewMode::Spread,
        };
        let mut stroke = Stroke::new([0.1, 0.2, 0.8, 1.0], 5.0, StrokePoint::new(1.0, 2.0, 0.6));
        stroke.points.push(StrokePoint::new(10.0, 20.0, 0.9));
        doc.strokes.push(stroke);

        save_atomic(&file, &doc).expect("save should succeed");
        assert!(file.exists());
        assert!(!temp_path_for(&file).exists());

        let loaded = load_document(&file).expect("load should succeed");
        assert_eq!(loaded, doc);

        let _ = fs::remove_dir_all(&dir);
    }
}
