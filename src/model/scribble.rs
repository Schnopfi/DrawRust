use super::{Document, PageLayout, Stroke, StrokeKind, StrokeSpatialIndex};

const MIN_POINTS: usize = 8;
const MIN_PATH_LEN: f32 = 80.0;
const MIN_DURATION_SECS: f32 = 0.02;
const MAX_DURATION_SECS: f32 = 2.6;
const MIN_AVG_SPEED: f32 = 140.0;
const MIN_AXIS_SPAN: f32 = 14.0;
const MIN_OSCILLATION_RATIO: f32 = 2.55;
const MIN_REVERSALS: usize = 3;
const SAMPLE_STEP: f32 = 8.0;

struct AxisStats {
    span: f32,
    travel: f32,
    oscillation_ratio: f32,
    reversals: usize,
}

fn evaluate_axis(pts: &[super::StrokePoint], mx: f32, my: f32, ux: f32, uy: f32) -> AxisStats {
    let first_s = (pts[0].x - mx) * ux + (pts[0].y - my) * uy;
    let mut s_min = first_s;
    let mut s_max = first_s;
    let mut travel = 0.0_f32;
    let mut prev_s = first_s;

    let mut projections = Vec::with_capacity(pts.len());
    projections.push(first_s);

    for p in &pts[1..] {
        let s = (p.x - mx) * ux + (p.y - my) * uy;
        s_min = s_min.min(s);
        s_max = s_max.max(s);
        travel += (s - prev_s).abs();
        prev_s = s;
        projections.push(s);
    }

    let span = s_max - s_min;
    let oscillation_ratio = if span > 1e-4 { travel / span } else { 0.0 };

    // Count direction reversals along `(ux, uy)` with hysteresis to ignore tiny hand tremor.
    let min_leg = (span * 0.22).clamp(8.0, 26.0);
    let mut dir: i8 = 0;
    let mut extreme_s = projections[0];
    let mut reversals = 0usize;

    for &s in &projections[1..] {
        match dir {
            0 => {
                if s - extreme_s >= min_leg {
                    dir = 1;
                    extreme_s = s;
                } else if extreme_s - s >= min_leg {
                    dir = -1;
                    extreme_s = s;
                }
            }
            1 => {
                if s > extreme_s {
                    extreme_s = s;
                } else if extreme_s - s >= min_leg {
                    dir = -1;
                    extreme_s = s;
                    reversals += 1;
                }
            }
            _ => {
                if s < extreme_s {
                    extreme_s = s;
                } else if s - extreme_s >= min_leg {
                    dir = 1;
                    extreme_s = s;
                    reversals += 1;
                }
            }
        }
    }

    AxisStats {
        span,
        travel,
        oscillation_ratio,
        reversals,
    }
}

/// Returns `true` if `stroke` looks like a fast back-and-forth scribble-to-erase gesture.
///
/// Evaluates both the dominant PCA axis and the perpendicular minor axis so horizontal,
/// vertical, diagonal, and compact up-and-down scribbles drifting across a word are detected
/// reliably, while rejecting slow shading, normal cursive writing, and shapes.
pub fn is_scribble_gesture(stroke: &Stroke, duration_secs: f32) -> bool {
    if stroke.kind != StrokeKind::Pen || stroke.points.len() < MIN_POINTS {
        return false;
    }
    if !(duration_secs > MIN_DURATION_SECS && duration_secs <= MAX_DURATION_SECS) {
        return false;
    }

    let pts = &stroke.points;
    let mut path_len = 0.0_f32;
    let mut mx = pts[0].x;
    let mut my = pts[0].y;
    for pair in pts.windows(2) {
        let dx = pair[1].x - pair[0].x;
        let dy = pair[1].y - pair[0].y;
        path_len += (dx * dx + dy * dy).sqrt();
        mx += pair[1].x;
        my += pair[1].y;
    }
    if path_len < MIN_PATH_LEN {
        return false;
    }
    if path_len / duration_secs < MIN_AVG_SPEED {
        return false;
    }

    let inv_n = 1.0 / pts.len() as f32;
    mx *= inv_n;
    my *= inv_n;

    // Closed-form 2x2 PCA covariance eigenvector for the dominant oscillation axis.
    let mut cxx = 0.0_f32;
    let mut cyy = 0.0_f32;
    let mut cxy = 0.0_f32;
    for p in pts {
        let dx = p.x - mx;
        let dy = p.y - my;
        cxx += dx * dx;
        cyy += dy * dy;
        cxy += dx * dy;
    }
    let theta = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
    let ux = theta.cos();
    let uy = theta.sin();

    let major = evaluate_axis(pts, mx, my, ux, uy);
    let minor = evaluate_axis(pts, mx, my, -uy, ux);

    let major_scribble = major.span >= MIN_AXIS_SPAN
        && major.oscillation_ratio >= MIN_OSCILLATION_RATIO
        && major.reversals >= MIN_REVERSALS;

    // Catches fast vertical up-down scribbles drifting horizontally across a word/cell
    // while rejecting monotonic cursive "wwww" and single "W"/"M" strokes.
    let drift_span = major.span.max(1.0);
    let minor_density = minor.travel / drift_span;
    let minor_scribble = minor.span >= MIN_AXIS_SPAN
        && minor.oscillation_ratio >= 3.2
        && ((minor.reversals >= 4 && minor_density >= 2.6)
            || (minor.reversals >= 3 && major.oscillation_ratio >= 1.35 && minor_density >= 1.8));

    major_scribble || minor_scribble
}

