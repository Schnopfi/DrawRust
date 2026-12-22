use std::f32::consts::{FRAC_PI_6, PI, TAU};

use super::{Stroke, StrokeKind, StrokePoint};

const SHAPE_PRESSURE: f32 = 0.75;
const ELLIPSE_SEGMENTS: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShapeKind {
    #[default]
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Axes,
}

impl ShapeKind {
    pub const ALL: [ShapeKind; 5] = [
        ShapeKind::Line,
        ShapeKind::Arrow,
        ShapeKind::Rectangle,
        ShapeKind::Ellipse,
        ShapeKind::Axes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ShapeKind::Line => "Linie",
            ShapeKind::Arrow => "Pfeil",
            ShapeKind::Rectangle => "Rechteck",
            ShapeKind::Ellipse => "Kreis",
            ShapeKind::Axes => "Achsen",
        }
    }
}

/// Generates one or more crisp vector pen strokes for the given shape dragged from `start` to `end`.
/// When `snap` is true (e.g. Shift held), lines/arrows snap to 15° increments and rectangles/ellipses
/// constrain to squares/circles.
pub fn generate_shape_strokes(
    kind: ShapeKind,
    start: [f32; 2],
    end: [f32; 2],
    snap: bool,
    color: [f32; 4],
    base_width: f32,
) -> Vec<Stroke> {
    match kind {
        ShapeKind::Line => {
            let e = if snap {
                snap_angle(start, end, FRAC_PI_6 * 0.5)
            } else {
                end
            };
            vec![make_polyline(&[start, e], color, base_width)]
        }
        ShapeKind::Arrow => {
            let e = if snap {
                snap_angle(start, end, FRAC_PI_6 * 0.5)
            } else {
                end
            };
            let mut out = vec![make_polyline(&[start, e], color, base_width)];
            if let Some(head) = make_arrowhead(start, e, color, base_width) {
                out.push(head);
            }
            out
        }
        ShapeKind::Rectangle => {
            let e = if snap {
                constrain_square(start, end)
            } else {
                end
            };
            let corners = [start, [e[0], start[1]], e, [start[0], e[1]], start];
            vec![make_polyline(&corners, color, base_width)]
        }
        ShapeKind::Ellipse => {
            let e = if snap {
                constrain_square(start, end)
            } else {
                end
            };
            let cx = (start[0] + e[0]) * 0.5;
            let cy = (start[1] + e[1]) * 0.5;
            let rx = (e[0] - start[0]).abs() * 0.5;
            let ry = (e[1] - start[1]).abs() * 0.5;
            let mut pts = Vec::with_capacity(ELLIPSE_SEGMENTS + 1);
            for i in 0..=ELLIPSE_SEGMENTS {
                let a = (i as f32 / ELLIPSE_SEGMENTS as f32) * TAU;
                pts.push([cx + a.cos() * rx, cy + a.sin() * ry]);
            }
            vec![make_polyline(&pts, color, base_width)]
        }
        ShapeKind::Axes => {
            let e = if snap {
                constrain_square(start, end)
            } else {
                end
            };
            let min_x = start[0].min(e[0]);
            let max_x = start[0].max(e[0]);
            let min_y = start[1].min(e[1]);
            let max_y = start[1].max(e[1]);
            let cx = (min_x + max_x) * 0.5;
            let cy = (min_y + max_y) * 0.5;

            let x_start = [min_x, cy];
            let x_end = [max_x, cy];
            // Y points down in screen/world space, so the mathematical +Y arrow sits at min_y.
            let y_start = [cx, max_y];
            let y_end = [cx, min_y];

            let mut out = vec![
                make_polyline(&[x_start, x_end], color, base_width),
                make_polyline(&[y_start, y_end], color, base_width),
            ];
            if let Some(hx) = make_arrowhead(x_start, x_end, color, base_width) {
                out.push(hx);
            }
            if let Some(hy) = make_arrowhead(y_start, y_end, color, base_width) {
                out.push(hy);
            }
            out
        }
    }
}

