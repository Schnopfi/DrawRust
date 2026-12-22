use std::collections::HashSet;

use uuid::Uuid;

use super::{CanvasImage, Document, Stroke, TextBox};

/// Ray-casting point-in-polygon check. Returns `false` if `poly` has fewer than 3 vertices.
pub fn point_in_polygon(pt: [f32; 2], poly: &[[f32; 2]]) -> bool {
    if poly.len() < 3 {
        return false;
    }

    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let xi = poly[i][0];
        let yi = poly[i][1];
        let xj = poly[j][0];
        let yj = poly[j][1];

        let intersects =
            ((yi > pt[1]) != (yj > pt[1])) && (pt[0] < (xj - xi) * (pt[1] - yi) / (yj - yi) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Returns `true` if any point of `stroke` lies inside the lasso polygon.
pub fn stroke_in_lasso(stroke: &Stroke, poly: &[[f32; 2]]) -> bool {
    stroke
        .points
        .iter()
        .any(|p| point_in_polygon(p.pos(), poly))
}

/// Returns `true` if the center or top-left corner of `tb` lies inside the lasso polygon.
pub fn textbox_in_lasso(tb: &TextBox, poly: &[[f32; 2]]) -> bool {
    let (min, max) = tb.estimated_bounds();
    let center = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5];
    point_in_polygon(center, poly) || point_in_polygon(min, poly)
}

/// Returns `true` if the center or any corner of `img` lies inside the lasso polygon.
pub fn image_in_lasso(img: &CanvasImage, poly: &[[f32; 2]]) -> bool {
    let (min, max) = img.bounds();
    let center = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5];
    point_in_polygon(center, poly)
        || point_in_polygon(min, poly)
        || point_in_polygon([max[0], min[1]], poly)
        || point_in_polygon(max, poly)
        || point_in_polygon([min[0], max[1]], poly)
}

/// Computes the combined world-space bounding box `(min, max)` of all selected strokes, text boxes & images.
pub fn selection_bounds(
    doc: &Document,
    stroke_ids: &[Uuid],
    text_ids: &[Uuid],
    image_ids: &[Uuid],
) -> Option<([f32; 2], [f32; 2])> {
    if stroke_ids.is_empty() && text_ids.is_empty() && image_ids.is_empty() {
        return None;
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut found = false;

    if !stroke_ids.is_empty() {
        let stroke_set: HashSet<Uuid> = stroke_ids.iter().copied().collect();
        for stroke in &doc.strokes {
            if stroke_set.contains(&stroke.id) {
                if let Some((smin, smax)) = stroke.bounds() {
                    min_x = min_x.min(smin[0]);
                    min_y = min_y.min(smin[1]);
                    max_x = max_x.max(smax[0]);
                    max_y = max_y.max(smax[1]);
                    found = true;
                }
            }
        }
    }

    if !text_ids.is_empty() {
        let text_set: HashSet<Uuid> = text_ids.iter().copied().collect();
        for tb in &doc.text_boxes {
            if text_set.contains(&tb.id) {
                let (tmin, tmax) = tb.estimated_bounds();
                min_x = min_x.min(tmin[0]);
                min_y = min_y.min(tmin[1]);
                max_x = max_x.max(tmax[0]);
                max_y = max_y.max(tmax[1]);
                found = true;
            }
        }
    }

    if !image_ids.is_empty() {
        let image_set: HashSet<Uuid> = image_ids.iter().copied().collect();
        for img in &doc.images {
            if image_set.contains(&img.id) {
                let (imin, imax) = img.bounds();
                min_x = min_x.min(imin[0]);
                min_y = min_y.min(imin[1]);
                max_x = max_x.max(imax[0]);
                max_y = max_y.max(imax[1]);
                found = true;
            }
        }
    }

    if found {
        Some(([min_x, min_y], [max_x, max_y]))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::StrokePoint;

    #[test]
    fn polygon_containment_and_selection_bounds() {
        let poly = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        assert!(point_in_polygon([50.0, 50.0], &poly));
        assert!(!point_in_polygon([150.0, 50.0], &poly));

        let mut doc = Document::new();
        let s_in = Stroke::new([0.0, 0.0, 0.0, 1.0], 4.0, StrokePoint::new(20.0, 30.0, 1.0));
        let s_out = Stroke::new(
            [0.0, 0.0, 0.0, 1.0],
            4.0,
            StrokePoint::new(200.0, 200.0, 1.0),
        );
        assert!(stroke_in_lasso(&s_in, &poly));
        assert!(!stroke_in_lasso(&s_out, &poly));

        let id = s_in.id;
        doc.strokes.push(s_in);
        doc.strokes.push(s_out);

        let (min, max) = selection_bounds(&doc, &[id], &[], &[]).expect("bounds");
        assert_eq!(min, [18.0, 28.0]);
        assert_eq!(max, [22.0, 32.0]);
    }
}
