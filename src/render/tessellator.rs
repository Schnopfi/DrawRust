use bytemuck::{Pod, Zeroable};

use crate::input::Camera;
use crate::model::document::{A4_HEIGHT, A4_SPINE_GAP, A4_WIDTH};
use crate::model::{BackgroundStyle, BookViewMode, Document, InfiniteWidth, PageLayout, Stroke};

const DISC_SEGMENTS: usize = 12;
const PATTERN_STEP: f32 = 32.0;

// Refined subtle journal accents for world-space canvas
const SPINE_ACCENT: [f32; 4] = [0.620, 0.482, 0.337, 1.0]; // #9E7B56 muted warm tan
const PAGE_BORDER: [f32; 4] = [0.788, 0.753, 0.694, 1.0]; // #C9C0B1 warm stone border
const SPINE_SHADOW: [f32; 4] = [0.22, 0.18, 0.14, 0.05];
const BOOK_DROP_SHADOW: [f32; 4] = [0.18, 0.16, 0.13, 0.09];
const SCROLL_SIDE_SHADOW: [f32; 4] = [0.18, 0.16, 0.13, 0.07];

const MOCHA_DESK: [f32; 4] = [0.067, 0.067, 0.106, 1.0]; // Crust #11111B
const MOCHA_SPINE: [f32; 4] = [0.345, 0.357, 0.439, 1.0]; // Surface2 #585B70
const MOCHA_BORDER: [f32; 4] = [0.271, 0.278, 0.353, 1.0]; // Surface1 #45475A
const MOCHA_DROP_SHADOW: [f32; 4] = [0.02, 0.02, 0.04, 0.35];

/// Returns the canvas clear color honoring Catppuccin Mocha dark mode while keeping
/// the writing surface itself bright paper white in every layout.
pub fn canvas_clear_color(doc: &Document, dark_mode: bool) -> [f32; 4] {
    if !dark_mode {
        return doc.canvas_clear_color();
    }
    match doc.layout {
        PageLayout::Infinite {
            width: InfiniteWidth::Unbounded,
        } => doc.background_color,
        PageLayout::Infinite {
            width: InfiniteWidth::A4Width,
        }
        | PageLayout::FixedA4 { .. } => MOCHA_DESK,
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct CanvasVertex {
    pub pos: [f32; 2],
    pub color: [f32; 4],
}

impl CanvasVertex {
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<CanvasVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute {
                offset: 0,
                shader_location: 0,
                format: wgpu::VertexFormat::Float32x2,
            },
            wgpu::VertexAttribute {
                offset: std::mem::size_of::<[f32; 2]>() as wgpu::BufferAddress,
                shader_location: 1,
                format: wgpu::VertexFormat::Float32x4,
            },
        ],
    };
}

/// Reusable scratch buffers for stroke ribbon tessellation (zero per-stroke heap allocations).
#[derive(Default)]
pub struct TessellatorScratch {
    clean: Vec<([f32; 2], f32)>,
    normals: Vec<[f32; 2]>,
}

/// Tessellates a pressure-sensitive stroke into triangles with round caps and joins.
#[cfg(test)]
pub fn tessellate_stroke(
    stroke: &Stroke,
    vertices: &mut Vec<CanvasVertex>,
    indices: &mut Vec<u32>,
) {
    let mut scratch = TessellatorScratch::default();
    tessellate_stroke_offset_with_scratch(stroke, [0.0, 0.0], &mut scratch, vertices, indices);
}

/// Tessellates a pressure-sensitive stroke translated by `offset` (`[dx, dy]`).
/// Both pens and highlighters use a continuous non-overlapping mitered ribbon with outward
/// semicircle end caps — ~8× fewer vertices than per-point discs and uniform translucent ink.
#[cfg(test)]
pub fn tessellate_stroke_offset(
    stroke: &Stroke,
    offset: [f32; 2],
    vertices: &mut Vec<CanvasVertex>,
    indices: &mut Vec<u32>,
) {
    let mut scratch = TessellatorScratch::default();
    tessellate_stroke_offset_with_scratch(stroke, offset, &mut scratch, vertices, indices);
}

