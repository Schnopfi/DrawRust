use std::borrow::Cow;
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Deserializer};

use crate::model::{CanvasImage, Stroke, StrokeKind, StrokePoint, TextBox, TextFont};
use crate::storage::assets::{store_image_bytes, store_image_file};

const SHAPE_PRESSURE: f32 = 0.72;
const ELLIPSE_SEGMENTS: usize = 48;
const CORNER_ARC_SEGMENTS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExcalidrawImportMode {
    #[default]
    InsertOnCurrentPage,
    NewPage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExcalidrawSizeMode {
    #[default]
    FitWidth,
    Original,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExcalidrawPlacement {
    #[default]
    Interactive,
    Center,
    Top,
}

#[derive(Debug, Clone)]
pub struct ImportedExcalidraw {
    pub strokes: Vec<Stroke>,
    pub text_boxes: Vec<TextBox>,
    pub images: Vec<CanvasImage>,
    pub bounds: Option<([f32; 2], [f32; 2])>,
    pub imported_elements: usize,
    pub imported_images: usize,
    pub missing_images: usize,
    pub skipped_unsupported: usize,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ExcalidrawEmbeddedFile {
    #[serde(rename = "dataURL")]
    data_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ExcalidrawFile {
    #[serde(default)]
    r#type: Option<String>,
    #[serde(default)]
    elements: Vec<ExcalidrawElement>,
    #[serde(default)]
    files: HashMap<String, ExcalidrawEmbeddedFile>,
}

fn default_opacity() -> f32 {
    100.0
}

fn default_stroke_width() -> f32 {
    1.5
}

fn default_font_size() -> f32 {
    20.0
}

fn default_font_family() -> u32 {
    1
}

fn deserialize_optional_nullable<'de, D>(de: D) -> Result<Option<Option<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Some(Option::<String>::deserialize(de)?))
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ExcalidrawElement {
    r#type: String,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    angle: f32,
    stroke_color: String,
    background_color: String,
    fill_style: String,
    #[serde(default = "default_stroke_width")]
    stroke_width: f32,
    stroke_style: String,
    #[serde(default = "default_opacity")]
    opacity: f32,
    is_deleted: bool,
    roundness: Option<serde_json::Value>,
    points: Vec<[f32; 2]>,
    pressures: Vec<f32>,
    start_arrowhead: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_nullable")]
    end_arrowhead: Option<Option<String>>,
    text: String,
    #[serde(default = "default_font_size")]
    font_size: f32,
    #[serde(default = "default_font_family")]
    font_family: u32,
    name: Option<String>,
    file_id: Option<String>,
}

impl Default for ExcalidrawElement {
    fn default() -> Self {
        Self {
            r#type: String::new(),
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            angle: 0.0,
            stroke_color: "#1e1e1e".to_string(),
            background_color: "transparent".to_string(),
            fill_style: "hachure".to_string(),
            stroke_width: default_stroke_width(),
            stroke_style: "solid".to_string(),
            opacity: default_opacity(),
            is_deleted: false,
            roundness: None,
            points: Vec::new(),
            pressures: Vec::new(),
            start_arrowhead: None,
            end_arrowhead: None,
            text: String::new(),
            font_size: default_font_size(),
            font_family: default_font_family(),
            name: None,
            file_id: None,
        }
    }
}

/// Reads and converts an `.excalidraw` / `.md` / `.json` file into DrawRust strokes, text boxes, and images.
/// When `images_dir` is provided (plus the source file's own folder), Obsidian `## Embedded Files` are resolved
/// recursively and stored content-hashed inside `<workspace_root>/.assets/`.
pub fn import_excalidraw_file_with_images(
    path: &Path,
    workspace_root: &Path,
    images_dir: Option<&Path>,
) -> Result<ImportedExcalidraw, String> {
    let raw =
        fs::read_to_string(path).map_err(|e| format!("Datei konnte nicht gelesen werden: {e}"))?;
    let mut search_dirs = Vec::new();
    if let Some(dir) = images_dir {
        if dir.is_dir() {
            search_dirs.push(dir.to_path_buf());
        }
    }
    if let Some(parent) = path.parent() {
        if parent.is_dir() {
            search_dirs.push(parent.to_path_buf());
        }
    }
    parse_excalidraw_inner(&raw, Some(workspace_root), &search_dirs)
}

/// Parses an `.excalidraw` / `.md` / `.json` file for live dialog preview (without writing assets).
pub fn inspect_excalidraw_file(path: &Path, images_dir: Option<&Path>) -> Result<String, String> {
    let raw =
        fs::read_to_string(path).map_err(|e| format!("Datei konnte nicht gelesen werden: {e}"))?;
    let mut search_dirs = Vec::new();
    if let Some(dir) = images_dir {
        if dir.is_dir() {
            search_dirs.push(dir.to_path_buf());
        }
    }
    if let Some(parent) = path.parent() {
        if parent.is_dir() {
            search_dirs.push(parent.to_path_buf());
        }
    }
    let imported = parse_excalidraw_inner(&raw, None, &search_dirs)?;
    let total_images = imported.imported_images + imported.missing_images;
    if imported.strokes.is_empty() && imported.text_boxes.is_empty() && total_images == 0 {
        return Ok("Keine importierbaren Elemente gefunden.".to_string());
    }
    let mut parts = vec![format!(
        "{} Elemente ({} Striche, {} Textfelder)",
        imported.imported_elements,
        imported.strokes.len(),
        imported.text_boxes.len()
    )];
    if total_images > 0 {
        if imported.missing_images == 0 {
            parts.push(format!(
                "{}/{} Bilder gefunden",
                imported.imported_images, total_images
            ));
        } else {
            parts.push(format!(
                "{}/{} Bilder gefunden ({} fehlen)",
                imported.imported_images, total_images, imported.missing_images
            ));
        }
    }
    if imported.skipped_unsupported > 0 {
        parts.push(format!(
            "{} nicht unterstützt",
            imported.skipped_unsupported
        ));
    }
    Ok(parts.join(" · "))
}

/// Opens a native OS directory picker (blocking; always call from a background thread).
pub fn pick_directory_blocking(initial_dir: Option<&Path>) -> Result<Option<PathBuf>, String> {
    #[cfg(target_os = "windows")]
    {
        let init_ps = initial_dir
            .map(|d| {
                let escaped = d.to_string_lossy().replace('\'', "''");
                format!("$d.SelectedPath = '{escaped}';")
            })
            .unwrap_or_default();
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             $d = New-Object System.Windows.Forms.FolderBrowserDialog; \
             $d.Description = 'Bilder-Ordner auswählen'; \
             {init_ps} \
             if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ [Console]::Out.Write($d.SelectedPath) }}"
        );
        let output = Command::new("powershell")
            .args(["-NoProfile", "-Sta", "-Command", &script])
            .output()
            .map_err(|e| format!("Ordnerdialog konnte nicht geöffnet werden: {e}"))?;
        let selected = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if selected.is_empty() {
            Ok(None)
        } else {
            Ok(Some(PathBuf::from(selected)))
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let mut zenity = Command::new("zenity");
        zenity.args([
            "--file-selection",
            "--directory",
            "--title=Bilder-Ordner auswählen",
        ]);
        if let Some(dir) = initial_dir {
            let mut s = dir.to_string_lossy().to_string();
            if !s.ends_with('/') {
                s.push('/');
            }
            zenity.arg(format!("--filename={s}"));
        }

        match zenity.output() {
            Ok(out) => {
                let selected = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if out.status.success() && !selected.is_empty() {
                    Ok(Some(PathBuf::from(selected)))
                } else {
                    Ok(None)
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let mut kdialog = Command::new("kdialog");
                kdialog.arg("--getexistingdirectory");
                kdialog.arg(initial_dir.unwrap_or_else(|| Path::new(".")));
                let out = kdialog
                    .output()
                    .map_err(|ke| format!("Kein Ordnerdialog gefunden (zenity/kdialog): {ke}"))?;
                let selected = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if out.status.success() && !selected.is_empty() {
                    Ok(Some(PathBuf::from(selected)))
                } else {
                    Ok(None)
                }
            }
            Err(e) => Err(format!("Ordnerdialog konnte nicht geöffnet werden: {e}")),
        }
    }
}

/// Opens a native OS file dialog (blocking; always call from a background thread).
pub fn pick_excalidraw_file_blocking(
    initial_dir: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    #[cfg(target_os = "windows")]
    {
        let init_dir_ps = initial_dir
            .map(|d| {
                let escaped = d.to_string_lossy().replace('\'', "''");
                format!("$d.InitialDirectory = '{escaped}';")
            })
            .unwrap_or_default();
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             $d = New-Object System.Windows.Forms.OpenFileDialog; \
             $d.Title = 'Excalidraw-Datei auswählen'; \
             $d.Filter = 'Excalidraw (*.excalidraw;*.md;*.json)|*.excalidraw;*.md;*.json|Alle Dateien (*.*)|*.*'; \
             {init_dir_ps} \
             if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ [Console]::Out.Write($d.FileName) }}"
        );
        let output = Command::new("powershell")
            .args(["-NoProfile", "-Sta", "-Command", &script])
            .output()
            .map_err(|e| format!("Dateidialog konnte nicht geöffnet werden: {e}"))?;
        let selected = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if selected.is_empty() {
            Ok(None)
        } else {
            Ok(Some(PathBuf::from(selected)))
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let mut zenity = Command::new("zenity");
        zenity.args([
            "--file-selection",
            "--title=Excalidraw-Datei auswählen",
            "--file-filter=Excalidraw (*.excalidraw *.md *.json) | *.excalidraw *.md *.json",
            "--file-filter=Alle Dateien | *",
        ]);
        if let Some(dir) = initial_dir {
            let mut s = dir.to_string_lossy().to_string();
            if !s.ends_with('/') {
                s.push('/');
            }
            zenity.arg(format!("--filename={s}"));
        }

        match zenity.output() {
            Ok(out) => {
                let selected = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if out.status.success() && !selected.is_empty() {
                    Ok(Some(PathBuf::from(selected)))
                } else {
                    Ok(None)
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let mut kdialog = Command::new("kdialog");
                kdialog.arg("--getopenfilename");
                kdialog.arg(initial_dir.unwrap_or_else(|| Path::new(".")));
                kdialog.arg("*.excalidraw *.md *.json|Excalidraw-Dateien");
                let out = kdialog
                    .output()
                    .map_err(|ke| format!("Kein Dateidialog gefunden (zenity/kdialog): {ke}"))?;
                let selected = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if out.status.success() && !selected.is_empty() {
                    Ok(Some(PathBuf::from(selected)))
                } else {
                    Ok(None)
                }
            }
            Err(e) => Err(format!("Dateidialog konnte nicht geöffnet werden: {e}")),
        }
    }
}

/// Parses an `.excalidraw` / `.json` or Obsidian Excalidraw `.md` string
/// (supporting both `compressed-json` LZ-String Base64 blocks and plain `json` blocks).
#[cfg(test)]
pub fn parse_excalidraw_str(raw: &str) -> Result<ImportedExcalidraw, String> {
    parse_excalidraw_inner(raw, None, &[])
}

fn parse_excalidraw_inner(
    raw: &str,
    workspace_root: Option<&Path>,
    search_dirs: &[PathBuf],
) -> Result<ImportedExcalidraw, String> {
    let embedded_md = parse_obsidian_embedded_files(raw);
    let json = extract_excalidraw_json(raw)?;
    let file: ExcalidrawFile =
        serde_json::from_str(&json).map_err(|e| format!("Ungültiges Excalidraw-JSON: {e}"))?;

    if let Some(ref t) = file.r#type {
        if t != "excalidraw" {
            return Err(format!(
                "Keine gültige Excalidraw-Datei (type = '{t}', erwartet 'excalidraw')."
            ));
        }
    }

    let has_images = file
        .elements
        .iter()
        .any(|e| !e.is_deleted && e.r#type == "image");
    let image_index = if has_images && !search_dirs.is_empty() {
        build_image_index(search_dirs)
    } else {
        HashMap::new()
    };

    let mut strokes = Vec::new();
    let mut text_boxes = Vec::new();
    let mut images = Vec::new();
    let mut imported_elements = 0usize;
    let mut imported_images = 0usize;
    let mut missing_images = 0usize;
    let mut skipped_unsupported = 0usize;

    // Collect fill strokes separately so they always render beneath outlines.
    let mut fill_strokes = Vec::new();
    let mut outline_strokes = Vec::new();

    for elem in &file.elements {
        if elem.is_deleted {
            continue;
        }
        let stroke_color = parse_css_color(&elem.stroke_color, elem.opacity).unwrap_or([
            0.12,
            0.12,
            0.12,
            (elem.opacity / 100.0).clamp(0.0, 1.0),
        ]);
        let bg_color = parse_css_color(&elem.background_color, elem.opacity);
        let width = shape_width(elem.stroke_width);

        match elem.r#type.as_str() {
            "freedraw" => {
                let fw = freedraw_width(elem.stroke_width);
                if let Some(s) = convert_freedraw(elem, stroke_color, fw) {
                    outline_strokes.push(s);
                    imported_elements += 1;
                }
            }
            "rectangle" => {
                let poly = build_rectangle_polygon(elem);
                if let Some(bg) = bg_color {
                    emit_shape_fill(&poly, bg, &elem.fill_style, width, &mut fill_strokes);
                }
                emit_styled_polyline(
                    &poly,
                    stroke_color,
                    width,
                    &elem.stroke_style,
                    &mut outline_strokes,
                );
                imported_elements += 1;
            }
            "diamond" => {
                let poly = build_diamond_polygon(elem);
                if let Some(bg) = bg_color {
                    emit_shape_fill(&poly, bg, &elem.fill_style, width, &mut fill_strokes);
                }
                emit_styled_polyline(
                    &poly,
                    stroke_color,
                    width,
                    &elem.stroke_style,
                    &mut outline_strokes,
                );
                imported_elements += 1;
            }
            "ellipse" => {
                let poly = build_ellipse_polygon(elem);
                if let Some(bg) = bg_color {
                    emit_shape_fill(&poly, bg, &elem.fill_style, width, &mut fill_strokes);
                }
                emit_styled_polyline(
                    &poly,
                    stroke_color,
                    width,
                    &elem.stroke_style,
                    &mut outline_strokes,
                );
                imported_elements += 1;
            }
            "line" | "arrow" => {
                let Some(pts) = build_line_points(elem) else {
                    continue;
                };
                if elem.r#type == "line" {
                    if let (Some(bg), Some(first), Some(last)) = (bg_color, pts.first(), pts.last())
                    {
                        let dist =
                            ((first[0] - last[0]).powi(2) + (first[1] - last[1]).powi(2)).sqrt();
                        if pts.len() >= 3 && dist <= 2.5 {
                            emit_shape_fill(&pts, bg, &elem.fill_style, width, &mut fill_strokes);
                        }
                    }
                }
                emit_styled_polyline(
                    &pts,
                    stroke_color,
                    width,
                    &elem.stroke_style,
                    &mut outline_strokes,
                );

                if elem.r#type == "arrow" && pts.len() >= 2 {
                    if let Some(ref start_head) = elem.start_arrowhead {
                        emit_arrowhead(
                            pts[1],
                            pts[0],
                            start_head,
                            stroke_color,
                            width,
                            &mut outline_strokes,
                        );
                    }
                    let end_head = match &elem.end_arrowhead {
                        None => Some("arrow"),
                        Some(None) => None,
                        Some(Some(s)) => Some(s.as_str()),
                    };
                    if let Some(head) = end_head {
                        let n = pts.len();
                        emit_arrowhead(
                            pts[n - 2],
                            pts[n - 1],
                            head,
                            stroke_color,
                            width,
                            &mut outline_strokes,
                        );
                    }
                }
                imported_elements += 1;
            }
            "text" => {
                if elem.text.trim().is_empty() {
                    continue;
                }
                let font = match elem.font_family {
                    3 => TextFont::CascadiaCode,
                    _ => TextFont::Sans,
                };
                let mut tb = TextBox::new_with_font(
                    [elem.x, elem.y],
                    stroke_color,
                    elem.font_size.clamp(8.0, 72.0),
                    font,
                );
                tb.text = elem.text.clone();
                tb.width = elem.width.abs().max(60.0);
                text_boxes.push(tb);
                imported_elements += 1;
            }
            "frame" => {
                let poly = build_rectangle_polygon(elem);
                emit_styled_polyline(
                    &poly,
                    [0.52, 0.52, 0.56, 0.85],
                    1.5,
                    "solid",
                    &mut outline_strokes,
                );
                if let Some(ref name) = elem.name {
                    if !name.trim().is_empty() {
                        let mut tb = TextBox::new_with_font(
                            [elem.x, elem.y - 22.0],
                            [0.42, 0.42, 0.46, 1.0],
                            14.0,
                            TextFont::Sans,
                        );
                        tb.text = name.trim().to_string();
                        tb.width = elem.width.abs().max(120.0);
                        text_boxes.push(tb);
                    }
                }
                imported_elements += 1;
            }
            "image" => {
                let mut resolved = false;
                if let Some(ref fid) = elem.file_id {
                    // 1. Inline base64 dataURL in standard `.excalidraw` files
                    if let Some(data_url) = file.files.get(fid).and_then(|f| f.data_url.as_deref())
                    {
                        if let Some(bytes) = decode_base64_data_url(data_url) {
                            if let Some(ws) = workspace_root {
                                if let Ok((asset_id, _, _)) = store_image_bytes(ws, &bytes) {
                                    let mut img = CanvasImage::new(
                                        asset_id,
                                        [elem.x, elem.y],
                                        [elem.width.abs().max(16.0), elem.height.abs().max(16.0)],
                                    );
                                    img.opacity = (elem.opacity / 100.0).clamp(0.05, 1.0);
                                    images.push(img);
                                    resolved = true;
                                }
                            } else {
                                resolved = true;
                            }
                        }
                    }

                    // 2. Obsidian `## Embedded Files` lookup (`fileId: [[filename.png]]`)
                    if !resolved {
                        if let Some(target_name) = embedded_md.get(fid) {
                            if let Some(found_path) =
                                resolve_image_path(target_name, search_dirs, &image_index)
                            {
                                if let Some(ws) = workspace_root {
                                    if let Ok((asset_id, _, _)) = store_image_file(ws, &found_path)
                                    {
                                        let mut img = CanvasImage::new(
                                            asset_id,
                                            [elem.x, elem.y],
                                            [
                                                elem.width.abs().max(16.0),
                                                elem.height.abs().max(16.0),
                                            ],
                                        );
                                        img.opacity = (elem.opacity / 100.0).clamp(0.05, 1.0);
                                        images.push(img);
                                        resolved = true;
                                    }
                                } else {
                                    resolved = true;
                                }
                            }
                        }
                    }
                }
                if resolved {
                    imported_images += 1;
                    imported_elements += 1;
                } else {
                    missing_images += 1;
                }
            }
            _ => {
                skipped_unsupported += 1;
            }
        }
    }

    strokes.extend(fill_strokes);
    strokes.extend(outline_strokes);

    let bounds = compute_bounds(&strokes, &text_boxes, &images);
    Ok(ImportedExcalidraw {
        strokes,
        text_boxes,
        images,
        bounds,
        imported_elements,
        imported_images,
        missing_images,
        skipped_unsupported,
    })
}

