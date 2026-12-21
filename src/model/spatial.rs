use std::collections::HashMap;

use super::Stroke;

const CELL_SIZE: f32 = 128.0;
const MAX_CELLS_PER_STROKE: i64 = 256;

/// Uniform spatial hash grid accelerating stroke hit-testing and area queries.
#[derive(Debug, Default)]
pub struct StrokeSpatialIndex {
    cells: HashMap<(i32, i32), Vec<usize>>,
    overflow: Vec<usize>,
}

impl StrokeSpatialIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn rebuild(&mut self, strokes: &[Stroke]) {
        self.cells.clear();
        self.overflow.clear();
        for (idx, stroke) in strokes.iter().enumerate() {
            self.insert(idx, stroke);
        }
    }

    pub fn insert(&mut self, index: usize, stroke: &Stroke) {
        let Some((min, max)) = stroke.bounds() else {
            return;
        };

        let min_cx = cell_coord(min[0]);
        let max_cx = cell_coord(max[0]);
        let min_cy = cell_coord(min[1]);
        let max_cy = cell_coord(max[1]);

        let span_x = (max_cx as i64 - min_cx as i64) + 1;
        let span_y = (max_cy as i64 - min_cy as i64) + 1;

        if span_x <= 0 || span_y <= 0 || span_x.saturating_mul(span_y) > MAX_CELLS_PER_STROKE {
            self.overflow.push(index);
            return;
        }

        for cx in min_cx..=max_cx {
            for cy in min_cy..=max_cy {
                self.cells.entry((cx, cy)).or_default().push(index);
            }
        }
    }

    pub fn query_aabb(&self, min: [f32; 2], max: [f32; 2]) -> Vec<usize> {
        let mut results = Vec::new();
        results.extend_from_slice(&self.overflow);

        let min_cx = cell_coord(min[0].min(max[0]));
        let max_cx = cell_coord(min[0].max(max[0]));
        let min_cy = cell_coord(min[1].min(max[1]));
        let max_cy = cell_coord(min[1].max(max[1]));

        let span_x = (max_cx as i64 - min_cx as i64) + 1;
        let span_y = (max_cy as i64 - min_cy as i64) + 1;

        if span_x.saturating_mul(span_y) > (self.cells.len() as i64).saturating_mul(4).max(64) {
            for list in self.cells.values() {
                results.extend_from_slice(list);
            }
        } else {
            for cx in min_cx..=max_cx {
                for cy in min_cy..=max_cy {
                    if let Some(list) = self.cells.get(&(cx, cy)) {
                        results.extend_from_slice(list);
                    }
                }
            }
        }

        results.sort_unstable();
        results.dedup();
        results
    }

    pub fn query_circle(&self, center: [f32; 2], radius: f32) -> Vec<usize> {
        let r = radius.max(0.0);
        self.query_aabb(
            [center[0] - r, center[1] - r],
            [center[0] + r, center[1] + r],
        )
    }
}

fn cell_coord(v: f32) -> i32 {
    (v / CELL_SIZE).floor() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::StrokePoint;

    fn make_segment(x0: f32, y0: f32, x1: f32, y1: f32) -> Stroke {
        let mut s = Stroke::new([0.0, 0.0, 0.0, 1.0], 4.0, StrokePoint::new(x0, y0, 1.0));
        s.points.push(StrokePoint::new(x1, y1, 1.0));
        s
    }

    #[test]
    fn empty_index_returns_empty() {
        let index = StrokeSpatialIndex::new();
        assert!(index.query_circle([0.0, 0.0], 10.0).is_empty());
        assert!(index
            .query_aabb([-100.0, -100.0], [100.0, 100.0])
            .is_empty());
    }

    #[test]
    fn filters_nearby_vs_distant_strokes() {
        let strokes = vec![
            make_segment(10.0, 10.0, 20.0, 20.0),
            make_segment(2000.0, 2000.0, 2050.0, 2050.0),
        ];
        let mut index = StrokeSpatialIndex::new();
        index.rebuild(&strokes);

        assert_eq!(index.query_circle([15.0, 15.0], 5.0), vec![0]);
        assert_eq!(index.query_circle([2025.0, 2025.0], 10.0), vec![1]);
        assert!(index.query_circle([-500.0, -500.0], 20.0).is_empty());
    }

    #[test]
    fn deduplicates_strokes_spanning_multiple_cells() {
        let strokes = vec![make_segment(0.0, 0.0, 300.0, 300.0)];
        let mut index = StrokeSpatialIndex::new();
        index.rebuild(&strokes);

        assert_eq!(index.query_aabb([0.0, 0.0], [300.0, 300.0]), vec![0]);
    }

    #[test]
    fn incremental_insert_matches_rebuild() {
        let strokes = vec![
            make_segment(0.0, 0.0, 100.0, 100.0),
            make_segment(90.0, 90.0, 220.0, 150.0),
            make_segment(-400.0, 10.0, -350.0, 50.0),
        ];
        let mut rebuilt = StrokeSpatialIndex::new();
        rebuilt.rebuild(&strokes);

        let mut incremental = StrokeSpatialIndex::new();
        for (i, s) in strokes.iter().enumerate() {
            incremental.insert(i, s);
        }

        assert_eq!(
            incremental.query_aabb([50.0, 50.0], [180.0, 160.0]),
            rebuilt.query_aabb([50.0, 50.0], [180.0, 160.0])
        );
        assert_eq!(
            incremental.query_circle([-380.0, 25.0], 20.0),
            rebuilt.query_circle([-380.0, 25.0], 20.0)
        );
    }
}