/// Same as `tessellate_stroke_offset`, reusing caller-owned scratch vectors to avoid allocations.
pub fn tessellate_stroke_offset_with_scratch(
    stroke: &Stroke,
    offset: [f32; 2],
    scratch: &mut TessellatorScratch,
    vertices: &mut Vec<CanvasVertex>,
    indices: &mut Vec<u32>,
) {
    let pts = &stroke.points;
    if pts.is_empty() {
        return;
    }
    let color = stroke.color;
    let [ox, oy] = offset;

    // Deduplicate near-identical consecutive points so segment normals are always well-defined.
    // Always keep the last point so short strokes never collapse prematurely.
    let clean = &mut scratch.clean;
    clean.clear();
    let last_idx = pts.len() - 1;
    let min_dist_sq = 1e-2_f32; // 0.1 world unit
    for (idx, p) in pts.iter().enumerate() {
        let pos = [p.x + ox, p.y + oy];
        let r = stroke.half_width_at_pressure(p.pressure).max(0.5);
        if idx != last_idx {
            if let Some((prev, _)) = clean.last() {
                let dx = pos[0] - prev[0];
                let dy = pos[1] - prev[1];
                if dx * dx + dy * dy < min_dist_sq {
                    continue;
                }
            }
        }
        clean.push((pos, r));
    }
    if clean.len() >= 2 {
        let a = clean[clean.len() - 2].0;
        let b = clean[clean.len() - 1].0;
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        if dx * dx + dy * dy < 1e-4 {
            clean.pop();
        }
    }

    if clean.is_empty() {
        return;
    }
    if clean.len() == 1 {
        let (pos, r) = clean[0];
        let segs = if r <= 3.0 { 8 } else { DISC_SEGMENTS };
        push_disc_segs(pos, r, color, segs, vertices, indices);
        return;
    }

    // Compute unit normals for each segment.
    let seg_count = clean.len() - 1;
    let normals = &mut scratch.normals;
    normals.clear();
    for i in 0..seg_count {
        let a = clean[i].0;
        let b = clean[i + 1].0;
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = (dx * dx + dy * dy).sqrt().max(1e-5);
        normals.push([-dy / len, dx / len]);
    }

    let base_idx = vertices.len() as u32;
    for i in 0..clean.len() {
        let (pos, r) = clean[i];
        let (nx, ny) = if i == 0 {
            (normals[0][0] * r, normals[0][1] * r)
        } else if i == seg_count {
            (normals[seg_count - 1][0] * r, normals[seg_count - 1][1] * r)
        } else {
            let n0 = normals[i - 1];
            let n1 = normals[i];
            let dot = n0[0] * n1[0] + n0[1] * n1[1];
            if dot < -0.25 {
                // Sharp reversal: avoid extreme miter spikes or twisted ribbons
                (n1[0] * r, n1[1] * r)
            } else {
                let bx = n0[0] + n1[0];
                let by = n0[1] + n1[1];
                let blen = (bx * bx + by * by).sqrt();
                if blen < 1e-4 {
                    (n1[0] * r, n1[1] * r)
                } else {
                    let ux = bx / blen;
                    let uy = by / blen;
                    let denom = (ux * n1[0] + uy * n1[1]).max(0.625); // clamp miter scale <= 1.6
                    let scale = (r / denom).min(r * 1.6);
                    (ux * scale, uy * scale)
                }
            }
        };

        vertices.push(CanvasVertex {
            pos: [pos[0] + nx, pos[1] + ny],
            color,
        });
        vertices.push(CanvasVertex {
            pos: [pos[0] - nx, pos[1] - ny],
            color,
        });
    }

    for i in 0..seg_count as u32 {
        let v = base_idx + i * 2;
        indices.extend_from_slice(&[v, v + 1, v + 2, v + 2, v + 1, v + 3]);
    }

    // Outward semicircle cap at the start point (facing opposite segment 0 direction).
    let (start_pos, start_r) = clean[0];
    let n_start = normals[0];
    let start_angle = n_start[1].atan2(n_start[0]);
    let start_half_segs = if start_r <= 3.0 { 4 } else { DISC_SEGMENTS / 2 };
    push_semicircle(
        start_pos,
        start_r,
        start_angle,
        true,
        start_half_segs,
        color,
        vertices,
        indices,
    );

    // Outward semicircle cap at the end point (facing along the last segment direction).
    let (end_pos, end_r) = clean[seg_count];
    let n_end = normals[seg_count - 1];
    let end_angle = n_end[1].atan2(n_end[0]);
    let end_half_segs = if end_r <= 3.0 { 4 } else { DISC_SEGMENTS / 2 };
    push_semicircle(
        end_pos,
        end_r,
        end_angle,
        false,
        end_half_segs,
        color,
        vertices,
        indices,
    );
}

