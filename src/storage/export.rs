use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use crate::model::document::{A4_HEIGHT, A4_PAGE_GAP, A4_WIDTH};
use crate::model::{
    BackgroundStyle, CanvasImage, Document, InfiniteWidth, PageLayout, Stroke, StrokeKind, TextBox,
    TextFont,
};
use crate::storage::assets::{load_asset_rgba, DecodedImage};

const PATTERN_STEP: f32 = 32.0;
const PDF_A4_W: f32 = 595.28;
const PDF_A4_H: f32 = 841.89;
const PT_PER_MM: f32 = 72.0 / 25.4;
const MAX_PDF_DIM: f32 = 14_400.0;
const MAX_EXPORT_PAGES: usize = 200;
const MAX_PNG_DIM: f32 = 3200.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfPageMode {
    #[default]
    SplitA4Vertical,
    SinglePage,
    SplitA4Grid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfOrientation {
    #[default]
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfExportOptions {
    pub page_mode: PdfPageMode,
    pub orientation: PdfOrientation,
    pub include_background: bool,
}

impl Default for PdfExportOptions {
    fn default() -> Self {
        Self {
            page_mode: PdfPageMode::SplitA4Vertical,
            orientation: PdfOrientation::Portrait,
            include_background: true,
        }
    }
}

struct ExportPage<'a> {
    world_min: [f32; 2],
    world_max: [f32; 2],
    pdf_size: [f32; 2],
    strokes: Vec<(&'a Stroke, [f32; 2])>,
    text_boxes: Vec<(&'a TextBox, [f32; 2])>,
    images: Vec<(&'a CanvasImage, [f32; 2])>,
}

type ExportItems<'a> = (
    Vec<(&'a Stroke, [f32; 2])>,
    Vec<(&'a TextBox, [f32; 2])>,
    Vec<(&'a CanvasImage, [f32; 2])>,
);

/// Exports the document as a valid PDF 1.4 file (100% pure Rust).
pub fn export_pdf(
    path: &Path,
    doc: &Document,
    workspace_root: &Path,
    opts: &PdfExportOptions,
) -> Result<(), String> {
    let pages = partition_pdf_pages(doc, opts);
    if pages.is_empty() {
        return Err("Keine Seiten zum Exportieren vorhanden.".to_string());
    }

    // Collect unique translucent alpha values (rounded to 2 decimals) for /ExtGState entries.
    let mut alpha_map: BTreeMap<u32, f32> = BTreeMap::new();
    for s in &doc.strokes {
        let a = s.color[3].clamp(0.0, 1.0);
        if a < 0.995 {
            let key = (a * 100.0).round() as u32;
            alpha_map.entry(key).or_insert(key as f32 / 100.0);
        }
    }
    for img in &doc.images {
        let a = img.opacity.clamp(0.0, 1.0);
        if a < 0.995 {
            let key = (a * 100.0).round() as u32;
            alpha_map.entry(key).or_insert(key as f32 / 100.0);
        }
    }

    // Load unique raster images referenced on any exported page.
    let mut image_name_map: BTreeMap<String, (String, usize)> = BTreeMap::new();
    let mut decoded_images: Vec<DecodedImage> = Vec::new();
    for page in &pages {
        for &(img, _) in &page.images {
            if image_name_map.contains_key(&img.asset_id) {
                continue;
            }
            if let Ok(decoded) = load_asset_rgba(workspace_root, &img.asset_id) {
                let idx = decoded_images.len();
                let res_name = format!("Im{idx}");
                image_name_map.insert(img.asset_id.clone(), (res_name, idx));
                decoded_images.push(decoded);
            }
        }
    }

    // Object ID layout:
    // 1: Catalog
    // 2: Pages
    // 3: Font /F1 (/Helvetica /WinAnsiEncoding)
    // 4: Font /F2 (/Courier /WinAnsiEncoding)
    // 5: Font /F3 (/Times-Roman /WinAnsiEncoding)
    // 6: ExtGState dict
    // 7.. : Image XObjects (plus optional /SMask grayscale object)
    // then: pairs of (Page obj, Content stream obj)
    let mut objects: Vec<Vec<u8>> =
        Vec::with_capacity(6 + decoded_images.len() * 2 + pages.len() * 2);

    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    // Placeholder for /Pages (index 1 -> object 2), filled after page IDs are assigned.
    objects.push(Vec::new());
    objects.push(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_vec(),
    );
    objects.push(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>".to_vec(),
    );
    objects.push(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman /Encoding /WinAnsiEncoding >>"
            .to_vec(),
    );

    let mut gs_entries = String::new();
    for (&key, &alpha) in &alpha_map {
        let _ = write!(
            gs_entries,
            "/GS{key} << /Type /ExtGState /ca {alpha:.2} /CA {alpha:.2} >> "
        );
    }
    objects.push(format!("<< {gs_entries}>>").into_bytes());

    let mut xobj_entries = String::new();
    for (idx, img) in decoded_images.iter().enumerate() {
        let has_alpha = img.rgba.as_chunks::<4>().0.iter().any(|p| p[3] < 255);
        let smask_obj_id = if has_alpha {
            let mut alpha_bytes = Vec::with_capacity((img.width * img.height) as usize);
            for p in img.rgba.as_chunks::<4>().0 {
                alpha_bytes.push(p[3]);
            }
            let z_alpha = wrap_zlib_stored(&alpha_bytes);
            let mut obj = Vec::with_capacity(z_alpha.len() + 128);
            let hdr = format!(
                "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
                img.width,
                img.height,
                z_alpha.len()
            );
            obj.extend_from_slice(hdr.as_bytes());
            obj.extend_from_slice(&z_alpha);
            obj.extend_from_slice(b"\nendstream");
            objects.push(obj);
            Some(objects.len()) // 1-based object ID
        } else {
            None
        };

        let mut rgb_bytes = Vec::with_capacity((img.width * img.height * 3) as usize);
        for p in img.rgba.as_chunks::<4>().0 {
            rgb_bytes.push(p[0]);
            rgb_bytes.push(p[1]);
            rgb_bytes.push(p[2]);
        }
        let z_rgb = wrap_zlib_stored(&rgb_bytes);
        let smask_part = smask_obj_id
            .map(|sid| format!(" /SMask {sid} 0 R"))
            .unwrap_or_default();
        let mut img_obj = Vec::with_capacity(z_rgb.len() + 160);
        let hdr = format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8{smask_part} /Filter /FlateDecode /Length {} >>\nstream\n",
            img.width,
            img.height,
            z_rgb.len()
        );
        img_obj.extend_from_slice(hdr.as_bytes());
        img_obj.extend_from_slice(&z_rgb);
        img_obj.extend_from_slice(b"\nendstream");
        objects.push(img_obj);
        let img_obj_id = objects.len();
        let _ = write!(xobj_entries, "/Im{idx} {img_obj_id} 0 R ");
    }

    let xobj_dict = if xobj_entries.is_empty() {
        String::new()
    } else {
        format!(" /XObject << {xobj_entries}>>")
    };

    let mut page_kids = Vec::with_capacity(pages.len());
    for page in &pages {
        let content = build_pdf_page_stream(doc, page, &alpha_map, &image_name_map, opts);
        let page_obj_id = objects.len() + 1;
        let stream_obj_id = page_obj_id + 1;
        page_kids.push(format!("{page_obj_id} 0 R"));

        let page_dict = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R >> /ExtGState 6 0 R{xobj_dict} >> /Contents {stream_obj_id} 0 R >>",
            page.pdf_size[0], page.pdf_size[1]
        );
        objects.push(page_dict.into_bytes());

        let mut stream_obj = Vec::with_capacity(content.len() + 64);
        let header = format!("<< /Length {} >>\nstream\n", content.len());
        stream_obj.extend_from_slice(header.as_bytes());
        stream_obj.extend_from_slice(&content);
        stream_obj.extend_from_slice(b"\nendstream");
        objects.push(stream_obj);
    }

    objects[1] = format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>",
        page_kids.join(" "),
        pages.len()
    )
    .into_bytes();

    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let mut offsets: Vec<usize> = Vec::with_capacity(objects.len() + 1);
    offsets.push(0);

    for (idx, body) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        let obj_header = format!("{} 0 obj\n", idx + 1);
        pdf.extend_from_slice(obj_header.as_bytes());
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    }

    let xref_offset = pdf.len();
    let xref_header = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    pdf.extend_from_slice(xref_header.as_bytes());
    for &off in &offsets[1..] {
        let entry = format!("{off:010} 00000 n \n");
        pdf.extend_from_slice(entry.as_bytes());
    }

    let trailer = format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
        objects.len() + 1,
        xref_offset
    );
    pdf.extend_from_slice(trailer.as_bytes());

    write_file_atomic(path, &pdf)
}

/// Exports the document as a valid RGBA PNG file.
/// For multi-page `FixedA4` documents, pages are stacked vertically with a clean gap.
pub fn export_png(path: &Path, doc: &Document, workspace_root: &Path) -> Result<(), String> {
    let pages = partition_export_pages(doc);
    if pages.is_empty() {
        return Err("Keine Seiten zum Exportieren vorhanden.".to_string());
    }
    let mut img_cache: HashMap<String, Option<DecodedImage>> = HashMap::new();

    let page_gap_world = 24.0_f32;
    let total_world_w = pages
        .iter()
        .map(|p| (p.world_max[0] - p.world_min[0]).max(1.0))
        .fold(1.0_f32, f32::max);
    let total_world_h: f32 = pages
        .iter()
        .map(|p| (p.world_max[1] - p.world_min[1]).max(1.0))
        .sum::<f32>()
        + page_gap_world * (pages.len().saturating_sub(1) as f32);

    let base_scale = 1.5_f32;
    let scale = base_scale
        .min(MAX_PNG_DIM / total_world_w)
        .min(MAX_PNG_DIM / total_world_h)
        .max(0.25);

    let img_w = (total_world_w * scale).ceil().clamp(1.0, MAX_PNG_DIM) as usize;
    let img_h = (total_world_h * scale).ceil().clamp(1.0, MAX_PNG_DIM) as usize;

    // Fill image with desk color (visible in gaps between stacked A4 pages).
    let desk_rgba = color_f32_to_u8([0.945, 0.941, 0.930, 1.0]);
    let mut pixels = vec![0u8; img_w * img_h * 4];
    for px in pixels.as_chunks_mut::<4>().0 {
        *px = desk_rgba;
    }

    let mut cur_y_px = 0.0_f32;
    for page in &pages {
        let pw = (page.world_max[0] - page.world_min[0]).max(1.0);
        let ph = (page.world_max[1] - page.world_min[1]).max(1.0);
        let px_x0 = ((total_world_w - pw) * 0.5 * scale).round() as isize;
        let px_y0 = cur_y_px.round() as isize;
        let px_w = (pw * scale).ceil() as isize;
        let px_h = (ph * scale).ceil() as isize;

        let paper_rgba = color_f32_to_u8(doc.background_color);
        fill_rect_clipped(
            &mut pixels,
            img_w,
            img_h,
            px_x0,
            px_y0,
            px_w,
            px_h,
            paper_rgba,
        );

        let to_px = |wx: f32, wy: f32| -> [f32; 2] {
            [
                px_x0 as f32 + (wx - page.world_min[0]) * scale,
                px_y0 as f32 + (wy - page.world_min[1]) * scale,
            ]
        };

        // Background pattern
        rasterize_pattern_png(
            &mut pixels,
            img_w,
            img_h,
            page.world_min,
            page.world_max,
            doc.background,
            px_x0,
            px_y0,
            scale,
        );

        // Raster images below highlighter & pen strokes
        for &(cimg, off) in &page.images {
            let entry = img_cache
                .entry(cimg.asset_id.clone())
                .or_insert_with(|| load_asset_rgba(workspace_root, &cimg.asset_id).ok());
            if let Some(decoded) = entry.as_ref() {
                let p0 = to_px(cimg.pos[0] + off[0], cimg.pos[1] + off[1]);
                let p1 = to_px(
                    cimg.pos[0] + off[0] + cimg.size[0],
                    cimg.pos[1] + off[1] + cimg.size[1],
                );
                blit_image_png(
                    &mut pixels,
                    img_w,
                    img_h,
                    decoded,
                    p0,
                    p1,
                    cimg.opacity,
                    [px_x0, px_y0, px_x0 + px_w, px_y0 + px_h],
                );
            }
        }

        // Highlighter strokes first (per-stroke coverage buffer avoids double-darkening joints)
        for &(s, off) in &page.strokes {
            if s.kind == StrokeKind::Highlighter {
                let to_px_off = |wx: f32, wy: f32| -> [f32; 2] {
                    [
                        px_x0 as f32 + (wx + off[0] - page.world_min[0]) * scale,
                        px_y0 as f32 + (wy + off[1] - page.world_min[1]) * scale,
                    ]
                };
                rasterize_highlighter_stroke(&mut pixels, img_w, img_h, s, scale, to_px_off);
            }
        }

        // Pen strokes on top
        for &(s, off) in &page.strokes {
            if s.kind == StrokeKind::Pen {
                let to_px_off = |wx: f32, wy: f32| -> [f32; 2] {
                    [
                        px_x0 as f32 + (wx + off[0] - page.world_min[0]) * scale,
                        px_y0 as f32 + (wy + off[1] - page.world_min[1]) * scale,
                    ]
                };
                rasterize_pen_stroke(&mut pixels, img_w, img_h, s, scale, to_px_off);
            }
        }

        // Text boxes rendered with built-in crisp 5x7 bitmap font
        for &(tb, off) in &page.text_boxes {
            let origin = to_px(tb.pos[0] + off[0], tb.pos[1] + off[1]);
            rasterize_textbox_bitmap(&mut pixels, img_w, img_h, tb, origin, scale);
        }

        cur_y_px += (ph + page_gap_world) * scale;
    }

    let png_bytes = encode_png_rgba(img_w as u32, img_h as u32, &pixels);
    write_file_atomic(path, &png_bytes)
}

fn pdf_a4_size(orientation: PdfOrientation) -> [f32; 2] {
    match orientation {
        PdfOrientation::Portrait => [PDF_A4_W, PDF_A4_H],
        PdfOrientation::Landscape => [PDF_A4_H, PDF_A4_W],
    }
}

fn world_a4_size(orientation: PdfOrientation) -> [f32; 2] {
    match orientation {
        PdfOrientation::Portrait => [A4_WIDTH, A4_HEIGHT],
        PdfOrientation::Landscape => [A4_HEIGHT, A4_WIDTH],
    }
}

fn clamp_pdf_size_uniform(w: f32, h: f32) -> [f32; 2] {
    let w = w.max(1.0);
    let h = h.max(1.0);
    let max_dim = w.max(h);
    if max_dim > MAX_PDF_DIM {
        let factor = MAX_PDF_DIM / max_dim;
        [w * factor, h * factor]
    } else {
        [w, h]
    }
}

fn rects_intersect(amin: [f32; 2], amax: [f32; 2], bmin: [f32; 2], bmax: [f32; 2]) -> bool {
    amax[0] >= bmin[0] && amin[0] <= bmax[0] && amax[1] >= bmin[1] && amin[1] <= bmax[1]
}

fn collect_items_in_rect(doc: &Document, rmin: [f32; 2], rmax: [f32; 2]) -> ExportItems<'_> {
    let mut strokes = Vec::new();
    for s in &doc.strokes {
        if let Some((smin, smax)) = s.bounds() {
            if rects_intersect(smin, smax, rmin, rmax) {
                strokes.push((s, [0.0, 0.0]));
            }
        }
    }
    let mut text_boxes = Vec::new();
    for tb in &doc.text_boxes {
        let (tmin, tmax) = tb.estimated_bounds();
        if rects_intersect(tmin, tmax, rmin, rmax) {
            text_boxes.push((tb, [0.0, 0.0]));
        }
    }
    let mut images = Vec::new();
    for img in &doc.images {
        let (imin, imax) = img.bounds();
        if rects_intersect(imin, imax, rmin, rmax) {
            images.push((img, [0.0, 0.0]));
        }
    }
    (strokes, text_boxes, images)
}