/// Returns sorted `(stroke_indices, text_box_indices)` in `doc` targeted by a scribble gesture.
pub fn find_scribble_targets(
    doc: &Document,
    spatial_index: &StrokeSpatialIndex,
    scribble: &Stroke,
    page_filter: Option<u32>,
) -> (Vec<usize>, Vec<usize>) {
    let Some((bmin, bmax)) = scribble.bounds() else {
        return (Vec::new(), Vec::new());
    };
    let hit_radius = (scribble.base_width * 1.5).max(12.0);
    let padded_min = [bmin[0] - hit_radius, bmin[1] - hit_radius];
    let padded_max = [bmax[0] + hit_radius, bmax[1] + hit_radius];

    let sampled = sample_stroke_points(scribble, SAMPLE_STEP);
    let a4_count = match doc.layout {
        PageLayout::FixedA4 { page_count, .. } => Some(page_count),
        _ => None,
    };

    let candidates = spatial_index.query_aabb(padded_min, padded_max);
    let mut matched_strokes = Vec::new();
    for idx in candidates {
        let Some(existing) = doc.strokes.get(idx) else {
            continue;
        };
        if let (Some(pf), Some(pc)) = (page_filter, a4_count) {
            if PageLayout::stroke_a4_page_index(existing, pc) != pf {
                continue;
            }
        }

        let contained = existing.bounds().is_some_and(|(smin, smax)| {
            smin[0] >= padded_min[0]
                && smin[1] >= padded_min[1]
                && smax[0] <= padded_max[0]
                && smax[1] <= padded_max[1]
        });
        let hit = contained || sampled.iter().any(|&pt| existing.hit_test(pt, hit_radius));
        if hit {
            matched_strokes.push(idx);
        }
    }
    matched_strokes.sort_unstable();

    let mut matched_texts = Vec::new();
    for (idx, tb) in doc.text_boxes.iter().enumerate() {
        if let (Some(pf), Some(pc)) = (page_filter, a4_count) {
            if PageLayout::textbox_a4_page_index(tb, pc) != pf {
                continue;
            }
        }
        if sampled.iter().any(|&pt| tb.contains_point(pt)) {
            matched_texts.push(idx);
        }
    }

    (matched_strokes, matched_texts)
}