fn parse_obsidian_embedded_files(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut in_section = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix("## ") {
            in_section = heading.trim().eq_ignore_ascii_case("Embedded Files");
            continue;
        }
        if !in_section {
            continue;
        }
        if trimmed == "%%" {
            break;
        }
        if let Some((id_part, rest)) = trimmed.split_once(':') {
            let fid = id_part.trim();
            let val = rest.trim();
            if fid.is_empty() || val.is_empty() {
                continue;
            }
            let target =
                if let Some(inner) = val.strip_prefix("[[").and_then(|s| s.strip_suffix("]]")) {
                    inner.split('|').next().unwrap_or(inner).trim()
                } else {
                    val
                };
            if !target.is_empty() {
                map.insert(fid.to_owned(), target.to_owned());
            }
        }
    }
    map
}

const MAX_INDEX_DIRS: usize = 2_000;
const MAX_INDEX_FILES: usize = 50_000;

fn build_image_index(dirs: &[PathBuf]) -> HashMap<String, PathBuf> {
    let mut index = HashMap::new();
    let mut scanned_dirs = 0usize;
    for dir in dirs {
        index_dir_recursive(dir, 0, &mut scanned_dirs, &mut index);
        if scanned_dirs >= MAX_INDEX_DIRS || index.len() >= MAX_INDEX_FILES {
            break;
        }
    }
    index
}