fn stitch_fixed_a4_items(doc: &Document, page_count: u32) -> ExportItems<'_> {
    let count = page_count.max(1);
    let strokes = doc
        .strokes
        .iter()
        .map(|s| {
            let idx = PageLayout::stroke_a4_page_index(s, count);
            (s, [0.0, -(idx as f32 * A4_PAGE_GAP)])
        })
        .collect();
    let text_boxes = doc
        .text_boxes
        .iter()
        .map(|tb| {
            let idx = PageLayout::textbox_a4_page_index(tb, count);
            (tb, [0.0, -(idx as f32 * A4_PAGE_GAP)])
        })
        .collect();
    let images = doc
        .images
        .iter()
        .map(|img| {
            let idx = PageLayout::image_a4_page_index(img, count);
            (img, [0.0, -(idx as f32 * A4_PAGE_GAP)])
        })
        .collect();
    (strokes, text_boxes, images)
}

fn partition_fixed_a4_landscape<'a>(doc: &'a Document, page_count: u32) -> Vec<ExportPage<'a>> {
    let count = page_count.max(1);
    let [pdf_w, pdf_h] = pdf_a4_size(PdfOrientation::Landscape);
    let world_w = A4_WIDTH;
    let slice_h = world_w * (pdf_h / pdf_w);
    let total_h = count as f32 * A4_HEIGHT;
    let num_pages = (total_h / slice_h)
        .ceil()
        .clamp(1.0, MAX_EXPORT_PAGES as f32) as usize;
    let (all_strokes, all_text_boxes, all_images) = stitch_fixed_a4_items(doc, count);

    (0..num_pages)
        .map(|i| {
            let y0 = i as f32 * slice_h;
            let rmin = [-world_w * 0.5, y0];
            let rmax = [world_w * 0.5, y0 + slice_h];
            let strokes = all_strokes
                .iter()
                .copied()
                .filter(|(s, off)| {
                    s.bounds().is_some_and(|(smin, smax)| {
                        rects_intersect(
                            [smin[0] + off[0], smin[1] + off[1]],
                            [smax[0] + off[0], smax[1] + off[1]],
                            rmin,
                            rmax,
                        )
                    })
                })
                .collect();
            let text_boxes = all_text_boxes
                .iter()
                .copied()
                .filter(|(tb, off)| {
                    let (tmin, tmax) = tb.estimated_bounds();
                    rects_intersect(
                        [tmin[0] + off[0], tmin[1] + off[1]],
                        [tmax[0] + off[0], tmax[1] + off[1]],
                        rmin,
                        rmax,
                    )
                })
                .collect();
            let images = all_images
                .iter()
                .copied()
                .filter(|(img, off)| {
                    let (imin, imax) = img.bounds();
                    rects_intersect(
                        [imin[0] + off[0], imin[1] + off[1]],
                        [imax[0] + off[0], imax[1] + off[1]],
                        rmin,
                        rmax,
                    )
                })
                .collect();
            ExportPage {
                world_min: rmin,
                world_max: rmax,
                pdf_size: [pdf_w, pdf_h],
                strokes,
                text_boxes,
                images,
            }
        })
        .collect()
}