#[allow(clippy::too_many_arguments)]
fn push_semicircle(
    center: [f32; 2],
    radius: f32,
    normal_angle: f32,
    is_start: bool,
    half_segs: usize,
    color: [f32; 4],
    vertices: &mut Vec<CanvasVertex>,
    indices: &mut Vec<u32>,
) {
    let center_idx = vertices.len() as u32;
    vertices.push(CanvasVertex { pos: center, color });

    let dir = if is_start { 1.0 } else { -1.0 };
    for i in 0..=half_segs {
        let frac = i as f32 / half_segs as f32;
        let angle = normal_angle + dir * frac * std::f32::consts::PI;
        vertices.push(CanvasVertex {
            pos: [
                center[0] + angle.cos() * radius,
                center[1] + angle.sin() * radius,
            ],
            color,
        });
    }

    for i in 0..half_segs as u32 {
        indices.extend_from_slice(&[center_idx, center_idx + 1 + i, center_idx + 2 + i]);
    }
}

fn push_disc_segs(
    center: [f32; 2],
    radius: f32,
    color: [f32; 4],
    segs: usize,
    vertices: &mut Vec<CanvasVertex>,
    indices: &mut Vec<u32>,
) {
    let center_idx = vertices.len() as u32;
    vertices.push(CanvasVertex { pos: center, color });

    for i in 0..=segs {
        let angle = (i as f32 / segs as f32) * std::f32::consts::TAU;
        vertices.push(CanvasVertex {
            pos: [
                center[0] + angle.cos() * radius,
                center[1] + angle.sin() * radius,
            ],
            color,
        });
    }

    for i in 0..segs as u32 {
        indices.extend_from_slice(&[center_idx, center_idx + 1 + i, center_idx + 2 + i]);
    }
}

