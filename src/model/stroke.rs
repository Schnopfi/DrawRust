use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StrokePoint {
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
}

impl StrokePoint {
    pub fn new(x: f32, y: f32, pressure: f32) -> Self {
        Self {
            x,
            y,
            pressure: pressure.clamp(0.0, 1.0),
        }
    }

    pub fn pos(&self) -> [f32; 2] {
        [self.x, self.y]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub id: Uuid,
    pub color: [f32; 4],
    pub base_width: f32,
    pub points: Vec<StrokePoint>,
}

impl Stroke {
    pub fn new(color: [f32; 4], base_width: f32, first_point: StrokePoint) -> Self {
        Self {
            id: Uuid::new_v4(),
            color,
            base_width: base_width.max(0.5),
            points: vec![first_point],
        }
    }

    /// Computes the half-width at a given pressure value in `[0.0, 1.0]`.
    pub fn half_width_at_pressure(&self, pressure: f32) -> f32 {
        (self.base_width * 0.5) * (0.2 + 0.8 * pressure.clamp(0.0, 1.0))
    }

    /// Returns the world-space axis-aligned bounding box `(min, max)` padded by stroke radius.
    pub fn bounds(&self) -> Option<([f32; 2], [f32; 2])> {
        let first = self.points.first()?;
        let mut min_x = first.x;
        let mut max_x = first.x;
        let mut min_y = first.y;
        let mut max_y = first.y;
        let mut max_r = self.half_width_at_pressure(first.pressure);

        for p in &self.points[1..] {
            min_x = min_x.min(p.x);
            max_x = max_x.max(p.x);
            min_y = min_y.min(p.y);
            max_y = max_y.max(p.y);
            max_r = max_r.max(self.half_width_at_pressure(p.pressure));
        }

        Some((
            [min_x - max_r, min_y - max_r],
            [max_x + max_r, max_y + max_r],
        ))
    }

    /// Returns true if a circle centered at `world_pos` with `radius` intersects this stroke.
    pub fn hit_test(&self, world_pos: [f32; 2], radius: f32) -> bool {
        let Some((min, max)) = self.bounds() else {
            return false;
        };

        if world_pos[0] + radius < min[0]
            || world_pos[0] - radius > max[0]
            || world_pos[1] + radius < min[1]
            || world_pos[1] - radius > max[1]
        {
            return false;
        }

        if self.points.len() == 1 {
            let p = &self.points[0];
            let r = self.half_width_at_pressure(p.pressure) + radius;
            return dist_sq(world_pos, p.pos()) <= r * r;
        }

        for pair in self.points.windows(2) {
            let a = &pair[0];
            let b = &pair[1];
            let seg_r = self
                .half_width_at_pressure(a.pressure)
                .max(self.half_width_at_pressure(b.pressure))
                + radius;
            if point_to_segment_dist_sq(world_pos, a.pos(), b.pos()) <= seg_r * seg_r {
                return true;
            }
        }

        false
    }
}

fn dist_sq(a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

fn point_to_segment_dist_sq(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let abx = b[0] - a[0];
    let aby = b[1] - a[1];
    let len_sq = abx * abx + aby * aby;
    if len_sq <= f32::EPSILON {
        return dist_sq(p, a);
    }
    let apx = p[0] - a[0];
    let apy = p[1] - a[1];
    let t = ((apx * abx + apy * aby) / len_sq).clamp(0.0, 1.0);
    let closest = [a[0] + abx * t, a[1] + aby * t];
    dist_sq(p, closest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stroke_bounds_include_radius() {
        let mut s = Stroke::new([0.0, 0.0, 0.0, 1.0], 10.0, StrokePoint::new(0.0, 0.0, 1.0));
        s.points.push(StrokePoint::new(20.0, 10.0, 0.5));
        let (min, max) = s.bounds().unwrap();
        assert_eq!(min, [-5.0, -5.0]);
        assert_eq!(max, [25.0, 15.0]);
    }

    #[test]
    fn hit_test_single_dot() {
        let s = Stroke::new([0.0, 0.0, 0.0, 1.0], 8.0, StrokePoint::new(10.0, 10.0, 1.0));
        assert!(s.hit_test([10.0, 10.0], 1.0));
        assert!(s.hit_test([14.5, 10.0], 1.0));
        assert!(!s.hit_test([25.0, 10.0], 1.0));
    }

    #[test]
    fn hit_test_segment_middle_and_miss() {
        let mut s = Stroke::new([0.0, 0.0, 0.0, 1.0], 4.0, StrokePoint::new(0.0, 0.0, 1.0));
        s.points.push(StrokePoint::new(100.0, 0.0, 1.0));
        assert!(s.hit_test([50.0, 2.5], 1.0));
        assert!(!s.hit_test([50.0, 10.0], 1.0));
    }
}