fn index_dir_recursive(
    dir: &Path,
    depth: usize,
    scanned_dirs: &mut usize,
    index: &mut HashMap<String, PathBuf>,
) {
    if depth > 12 || *scanned_dirs >= MAX_INDEX_DIRS || index.len() >= MAX_INDEX_FILES {
        return;
    }
    *scanned_dirs += 1;
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *scanned_dirs >= MAX_INDEX_DIRS || index.len() >= MAX_INDEX_FILES {
            return;
        }
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            index_dir_recursive(&path, depth + 1, scanned_dirs, index);
        } else {
            let key = name.to_ascii_lowercase();
            index.entry(key).or_insert(path);
        }
    }
}

fn resolve_image_path(
    target: &str,
    search_dirs: &[PathBuf],
    index: &HashMap<String, PathBuf>,
) -> Option<PathBuf> {
    let direct = Path::new(target);
    if direct.is_absolute() && direct.is_file() {
        return Some(direct.to_path_buf());
    }
    for dir in search_dirs {
        let candidate = dir.join(target);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let filename = direct.file_name()?.to_str()?.to_ascii_lowercase();
    index.get(&filename).cloned()
}

fn decode_base64_data_url(data_url: &str) -> Option<Vec<u8>> {
    let (_, b64_part) = data_url.split_once(";base64,")?;
    let mut out = Vec::with_capacity(b64_part.len() * 3 / 4);
    let mut buf = [0u8; 4];
    let mut n = 0usize;
    for &byte in b64_part.as_bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            buf[n] = 64;
            n += 1;
        } else if byte < 128 && BASE64_REV_LUT[byte as usize] != 0xFF {
            buf[n] = BASE64_REV_LUT[byte as usize];
            n += 1;
        } else {
            return None;
        }
        if n == 4 {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            if buf[2] < 64 {
                out.push((buf[1] << 4) | (buf[2] >> 2));
            }
            if buf[3] < 64 {
                out.push((buf[2] << 6) | buf[3]);
            }
            n = 0;
        }
    }
    Some(out)
}

