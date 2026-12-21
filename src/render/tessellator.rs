use bytemuck::{Pod, Zeroable};

use crate::input::Camera;
use crate::model::{BackgroundStyle, Document, PageLayout, Stroke};

const DISC_SEGMENTS: usize = 12;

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

/// Tessellates a pressure-sensitive stroke into triangles with round caps and joins.
pub fn tessellate_stroke(
    stroke: &Stroke,
    vertices: &mut Vec<CanvasVertex>,
    indices: &mut Vec<u32>,
) {
    let pts = &stroke.points;
    if pts.is_empty() {
        return;
    }

    let color = stroke.color;

    if pts.len() == 1 {
        let p = &pts[0];
        let r = stroke.half_width_at_pressure(p.pressure).max(0.5);
        push_disc(p.pos(), r, color, vertices, indices);
        return;
    }

    // Draw connecting variable-width quads for each segment
    for pair in pts.windows(2) {
        let a = &pair[0];
        let b = &pair[1];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len = (dx * dx + dy * dy).sqrt();
        if len <= 1e-4 {
            continue;
        }
        let nx = -dy / len;
        let ny = dx / len;
        let ra = stroke.half_width_at_pressure(a.pressure).max(0.5);
        let rb = stroke.half_width_at_pressure(b.pressure).max(0.5);

        let base = vertices.len() as u32;
        vertices.push(CanvasVertex {
            pos: [a.x + nx * ra, a.y + ny * ra],
            color,
        });
        vertices.push(CanvasVertex {
            pos: [a.x - nx * ra, a.y - ny * ra],
            color,
        });
        vertices.push(CanvasVertex {
            pos: [b.x + nx * rb, b.y + ny * rb],
            color,
        });
        vertices.push(CanvasVertex {
            pos: [b.x - nx * rb, b.y - ny * rb],
            color,
        });
        indices.extend_from_slice(&[base, base + 1, base + 2, base + 2, base + 1, base + 3]);
    }

    // Draw round discs at every vertex to produce smooth caps and joins without miter spikes
    for p in pts {
        let r = stroke.half_width_at_pressure(p.pressure).max(0.5);
        push_disc(p.pos(), r, color, vertices, indices);
    }
}

fn push_disc(
    center: [f32; 2],
    radius: f32,
    color: [f32; 4],
    vertices: &mut Vec<CanvasVertex>,
    indices: &mut Vec<u32>,
) {
    let center_idx = vertices.len() as u32;
    vertices.push(CanvasVertex { pos: center, color });

    for i in 0..=DISC_SEGMENTS {
        let angle = (i as f32 / DISC_SEGMENTS as f32) * std::f32::consts::TAU;
        vertices.push(CanvasVertex {
            pos: [
                center[0] + angle.cos() * radius,
                center[1] + angle.sin() * radius,
            ],
            color,
        });
    }

    for i in 0..DISC_SEGMENTS as u32 {
        indices.extend_from_slice(&[center_idx, center_idx + 1 + i, center_idx + 2 + i]);
    }
}