fn partition_pdf_pages<'a>(doc: &'a Document, opts: &PdfExportOptions) -> Vec<ExportPage<'a>> {
    let bounds = document_content_bounds(doc);
    match opts.page_mode {
        PdfPageMode::SinglePage => match doc.layout {
            PageLayout::FixedA4 { page_count, .. } => {
                let count = page_count.max(1);
                let (strokes, text_boxes, images) = stitch_fixed_a4_items(doc, count);
                vec![ExportPage {
                    world_min: [-A4_WIDTH * 0.5, 0.0],
                    world_max: [A4_WIDTH * 0.5, count as f32 * A4_HEIGHT],
                    pdf_size: clamp_pdf_size_uniform(PDF_A4_W, PDF_A4_H * count as f32),
                    strokes,
                    text_boxes,
                    images,
                }]
            }
            PageLayout::Infinite {
                width: InfiniteWidth::A4Width,
            } => {
                let (min_y, max_y) = if let Some((bmin, bmax)) = bounds {
                    let min_y = (bmin[1] - 40.0).min(0.0);
                    let max_y = (bmax[1] + 40.0).max(min_y + A4_HEIGHT);
                    (min_y, max_y)
                } else {
                    (0.0, A4_HEIGHT)
                };
                let world_h = (max_y - min_y).max(A4_HEIGHT);
                let pdf_h = PDF_A4_W * (world_h / A4_WIDTH);
                vec![ExportPage {
                    world_min: [-A4_WIDTH * 0.5, min_y],
                    world_max: [A4_WIDTH * 0.5, max_y],
                    pdf_size: clamp_pdf_size_uniform(PDF_A4_W, pdf_h),
                    strokes: doc.strokes.iter().map(|s| (s, [0.0, 0.0])).collect(),
                    text_boxes: doc.text_boxes.iter().map(|tb| (tb, [0.0, 0.0])).collect(),
                    images: doc.images.iter().map(|img| (img, [0.0, 0.0])).collect(),
                }]
            }
            PageLayout::Infinite {
                width: InfiniteWidth::Unbounded,
            } => {
                let (world_min, world_max) = if let Some((bmin, bmax)) = bounds {
                    (
                        [bmin[0] - 48.0, bmin[1] - 48.0],
                        [bmax[0] + 48.0, bmax[1] + 48.0],
                    )
                } else {
                    (
                        [-A4_WIDTH * 0.5, -A4_HEIGHT * 0.5],
                        [A4_WIDTH * 0.5, A4_HEIGHT * 0.5],
                    )
                };
                let world_w = (world_max[0] - world_min[0]).max(100.0);
                let world_h = (world_max[1] - world_min[1]).max(100.0);
                let pt_per_world = PDF_A4_W / A4_WIDTH;
                vec![ExportPage {
                    world_min,
                    world_max,
                    pdf_size: clamp_pdf_size_uniform(
                        world_w * pt_per_world,
                        world_h * pt_per_world,
                    ),
                    strokes: doc.strokes.iter().map(|s| (s, [0.0, 0.0])).collect(),
                    text_boxes: doc.text_boxes.iter().map(|tb| (tb, [0.0, 0.0])).collect(),
                    images: doc.images.iter().map(|img| (img, [0.0, 0.0])).collect(),
                }]
            }
        },
        PdfPageMode::SplitA4Vertical => match doc.layout {
            PageLayout::FixedA4 { page_count, .. } => match opts.orientation {
                PdfOrientation::Portrait => partition_export_pages(doc),
                PdfOrientation::Landscape => partition_fixed_a4_landscape(doc, page_count),
            },
            PageLayout::Infinite {
                width: InfiniteWidth::A4Width,
            } => {
                let [pdf_w, pdf_h] = pdf_a4_size(opts.orientation);
                let world_w = A4_WIDTH;
                let slice_h = world_w * (pdf_h / pdf_w);
                let min_y = bounds
                    .map(|(bmin, _)| (bmin[1] - 24.0).min(0.0))
                    .unwrap_or(0.0);
                let max_y = bounds
                    .map(|(_, bmax)| (bmax[1] + 24.0).max(min_y + slice_h))
                    .unwrap_or(min_y + slice_h);
                let num_pages = ((max_y - min_y) / slice_h)
                    .ceil()
                    .clamp(1.0, MAX_EXPORT_PAGES as f32) as usize;
                (0..num_pages)
                    .map(|i| {
                        let y0 = min_y + i as f32 * slice_h;
                        let rmin = [-world_w * 0.5, y0];
                        let rmax = [world_w * 0.5, y0 + slice_h];
                        let (strokes, text_boxes, images) = collect_items_in_rect(doc, rmin, rmax);
                        ExportPage {
                            world_min: rmin,
                            world_max: rmax,
                            pdf_size: [pdf_w, pdf_h],
                            strokes,
                            text_boxes,
                            images,
                        }
                    })
                    .collect()
            }
            PageLayout::Infinite {
                width: InfiniteWidth::Unbounded,
            } => {
                let [pdf_w, pdf_h] = pdf_a4_size(opts.orientation);
                let Some((bmin, bmax)) = bounds else {
                    let slice_h = A4_WIDTH * (pdf_h / pdf_w);
                    return vec![ExportPage {
                        world_min: [-A4_WIDTH * 0.5, -slice_h * 0.5],
                        world_max: [A4_WIDTH * 0.5, slice_h * 0.5],
                        pdf_size: [pdf_w, pdf_h],
                        strokes: Vec::new(),
                        text_boxes: Vec::new(),
                        images: Vec::new(),
                    }];
                };
                let world_w = (bmax[0] - bmin[0] + 64.0).max(A4_WIDTH);
                let cx = (bmin[0] + bmax[0]) * 0.5;
                let min_x = cx - world_w * 0.5;
                let max_x = cx + world_w * 0.5;
                let slice_h = world_w * (pdf_h / pdf_w);
                let min_y = bmin[1] - 32.0;
                let max_y = (bmax[1] + 32.0).max(min_y + slice_h);
                let num_pages = ((max_y - min_y) / slice_h)
                    .ceil()
                    .clamp(1.0, MAX_EXPORT_PAGES as f32) as usize;
                (0..num_pages)
                    .map(|i| {
                        let y0 = min_y + i as f32 * slice_h;
                        let rmin = [min_x, y0];
                        let rmax = [max_x, y0 + slice_h];
                        let (strokes, text_boxes, images) = collect_items_in_rect(doc, rmin, rmax);
                        ExportPage {
                            world_min: rmin,
                            world_max: rmax,
                            pdf_size: [pdf_w, pdf_h],
                            strokes,
                            text_boxes,
                            images,
                        }
                    })
                    .collect()
            }
        },
        PdfPageMode::SplitA4Grid => {
            let [tile_w, tile_h] = world_a4_size(opts.orientation);
            let [pdf_w, pdf_h] = pdf_a4_size(opts.orientation);
            match doc.layout {
                PageLayout::FixedA4 { page_count, .. } => match opts.orientation {
                    PdfOrientation::Portrait => partition_export_pages(doc),
                    PdfOrientation::Landscape => partition_fixed_a4_landscape(doc, page_count),
                },
                PageLayout::Infinite {
                    width: InfiniteWidth::A4Width,
                } => {
                    let min_x = -tile_w.max(A4_WIDTH) * 0.5;
                    let max_x = tile_w.max(A4_WIDTH) * 0.5;
                    let min_y = bounds
                        .map(|(bmin, _)| (bmin[1] - 24.0).min(0.0))
                        .unwrap_or(0.0);
                    let max_y = bounds
                        .map(|(_, bmax)| (bmax[1] + 24.0).max(min_y + tile_h))
                        .unwrap_or(min_y + tile_h);
                    let rows = ((max_y - min_y) / tile_h)
                        .ceil()
                        .clamp(1.0, MAX_EXPORT_PAGES as f32)
                        as usize;
                    (0..rows)
                        .map(|r| {
                            let y0 = min_y + r as f32 * tile_h;
                            let rmin = [min_x, y0];
                            let rmax = [max_x, y0 + tile_h];
                            let (strokes, text_boxes, images) =
                                collect_items_in_rect(doc, rmin, rmax);
                            ExportPage {
                                world_min: rmin,
                                world_max: rmax,
                                pdf_size: [pdf_w, pdf_h],
                                strokes,
                                text_boxes,
                                images,
                            }
                        })
                        .collect()
                }
                PageLayout::Infinite {
                    width: InfiniteWidth::Unbounded,
                } => {
                    let Some((bmin, bmax)) = bounds else {
                        return vec![ExportPage {
                            world_min: [-tile_w * 0.5, -tile_h * 0.5],
                            world_max: [tile_w * 0.5, tile_h * 0.5],
                            pdf_size: [pdf_w, pdf_h],
                            strokes: Vec::new(),
                            text_boxes: Vec::new(),
                            images: Vec::new(),
                        }];
                    };
                    let min_x = bmin[0] - 24.0;
                    let min_y = bmin[1] - 24.0;
                    let max_x = bmax[0] + 24.0;
                    let max_y = bmax[1] + 24.0;
                    let cols = ((max_x - min_x) / tile_w).ceil().max(1.0) as usize;
                    let rows = ((max_y - min_y) / tile_h).ceil().max(1.0) as usize;
                    let multi_tile = cols.saturating_mul(rows) > 1;
                    let mut pages = Vec::new();
                    'outer: for r in 0..rows {
                        for c in 0..cols {
                            let x0 = min_x + c as f32 * tile_w;
                            let y0 = min_y + r as f32 * tile_h;
                            let rmin = [x0, y0];
                            let rmax = [x0 + tile_w, y0 + tile_h];
                            let (strokes, text_boxes, images) =
                                collect_items_in_rect(doc, rmin, rmax);
                            if multi_tile
                                && strokes.is_empty()
                                && text_boxes.is_empty()
                                && images.is_empty()
                            {
                                continue;
                            }
                            pages.push(ExportPage {
                                world_min: rmin,
                                world_max: rmax,
                                pdf_size: [pdf_w, pdf_h],
                                strokes,
                                text_boxes,
                                images,
                            });
                            if pages.len() >= MAX_EXPORT_PAGES {
                                break 'outer;
                            }
                        }
                    }
                    if pages.is_empty() {
                        pages.push(ExportPage {
                            world_min: [min_x, min_y],
                            world_max: [min_x + tile_w, min_y + tile_h],
                            pdf_size: [pdf_w, pdf_h],
                            strokes: Vec::new(),
                            text_boxes: Vec::new(),
                            images: Vec::new(),
                        });
                    }
                    pages
                }
            }
        }
    }
}