fn freedraw_width(stroke_width: f32) -> f32 {
    (stroke_width.max(0.25) * 4.5).clamp(2.2, 28.0)
}

fn shape_width(stroke_width: f32) -> f32 {
    (stroke_width.max(0.5) * 1.8).clamp(1.4, 24.0)
}

fn extract_excalidraw_json(raw: &str) -> Result<Cow<'_, str>, String> {
    let trimmed = raw.trim_start_matches('\u{FEFF}').trim_start();
    if trimmed.starts_with('{') {
        return Ok(Cow::Borrowed(trimmed));
    }

    if let Some(compressed) = find_fenced_block(trimmed, "compressed-json") {
        let b64: String = compressed
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        if b64.is_empty() {
            return Err("Der ```compressed-json```-Block ist leer.".to_string());
        }
        let json = lz_decompress_from_base64(&b64)?;
        return Ok(Cow::Owned(json));
    }

    if let Some(plain_json) = find_fenced_block(trimmed, "json") {
        return Ok(Cow::Borrowed(plain_json.trim()));
    }

    Err("Kein Excalidraw-JSON oder ```compressed-json```-Block in der Datei gefunden.".to_string())
}

fn find_fenced_block<'a>(text: &'a str, lang: &str) -> Option<&'a str> {
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        let line_end = offset + line.len();
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("```") {
            if rest.trim().eq_ignore_ascii_case(lang) {
                let body = &text[line_end..];
                let mut body_offset = 0usize;
                for inner in body.split_inclusive('\n') {
                    if inner.trim().starts_with("```") {
                        return Some(&body[..body_offset]);
                    }
                    body_offset += inner.len();
                }
                return Some(body);
            }
        }
        offset = line_end;
    }
    None
}

const BASE64_REV_LUT: [u8; 128] = {
    let mut lut = [0xFFu8; 128];
    let key = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=";
    let mut i = 0;
    while i < key.len() {
        lut[key[i] as usize] = i as u8;
        i += 1;
    }
    lut
};

/// Pure-Rust implementation of JS `lz-string`'s `decompressFromBase64`,
/// using a single UTF-16 arena to avoid per-dictionary-entry heap allocations.
fn lz_decompress_from_base64(input: &str) -> Result<String, String> {
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Ok(String::new());
    }

    struct BitReader<'a> {
        bytes: &'a [u8],
        data_val: u32,
        data_pos: u32,
        data_idx: usize,
    }

    impl<'a> BitReader<'a> {
        fn next_val(bytes: &[u8], idx: usize) -> Result<u32, String> {
            let &b = bytes
                .get(idx)
                .ok_or_else(|| "Komprimierte Excalidraw-Daten sind abgeschnitten.".to_string())?;
            let v = if b < 128 {
                BASE64_REV_LUT[b as usize]
            } else {
                0xFF
            };
            if v == 0xFF {
                return Err(
                    "Ungültiges Base64-Zeichen in komprimierten Excalidraw-Daten.".to_string(),
                );
            }
            Ok(v as u32)
        }

        fn new(bytes: &'a [u8]) -> Result<Self, String> {
            let data_val = Self::next_val(bytes, 0)?;
            Ok(Self {
                bytes,
                data_val,
                data_pos: 32,
                data_idx: 1,
            })
        }

        fn read_bits(&mut self, n_bits: u32) -> Result<u32, String> {
            let mut bits = 0u32;
            let max_power = 1u32 << n_bits;
            let mut power = 1u32;
            while power != max_power {
                let resb = self.data_val & self.data_pos;
                self.data_pos >>= 1;
                if self.data_pos == 0 {
                    self.data_pos = 32;
                    self.data_val = Self::next_val(self.bytes, self.data_idx)?;
                    self.data_idx += 1;
                }
                if resb > 0 {
                    bits |= power;
                }
                power <<= 1;
            }
            Ok(bits)
        }
    }

    let mut reader = BitReader::new(bytes)?;

    // Entries 0, 1, 2 are reserved control codes; actual strings start at index 3.
    let mut dict: Vec<(usize, usize)> = Vec::with_capacity(4096);
    dict.push((0, 0));
    dict.push((0, 0));
    dict.push((0, 0));
    let mut arena: Vec<u16> = Vec::with_capacity(input.len() * 4);
    let mut out: Vec<u16> = Vec::with_capacity(input.len() * 4);

    let first_code = match reader.read_bits(2)? {
        0 => reader.read_bits(8)? as u16,
        1 => reader.read_bits(16)? as u16,
        2 => return Ok(String::new()),
        _ => return Err("Ungültiger LZ-String-Header.".to_string()),
    };

    let first_start = arena.len();
    arena.push(first_code);
    dict.push((first_start, 1));
    out.push(first_code);

    let mut w_start = first_start;
    let mut w_len = 1usize;
    let mut enlarge_in: usize = 4;
    let mut dict_size: usize = 4;
    let mut num_bits: u32 = 3;

    loop {
        if reader.data_idx > bytes.len() {
            return Ok(String::new());
        }
        let mut c = reader.read_bits(num_bits)? as usize;
        match c {
            0 => {
                let ch = reader.read_bits(8)? as u16;
                let s = arena.len();
                arena.push(ch);
                dict.push((s, 1));
                c = dict_size;
                dict_size += 1;
                enlarge_in -= 1;
            }
            1 => {
                let ch = reader.read_bits(16)? as u16;
                let s = arena.len();
                arena.push(ch);
                dict.push((s, 1));
                c = dict_size;
                dict_size += 1;
                enlarge_in -= 1;
            }
            2 => break,
            _ => {}
        }

        if enlarge_in == 0 {
            enlarge_in = 1usize << num_bits;
            num_bits += 1;
        }

        let (e_start, e_len) = if c < dict.len() {
            dict[c]
        } else if c == dict_size {
            let s = arena.len();
            let first_ch = arena[w_start];
            arena.extend_from_within(w_start..w_start + w_len);
            arena.push(first_ch);
            (s, w_len + 1)
        } else {
            return Err("Beschädigter LZ-String-Datenstrom.".to_string());
        };

        out.extend_from_slice(&arena[e_start..e_start + e_len]);

        let new_s = arena.len();
        let entry_first_ch = arena[e_start];
        arena.extend_from_within(w_start..w_start + w_len);
        arena.push(entry_first_ch);
        dict.push((new_s, w_len + 1));
        dict_size += 1;
        enlarge_in -= 1;

        w_start = e_start;
        w_len = e_len;

        if enlarge_in == 0 {
            enlarge_in = 1usize << num_bits;
            num_bits += 1;
        }
    }

    Ok(String::from_utf16_lossy(&out))
}

