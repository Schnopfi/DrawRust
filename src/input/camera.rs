pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 20.0;

#[derive(Debug, Clone, Copy)]
pub struct Camera {
    /// World-space coordinate centered at the middle of the viewport.
    pub offset: [f32; 2],
    /// Logical pixels per world unit.
    pub zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            offset: [0.0, 0.0],
            zoom: 1.0,
        }
    }
}

impl Camera {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn screen_to_world(&self, screen: [f32; 2], viewport: [f32; 2]) -> [f32; 2] {
        [
            (screen[0] - viewport[0] * 0.5) / self.zoom + self.offset[0],
            (screen[1] - viewport[1] * 0.5) / self.zoom + self.offset[1],
        ]
    }

    #[cfg(test)]
    pub fn world_to_screen(&self, world: [f32; 2], viewport: [f32; 2]) -> [f32; 2] {
        [
            (world[0] - self.offset[0]) * self.zoom + viewport[0] * 0.5,
            (world[1] - self.offset[1]) * self.zoom + viewport[1] * 0.5,
        ]
    }

    pub fn pan_screen_delta(&mut self, delta: [f32; 2]) {
        self.offset[0] -= delta[0] / self.zoom;
        self.offset[1] -= delta[1] / self.zoom;
    }

    pub fn zoom_at(&mut self, screen_pos: [f32; 2], factor: f32, viewport: [f32; 2]) {
        let before = self.screen_to_world(screen_pos, viewport);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let after = self.screen_to_world(screen_pos, viewport);
        self.offset[0] += before[0] - after[0];
        self.offset[1] += before[1] - after[1];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_world_roundtrip() {
        let cam = Camera {
            offset: [120.0, -45.0],
            zoom: 2.5,
        };
        let viewport = [1280.0, 800.0];
        let screen = [345.0, 612.0];
        let world = cam.screen_to_world(screen, viewport);
        let back = cam.world_to_screen(world, viewport);
        assert!((back[0] - screen[0]).abs() < 1e-3);
        assert!((back[1] - screen[1]).abs() < 1e-3);
    }

    #[test]
    fn zoom_at_keeps_anchor_fixed() {
        let mut cam = Camera {
            offset: [50.0, 30.0],
            zoom: 1.0,
        };
        let viewport = [1000.0, 600.0];
        let cursor = [700.0, 200.0];
        let before = cam.screen_to_world(cursor, viewport);
        cam.zoom_at(cursor, 2.0, viewport);
        let after = cam.screen_to_world(cursor, viewport);
        assert!((before[0] - after[0]).abs() < 1e-3);
        assert!((before[1] - after[1]).abs() < 1e-3);
    }
}