/// Computes a concise German preview summary describing the PDF output for the given options.
pub fn preview_pdf_export(
    layout: PageLayout,
    content_bounds: Option<([f32; 2], [f32; 2])>,
    opts: &PdfExportOptions,
) -> String {
    let orient_label = match opts.orientation {
        PdfOrientation::Portrait => "Hochformat",
        PdfOrientation::Landscape => "Querformat",
    };
    let [pdf_w, pdf_h] = pdf_a4_size(opts.orientation);
    let [tile_w, tile_h] = world_a4_size(opts.orientation);

    match opts.page_mode {
        PdfPageMode::SinglePage => {
            let [w_pt, h_pt] = match layout {
                PageLayout::FixedA4 { page_count, .. } => {
                    clamp_pdf_size_uniform(PDF_A4_W, PDF_A4_H * page_count.max(1) as f32)
                }
                PageLayout::Infinite {
                    width: InfiniteWidth::A4Width,
                } => {
                    let (min_y, max_y) = if let Some((bmin, bmax)) = content_bounds {
                        let min_y = (bmin[1] - 40.0).min(0.0);
                        let max_y = (bmax[1] + 40.0).max(min_y + A4_HEIGHT);
                        (min_y, max_y)
                    } else {
                        (0.0, A4_HEIGHT)
                    };
                    let world_h = (max_y - min_y).max(A4_HEIGHT);
                    clamp_pdf_size_uniform(PDF_A4_W, PDF_A4_W * (world_h / A4_WIDTH))
                }
                PageLayout::Infinite {
                    width: InfiniteWidth::Unbounded,
                } => {
                    let (world_w, world_h) = if let Some((bmin, bmax)) = content_bounds {
                        (
                            (bmax[0] - bmin[0] + 96.0).max(100.0),
                            (bmax[1] - bmin[1] + 96.0).max(100.0),
                        )
                    } else {
                        (A4_WIDTH, A4_HEIGHT)
                    };
                    let pt_per_world = PDF_A4_W / A4_WIDTH;
                    clamp_pdf_size_uniform(world_w * pt_per_world, world_h * pt_per_world)
                }
            };
            let w_mm = (w_pt / PT_PER_MM).round() as u32;
            let h_mm = (h_pt / PT_PER_MM).round() as u32;
            format!("1 lange Seite ({w_mm} × {h_mm} mm)")
        }
        PdfPageMode::SplitA4Vertical => {
            let pages = match layout {
                PageLayout::FixedA4 { page_count, .. } => match opts.orientation {
                    PdfOrientation::Portrait => page_count.max(1) as usize,
                    PdfOrientation::Landscape => {
                        let slice_h = A4_WIDTH * (pdf_h / pdf_w);
                        let total_h = page_count.max(1) as f32 * A4_HEIGHT;
                        (total_h / slice_h)
                            .ceil()
                            .clamp(1.0, MAX_EXPORT_PAGES as f32) as usize
                    }
                },
                PageLayout::Infinite {
                    width: InfiniteWidth::A4Width,
                } => {
                    let slice_h = A4_WIDTH * (pdf_h / pdf_w);
                    let min_y = content_bounds
                        .map(|(bmin, _)| (bmin[1] - 24.0).min(0.0))
                        .unwrap_or(0.0);
                    let max_y = content_bounds
                        .map(|(_, bmax)| (bmax[1] + 24.0).max(min_y + slice_h))
                        .unwrap_or(min_y + slice_h);
                    ((max_y - min_y) / slice_h)
                        .ceil()
                        .clamp(1.0, MAX_EXPORT_PAGES as f32) as usize
                }
                PageLayout::Infinite {
                    width: InfiniteWidth::Unbounded,
                } => {
                    if let Some((bmin, bmax)) = content_bounds {
                        let world_w = (bmax[0] - bmin[0] + 64.0).max(A4_WIDTH);
                        let slice_h = world_w * (pdf_h / pdf_w);
                        let min_y = bmin[1] - 32.0;
                        let max_y = (bmax[1] + 32.0).max(min_y + slice_h);
                        ((max_y - min_y) / slice_h)
                            .ceil()
                            .clamp(1.0, MAX_EXPORT_PAGES as f32) as usize
                    } else {
                        1
                    }
                }
            };
            if pages == 1 {
                format!("1 A4-Seite ({orient_label})")
            } else {
                format!("{pages} A4-Seiten ({orient_label})")
            }
        }
        PdfPageMode::SplitA4Grid => match layout {
            PageLayout::FixedA4 { page_count, .. } => match opts.orientation {
                PdfOrientation::Portrait => {
                    let p = page_count.max(1);
                    if p == 1 {
                        format!("1 A4-Seite ({orient_label})")
                    } else {
                        format!("{p} A4-Seiten ({orient_label})")
                    }
                }
                PdfOrientation::Landscape => {
                    let slice_h = A4_WIDTH * (pdf_h / pdf_w);
                    let total_h = page_count.max(1) as f32 * A4_HEIGHT;
                    let p = (total_h / slice_h)
                        .ceil()
                        .clamp(1.0, MAX_EXPORT_PAGES as f32) as usize;
                    format!("{p} A4-Seiten ({orient_label})")
                }
            },
            PageLayout::Infinite {
                width: InfiniteWidth::A4Width,
            } => {
                let min_y = content_bounds
                    .map(|(bmin, _)| (bmin[1] - 24.0).min(0.0))
                    .unwrap_or(0.0);
                let max_y = content_bounds
                    .map(|(_, bmax)| (bmax[1] + 24.0).max(min_y + tile_h))
                    .unwrap_or(min_y + tile_h);
                let rows = ((max_y - min_y) / tile_h)
                    .ceil()
                    .clamp(1.0, MAX_EXPORT_PAGES as f32) as usize;
                if rows == 1 {
                    format!("1 A4-Seite ({orient_label})")
                } else {
                    format!("{rows} A4-Seiten ({orient_label})")
                }
            }
            PageLayout::Infinite {
                width: InfiniteWidth::Unbounded,
            } => {
                if let Some((bmin, bmax)) = content_bounds {
                    let cols = ((bmax[0] - bmin[0] + 48.0) / tile_w).ceil().max(1.0) as usize;
                    let rows = ((bmax[1] - bmin[1] + 48.0) / tile_h).ceil().max(1.0) as usize;
                    let total = cols.saturating_mul(rows).min(MAX_EXPORT_PAGES);
                    if cols == 1 && rows == 1 {
                        format!("1 A4-Seite ({orient_label})")
                    } else {
                        format!("{cols}×{rows} A4-Raster (max. {total} Seiten, {orient_label})")
                    }
                } else {
                    format!("1 A4-Seite ({orient_label})")
                }
            }
        },
    }
}

fn partition_export_pages(doc: &Document) -> Vec<ExportPage<'_>> {
    match doc.layout {
        PageLayout::FixedA4 { page_count, .. } => {
            let count = page_count.max(1);
            let mut pages: Vec<ExportPage<'_>> = (0..count)
                .map(|i| {
                    let (min, max) = PageLayout::a4_page_rect(i);
                    ExportPage {
                        world_min: min,
                        world_max: max,
                        pdf_size: [PDF_A4_W, PDF_A4_H],
                        strokes: Vec::new(),
                        text_boxes: Vec::new(),
                        images: Vec::new(),
                    }
                })
                .collect();

            for s in &doc.strokes {
                let idx = PageLayout::stroke_a4_page_index(s, count) as usize;
                pages[idx].strokes.push((s, [0.0, 0.0]));
            }
            for tb in &doc.text_boxes {
                let idx = PageLayout::textbox_a4_page_index(tb, count) as usize;
                pages[idx].text_boxes.push((tb, [0.0, 0.0]));
            }
            for img in &doc.images {
                let idx = PageLayout::image_a4_page_index(img, count) as usize;
                pages[idx].images.push((img, [0.0, 0.0]));
            }
            pages
        }
        PageLayout::Infinite {
            width: InfiniteWidth::A4Width,
        } => {
            let mut min_y = 0.0_f32;
            let mut max_y = A4_HEIGHT;
            if let Some((bmin, bmax)) = document_content_bounds(doc) {
                min_y = (bmin[1] - 40.0).min(0.0);
                max_y = (bmax[1] + 40.0).max(min_y + A4_HEIGHT);
            }
            let world_h = (max_y - min_y).max(A4_HEIGHT);
            let pdf_h = PDF_A4_W * (world_h / A4_WIDTH);
            vec![ExportPage {
                world_min: [-A4_WIDTH * 0.5, min_y],
                world_max: [A4_WIDTH * 0.5, max_y],
                pdf_size: [PDF_A4_W, pdf_h],
                strokes: doc.strokes.iter().map(|s| (s, [0.0, 0.0])).collect(),
                text_boxes: doc.text_boxes.iter().map(|tb| (tb, [0.0, 0.0])).collect(),
                images: doc.images.iter().map(|img| (img, [0.0, 0.0])).collect(),
            }]
        }
        PageLayout::Infinite {
            width: InfiniteWidth::Unbounded,
        } => {
            let (world_min, world_max) = if let Some((bmin, bmax)) = document_content_bounds(doc) {
                (
                    [bmin[0] - 48.0, bmin[1] - 48.0],
                    [bmax[0] + 48.0, bmax[1] + 48.0],
                )
            } else {
                (
                    [-A4_WIDTH * 0.5, -A4_HEIGHT * 0.5],
                    [A4_WIDTH * 0.5, A4_HEIGHT * 0.5],
                )
            };
            let world_w = (world_max[0] - world_min[0]).max(100.0);
            let world_h = (world_max[1] - world_min[1]).max(100.0);
            let pt_per_world = PDF_A4_W / A4_WIDTH;
            vec![ExportPage {
                world_min,
                world_max,
                pdf_size: [world_w * pt_per_world, world_h * pt_per_world],
                strokes: doc.strokes.iter().map(|s| (s, [0.0, 0.0])).collect(),
                text_boxes: doc.text_boxes.iter().map(|tb| (tb, [0.0, 0.0])).collect(),
                images: doc.images.iter().map(|img| (img, [0.0, 0.0])).collect(),
            }]
        }
    }
}