fn rotate_pt(pt: [f32; 2], center: [f32; 2], angle: f32) -> [f32; 2] {
    if angle.abs() < 1e-5 {
        return pt;
    }
    let dx = pt[0] - center[0];
    let dy = pt[1] - center[1];
    let (sa, ca) = angle.sin_cos();
    [center[0] + dx * ca - dy * sa, center[1] + dx * sa + dy * ca]
}

fn points_center(pts: &[[f32; 2]]) -> [f32; 2] {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for p in pts {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    if !min_x.is_finite() {
        return [0.0, 0.0];
    }
    [(min_x + max_x) * 0.5, (min_y + max_y) * 0.5]
}

fn convert_freedraw(elem: &ExcalidrawElement, color: [f32; 4], width: f32) -> Option<Stroke> {
    if elem.points.is_empty() {
        return None;
    }
    let translated: Vec<[f32; 2]> = elem
        .points
        .iter()
        .map(|p| [elem.x + p[0], elem.y + p[1]])
        .collect();
    let center = points_center(&translated);
    let kind = if color[3] < 0.90 {
        StrokeKind::Highlighter
    } else {
        StrokeKind::Pen
    };
    let has_pressures = elem.pressures.len() == elem.points.len();
    let p0_raw = rotated_if(translated[0], center, elem.angle);
    let p0_press = if has_pressures {
        elem.pressures[0].clamp(0.1, 1.0)
    } else {
        SHAPE_PRESSURE
    };
    let mut stroke = Stroke::new_with_kind(
        kind,
        color,
        width,
        StrokePoint::new(p0_raw[0], p0_raw[1], p0_press),
    );
    let last_idx = translated.len() - 1;
    let min_step_sq = 0.75_f32 * 0.75_f32;
    let mut last_kept = p0_raw;
    for (i, &pt) in translated.iter().enumerate().skip(1) {
        let r = rotated_if(pt, center, elem.angle);
        if i != last_idx {
            let dx = r[0] - last_kept[0];
            let dy = r[1] - last_kept[1];
            if dx * dx + dy * dy < min_step_sq {
                continue;
            }
        }
        let pr = if has_pressures {
            elem.pressures[i].clamp(0.1, 1.0)
        } else {
            SHAPE_PRESSURE
        };
        stroke.points.push(StrokePoint::new(r[0], r[1], pr));
        last_kept = r;
    }
    Some(stroke)
}

fn rotated_if(pt: [f32; 2], center: [f32; 2], angle: f32) -> [f32; 2] {
    rotate_pt(pt, center, angle)
}

fn build_rectangle_polygon(elem: &ExcalidrawElement) -> Vec<[f32; 2]> {
    let x0 = elem.x.min(elem.x + elem.width);
    let x1 = elem.x.max(elem.x + elem.width);
    let y0 = elem.y.min(elem.y + elem.height);
    let y1 = elem.y.max(elem.y + elem.height);
    let w = x1 - x0;
    let h = y1 - y0;
    let center = [(x0 + x1) * 0.5, (y0 + y1) * 0.5];

    let mut pts = if elem.roundness.is_some() && w > 8.0 && h > 8.0 {
        let r = (w.min(h) * 0.12).min(24.0);
        let mut out = Vec::with_capacity((CORNER_ARC_SEGMENTS + 1) * 4 + 1);
        let corners = [
            ([x1 - r, y0 + r], -FRAC_PI_2, 0.0),
            ([x1 - r, y1 - r], 0.0, FRAC_PI_2),
            ([x0 + r, y1 - r], FRAC_PI_2, PI),
            ([x0 + r, y0 + r], PI, PI + FRAC_PI_2),
        ];
        for (cc, a0, a1) in corners {
            for i in 0..=CORNER_ARC_SEGMENTS {
                let t = i as f32 / CORNER_ARC_SEGMENTS as f32;
                let a = a0 + (a1 - a0) * t;
                out.push([cc[0] + a.cos() * r, cc[1] + a.sin() * r]);
            }
        }
        if let Some(&first) = out.first() {
            out.push(first);
        }
        out
    } else {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]]
    };

    for p in &mut pts {
        *p = rotate_pt(*p, center, elem.angle);
    }
    pts
}

fn build_diamond_polygon(elem: &ExcalidrawElement) -> Vec<[f32; 2]> {
    let x0 = elem.x.min(elem.x + elem.width);
    let x1 = elem.x.max(elem.x + elem.width);
    let y0 = elem.y.min(elem.y + elem.height);
    let y1 = elem.y.max(elem.y + elem.height);
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let center = [cx, cy];

    vec![[cx, y0], [x1, cy], [cx, y1], [x0, cy], [cx, y0]]
        .into_iter()
        .map(|p| rotate_pt(p, center, elem.angle))
        .collect()
}

fn build_ellipse_polygon(elem: &ExcalidrawElement) -> Vec<[f32; 2]> {
    let cx = elem.x + elem.width * 0.5;
    let cy = elem.y + elem.height * 0.5;
    let rx = (elem.width * 0.5).abs();
    let ry = (elem.height * 0.5).abs();
    let center = [cx, cy];

    (0..=ELLIPSE_SEGMENTS)
        .map(|i| {
            let a = (i as f32 / ELLIPSE_SEGMENTS as f32) * TAU;
            rotate_pt([cx + a.cos() * rx, cy + a.sin() * ry], center, elem.angle)
        })
        .collect()
}

fn build_line_points(elem: &ExcalidrawElement) -> Option<Vec<[f32; 2]>> {
    if elem.points.len() < 2 {
        return None;
    }
    let translated: Vec<[f32; 2]> = elem
        .points
        .iter()
        .map(|p| [elem.x + p[0], elem.y + p[1]])
        .collect();
    let center = points_center(&translated);

    let smoothed = if elem.roundness.is_some() && translated.len() >= 3 {
        smooth_quadratic_polyline(&translated, 6)
    } else {
        translated
    };

    Some(
        smoothed
            .into_iter()
            .map(|p| rotate_pt(p, center, elem.angle))
            .collect(),
    )
}

fn smooth_quadratic_polyline(pts: &[[f32; 2]], steps_per_seg: usize) -> Vec<[f32; 2]> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut out = vec![pts[0]];
    for i in 1..(pts.len() - 1) {
        let p0 = if i == 1 {
            pts[0]
        } else {
            [
                (pts[i - 1][0] + pts[i][0]) * 0.5,
                (pts[i - 1][1] + pts[i][1]) * 0.5,
            ]
        };
        let p1 = pts[i];
        let p2 = if i + 1 == pts.len() - 1 {
            pts[i + 1]
        } else {
            [
                (pts[i][0] + pts[i + 1][0]) * 0.5,
                (pts[i][1] + pts[i + 1][1]) * 0.5,
            ]
        };
        for s in 1..=steps_per_seg {
            let t = s as f32 / steps_per_seg as f32;
            let u = 1.0 - t;
            out.push([
                u * u * p0[0] + 2.0 * u * t * p1[0] + t * t * p2[0],
                u * u * p0[1] + 2.0 * u * t * p1[1] + t * t * p2[1],
            ]);
        }
    }
    out
}