/// Tessellates the document background:
/// - `Infinite { width: Unbounded }`: full-screen clean ivory paper with fixed-size pattern.
/// - `Infinite { width: A4Width }`: vertical paper scroll strip (A4 width, infinite height)
///   with soft side shadows, thin warm-stone borders, and clipped pattern.
/// - `FixedA4 { page_count }`: stacked A4 pages with a slim warm leather spine accent and soft shadow.
pub fn tessellate_background(
    camera: &Camera,
    viewport: [f32; 2],
    doc: &Document,
    active_spread: u32,
    dark_mode: bool,
    vertices: &mut Vec<CanvasVertex>,
    indices: &mut Vec<u32>,
) {
    let min_world = camera.screen_to_world([0.0, 0.0], viewport);
    let max_world = camera.screen_to_world(viewport, viewport);

    let paper_color = doc.background_color;
    let spine_color = if dark_mode { MOCHA_SPINE } else { SPINE_ACCENT };
    let border_color = if dark_mode { MOCHA_BORDER } else { PAGE_BORDER };
    let spine_shadow_color = SPINE_SHADOW;
    let drop_shadow_color = if dark_mode {
        MOCHA_DROP_SHADOW
    } else {
        BOOK_DROP_SHADOW
    };
    let scroll_shadow_color = if dark_mode {
        MOCHA_DROP_SHADOW
    } else {
        SCROLL_SIDE_SHADOW
    };

    match doc.layout {
        PageLayout::Infinite {
            width: InfiniteWidth::Unbounded,
        } => {
            tessellate_pattern_in_rect(
                min_world,
                max_world,
                camera.zoom,
                doc.background,
                true,
                vertices,
                indices,
            );
        }
        PageLayout::Infinite {
            width: InfiniteWidth::A4Width,
        } => {
            let half_w = A4_WIDTH * 0.5;
            let smin = [-half_w, min_world[1] - 4.0];
            let smax = [half_w, max_world[1] + 4.0];
            let border = 1.0 / camera.zoom;

            if smax[0] + 12.0 >= min_world[0] && smin[0] - 12.0 <= max_world[0] {
                push_rect(
                    smax[0],
                    smin[1],
                    smax[0] + 6.0,
                    smax[1],
                    scroll_shadow_color,
                    vertices,
                    indices,
                );
                push_rect(
                    smin[0] - 3.0,
                    smin[1],
                    smin[0],
                    smax[1],
                    scroll_shadow_color,
                    vertices,
                    indices,
                );

                push_rect(
                    smin[0],
                    smin[1],
                    smax[0],
                    smax[1],
                    paper_color,
                    vertices,
                    indices,
                );

                let clip_min = [smin[0].max(min_world[0]), min_world[1]];
                let clip_max = [smax[0].min(max_world[0]), max_world[1]];
                if clip_min[0] < clip_max[0] && clip_min[1] < clip_max[1] {
                    tessellate_pattern_in_rect(
                        clip_min,
                        clip_max,
                        camera.zoom,
                        doc.background,
                        false,
                        vertices,
                        indices,
                    );
                }

                push_rect(
                    smin[0] - border,
                    smin[1],
                    smin[0],
                    smax[1],
                    border_color,
                    vertices,
                    indices,
                );
                push_rect(
                    smax[0],
                    smin[1],
                    smax[0] + border,
                    smax[1],
                    border_color,
                    vertices,
                    indices,
                );
            }
        }
        PageLayout::FixedA4 {
            page_count,
            view_mode: BookViewMode::Spread,
        } => {
            let border = 1.0 / camera.zoom;
            let cover_pad = 10.0;
            let left_idx = active_spread.saturating_mul(2);
            let has_right = left_idx + 1 < page_count;

            let spread_min_x = -A4_WIDTH - A4_SPINE_GAP * 0.5;
            let spread_max_x = if has_right {
                A4_WIDTH + A4_SPINE_GAP * 0.5
            } else {
                A4_SPINE_GAP * 0.5
            };

            let cover_min = [spread_min_x - cover_pad, -cover_pad];
            let cover_max = [spread_max_x + cover_pad, A4_HEIGHT + cover_pad];

            if cover_max[0] + 12.0 >= min_world[0]
                && cover_min[0] - 4.0 <= max_world[0]
                && cover_max[1] + 12.0 >= min_world[1]
                && cover_min[1] - 4.0 <= max_world[1]
            {
                push_rect(
                    cover_min[0] + 6.0,
                    cover_min[1] + 6.0,
                    cover_max[0] + 6.0,
                    cover_max[1] + 6.0,
                    drop_shadow_color,
                    vertices,
                    indices,
                );

                push_rect(
                    cover_min[0],
                    cover_min[1],
                    cover_max[0],
                    cover_max[1],
                    spine_color,
                    vertices,
                    indices,
                );

                for page_idx in [left_idx, left_idx + 1] {
                    if page_idx >= page_count {
                        continue;
                    }
                    let Some((pmin, pmax)) =
                        PageLayout::a4_display_rect(page_idx, BookViewMode::Spread, active_spread)
                    else {
                        continue;
                    };

                    push_rect(
                        pmin[0],
                        pmin[1],
                        pmax[0],
                        pmax[1],
                        paper_color,
                        vertices,
                        indices,
                    );

                    let is_left = page_idx == left_idx;
                    if is_left {
                        push_rect(
                            pmax[0] - 10.0,
                            pmin[1],
                            pmax[0],
                            pmax[1],
                            spine_shadow_color,
                            vertices,
                            indices,
                        );
                    } else {
                        push_rect(
                            pmin[0],
                            pmin[1],
                            pmin[0] + 10.0,
                            pmax[1],
                            spine_shadow_color,
                            vertices,
                            indices,
                        );
                    }

                    let clip_min = [pmin[0].max(min_world[0]), pmin[1].max(min_world[1])];
                    let clip_max = [pmax[0].min(max_world[0]), pmax[1].min(max_world[1])];
                    if clip_min[0] < clip_max[0] && clip_min[1] < clip_max[1] {
                        tessellate_pattern_in_rect(
                            clip_min,
                            clip_max,
                            camera.zoom,
                            doc.background,
                            false,
                            vertices,
                            indices,
                        );
                    }

                    push_rect(
                        pmin[0],
                        pmin[1],
                        pmax[0],
                        pmin[1] + border,
                        border_color,
                        vertices,
                        indices,
                    );
                    push_rect(
                        pmin[0],
                        pmax[1] - border,
                        pmax[0],
                        pmax[1],
                        border_color,
                        vertices,
                        indices,
                    );
                    push_rect(
                        pmin[0],
                        pmin[1],
                        pmin[0] + border,
                        pmax[1],
                        border_color,
                        vertices,
                        indices,
                    );
                    push_rect(
                        pmax[0] - border,
                        pmin[1],
                        pmax[0],
                        pmax[1],
                        border_color,
                        vertices,
                        indices,
                    );
                }
            }
        }
        PageLayout::FixedA4 {
            page_count,
            view_mode: BookViewMode::Vertical,
        } => {
            let spine_w = 8.0;
            let border = 1.0 / camera.zoom;

            for page_idx in 0..page_count {
                let (pmin, pmax) = PageLayout::a4_page_rect(page_idx);
                let outer_min = [pmin[0] - spine_w, pmin[1]];

                if pmax[0] + 10.0 < min_world[0]
                    || outer_min[0] - 4.0 > max_world[0]
                    || pmax[1] + 10.0 < min_world[1]
                    || outer_min[1] - 4.0 > max_world[1]
                {
                    continue;
                }

                push_rect(
                    outer_min[0] + 5.0,
                    pmin[1] + 5.0,
                    pmax[0] + 5.0,
                    pmax[1] + 5.0,
                    drop_shadow_color,
                    vertices,
                    indices,
                );

                push_rect(
                    outer_min[0],
                    pmin[1],
                    pmin[0],
                    pmax[1],
                    spine_color,
                    vertices,
                    indices,
                );

                push_rect(
                    pmin[0],
                    pmin[1],
                    pmax[0],
                    pmax[1],
                    paper_color,
                    vertices,
                    indices,
                );

                push_rect(
                    pmin[0],
                    pmin[1],
                    pmin[0] + 6.0,
                    pmax[1],
                    spine_shadow_color,
                    vertices,
                    indices,
                );

                let clip_min = [pmin[0].max(min_world[0]), pmin[1].max(min_world[1])];
                let clip_max = [pmax[0].min(max_world[0]), pmax[1].min(max_world[1])];
                if clip_min[0] < clip_max[0] && clip_min[1] < clip_max[1] {
                    tessellate_pattern_in_rect(
                        clip_min,
                        clip_max,
                        camera.zoom,
                        doc.background,
                        false,
                        vertices,
                        indices,
                    );
                }

                push_rect(
                    outer_min[0],
                    pmin[1],
                    pmax[0],
                    pmin[1] + border,
                    border_color,
                    vertices,
                    indices,
                );
                push_rect(
                    outer_min[0],
                    pmax[1] - border,
                    pmax[0],
                    pmax[1],
                    border_color,
                    vertices,
                    indices,
                );
                push_rect(
                    outer_min[0],
                    pmin[1],
                    outer_min[0] + border,
                    pmax[1],
                    border_color,
                    vertices,
                    indices,
                );
                push_rect(
                    pmax[0] - border,
                    pmin[1],
                    pmax[0],
                    pmax[1],
                    border_color,
                    vertices,
                    indices,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn tessellate_pattern_in_rect(
    bounds_min: [f32; 2],
    bounds_max: [f32; 2],
    zoom: f32,
    style: BackgroundStyle,
    highlight_origin_axes: bool,
    vertices: &mut Vec<CanvasVertex>,
    indices: &mut Vec<u32>,
) {
    if matches!(style, BackgroundStyle::Blank) {
        return;
    }

    // Fixed world-space spacing so the grid/lines/dots stay consistent at every zoom level.
    let step = PATTERN_STEP;
    let screen_step = step * zoom;
    if screen_step < 4.0 {
        return;
    }
    let fade = ((screen_step - 4.0) / 6.0).clamp(0.0, 1.0);

    let start_x = (bounds_min[0] / step).floor() as i64;
    let end_x = (bounds_max[0] / step).ceil() as i64;
    let start_y = (bounds_min[1] / step).floor() as i64;
    let end_y = (bounds_max[1] / step).ceil() as i64;

    if (end_x - start_x) > 1000 || (end_y - start_y) > 1000 {
        return;
    }

    match style {
        BackgroundStyle::Blank => {}
        BackgroundStyle::Grid => {
            let line_color = [0.85, 0.84, 0.81, 0.80 * fade];
            let axis_color = [0.76, 0.74, 0.70, 0.90 * fade];
            let half_thick = (0.5 / zoom).max(0.45);

            for ix in start_x..=end_x {
                let x = ix as f32 * step;
                if x < bounds_min[0] || x > bounds_max[0] {
                    continue;
                }
                let color = if highlight_origin_axes && ix == 0 {
                    axis_color
                } else {
                    line_color
                };
                push_rect(
                    (x - half_thick).max(bounds_min[0]),
                    bounds_min[1],
                    (x + half_thick).min(bounds_max[0]),
                    bounds_max[1],
                    color,
                    vertices,
                    indices,
                );
            }
            for iy in start_y..=end_y {
                let y = iy as f32 * step;
                if y < bounds_min[1] || y > bounds_max[1] {
                    continue;
                }
                let color = if highlight_origin_axes && iy == 0 {
                    axis_color
                } else {
                    line_color
                };
                push_rect(
                    bounds_min[0],
                    (y - half_thick).max(bounds_min[1]),
                    bounds_max[0],
                    (y + half_thick).min(bounds_max[1]),
                    color,
                    vertices,
                    indices,
                );
            }
        }
        BackgroundStyle::Lined => {
            let line_color = [0.83, 0.82, 0.79, 0.85 * fade];
            let half_thick = (0.5 / zoom).max(0.45);

            for iy in start_y..=end_y {
                let y = iy as f32 * step;
                if y < bounds_min[1] || y > bounds_max[1] {
                    continue;
                }
                push_rect(
                    bounds_min[0],
                    (y - half_thick).max(bounds_min[1]),
                    bounds_max[0],
                    (y + half_thick).min(bounds_max[1]),
                    line_color,
                    vertices,
                    indices,
                );
            }
        }
        BackgroundStyle::Dots => {
            if screen_step < 7.0 {
                return;
            }
            let count = (end_x - start_x + 1).saturating_mul(end_y - start_y + 1);
            if count > 25_000 {
                return;
            }
            let dot_color = [0.74, 0.72, 0.68, 0.85 * fade];
            let half_size = (1.1 / zoom).max(0.9);
            for ix in start_x..=end_x {
                let x = ix as f32 * step;
                if x < bounds_min[0] || x > bounds_max[0] {
                    continue;
                }
                for iy in start_y..=end_y {
                    let y = iy as f32 * step;
                    if y < bounds_min[1] || y > bounds_max[1] {
                        continue;
                    }
                    push_rect(
                        (x - half_size).max(bounds_min[0]),
                        (y - half_size).max(bounds_min[1]),
                        (x + half_size).min(bounds_max[0]),
                        (y + half_size).min(bounds_max[1]),
                        dot_color,
                        vertices,
                        indices,
                    );
                }
            }
        }
    }
}

fn push_rect(
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    color: [f32; 4],
    vertices: &mut Vec<CanvasVertex>,
    indices: &mut Vec<u32>,
) {
    let base = vertices.len() as u32;
    vertices.push(CanvasVertex {
        pos: [min_x, min_y],
        color,
    });
    vertices.push(CanvasVertex {
        pos: [max_x, min_y],
        color,
    });
    vertices.push(CanvasVertex {
        pos: [max_x, max_y],
        color,
    });
    vertices.push(CanvasVertex {
        pos: [min_x, max_y],
        color,
    });
    indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{StrokeKind, StrokePoint};

    #[test]
    fn tessellate_single_point_stroke_emits_triangles() {
        let stroke = Stroke::new([0.0, 0.0, 0.0, 1.0], 6.0, StrokePoint::new(0.0, 0.0, 0.8));
        let mut verts = Vec::new();
        let mut idxs = Vec::new();
        tessellate_stroke(&stroke, &mut verts, &mut idxs);
        assert!(!verts.is_empty());
        assert_eq!(idxs.len() % 3, 0);
    }

    #[test]
    fn tessellate_multi_point_stroke_emits_valid_indices() {
        let mut stroke = Stroke::new([0.0, 0.0, 0.0, 1.0], 6.0, StrokePoint::new(0.0, 0.0, 0.2));
        stroke.points.push(StrokePoint::new(10.0, 5.0, 1.0));
        stroke.points.push(StrokePoint::new(20.0, -5.0, 0.5));
        let mut verts = Vec::new();
        let mut idxs = Vec::new();
        tessellate_stroke(&stroke, &mut verts, &mut idxs);
        assert!(!verts.is_empty());
        assert_eq!(idxs.len() % 3, 0);
        assert!(idxs.iter().all(|&i| (i as usize) < verts.len()));
    }

    #[test]
    fn tessellate_background_modes() {
        let cam = Camera::default();
        let mut doc = Document::new();
        let mut verts = Vec::new();
        let mut idxs = Vec::new();

        doc.background = BackgroundStyle::Blank;
        tessellate_background(&cam, [800.0, 600.0], &doc, 0, false, &mut verts, &mut idxs);
        assert!(verts.is_empty());

        for style in [
            BackgroundStyle::Grid,
            BackgroundStyle::Lined,
            BackgroundStyle::Dots,
        ] {
            verts.clear();
            idxs.clear();
            doc.background = style;
            tessellate_background(&cam, [800.0, 600.0], &doc, 0, false, &mut verts, &mut idxs);
            assert!(!verts.is_empty());
            assert_eq!(idxs.len() % 3, 0);
        }
    }

    #[test]
    fn tessellate_scroll_a4_width() {
        let cam = Camera::default();
        let mut doc = Document::new();
        doc.layout = PageLayout::Infinite {
            width: InfiniteWidth::A4Width,
        };
        doc.background = BackgroundStyle::Grid;

        let mut verts = Vec::new();
        let mut idxs = Vec::new();
        tessellate_background(&cam, [1200.0, 900.0], &doc, 0, false, &mut verts, &mut idxs);
        assert!(!verts.is_empty());
        assert_eq!(idxs.len() % 3, 0);
        assert!(idxs.iter().all(|&i| (i as usize) < verts.len()));
    }

    #[test]
    fn tessellate_fixed_a4_sheets() {
        let cam = Camera {
            offset: [0.0, 600.0],
            zoom: 0.4,
        };
        for view_mode in [BookViewMode::Spread, BookViewMode::Vertical] {
            let mut doc = Document::new();
            doc.layout = PageLayout::FixedA4 {
                page_count: 2,
                view_mode,
            };
            doc.background = BackgroundStyle::Lined;

            let mut verts = Vec::new();
            let mut idxs = Vec::new();
            tessellate_background(
                &cam,
                [1200.0, 1000.0],
                &doc,
                0,
                false,
                &mut verts,
                &mut idxs,
            );
            assert!(!verts.is_empty());
            assert_eq!(idxs.len() % 3, 0);
            assert!(idxs.iter().all(|&i| (i as usize) < verts.len()));
        }
    }

    #[test]
    fn tessellate_mocha_dark_mode() {
        let cam = Camera::default();
        let mut doc = Document::new();
        let mut verts = Vec::new();
        let mut idxs = Vec::new();
        tessellate_background(&cam, [800.0, 600.0], &doc, 0, true, &mut verts, &mut idxs);
        assert!(!verts.is_empty());
        // Writing area stays bright white paper even in dark mode.
        assert_eq!(canvas_clear_color(&doc, true), doc.background_color);

        // Desk around scroll and book uses Mocha Crust.
        doc.layout = PageLayout::Infinite {
            width: InfiniteWidth::A4Width,
        };
        assert_eq!(canvas_clear_color(&doc, true), MOCHA_DESK);
        doc.layout = PageLayout::FixedA4 {
            page_count: 2,
            view_mode: BookViewMode::Spread,
        };
        assert_eq!(canvas_clear_color(&doc, true), MOCHA_DESK);

        let black = Stroke::new([0.1, 0.11, 0.13, 1.0], 4.0, StrokePoint::new(0.0, 0.0, 0.8));
        verts.clear();
        idxs.clear();
        tessellate_stroke_offset(&black, [0.0, 0.0], &mut verts, &mut idxs);
        assert_eq!(verts[0].color, black.color); // Ink color stays identical in both modes.
    }

    #[test]
    fn pattern_spacing_stays_consistent_across_zooms() {
        let doc = Document::new(); // Infinite Unbounded + Grid
        let mut verts = Vec::new();
        let mut idxs = Vec::new();

        // Across normal zooms (0.5, 1.0, 2.0) grid lines must stay at fixed world intervals of 32.0
        for zoom in [0.5_f32, 1.0_f32, 2.0_f32] {
            let cam = Camera {
                offset: [0.0, 0.0],
                zoom,
            };
            verts.clear();
            idxs.clear();
            tessellate_background(&cam, [800.0, 600.0], &doc, 0, false, &mut verts, &mut idxs);
            assert!(
                !verts.is_empty(),
                "grid should emit vertices at zoom {zoom}"
            );
            assert_eq!(idxs.len() % 3, 0);
            assert!(idxs.iter().all(|&i| (i as usize) < verts.len()));

            let min_x = cam.screen_to_world([0.0, 0.0], [800.0, 600.0])[0];
            let max_x = cam.screen_to_world([800.0, 600.0], [800.0, 600.0])[0];
            let mut checked_lines = 0usize;

            // Vertical lines are pairs of vertices spanning bounds_min[1]..bounds_max[1];
            // check that the midpoint X of each unclipped interior vertical line lies on a multiple of PATTERN_STEP.
            for quad in verts.as_chunks::<4>().0 {
                let height = (quad[2].pos[1] - quad[0].pos[1]).abs();
                let width = (quad[1].pos[0] - quad[0].pos[0]).abs();
                let touches_edge =
                    (quad[0].pos[0] - min_x).abs() < 1e-3 || (quad[1].pos[0] - max_x).abs() < 1e-3;
                if height > width * 4.0 && !touches_edge {
                    let cx = (quad[0].pos[0] + quad[1].pos[0]) * 0.5;
                    let rem = (cx / PATTERN_STEP - (cx / PATTERN_STEP).round()).abs();
                    assert!(
                        rem < 1e-3,
                        "vertical line at x={cx} not on 32.0 grid at zoom {zoom}"
                    );
                    checked_lines += 1;
                }
            }
            assert!(
                checked_lines > 0,
                "expected interior vertical grid lines at zoom {zoom}"
            );
        }

        // Far zoomed out where screen_step = 32.0 * 0.1 = 3.2 < 4.0 -> emits nothing
        let far_cam = Camera {
            offset: [0.0, 0.0],
            zoom: 0.1,
        };
        verts.clear();
        idxs.clear();
        tessellate_background(
            &far_cam,
            [800.0, 600.0],
            &doc,
            0,
            false,
            &mut verts,
            &mut idxs,
        );
        assert!(verts.is_empty());
    }

    #[test]
    fn tessellate_highlighter_emits_valid_ribbon() {
        let mut verts = Vec::new();
        let mut idxs = Vec::new();

        // Single-point highlighter dot
        let dot = Stroke::new_with_kind(
            StrokeKind::Highlighter,
            [0.98, 0.87, 0.22, 0.36],
            18.0,
            StrokePoint::new(10.0, 10.0, 0.7),
        );
        tessellate_stroke(&dot, &mut verts, &mut idxs);
        assert!(!verts.is_empty());
        assert_eq!(idxs.len() % 3, 0);
        assert!(idxs.iter().all(|&i| (i as usize) < verts.len()));

        // Multi-point angled highlighter ribbon
        verts.clear();
        idxs.clear();
        let mut ribbon = Stroke::new_with_kind(
            StrokeKind::Highlighter,
            [0.98, 0.87, 0.22, 0.36],
            18.0,
            StrokePoint::new(0.0, 0.0, 0.7),
        );
        ribbon.points.push(StrokePoint::new(80.0, 0.0, 0.8));
        ribbon.points.push(StrokePoint::new(120.0, 60.0, 0.7));
        tessellate_stroke(&ribbon, &mut verts, &mut idxs);
        assert!(!verts.is_empty());
        assert_eq!(idxs.len() % 3, 0);
        assert!(idxs.iter().all(|&i| (i as usize) < verts.len()));
    }

    #[test]
    fn ribbon_tessellation_stays_compact_for_large_strokes() {
        let mut s = Stroke::new([0.1, 0.1, 0.1, 1.0], 3.0, StrokePoint::new(0.0, 0.0, 0.7));
        for i in 1..10_000 {
            s.points.push(StrokePoint::new(
                i as f32 * 2.0,
                (i as f32 * 0.1).sin() * 20.0,
                0.7,
            ));
        }
        let mut verts = Vec::new();
        let mut idxs = Vec::new();
        tessellate_stroke(&s, &mut verts, &mut idxs);
        // Previously 10k points emitted ~170k verts; ribbon stays around ~20k.
        assert!(verts.len() < 30_000, "too many vertices: {}", verts.len());
        assert_eq!(idxs.len() % 3, 0);
        assert!(idxs.iter().all(|&i| (i as usize) < verts.len()));
    }
}