pub fn document_content_bounds(doc: &Document) -> Option<([f32; 2], [f32; 2])> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut found = false;

    for s in &doc.strokes {
        if let Some((smin, smax)) = s.bounds() {
            min_x = min_x.min(smin[0]);
            min_y = min_y.min(smin[1]);
            max_x = max_x.max(smax[0]);
            max_y = max_y.max(smax[1]);
            found = true;
        }
    }
    for tb in &doc.text_boxes {
        let (tmin, tmax) = tb.estimated_bounds();
        min_x = min_x.min(tmin[0]);
        min_y = min_y.min(tmin[1]);
        max_x = max_x.max(tmax[0]);
        max_y = max_y.max(tmax[1]);
        found = true;
    }
    for img in &doc.images {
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

fn build_pdf_page_stream(
    doc: &Document,
    page: &ExportPage<'_>,
    alpha_map: &BTreeMap<u32, f32>,
    image_name_map: &BTreeMap<String, (String, usize)>,
    opts: &PdfExportOptions,
) -> Vec<u8> {
    let world_w = (page.world_max[0] - page.world_min[0]).max(1.0);
    let world_h = (page.world_max[1] - page.world_min[1]).max(1.0);
    let sx = page.pdf_size[0] / world_w;
    let sy = page.pdf_size[1] / world_h;
    let s_avg = (sx + sy) * 0.5;

    let map_x = |wx: f32| (wx - page.world_min[0]) * sx;
    let map_y = |wy: f32| page.pdf_size[1] - (wy - page.world_min[1]) * sy;

    let mut out = String::new();

    // 1. Paper fill + hard page clip rect so strokes/text crossing split boundaries clip cleanly.
    let bg = doc.background_color;
    let _ = writeln!(
        out,
        "{:.3} {:.3} {:.3} rg 0 0 {:.2} {:.2} re f",
        bg[0], bg[1], bg[2], page.pdf_size[0], page.pdf_size[1]
    );
    let _ = writeln!(
        out,
        "0 0 {:.2} {:.2} re W n",
        page.pdf_size[0], page.pdf_size[1]
    );

    // 2. Background pattern at fixed world spacing
    let start_x = (page.world_min[0] / PATTERN_STEP).floor() as i64;
    let end_x = (page.world_max[0] / PATTERN_STEP).ceil() as i64;
    let start_y = (page.world_min[1] / PATTERN_STEP).floor() as i64;
    let end_y = (page.world_max[1] / PATTERN_STEP).ceil() as i64;

    if opts.include_background && (end_x - start_x) <= 500 && (end_y - start_y) <= 500 {
        match doc.background {
            BackgroundStyle::Blank => {}
            BackgroundStyle::Grid => {
                let _ = writeln!(out, "0.850 0.840 0.810 RG 0.50 w");
                for ix in start_x..=end_x {
                    let wx = ix as f32 * PATTERN_STEP;
                    if wx >= page.world_min[0] && wx <= page.world_max[0] {
                        let px = map_x(wx);
                        let _ = writeln!(out, "{px:.2} 0 m {px:.2} {:.2} l S", page.pdf_size[1]);
                    }
                }
                for iy in start_y..=end_y {
                    let wy = iy as f32 * PATTERN_STEP;
                    if wy >= page.world_min[1] && wy <= page.world_max[1] {
                        let py = map_y(wy);
                        let _ = writeln!(out, "0 {py:.2} m {:.2} {py:.2} l S", page.pdf_size[0]);
                    }
                }
            }
            BackgroundStyle::Lined => {
                let _ = writeln!(out, "0.830 0.820 0.790 RG 0.55 w");
                for iy in start_y..=end_y {
                    let wy = iy as f32 * PATTERN_STEP;
                    if wy >= page.world_min[1] && wy <= page.world_max[1] {
                        let py = map_y(wy);
                        let _ = writeln!(out, "0 {py:.2} m {:.2} {py:.2} l S", page.pdf_size[0]);
                    }
                }
            }
            BackgroundStyle::Dots => {
                let _ = writeln!(out, "0.740 0.720 0.680 rg");
                let r = (1.1 * s_avg).clamp(0.6, 2.0);
                for ix in start_x..=end_x {
                    let wx = ix as f32 * PATTERN_STEP;
                    if wx < page.world_min[0] || wx > page.world_max[0] {
                        continue;
                    }
                    let px = map_x(wx);
                    for iy in start_y..=end_y {
                        let wy = iy as f32 * PATTERN_STEP;
                        if wy < page.world_min[1] || wy > page.world_max[1] {
                            continue;
                        }
                        let py = map_y(wy);
                        let _ = writeln!(
                            out,
                            "{:.2} {:.2} {:.2} {:.2} re f",
                            px - r,
                            py - r,
                            r * 2.0,
                            r * 2.0
                        );
                    }
                }
            }
        }
    }

    // 2b. Raster images below highlighter & pen strokes
    for &(img, off) in &page.images {
        if let Some((res_name, _)) = image_name_map.get(&img.asset_id) {
            let x = map_x(img.pos[0] + off[0]);
            let y_bottom = map_y(img.pos[1] + off[1] + img.size[1]);
            let w = img.size[0] * sx;
            let h = img.size[1] * sy;
            let a = img.opacity.clamp(0.0, 1.0);
            let key = (a * 100.0).round() as u32;
            let gs_cmd = if a < 0.995 && alpha_map.contains_key(&key) {
                format!(" /GS{key} gs")
            } else {
                String::new()
            };
            let _ = writeln!(
                out,
                "q{gs_cmd} {w:.2} 0 0 {h:.2} {x:.2} {y_bottom:.2} cm /{res_name} Do Q"
            );
        }
    }

    // 3. Highlighter strokes (uniform alpha via ExtGState, round caps/joins)
    let _ = writeln!(out, "1 J 1 j");
    for &(s, off) in &page.strokes {
        if s.kind != StrokeKind::Highlighter || s.points.is_empty() {
            continue;
        }
        emit_pdf_stroke(&mut out, s, off, s_avg, &map_x, &map_y, alpha_map, true);
    }

    // 4. Pen strokes on top
    for &(s, off) in &page.strokes {
        if s.kind != StrokeKind::Pen || s.points.is_empty() {
            continue;
        }
        emit_pdf_stroke(&mut out, s, off, s_avg, &map_x, &map_y, alpha_map, false);
    }

    // 5. Text boxes (Helvetica / Courier / Times-Roman + WinAnsiEncoding for German umlauts)
    let mut bytes = out.into_bytes();
    for &(tb, off) in &page.text_boxes {
        if tb.text.trim().is_empty() {
            continue;
        }
        let font_pt = (tb.font_size * s_avg).clamp(5.0, 96.0);
        let leading = font_pt * 1.32;
        let x0 = map_x(tb.pos[0] + off[0]);
        let y0 = map_y(tb.pos[1] + off[1]) - font_pt;
        let c = tb.color;

        let font_ref = match tb.font {
            TextFont::Sans => "/F1",
            TextFont::CascadiaCode | TextFont::Mono => "/F2",
            TextFont::Serif => "/F3",
        };
        let wrapped = wrap_text_for_width(&tb.text, tb.width, tb.font_size, tb.font);
        let mut tb_header = String::new();
        let _ = writeln!(
            tb_header,
            "q BT {font_ref} {font_pt:.2} Tf {leading:.2} TL {:.3} {:.3} {:.3} rg {x0:.2} {y0:.2} Td",
            c[0], c[1], c[2]
        );
        bytes.extend_from_slice(tb_header.as_bytes());
        for (idx, line) in wrapped.iter().enumerate() {
            if idx > 0 {
                bytes.extend_from_slice(b" T* ");
            }
            bytes.extend_from_slice(b"(");
            bytes.extend_from_slice(&encode_pdf_winansi_string(line));
            bytes.extend_from_slice(b") Tj");
        }
        bytes.extend_from_slice(b" ET Q\n");
    }

    bytes
}

#[allow(clippy::too_many_arguments)]
fn emit_pdf_stroke<FX, FY>(
    out: &mut String,
    stroke: &Stroke,
    offset: [f32; 2],
    scale: f32,
    map_x: &FX,
    map_y: &FY,
    alpha_map: &BTreeMap<u32, f32>,
    uniform_polyline: bool,
) where
    FX: Fn(f32) -> f32,
    FY: Fn(f32) -> f32,
{
    let c = stroke.color;
    let key = (c[3].clamp(0.0, 1.0) * 100.0).round() as u32;
    let use_gs = c[3] < 0.995 && alpha_map.contains_key(&key);

    if use_gs {
        let _ = writeln!(out, "q /GS{key} gs");
    }
    let _ = writeln!(out, "{:.3} {:.3} {:.3} RG", c[0], c[1], c[2]);

    if stroke.points.len() == 1 {
        let p = &stroke.points[0];
        let w = (stroke.half_width_at_pressure(p.pressure) * 2.0 * scale).max(0.5);
        let x = map_x(p.x + offset[0]);
        let y = map_y(p.y + offset[1]);
        let _ = writeln!(out, "{w:.2} w {x:.2} {y:.2} m {x:.2} {y:.2} l S");
    } else if uniform_polyline {
        let avg_p =
            stroke.points.iter().map(|p| p.pressure).sum::<f32>() / stroke.points.len() as f32;
        let w = (stroke.half_width_at_pressure(avg_p) * 2.0 * scale).max(0.5);
        let first = &stroke.points[0];
        let _ = write!(
            out,
            "{w:.2} w {:.2} {:.2} m",
            map_x(first.x + offset[0]),
            map_y(first.y + offset[1])
        );
        for p in &stroke.points[1..] {
            let _ = write!(
                out,
                " {:.2} {:.2} l",
                map_x(p.x + offset[0]),
                map_y(p.y + offset[1])
            );
        }
        let _ = writeln!(out, " S");
    } else {
        for pair in stroke.points.windows(2) {
            let a = &pair[0];
            let b = &pair[1];
            let p_avg = (a.pressure + b.pressure) * 0.5;
            let w = (stroke.half_width_at_pressure(p_avg) * 2.0 * scale).max(0.4);
            let _ = writeln!(
                out,
                "{w:.2} w {:.2} {:.2} m {:.2} {:.2} l S",
                map_x(a.x + offset[0]),
                map_y(a.y + offset[1]),
                map_x(b.x + offset[0]),
                map_y(b.y + offset[1])
            );
        }
    }

    if use_gs {
        let _ = writeln!(out, "Q");
    }
}

fn wrap_text_for_width(text: &str, width: f32, font_size: f32, font: TextFont) -> Vec<String> {
    let char_factor = match font {
        TextFont::CascadiaCode | TextFont::Mono => 0.60,
        TextFont::Sans | TextFont::Serif => 0.55,
    };
    let max_chars = (width / (font_size * char_factor).max(4.0))
        .floor()
        .max(1.0) as usize;
    let mut lines = Vec::new();
    for raw in text.split('\n') {
        if raw.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        for word in raw.split_whitespace() {
            let candidate_len = if current.is_empty() {
                word.chars().count()
            } else {
                current.chars().count() + 1 + word.chars().count()
            };
            if !current.is_empty() && candidate_len > max_chars {
                lines.push(std::mem::take(&mut current));
            }
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
        }
        if !current.is_empty() || raw.trim().is_empty() {
            lines.push(current);
        }
    }
    lines
}

fn encode_pdf_winansi_string(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for ch in s.chars() {
        let byte = match ch {
            '\\' => {
                out.extend_from_slice(b"\\\\");
                continue;
            }
            '(' => {
                out.extend_from_slice(b"\\(");
                continue;
            }
            ')' => {
                out.extend_from_slice(b"\\)");
                continue;
            }
            ' '..='~' => ch as u8,
            '\u{00A0}'..='\u{00FF}' => ch as u8, // Latin-1 matches WinAnsi for umlauts & ß
            '–' => 0x96,
            '—' => 0x97,
            '€' => 0x80,
            '•' => 0x95,
            _ => b'?',
        };
        out.push(byte);
    }
    out
}

// --- Pure-Rust RGBA software rasterizer & PNG encoder ---

fn color_f32_to_u8(c: [f32; 4]) -> [u8; 4] {
    [
        (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

#[allow(clippy::too_many_arguments)]
fn blit_image_png(
    pixels: &mut [u8],
    img_w: usize,
    img_h: usize,
    src: &DecodedImage,
    p0: [f32; 2],
    p1: [f32; 2],
    opacity: f32,
    clip: [isize; 4],
) {
    let dst_w = p1[0] - p0[0];
    let dst_h = p1[1] - p0[1];
    if dst_w < 1.0 || dst_h < 1.0 || src.width == 0 || src.height == 0 {
        return;
    }
    let min_x = (p0[0].floor() as isize).max(clip[0]).max(0);
    let min_y = (p0[1].floor() as isize).max(clip[1]).max(0);
    let max_x = (p1[0].ceil() as isize).min(clip[2]).min(img_w as isize);
    let max_y = (p1[1].ceil() as isize).min(clip[3]).min(img_h as isize);
    let op = opacity.clamp(0.0, 1.0);
    let sw_m1 = (src.width.saturating_sub(1)) as f32;
    let sh_m1 = (src.height.saturating_sub(1)) as f32;

    for y in min_y..max_y {
        let v = ((y as f32 - p0[1]) / dst_h).clamp(0.0, 1.0) * sh_m1;
        let y0 = v.floor() as usize;
        let y1 = (y0 + 1).min(src.height as usize - 1);
        let fy = v - y0 as f32;
        for x in min_x..max_x {
            let u = ((x as f32 - p0[0]) / dst_w).clamp(0.0, 1.0) * sw_m1;
            let x0 = u.floor() as usize;
            let x1 = (x0 + 1).min(src.width as usize - 1);
            let fx = u - x0 as f32;

            let sample = |sx: usize, sy: usize| -> [f32; 4] {
                let i = (sy * src.width as usize + sx) * 4;
                [
                    src.rgba[i] as f32,
                    src.rgba[i + 1] as f32,
                    src.rgba[i + 2] as f32,
                    src.rgba[i + 3] as f32,
                ]
            };
            let c00 = sample(x0, y0);
            let c10 = sample(x1, y0);
            let c01 = sample(x0, y1);
            let c11 = sample(x1, y1);
            let mut out = [0u8; 4];
            for ch in 0..4 {
                let top = c00[ch] + (c10[ch] - c00[ch]) * fx;
                let bot = c01[ch] + (c11[ch] - c01[ch]) * fx;
                out[ch] = (top + (bot - top) * fy).round().clamp(0.0, 255.0) as u8;
            }
            blend_pixel(pixels, img_w, x, y, out, op);
        }
    }
}

fn blend_pixel(pixels: &mut [u8], img_w: usize, x: isize, y: isize, src: [u8; 4], coverage: f32) {
    if x < 0 || y < 0 || x >= img_w as isize {
        return;
    }
    let idx = (y as usize * img_w + x as usize) * 4;
    if idx + 3 >= pixels.len() {
        return;
    }
    let sa = (src[3] as f32 / 255.0) * coverage.clamp(0.0, 1.0);
    if sa <= 0.001 {
        return;
    }
    let inv = 1.0 - sa;
    pixels[idx] = (src[0] as f32 * sa + pixels[idx] as f32 * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    pixels[idx + 1] = (src[1] as f32 * sa + pixels[idx + 1] as f32 * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    pixels[idx + 2] = (src[2] as f32 * sa + pixels[idx + 2] as f32 * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    pixels[idx + 3] = 255;
}

#[allow(clippy::too_many_arguments)]
fn fill_rect_clipped(
    pixels: &mut [u8],
    img_w: usize,
    img_h: usize,
    x0: isize,
    y0: isize,
    w: isize,
    h: isize,
    rgba: [u8; 4],
) {
    let sx = x0.max(0);
    let sy = y0.max(0);
    let ex = (x0 + w).min(img_w as isize);
    let ey = (y0 + h).min(img_h as isize);
    for y in sy..ey {
        for x in sx..ex {
            let idx = (y as usize * img_w + x as usize) * 4;
            pixels[idx..idx + 4].copy_from_slice(&rgba);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn rasterize_pattern_png(
    pixels: &mut [u8],
    img_w: usize,
    img_h: usize,
    world_min: [f32; 2],
    world_max: [f32; 2],
    style: BackgroundStyle,
    px_x0: isize,
    px_y0: isize,
    scale: f32,
) {
    if matches!(style, BackgroundStyle::Blank) {
        return;
    }
    let start_x = (world_min[0] / PATTERN_STEP).floor() as i64;
    let end_x = (world_max[0] / PATTERN_STEP).ceil() as i64;
    let start_y = (world_min[1] / PATTERN_STEP).floor() as i64;
    let end_y = (world_max[1] / PATTERN_STEP).ceil() as i64;
    if (end_x - start_x) > 500 || (end_y - start_y) > 500 {
        return;
    }
    let page_px_w = ((world_max[0] - world_min[0]) * scale).ceil() as isize;
    let page_px_h = ((world_max[1] - world_min[1]) * scale).ceil() as isize;

    match style {
        BackgroundStyle::Blank => {}
        BackgroundStyle::Grid => {
            let line = color_f32_to_u8([0.85, 0.84, 0.81, 0.85]);
            for ix in start_x..=end_x {
                let wx = ix as f32 * PATTERN_STEP;
                if wx >= world_min[0] && wx <= world_max[0] {
                    let x = px_x0 + ((wx - world_min[0]) * scale).round() as isize;
                    fill_rect_clipped(pixels, img_w, img_h, x, px_y0, 1, page_px_h, line);
                }
            }
            for iy in start_y..=end_y {
                let wy = iy as f32 * PATTERN_STEP;
                if wy >= world_min[1] && wy <= world_max[1] {
                    let y = px_y0 + ((wy - world_min[1]) * scale).round() as isize;
                    fill_rect_clipped(pixels, img_w, img_h, px_x0, y, page_px_w, 1, line);
                }
            }
        }
        BackgroundStyle::Lined => {
            let line = color_f32_to_u8([0.83, 0.82, 0.79, 0.9]);
            for iy in start_y..=end_y {
                let wy = iy as f32 * PATTERN_STEP;
                if wy >= world_min[1] && wy <= world_max[1] {
                    let y = px_y0 + ((wy - world_min[1]) * scale).round() as isize;
                    fill_rect_clipped(pixels, img_w, img_h, px_x0, y, page_px_w, 1, line);
                }
            }
        }
        BackgroundStyle::Dots => {
            let dot = color_f32_to_u8([0.74, 0.72, 0.68, 0.9]);
            let d = (2.0 * scale).round().max(2.0) as isize;
            for ix in start_x..=end_x {
                let wx = ix as f32 * PATTERN_STEP;
                if wx < world_min[0] || wx > world_max[0] {
                    continue;
                }
                let x = px_x0 + ((wx - world_min[0]) * scale).round() as isize;
                for iy in start_y..=end_y {
                    let wy = iy as f32 * PATTERN_STEP;
                    if wy < world_min[1] || wy > world_max[1] {
                        continue;
                    }
                    let y = px_y0 + ((wy - world_min[1]) * scale).round() as isize;
                    fill_rect_clipped(pixels, img_w, img_h, x - d / 2, y - d / 2, d, d, dot);
                }
            }
        }
    }
}

fn rasterize_pen_stroke<F>(
    pixels: &mut [u8],
    img_w: usize,
    img_h: usize,
    stroke: &Stroke,
    scale: f32,
    to_px: F,
) where
    F: Fn(f32, f32) -> [f32; 2],
{
    let color = color_f32_to_u8(stroke.color);
    let pts = &stroke.points;
    if pts.is_empty() {
        return;
    }
    if pts.len() == 1 {
        let c = to_px(pts[0].x, pts[0].y);
        let r = (stroke.half_width_at_pressure(pts[0].pressure) * scale).max(0.75);
        rasterize_capsule(pixels, img_w, img_h, c, c, r, r, color);
        return;
    }
    for pair in pts.windows(2) {
        let a = to_px(pair[0].x, pair[0].y);
        let b = to_px(pair[1].x, pair[1].y);
        let ra = (stroke.half_width_at_pressure(pair[0].pressure) * scale).max(0.6);
        let rb = (stroke.half_width_at_pressure(pair[1].pressure) * scale).max(0.6);
        rasterize_capsule(pixels, img_w, img_h, a, b, ra, rb, color);
    }
}

fn rasterize_highlighter_stroke<F>(
    pixels: &mut [u8],
    img_w: usize,
    img_h: usize,
    stroke: &Stroke,
    scale: f32,
    to_px: F,
) where
    F: Fn(f32, f32) -> [f32; 2],
{
    let pts = &stroke.points;
    if pts.is_empty() {
        return;
    }
    // Compute pixel-space bounding box of this stroke to allocate a tiny per-stroke coverage mask
    // so overlapping capsules never double-darken a single highlighter stroke.
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut max_r = 1.0_f32;

    let px_pts: Vec<([f32; 2], f32)> = pts
        .iter()
        .map(|p| {
            let pp = to_px(p.x, p.y);
            let r = (stroke.half_width_at_pressure(p.pressure) * scale).max(1.0);
            min_x = min_x.min(pp[0]);
            min_y = min_y.min(pp[1]);
            max_x = max_x.max(pp[0]);
            max_y = max_y.max(pp[1]);
            max_r = max_r.max(r);
            (pp, r)
        })
        .collect();

    let x0 = ((min_x - max_r - 2.0).floor() as isize).max(0);
    let y0 = ((min_y - max_r - 2.0).floor() as isize).max(0);
    let x1 = ((max_x + max_r + 2.0).ceil() as isize).min(img_w as isize);
    let y1 = ((max_y + max_r + 2.0).ceil() as isize).min(img_h as isize);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let mw = (x1 - x0) as usize;
    let mh = (y1 - y0) as usize;
    let mut mask = vec![0.0_f32; mw * mh];

    let stamp = |a: [f32; 2], b: [f32; 2], ra: f32, rb: f32, mask: &mut [f32]| {
        let sx = ((a[0].min(b[0]) - ra.max(rb) - 1.5).floor() as isize).max(x0);
        let sy = ((a[1].min(b[1]) - ra.max(rb) - 1.5).floor() as isize).max(y0);
        let ex = ((a[0].max(b[0]) + ra.max(rb) + 1.5).ceil() as isize).min(x1);
        let ey = ((a[1].max(b[1]) + ra.max(rb) + 1.5).ceil() as isize).min(y1);
        let abx = b[0] - a[0];
        let aby = b[1] - a[1];
        let len_sq = abx * abx + aby * aby;
        for py in sy..ey {
            for px in sx..ex {
                let fx = px as f32 + 0.5;
                let fy = py as f32 + 0.5;
                let t = if len_sq <= 1e-4 {
                    0.0
                } else {
                    (((fx - a[0]) * abx + (fy - a[1]) * aby) / len_sq).clamp(0.0, 1.0)
                };
                let cx = a[0] + abx * t;
                let cy = a[1] + aby * t;
                let r = ra + (rb - ra) * t;
                let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
                let cov = (r + 0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let midx = (py - y0) as usize * mw + (px - x0) as usize;
                    if cov > mask[midx] {
                        mask[midx] = cov;
                    }
                }
            }
        }
    };

    if px_pts.len() == 1 {
        stamp(
            px_pts[0].0,
            px_pts[0].0,
            px_pts[0].1,
            px_pts[0].1,
            &mut mask,
        );
    } else {
        for pair in px_pts.windows(2) {
            stamp(pair[0].0, pair[1].0, pair[0].1, pair[1].1, &mut mask);
        }
    }

    let color = color_f32_to_u8(stroke.color);
    for my in 0..mh {
        for mx in 0..mw {
            let cov = mask[my * mw + mx];
            if cov > 0.001 {
                blend_pixel(
                    pixels,
                    img_w,
                    x0 + mx as isize,
                    y0 + my as isize,
                    color,
                    cov,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn rasterize_capsule(
    pixels: &mut [u8],
    img_w: usize,
    img_h: usize,
    a: [f32; 2],
    b: [f32; 2],
    ra: f32,
    rb: f32,
    color: [u8; 4],
) {
    let max_r = ra.max(rb) + 1.5;
    let sx = ((a[0].min(b[0]) - max_r).floor() as isize).max(0);
    let sy = ((a[1].min(b[1]) - max_r).floor() as isize).max(0);
    let ex = ((a[0].max(b[0]) + max_r).ceil() as isize).min(img_w as isize);
    let ey = ((a[1].max(b[1]) + max_r).ceil() as isize).min(img_h as isize);

    let abx = b[0] - a[0];
    let aby = b[1] - a[1];
    let len_sq = abx * abx + aby * aby;

    for py in sy..ey {
        for px in sx..ex {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let t = if len_sq <= 1e-4 {
                0.0
            } else {
                (((fx - a[0]) * abx + (fy - a[1]) * aby) / len_sq).clamp(0.0, 1.0)
            };
            let cx = a[0] + abx * t;
            let cy = a[1] + aby * t;
            let r = ra + (rb - ra) * t;
            let dist = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let cov = (r + 0.6 - dist).clamp(0.0, 1.0);
            if cov > 0.001 {
                blend_pixel(pixels, img_w, px, py, color, cov);
            }
        }
    }
}

fn rasterize_textbox_bitmap(
    pixels: &mut [u8],
    img_w: usize,
    img_h: usize,
    tb: &TextBox,
    origin: [f32; 2],
    scale: f32,
) {
    if tb.text.trim().is_empty() {
        return;
    }
    let color = color_f32_to_u8(tb.color);
    let px_scale = ((tb.font_size * scale) / 7.0).round().max(1.0) as isize;
    let adv_x = px_scale * 6;
    let adv_y = px_scale * 9;
    let lines = wrap_text_for_width(&tb.text, tb.width, tb.font_size, tb.font);

    for (li, line) in lines.iter().enumerate() {
        let ly = origin[1].round() as isize + li as isize * adv_y;
        let mut lx = origin[0].round() as isize;
        for ch in line.chars() {
            let glyph = glyph_5x7(ch);
            for (row, bits) in glyph.iter().enumerate() {
                for col in 0..5 {
                    if (bits >> (4 - col)) & 1 == 1 {
                        fill_rect_clipped(
                            pixels,
                            img_w,
                            img_h,
                            lx + col * px_scale,
                            ly + row as isize * px_scale,
                            px_scale,
                            px_scale,
                            color,
                        );
                    }
                }
            }
            lx += adv_x;
        }
    }
}

/// Compact 5x7 bitmap glyphs for PNG export of ASCII + German umlauts.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x0E, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'Ä' | 'ä' => [0x0A, 0x00, 0x0E, 0x11, 0x1F, 0x11, 0x11],
        'Ö' | 'ö' => [0x0A, 0x00, 0x0E, 0x11, 0x11, 0x11, 0x0E],
        'Ü' | 'ü' => [0x0A, 0x00, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'ß' => [0x0C, 0x12, 0x14, 0x12, 0x11, 0x12, 0x10],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '-' | '–' | '—' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '=' => [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '?' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        ' ' => [0x00; 7],
        _ => [0x00, 0x0E, 0x0A, 0x0A, 0x0A, 0x0E, 0x00],
    }
}

fn encode_png_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // color type RGBA
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    write_png_chunk(&mut out, *b"IHDR", &ihdr);

    // Build filtered scanlines (filter type 0 = None)
    let row_bytes = width as usize * 4;
    let mut raw = Vec::with_capacity((row_bytes + 1) * height as usize);
    for row in rgba.chunks_exact(row_bytes) {
        raw.push(0);
        raw.extend_from_slice(row);
    }

    let zlib = wrap_zlib_stored(&raw);
    write_png_chunk(&mut out, *b"IDAT", &zlib);
    write_png_chunk(&mut out, *b"IEND", &[]);
    out
}

fn wrap_zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut z = Vec::with_capacity(data.len() + 6 + (data.len() / 65535 + 1) * 5);
    z.push(0x78);
    z.push(0x01);

    let mut offset = 0usize;
    while offset < data.len() {
        let chunk_len = (data.len() - offset).min(65535);
        let is_final = offset + chunk_len == data.len();
        z.push(if is_final { 1 } else { 0 });
        let len_u16 = chunk_len as u16;
        z.extend_from_slice(&len_u16.to_le_bytes());
        z.extend_from_slice(&(!len_u16).to_le_bytes());
        z.extend_from_slice(&data[offset..offset + chunk_len]);
        offset += chunk_len;
    }

    if data.is_empty() {
        z.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    }

    let adler = adler32(data);
    z.extend_from_slice(&adler.to_be_bytes());
    z
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&chunk_type);
    out.extend_from_slice(data);
    let mut crc_buf = Vec::with_capacity(4 + data.len());
    crc_buf.extend_from_slice(&chunk_type);
    crc_buf.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut a = 1u32;
    let mut b = 0u32;
    // Process in 5552-byte chunks to avoid overflowing u32 before taking modulo.
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += byte as u32;
            b += a;
        }
        a %= MOD;
        b %= MOD;
    }
    (b << 16) | a
}

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut j = 0;
        while j < 8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
            j += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc = CRC32_TABLE[((crc ^ byte as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Export-Ordner konnte nicht erstellt werden: {e}"))?;
        }
    }
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    fs::write(&tmp, bytes).map_err(|e| format!("Export fehlgeschlagen: {e}"))?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Export-Umbenennen fehlgeschlagen: {e}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BookViewMode, StrokePoint};

    fn sample_doc() -> Document {
        let mut doc = Document::new();
        doc.layout = PageLayout::FixedA4 {
            page_count: 2,
            view_mode: BookViewMode::Spread,
        };
        let mut hl = Stroke::new_with_kind(
            StrokeKind::Highlighter,
            [0.98, 0.87, 0.22, 0.36],
            18.0,
            StrokePoint::new(-100.0, 120.0, 0.8),
        );
        hl.points.push(StrokePoint::new(100.0, 120.0, 0.8));
        doc.strokes.push(hl);

        let mut pen = Stroke::new(
            [0.1, 0.1, 0.1, 1.0],
            4.0,
            StrokePoint::new(-80.0, 120.0, 0.7),
        );
        pen.points.push(StrokePoint::new(80.0, 140.0, 0.9));
        doc.strokes.push(pen);

        let mut tb = TextBox::new([-120.0, 200.0], [0.1, 0.2, 0.5, 1.0], 18.0);
        tb.text = "Prüfung: äöü ÄÖÜ ß!".to_string();
        doc.text_boxes.push(tb);
        let mut tb_code = TextBox::new_with_font(
            [-120.0, 320.0],
            [0.1, 0.2, 0.5, 1.0],
            16.0,
            TextFont::CascadiaCode,
        );
        tb_code.text = "fn main() {}".to_string();
        doc.text_boxes.push(tb_code);
        doc
    }

    #[test]
    fn export_pdf_writes_valid_multipage_a4_pdf() {
        let path = std::env::temp_dir().join(format!("drawrust_test_{}.pdf", uuid::Uuid::new_v4()));
        let doc = sample_doc();
        let ws_root =
            std::env::temp_dir().join(format!("drawrust_exp_ws_{}", uuid::Uuid::new_v4()));
        let opts = PdfExportOptions::default();
        export_pdf(&path, &doc, &ws_root, &opts).expect("pdf export should succeed");

        let bytes = fs::read(&path).expect("read pdf");
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains("/Count 2"));
        assert!(text.contains("/F2"));
        assert!(text.contains("/Courier"));
        assert!(text.contains("re W n"));
        assert!(text.contains("%%EOF"));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn export_pdf_single_page_merges_fixed_a4() {
        let path =
            std::env::temp_dir().join(format!("drawrust_test_single_{}.pdf", uuid::Uuid::new_v4()));
        let doc = sample_doc();
        let opts = PdfExportOptions {
            page_mode: PdfPageMode::SinglePage,
            orientation: PdfOrientation::Portrait,
            include_background: true,
        };
        let ws_root =
            std::env::temp_dir().join(format!("drawrust_exp_ws_{}", uuid::Uuid::new_v4()));
        export_pdf(&path, &doc, &ws_root, &opts).expect("single page pdf export should succeed");

        let bytes = fs::read(&path).expect("read pdf");
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/Count 1"));
        assert!(text.contains("/MediaBox [0 0 595.28 1683.78]"));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn export_pdf_split_a4_vertical_splits_tall_scroll() {
        let path =
            std::env::temp_dir().join(format!("drawrust_test_scroll_{}.pdf", uuid::Uuid::new_v4()));
        let mut doc = Document::new();
        doc.layout = PageLayout::Infinite {
            width: InfiniteWidth::A4Width,
        };
        let mut tall = Stroke::new([0.1, 0.1, 0.1, 1.0], 3.0, StrokePoint::new(0.0, 100.0, 0.8));
        tall.points.push(StrokePoint::new(0.0, 2600.0, 0.8));
        doc.strokes.push(tall);

        let opts = PdfExportOptions {
            page_mode: PdfPageMode::SplitA4Vertical,
            orientation: PdfOrientation::Portrait,
            include_background: true,
        };
        let ws_root =
            std::env::temp_dir().join(format!("drawrust_exp_ws_{}", uuid::Uuid::new_v4()));
        export_pdf(&path, &doc, &ws_root, &opts).expect("tall scroll split export should succeed");

        let bytes = fs::read(&path).expect("read pdf");
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/Count 3"));
        assert!(text.contains("re W n"));
        assert!(
            preview_pdf_export(doc.layout, document_content_bounds(&doc), &opts)
                .contains("3 A4-Seiten")
        );

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn export_pdf_split_a4_grid_skips_empty_tiles() {
        let path =
            std::env::temp_dir().join(format!("drawrust_test_grid_{}.pdf", uuid::Uuid::new_v4()));
        let mut doc = Document::new();
        doc.layout = PageLayout::Infinite {
            width: InfiniteWidth::Unbounded,
        };
        // Top-left and bottom-right corners only -> diagonal empty tiles should be skipped.
        doc.strokes.push(Stroke::new(
            [0.1, 0.1, 0.1, 1.0],
            3.0,
            StrokePoint::new(0.0, 0.0, 0.8),
        ));
        doc.strokes.push(Stroke::new(
            [0.1, 0.1, 0.1, 1.0],
            3.0,
            StrokePoint::new(1800.0, 2400.0, 0.8),
        ));

        let opts = PdfExportOptions {
            page_mode: PdfPageMode::SplitA4Grid,
            orientation: PdfOrientation::Portrait,
            include_background: true,
        };
        let pages = partition_pdf_pages(&doc, &opts);
        assert_eq!(pages.len(), 2);

        let ws_root =
            std::env::temp_dir().join(format!("drawrust_exp_ws_{}", uuid::Uuid::new_v4()));
        export_pdf(&path, &doc, &ws_root, &opts).expect("grid pdf export should succeed");
        let bytes = fs::read(&path).expect("read pdf");
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/Count 2"));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn export_pdf_landscape_and_no_background() {
        let path =
            std::env::temp_dir().join(format!("drawrust_test_land_{}.pdf", uuid::Uuid::new_v4()));
        let mut doc = Document::new();
        doc.layout = PageLayout::Infinite {
            width: InfiniteWidth::A4Width,
        };
        doc.background = BackgroundStyle::Grid;
        doc.strokes.push(Stroke::new(
            [0.1, 0.1, 0.1, 1.0],
            3.0,
            StrokePoint::new(0.0, 100.0, 0.8),
        ));

        let opts = PdfExportOptions {
            page_mode: PdfPageMode::SplitA4Vertical,
            orientation: PdfOrientation::Landscape,
            include_background: false,
        };
        let ws_root =
            std::env::temp_dir().join(format!("drawrust_exp_ws_{}", uuid::Uuid::new_v4()));
        export_pdf(&path, &doc, &ws_root, &opts).expect("landscape pdf export should succeed");

        let bytes = fs::read(&path).expect("read pdf");
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/MediaBox [0 0 841.89 595.28]"));
        assert!(!text.contains("0.850 0.840 0.810 RG"));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn export_png_writes_valid_png_file() {
        let path_a4 =
            std::env::temp_dir().join(format!("drawrust_test_{}_a4.png", uuid::Uuid::new_v4()));
        let path_inf =
            std::env::temp_dir().join(format!("drawrust_test_{}_inf.png", uuid::Uuid::new_v4()));

        let ws_root =
            std::env::temp_dir().join(format!("drawrust_exp_ws_{}", uuid::Uuid::new_v4()));
        let (asset_id, _, _) = crate::storage::assets::store_rgba_image(
            &ws_root,
            2,
            2,
            &[
                255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 255, 255, 255, 0, 255,
            ],
        )
        .expect("store test asset");

        let mut doc_a4 = sample_doc();
        doc_a4.images.push(CanvasImage::new(
            asset_id.clone(),
            [-100.0, 260.0],
            [180.0, 90.0],
        ));
        let pdf_with_img =
            std::env::temp_dir().join(format!("drawrust_test_img_{}.pdf", uuid::Uuid::new_v4()));
        export_pdf(
            &pdf_with_img,
            &doc_a4,
            &ws_root,
            &PdfExportOptions::default(),
        )
        .expect("pdf with image should succeed");
        let pdf_bytes = fs::read(&pdf_with_img).expect("read pdf with image");
        let pdf_text = String::from_utf8_lossy(&pdf_bytes);
        assert!(pdf_text.contains("/Subtype /Image"));
        assert!(pdf_text.contains("/SMask"));
        assert!(pdf_text.contains("/Im0 Do"));

        export_png(&path_a4, &doc_a4, &ws_root).expect("a4 png export should succeed");
        let bytes = fs::read(&path_a4).expect("read png");
        assert_eq!(&bytes[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        assert!(bytes.windows(4).any(|w| w == b"IHDR"));
        assert!(bytes.windows(4).any(|w| w == b"IEND"));

        let mut doc_inf = Document::new();
        doc_inf.strokes.push(Stroke::new(
            [0.1, 0.1, 0.1, 1.0],
            3.0,
            StrokePoint::new(0.0, 0.0, 0.8),
        ));
        export_png(&path_inf, &doc_inf, &ws_root).expect("infinite png export should succeed");
        let bytes_inf = fs::read(&path_inf).expect("read inf png");
        assert_eq!(&bytes_inf[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);

        let _ = fs::remove_file(&path_a4);
        let _ = fs::remove_file(&path_inf);
        let _ = fs::remove_file(&pdf_with_img);
        let _ = fs::remove_dir_all(&ws_root);
    }
}