fn make_stroke(pts: &[[f32; 2]], color: [f32; 4], width: f32, kind: StrokeKind) -> Option<Stroke> {
    let first = *pts.first()?;
    let mut s = Stroke::new_with_kind(
        kind,
        color,
        width,
        StrokePoint::new(first[0], first[1], SHAPE_PRESSURE),
    );
    for p in &pts[1..] {
        s.points.push(StrokePoint::new(p[0], p[1], SHAPE_PRESSURE));
    }
    Some(s)
}

fn emit_styled_polyline(
    pts: &[[f32; 2]],
    color: [f32; 4],
    width: f32,
    style: &str,
    out: &mut Vec<Stroke>,
) {
    if pts.is_empty() {
        return;
    }
    let kind = if color[3] < 0.90 {
        StrokeKind::Highlighter
    } else {
        StrokeKind::Pen
    };

    match style {
        "dashed" => {
            let dash_len = (width * 4.2).max(10.0);
            let gap_len = (width * 3.0).max(7.0);
            emit_dashed_segments(pts, dash_len, gap_len, color, width, kind, out);
        }
        "dotted" => {
            let step = (width * 2.6).max(6.0);
            emit_dotted_points(pts, step, color, width, kind, out);
        }
        _ => {
            if let Some(s) = make_stroke(pts, color, width, kind) {
                out.push(s);
            }
        }
    }
}

fn emit_dashed_segments(
    pts: &[[f32; 2]],
    dash_len: f32,
    gap_len: f32,
    color: [f32; 4],
    width: f32,
    kind: StrokeKind,
    out: &mut Vec<Stroke>,
) {
    let mut drawing = true;
    let mut remaining = dash_len;
    let mut cur_dash: Vec<[f32; 2]> = Vec::new();

    for pair in pts.windows(2) {
        let mut a = pair[0];
        let b = pair[1];
        let mut dx = b[0] - a[0];
        let mut dy = b[1] - a[1];
        let mut seg_len = (dx * dx + dy * dy).sqrt();
        if seg_len < 1e-4 {
            continue;
        }
        dx /= seg_len;
        dy /= seg_len;

        while seg_len > 1e-4 {
            if drawing && cur_dash.is_empty() {
                cur_dash.push(a);
            }
            if seg_len >= remaining {
                let next = [a[0] + dx * remaining, a[1] + dy * remaining];
                if drawing {
                    cur_dash.push(next);
                    if let Some(s) = make_stroke(&cur_dash, color, width, kind) {
                        out.push(s);
                    }
                    cur_dash.clear();
                    drawing = false;
                    seg_len -= remaining;
                    remaining = gap_len;
                } else {
                    drawing = true;
                    seg_len -= remaining;
                    remaining = dash_len;
                }
                a = next;
            } else {
                if drawing {
                    cur_dash.push(b);
                }
                remaining -= seg_len;
                seg_len = 0.0;
            }
        }
    }
    if drawing && cur_dash.len() >= 2 {
        if let Some(s) = make_stroke(&cur_dash, color, width, kind) {
            out.push(s);
        }
    }
}

fn emit_dotted_points(
    pts: &[[f32; 2]],
    step: f32,
    color: [f32; 4],
    width: f32,
    kind: StrokeKind,
    out: &mut Vec<Stroke>,
) {
    let mut accum = 0.0_f32;
    out.push(Stroke::new_with_kind(
        kind,
        color,
        width,
        StrokePoint::new(pts[0][0], pts[0][1], SHAPE_PRESSURE),
    ));
    for pair in pts.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-4 {
            continue;
        }
        let mut d = step - accum;
        while d <= len {
            let t = d / len;
            out.push(Stroke::new_with_kind(
                kind,
                color,
                width,
                StrokePoint::new(a[0] + dx * t, a[1] + dy * t, SHAPE_PRESSURE),
            ));
            d += step;
        }
        accum = (accum + len) % step;
    }
}