fn make_polyline(pts: &[[f32; 2]], color: [f32; 4], base_width: f32) -> Stroke {
    let first = StrokePoint::new(pts[0][0], pts[0][1], SHAPE_PRESSURE);
    let mut stroke = Stroke::new_with_kind(StrokeKind::Pen, color, base_width, first);
    for p in &pts[1..] {
        stroke
            .points
            .push(StrokePoint::new(p[0], p[1], SHAPE_PRESSURE));
    }
    stroke
}

fn make_arrowhead(
    start: [f32; 2],
    end: [f32; 2],
    color: [f32; 4],
    base_width: f32,
) -> Option<Stroke> {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len < 4.0 {
        return None;
    }
    let wing = (len * 0.22).clamp(10.0, 28.0);
    let base_angle = (-dy).atan2(-dx);
    let spread = 28.0_f32 * (PI / 180.0);
    let left = [
        end[0] + (base_angle + spread).cos() * wing,
        end[1] + (base_angle + spread).sin() * wing,
    ];
    let right = [
        end[0] + (base_angle - spread).cos() * wing,
        end[1] + (base_angle - spread).sin() * wing,
    ];
    Some(make_polyline(&[left, end, right], color, base_width))
}

fn snap_angle(start: [f32; 2], end: [f32; 2], step_rad: f32) -> [f32; 2] {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-4 {
        return end;
    }
    let angle = dy.atan2(dx);
    let snapped = (angle / step_rad).round() * step_rad;
    [
        start[0] + snapped.cos() * len,
        start[1] + snapped.sin() * len,
    ]
}

fn constrain_square(start: [f32; 2], end: [f32; 2]) -> [f32; 2] {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let side = dx.abs().max(dy.abs());
    let sx = if dx >= 0.0 { 1.0 } else { -1.0 };
    let sy = if dy >= 0.0 { 1.0 } else { -1.0 };
    [start[0] + sx * side, start[1] + sy * side]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_shape_kinds_generate_valid_strokes() {
        let color = [0.1, 0.1, 0.1, 1.0];
        for kind in ShapeKind::ALL {
            let strokes =
                generate_shape_strokes(kind, [0.0, 0.0], [120.0, 80.0], false, color, 3.0);
            assert!(!strokes.is_empty(), "{kind:?} should emit strokes");
            assert!(strokes.iter().all(|s| s.kind == StrokeKind::Pen));
            assert!(strokes.iter().all(|s| s.points.len() >= 2));
        }
    }

    #[test]
    fn snap_constrains_line_and_rectangle() {
        let color = [0.1, 0.1, 0.1, 1.0];
        let line =
            generate_shape_strokes(ShapeKind::Line, [0.0, 0.0], [100.0, 5.0], true, color, 2.0);
        assert!(line[0].points[1].y.abs() < 1e-3);

        let rect = generate_shape_strokes(
            ShapeKind::Rectangle,
            [10.0, 20.0],
            [110.0, 70.0],
            true,
            color,
            2.0,
        );
        let p2 = rect[0].points[2];
        assert!(((p2.x - 10.0).abs() - (p2.y - 20.0).abs()).abs() < 1e-3);
    }

    #[test]
    fn ellipse_has_closed_smooth_contour() {
        let color = [0.1, 0.1, 0.1, 1.0];
        let ell = generate_shape_strokes(
            ShapeKind::Ellipse,
            [0.0, 0.0],
            [80.0, 40.0],
            false,
            color,
            2.0,
        );
        let pts = &ell[0].points;
        assert_eq!(pts.len(), ELLIPSE_SEGMENTS + 1);
        assert!((pts[0].x - pts[ELLIPSE_SEGMENTS].x).abs() < 1e-3);
        assert!((pts[0].y - pts[ELLIPSE_SEGMENTS].y).abs() < 1e-3);
    }
}