fn sample_stroke_points(stroke: &Stroke, max_step: f32) -> Vec<[f32; 2]> {
    let pts = &stroke.points;
    if pts.is_empty() {
        return Vec::new();
    }
    let mut out = vec![pts[0].pos()];
    for pair in pts.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len = (dx * dx + dy * dy).sqrt();
        let steps = (len / max_step).ceil().max(1.0) as usize;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            out.push([a.x + dx * t, a.y + dy * t]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{StrokePoint, TextBox};

    fn stroke_from_coords(coords: &[[f32; 2]]) -> Stroke {
        let mut s = Stroke::new(
            [0.1, 0.1, 0.1, 1.0],
            3.5,
            StrokePoint::new(coords[0][0], coords[0][1], 0.7),
        );
        for c in &coords[1..] {
            s.points.push(StrokePoint::new(c[0], c[1], 0.7));
        }
        s
    }

    #[test]
    fn detects_fast_horizontal_and_diagonal_scribbles() {
        // Horizontal 4-pass scribble (0 -> 80 -> 0 -> 80 -> 0 -> 80)
        let horiz = stroke_from_coords(&[
            [0.0, 0.0],
            [40.0, 4.0],
            [80.0, 8.0],
            [40.0, 12.0],
            [0.0, 16.0],
            [40.0, 20.0],
            [80.0, 24.0],
            [40.0, 28.0],
            [0.0, 32.0],
            [40.0, 36.0],
            [80.0, 40.0],
        ]);
        assert!(is_scribble_gesture(&horiz, 0.45));

        // Diagonal scribble rotated 40°
        let angle = 40.0_f32.to_radians();
        let (ca, sa) = (angle.cos(), angle.sin());
        let diag_pts: Vec<[f32; 2]> = horiz
            .points
            .iter()
            .map(|p| [p.x * ca - p.y * sa, p.x * sa + p.y * ca])
            .collect();
        let diag = stroke_from_coords(&diag_pts);
        assert!(is_scribble_gesture(&diag, 0.45));
    }

    #[test]
    fn detects_vertical_up_down_scribbles_drifting_right() {
        // Compact up-down scribble (~48px wide x 32px tall, ~7 vertical reversals)
        let compact = stroke_from_coords(&[
            [0.0, 4.0],
            [4.0, 32.0],
            [10.0, 2.0],
            [16.0, 30.0],
            [22.0, 0.0],
            [28.0, 32.0],
            [34.0, 3.0],
            [40.0, 31.0],
            [48.0, 6.0],
        ]);
        assert!(is_scribble_gesture(&compact, 0.45));

        // Wider up-down word scratch-out (~100px wide x 30px tall, 10 legs / 9 reversals)
        let wide_coords: Vec<[f32; 2]> = (0..=10)
            .map(|i| [i as f32 * 10.0, if i % 2 == 0 { 0.0 } else { 30.0 }])
            .collect();
        let wide = stroke_from_coords(&wide_coords);
        assert!(is_scribble_gesture(&wide, 0.55));

        // Pure vertical in-place scribble (20px wide x 60px tall, 4 reversals)
        let vert = stroke_from_coords(&[
            [0.0, 0.0],
            [4.0, 60.0],
            [8.0, 0.0],
            [12.0, 60.0],
            [16.0, 0.0],
            [18.0, 60.0],
            [20.0, 10.0],
            [20.0, 50.0],
        ]);
        assert!(is_scribble_gesture(&vert, 0.45));
    }

    #[test]
    fn rejects_slow_shading_normal_writing_and_shapes() {
        let horiz = stroke_from_coords(&[
            [0.0, 0.0],
            [40.0, 4.0],
            [80.0, 8.0],
            [40.0, 12.0],
            [0.0, 16.0],
            [40.0, 20.0],
            [80.0, 24.0],
            [40.0, 28.0],
            [0.0, 32.0],
            [40.0, 36.0],
            [80.0, 40.0],
        ]);
        // Slow shading (> 2.6s or slow speed) must NOT erase
        assert!(!is_scribble_gesture(&horiz, 3.5));

        // Straight line
        let line = stroke_from_coords(&[
            [0.0, 0.0],
            [20.0, 0.0],
            [40.0, 0.0],
            [60.0, 0.0],
            [80.0, 0.0],
            [100.0, 0.0],
            [120.0, 0.0],
            [140.0, 0.0],
        ]);
        assert!(!is_scribble_gesture(&line, 0.3));

        // Circle
        let circle_pts: Vec<[f32; 2]> = (0..=16)
            .map(|i| {
                let a = (i as f32 / 16.0) * std::f32::consts::TAU;
                [a.cos() * 40.0, a.sin() * 40.0]
            })
            .collect();
        let circle = stroke_from_coords(&circle_pts);
        assert!(!is_scribble_gesture(&circle, 0.4));

        // Cursive "wwww" advancing monotonically left-to-right
        let wave_pts: Vec<[f32; 2]> = (0..20)
            .map(|i| [i as f32 * 10.0, if i % 2 == 0 { 0.0 } else { 22.0 }])
            .collect();
        let wave = stroke_from_coords(&wave_pts);
        assert!(!is_scribble_gesture(&wave, 0.4));

        // Single fast "W" (4 legs / 3 reversals, no horizontal backtrack)
        let single_w = stroke_from_coords(&[
            [0.0, 0.0],
            [5.0, 12.0],
            [10.0, 24.0],
            [15.0, 12.0],
            [20.0, 0.0],
            [25.0, 12.0],
            [30.0, 24.0],
            [35.0, 12.0],
            [40.0, 0.0],
        ]);
        assert!(!is_scribble_gesture(&single_w, 0.35));

        // Highlighter strokes should never trigger scribble-to-erase
        let mut hl = horiz.clone();
        hl.kind = StrokeKind::Highlighter;
        assert!(!is_scribble_gesture(&hl, 0.4));
    }

    #[test]
    fn find_scribble_targets_hits_overlapping_strokes_dots_and_textboxes_only() {
        let mut doc = Document::new();
        let overlapping = stroke_from_coords(&[[10.0, 5.0], [70.0, 35.0]]);
        let dot_inside = stroke_from_coords(&[[40.0, 18.0]]);
        let far_away = stroke_from_coords(&[[400.0, 400.0], [450.0, 420.0]]);
        doc.strokes.extend([overlapping, dot_inside, far_away]);

        let mut tb_hit = TextBox::new([20.0, 10.0], [0.1, 0.1, 0.1, 1.0], 18.0);
        tb_hit.text = "Fehler".to_string();
        let mut tb_miss = TextBox::new([500.0, 500.0], [0.1, 0.1, 0.1, 1.0], 18.0);
        tb_miss.text = "Behalten".to_string();
        doc.text_boxes.extend([tb_hit, tb_miss]);

        let mut index = StrokeSpatialIndex::new();
        index.rebuild(&doc.strokes);

        let scribble = stroke_from_coords(&[
            [0.0, 0.0],
            [80.0, 10.0],
            [0.0, 20.0],
            [80.0, 30.0],
            [0.0, 40.0],
            [80.0, 42.0],
            [0.0, 44.0],
            [80.0, 45.0],
        ]);

        let (strokes, texts) = find_scribble_targets(&doc, &index, &scribble, None);
        assert_eq!(strokes, vec![0, 1]);
        assert_eq!(texts, vec![0]);
    }
}