fn emit_arrowhead(
    from: [f32; 2],
    tip: [f32; 2],
    head_type: &str,
    color: [f32; 4],
    width: f32,
    out: &mut Vec<Stroke>,
) {
    let dx = tip[0] - from[0];
    let dy = tip[1] - from[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len < 2.0 {
        return;
    }
    let kind = if color[3] < 0.90 {
        StrokeKind::Highlighter
    } else {
        StrokeKind::Pen
    };
    let size = (width * 5.0).clamp(12.0, 28.0).min(len * 0.65);
    let back_angle = (-dy).atan2(-dx);

    match head_type {
        "arrow" => {
            let spread = 28.0_f32.to_radians();
            let left = [
                tip[0] + (back_angle + spread).cos() * size,
                tip[1] + (back_angle + spread).sin() * size,
            ];
            let right = [
                tip[0] + (back_angle - spread).cos() * size,
                tip[1] + (back_angle - spread).sin() * size,
            ];
            if let Some(s) = make_stroke(&[left, tip, right], color, width, kind) {
                out.push(s);
            }
        }
        "triangle" | "triangle_outline" => {
            let spread = 25.0_f32.to_radians();
            let left = [
                tip[0] + (back_angle + spread).cos() * size,
                tip[1] + (back_angle + spread).sin() * size,
            ];
            let right = [
                tip[0] + (back_angle - spread).cos() * size,
                tip[1] + (back_angle - spread).sin() * size,
            ];
            if let Some(s) = make_stroke(&[left, tip, right, left], color, width, kind) {
                out.push(s);
            }
        }
        "bar" => {
            let perp = back_angle + FRAC_PI_2;
            let half = size * 0.45;
            let p1 = [tip[0] + perp.cos() * half, tip[1] + perp.sin() * half];
            let p2 = [tip[0] - perp.cos() * half, tip[1] - perp.sin() * half];
            if let Some(s) = make_stroke(&[p1, p2], color, width, kind) {
                out.push(s);
            }
        }
        "dot" => {
            let r = (size * 0.25).max(3.5);
            let pts: Vec<[f32; 2]> = (0..=16)
                .map(|i| {
                    let a = (i as f32 / 16.0) * TAU;
                    [tip[0] + a.cos() * r, tip[1] + a.sin() * r]
                })
                .collect();
            if let Some(s) = make_stroke(&pts, color, width, kind) {
                out.push(s);
            }
        }
        "diamond" => {
            let half_l = size * 0.55;
            let half_w = size * 0.32;
            let dir = [back_angle.cos(), back_angle.sin()];
            let perp = [-dir[1], dir[0]];
            let mid = [tip[0] + dir[0] * half_l, tip[1] + dir[1] * half_l];
            let back = [
                tip[0] + dir[0] * half_l * 2.0,
                tip[1] + dir[1] * half_l * 2.0,
            ];
            let left = [mid[0] + perp[0] * half_w, mid[1] + perp[1] * half_w];
            let right = [mid[0] - perp[0] * half_w, mid[1] - perp[1] * half_w];
            if let Some(s) = make_stroke(&[tip, left, back, right, tip], color, width, kind) {
                out.push(s);
            }
        }
        _ => {}
    }
}

fn emit_shape_fill(
    polygon: &[[f32; 2]],
    bg_color: [f32; 4],
    fill_style: &str,
    stroke_width: f32,
    out: &mut Vec<Stroke>,
) {
    if polygon.len() < 3 {
        return;
    }
    match fill_style {
        "solid" => {
            let fill_col = [
                bg_color[0],
                bg_color[1],
                bg_color[2],
                (bg_color[3] * 0.38).min(0.42),
            ];
            emit_hatch_angle(polygon, 0.0, 5.5, 8.0, fill_col, out);
        }
        "cross-hatch" => {
            let line_w = (stroke_width * 0.7).clamp(1.2, 4.0);
            let fill_col = [
                bg_color[0],
                bg_color[1],
                bg_color[2],
                (bg_color[3] * 0.55).min(0.65),
            ];
            emit_hatch_angle(polygon, -45.0_f32.to_radians(), 10.0, line_w, fill_col, out);
            emit_hatch_angle(polygon, 45.0_f32.to_radians(), 10.0, line_w, fill_col, out);
        }
        _ => {
            // Default Excalidraw "hachure"
            let line_w = (stroke_width * 0.7).clamp(1.2, 4.0);
            let fill_col = [
                bg_color[0],
                bg_color[1],
                bg_color[2],
                (bg_color[3] * 0.6).min(0.7),
            ];
            emit_hatch_angle(polygon, -45.0_f32.to_radians(), 9.0, line_w, fill_col, out);
        }
    }
}

fn emit_hatch_angle(
    polygon: &[[f32; 2]],
    angle: f32,
    spacing: f32,
    line_width: f32,
    color: [f32; 4],
    out: &mut Vec<Stroke>,
) {
    let (sa, ca) = angle.sin_cos();
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut rot_poly = Vec::with_capacity(polygon.len());
    for p in polygon {
        let rx = p[0] * ca + p[1] * sa;
        let ry = -p[0] * sa + p[1] * ca;
        min_y = min_y.min(ry);
        max_y = max_y.max(ry);
        rot_poly.push([rx, ry]);
    }
    if max_y - min_y < spacing * 0.5 {
        return;
    }

    let mut y = min_y + spacing * 0.5;
    let mut count = 0usize;
    let mut xs = Vec::with_capacity(8);
    while y < max_y && count < 400 {
        xs.clear();
        for pair in rot_poly.windows(2) {
            let a = pair[0];
            let b = pair[1];
            if (a[1] <= y && b[1] > y) || (b[1] <= y && a[1] > y) {
                let t = (y - a[1]) / (b[1] - a[1]);
                xs.push(a[0] + t * (b[0] - a[0]));
            }
        }
        xs.sort_by(f32::total_cmp);
        for seg in xs.as_chunks::<2>().0 {
            let x0 = seg[0];
            let x1 = seg[1];
            if x1 - x0 < 2.0 {
                continue;
            }
            let p0 = [x0 * ca - y * sa, x0 * sa + y * ca];
            let p1 = [x1 * ca - y * sa, x1 * sa + y * ca];
            if let Some(s) = make_stroke(&[p0, p1], color, line_width, StrokeKind::Highlighter) {
                out.push(s);
            }
        }
        y += spacing;
        count += 1;
    }
}

fn compute_bounds(
    strokes: &[Stroke],
    text_boxes: &[TextBox],
    images: &[CanvasImage],
) -> Option<([f32; 2], [f32; 2])> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut found = false;

    for s in strokes {
        if let Some((smin, smax)) = s.bounds() {
            min_x = min_x.min(smin[0]);
            min_y = min_y.min(smin[1]);
            max_x = max_x.max(smax[0]);
            max_y = max_y.max(smax[1]);
            found = true;
        }
    }
    for tb in text_boxes {
        let (tmin, tmax) = tb.estimated_bounds();
        min_x = min_x.min(tmin[0]);
        min_y = min_y.min(tmin[1]);
        max_x = max_x.max(tmax[0]);
        max_y = max_y.max(tmax[1]);
        found = true;
    }
    for img in images {
        let (imin, imax) = img.bounds();
        min_x = min_x.min(imin[0]);
        min_y = min_y.min(imin[1]);
        max_x = max_x.max(imax[0]);
        max_y = max_y.max(imax[1]);
        found = true;
    }
    if found {
        Some(([min_x, min_y], [max_x, max_y]))
    } else {
        None
    }
}

fn parse_css_color(raw: &str, opacity_pct: f32) -> Option<[f32; 4]> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() || s == "transparent" || s == "none" {
        return None;
    }
    let op = (opacity_pct / 100.0).clamp(0.0, 1.0);
    if op <= 0.001 {
        return None;
    }

    let rgba = if let Some(hex) = s.strip_prefix('#') {
        match hex.len() {
            3 => {
                let r = parse_hex_nibble(hex.as_bytes()[0])? as f32 / 15.0;
                let g = parse_hex_nibble(hex.as_bytes()[1])? as f32 / 15.0;
                let b = parse_hex_nibble(hex.as_bytes()[2])? as f32 / 15.0;
                [r, g, b, 1.0]
            }
            4 => {
                let r = parse_hex_nibble(hex.as_bytes()[0])? as f32 / 15.0;
                let g = parse_hex_nibble(hex.as_bytes()[1])? as f32 / 15.0;
                let b = parse_hex_nibble(hex.as_bytes()[2])? as f32 / 15.0;
                let a = parse_hex_nibble(hex.as_bytes()[3])? as f32 / 15.0;
                [r, g, b, a]
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()? as f32 / 255.0;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()? as f32 / 255.0;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()? as f32 / 255.0;
                [r, g, b, 1.0]
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()? as f32 / 255.0;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()? as f32 / 255.0;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()? as f32 / 255.0;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()? as f32 / 255.0;
                [r, g, b, a]
            }
            _ => return None,
        }
    } else {
        match s.as_str() {
            "black" => [0.0, 0.0, 0.0, 1.0],
            "white" => [1.0, 1.0, 1.0, 1.0],
            "red" => [0.85, 0.15, 0.15, 1.0],
            "green" => [0.15, 0.62, 0.25, 1.0],
            "blue" => [0.12, 0.35, 0.85, 1.0],
            "gray" | "grey" => [0.5, 0.5, 0.5, 1.0],
            "orange" => [0.95, 0.52, 0.10, 1.0],
            "yellow" => [0.95, 0.84, 0.18, 1.0],
            "purple" => [0.55, 0.25, 0.75, 1.0],
            _ => return None,
        }
    };

    Some([rgba[0], rgba[1], rgba[2], rgba[3] * op])
}