/// Tessellates the document background (infinite canvas pattern or stacked A4 sheets).
pub fn tessellate_background(
    camera: &Camera,
    viewport: [f32; 2],
    doc: &Document,
    vertices: &mut Vec<CanvasVertex>,
    indices: &mut Vec<u32>,
) {
    let min_world = camera.screen_to_world([0.0, 0.0], viewport);
    let max_world = camera.screen_to_world(viewport, viewport);

    match doc.layout {
        PageLayout::Infinite => {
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
        PageLayout::FixedA4 { page_count } => {
            let shadow_color = [0.0, 0.0, 0.0, 0.12];
            let border_color = [0.64, 0.67, 0.72, 1.0];
            let border_thick = 1.0 / camera.zoom;

            for page_idx in 0..page_count {
                let (pmin, pmax) = PageLayout::a4_page_rect(page_idx);
                if pmax[0] + 10.0 < min_world[0]
                    || pmin[0] > max_world[0]
                    || pmax[1] + 10.0 < min_world[1]
                    || pmin[1] > max_world[1]
                {
                    continue;
                }

                // Soft drop shadow
                push_rect(
                    pmin[0] + 6.0,
                    pmin[1] + 6.0,
                    pmax[0] + 6.0,
                    pmax[1] + 6.0,
                    shadow_color,
                    vertices,
                    indices,
                );

                // Paper sheet
                push_rect(
                    pmin[0],
                    pmin[1],
                    pmax[0],
                    pmax[1],
                    doc.background_color,
                    vertices,
                    indices,
                );

                // Clipped background pattern inside the visible intersection of the sheet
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

                // Subtle 1-screen-px border around the sheet
                push_rect(
                    pmin[0],
                    pmin[1],
                    pmax[0],
                    pmin[1] + border_thick,
                    border_color,
                    vertices,
                    indices,
                );
                push_rect(
                    pmin[0],
                    pmax[1] - border_thick,
                    pmax[0],
                    pmax[1],
                    border_color,
                    vertices,
                    indices,
                );
                push_rect(
                    pmin[0],
                    pmin[1],
                    pmin[0] + border_thick,
                    pmax[1],
                    border_color,
                    vertices,
                    indices,
                );
                push_rect(
                    pmax[0] - border_thick,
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

    // Adapt spacing so grid lines stay comfortably spaced when zoomed out.
    let mut step = 32.0_f32;
    while step * zoom < 18.0 {
        step *= 2.0;
    }
    while step * zoom > 96.0 && step > 8.0 {
        step *= 0.5;
    }

    let start_x = (bounds_min[0] / step).floor() as i64;
    let end_x = (bounds_max[0] / step).ceil() as i64;
    let start_y = (bounds_min[1] / step).floor() as i64;
    let end_y = (bounds_max[1] / step).ceil() as i64;

    // Safety cap in case of extreme viewport dimensions.
    if (end_x - start_x) > 400 || (end_y - start_y) > 400 {
        return;
    }

    match style {
        BackgroundStyle::Blank => {}
        BackgroundStyle::Grid => {
            let line_color = [0.82, 0.85, 0.89, 0.85];
            let axis_color = [0.70, 0.76, 0.84, 0.95];
            let half_thick = 0.5 / zoom;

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
            let line_color = [0.78, 0.83, 0.90, 0.90];
            let half_thick = 0.5 / zoom;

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
            let dot_color = [0.70, 0.74, 0.80, 0.9];
            let half_size = 1.25 / zoom;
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
    use crate::model::StrokePoint;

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
        tessellate_background(&cam, [800.0, 600.0], &doc, &mut verts, &mut idxs);
        assert!(verts.is_empty());

        for style in [
            BackgroundStyle::Grid,
            BackgroundStyle::Lined,
            BackgroundStyle::Dots,
        ] {
            verts.clear();
            idxs.clear();
            doc.background = style;
            tessellate_background(&cam, [800.0, 600.0], &doc, &mut verts, &mut idxs);
            assert!(!verts.is_empty());
            assert_eq!(idxs.len() % 3, 0);
        }
    }

    #[test]
    fn tessellate_fixed_a4_sheets() {
        let cam = Camera {
            offset: [0.0, 800.0],
            zoom: 0.5,
        };
        let mut doc = Document::new();
        doc.layout = PageLayout::FixedA4 { page_count: 2 };
        doc.background = BackgroundStyle::Lined;

        let mut verts = Vec::new();
        let mut idxs = Vec::new();
        tessellate_background(&cam, [1200.0, 1000.0], &doc, &mut verts, &mut idxs);
        assert!(!verts.is_empty());
        assert_eq!(idxs.len() % 3, 0);
        assert!(idxs.iter().all(|&i| (i as usize) < verts.len()));
    }
}