fn parse_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_excalidraw_v2_scene() {
        let json = r##"{
            "type": "excalidraw",
            "version": 2,
            "elements": [
                {
                    "type": "rectangle",
                    "x": 100, "y": 50, "width": 160, "height": 90,
                    "angle": 0,
                    "strokeColor": "#1971c2",
                    "backgroundColor": "#a5d8ff",
                    "fillStyle": "hachure",
                    "strokeWidth": 2,
                    "strokeStyle": "solid",
                    "opacity": 100,
                    "roundness": { "type": 3 }
                },
                {
                    "type": "diamond",
                    "x": 320, "y": 50, "width": 100, "height": 80,
                    "strokeColor": "#e03131",
                    "backgroundColor": "transparent",
                    "strokeWidth": 2
                },
                {
                    "type": "ellipse",
                    "x": 460, "y": 50, "width": 80, "height": 80,
                    "strokeColor": "#2f9e44",
                    "backgroundColor": "transparent",
                    "strokeWidth": 2
                },
                {
                    "type": "line",
                    "x": 100, "y": 200,
                    "points": [[0, 0], [180, 0]],
                    "strokeColor": "#1e1e1e",
                    "strokeWidth": 2,
                    "strokeStyle": "dashed"
                },
                {
                    "type": "arrow",
                    "x": 260, "y": 95,
                    "points": [[0, 0], [60, 0]],
                    "strokeColor": "#1e1e1e",
                    "strokeWidth": 2,
                    "startArrowhead": null,
                    "endArrowhead": "arrow"
                },
                {
                    "type": "freedraw",
                    "x": 50, "y": 250,
                    "points": [[0, 0], [20, 15], [45, 10]],
                    "pressures": [0.4, 0.8, 0.6],
                    "strokeColor": "#f08c00",
                    "strokeWidth": 2
                },
                {
                    "type": "text",
                    "x": 115, "y": 80, "width": 130, "height": 30,
                    "text": "fn main() {}",
                    "fontSize": 18,
                    "fontFamily": 3,
                    "strokeColor": "#1e1e1e"
                },
                {
                    "type": "frame",
                    "x": 20, "y": 20, "width": 560, "height": 300,
                    "name": "Architektur"
                },
                {
                    "type": "image",
                    "x": 0, "y": 0, "width": 50, "height": 50
                },
                {
                    "type": "rectangle",
                    "x": 0, "y": 0, "width": 50, "height": 50,
                    "isDeleted": true
                }
            ]
        }"##;

        let imported = parse_excalidraw_str(json).expect("valid excalidraw json");
        assert_eq!(imported.imported_elements, 8);
        assert_eq!(imported.missing_images, 1);
        assert!(imported.bounds.is_some());
        assert!(!imported.strokes.is_empty());
        assert_eq!(imported.text_boxes.len(), 2); // code text + frame title
        assert_eq!(imported.text_boxes[0].font, TextFont::CascadiaCode);
        assert_eq!(imported.text_boxes[0].text, "fn main() {}");
        assert_eq!(imported.text_boxes[1].text, "Architektur");
    }

    #[test]
    fn parses_colors_rotation_and_rejects_invalid_input() {
        assert_eq!(parse_css_color("transparent", 100.0), None);
        assert!(parse_css_color("#f00", 50.0).is_some_and(|c| (c[3] - 0.5).abs() < 0.01));
        assert!(parse_css_color("#11223380", 100.0).is_some_and(|c| (c[3] - 0.5).abs() < 0.02));

        let rotated = rotate_pt([10.0, 0.0], [0.0, 0.0], FRAC_PI_2);
        assert!(rotated[0].abs() < 1e-4 && (rotated[1] - 10.0).abs() < 1e-4);

        assert!(parse_excalidraw_str("not json").is_err());
        assert!(parse_excalidraw_str(r#"{"type":"other","elements":[]}"#).is_err());

        let empty = parse_excalidraw_str(r#"{"type":"excalidraw","elements":[]}"#).unwrap();
        assert_eq!(empty.imported_elements, 0);
        assert!(empty.bounds.is_none());
    }

    #[test]
    fn parses_obsidian_compressed_json_and_plain_md() {
        let compressed_md = "---\nexcalidraw-plugin: parsed\ntags: [excalidraw]\n---\n\
            # Excalidraw Data\n## Drawing\n```compressed-json\n\
            N4IgLgngDgpiBcIYA8DGBDANgSwCYCd0B3EAGiUxgFsYA7MAZwQG1RJYEQAzfGGA4mRDIEARgAM5CAgBMkkFAD22ek3j\n\n\
            Nmk8QF1SzAMyTRAVm26FvBgwCulluIB0x0o4Ac5hmHyKA1jADCipiK+JwAxKIwkZFCnt5+AOp4YAAWCI7GAL7amUA===\n\
            ```\n%%\n";
        let imported = parse_excalidraw_str(compressed_md).expect("compressed md should parse");
        assert_eq!(imported.imported_elements, 1);
        assert_eq!(imported.strokes.len(), 1);
        assert_eq!(imported.strokes[0].points.len(), 2);
        assert!(imported.strokes[0].base_width >= 2.2);

        let plain_md = "---\nexcalidraw-plugin: parsed\n---\n```json\n\
            {\"type\":\"excalidraw\",\"elements\":[{\"type\":\"text\",\"x\":10,\"y\":20,\"width\":120,\"height\":24,\"text\":\"Hallo\",\"fontSize\":18,\"fontFamily\":3}]}\n\
            ```\n";
        let imported_plain = parse_excalidraw_str(plain_md).expect("plain md json should parse");
        assert_eq!(imported_plain.text_boxes.len(), 1);
        assert_eq!(imported_plain.text_boxes[0].font, TextFont::CascadiaCode);

        assert!(parse_excalidraw_str("# Nur Markdown ohne Drawing").is_err());
        assert!(parse_excalidraw_str("```compressed-json\n!!!\n```").is_err());

        // Optional real-file smoke check when DRAWRUST_TEST_EXCALIDRAW is set.
        if let Ok(path) = std::env::var("DRAWRUST_TEST_EXCALIDRAW") {
            let raw = fs::read_to_string(&path).expect("read real excalidraw");
            let real =
                parse_excalidraw_str(&raw).expect("real Obsidian Excalidraw file should parse");
            assert!(real.imported_elements > 0);
            assert!(!real.strokes.is_empty());
        }
    }

    #[test]
    fn imports_embedded_obsidian_image_from_subfolder() {
        let dir = std::env::temp_dir().join(format!("drawrust_exc_img_{}", uuid::Uuid::new_v4()));
        let ws_root = dir.join("ws");
        let img_root = dir.join("vault_imgs");
        let nested = img_root.join("sub");
        fs::create_dir_all(&nested).unwrap();

        let (dummy_id, _, _) =
            crate::storage::assets::store_rgba_image(&dir.join("tmp"), 2, 2, &[255; 16]).unwrap();
        let src_png = dir.join("tmp").join(".assets").join(&dummy_id);
        fs::copy(&src_png, nested.join("MyShot.png")).unwrap();

        let md_path = dir.join("note.md");
        let md = "## Embedded Files\n\
                  abc123: [[MyShot.png]]\n\
                  %%\n\
                  ```json\n\
                  {\"type\":\"excalidraw\",\"elements\":[{\"type\":\"image\",\"x\":40,\"y\":60,\"width\":200,\"height\":100,\"fileId\":\"abc123\",\"opacity\":80}]}\n\
                  ```\n";
        fs::write(&md_path, md).unwrap();

        let imported = import_excalidraw_file_with_images(&md_path, &ws_root, Some(&img_root))
            .expect("import with images should succeed");
        assert_eq!(imported.imported_images, 1);
        assert_eq!(imported.missing_images, 0);
        assert_eq!(imported.images.len(), 1);
        assert_eq!(imported.images[0].pos, [40.0, 60.0]);
        assert_eq!(imported.images[0].size, [200.0, 100.0]);
        assert!((imported.images[0].opacity - 0.8).abs() < 0.01);
        assert!(
            crate::storage::assets::asset_path(&ws_root, &imported.images[0].asset_id)
                .unwrap()
                .exists()
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
