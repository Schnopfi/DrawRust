use serde::{Deserialize, Serialize};
use uuid::Uuid;

fn default_opacity() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CanvasImage {
    pub id: Uuid,
    /// Filename inside `<workspace_root>/.assets/`, content-hashed for automatic deduplication.
    pub asset_id: String,
    pub pos: [f32; 2],
    pub size: [f32; 2],
    #[serde(default = "default_opacity")]
    pub opacity: f32,
}

impl CanvasImage {
    pub fn new(asset_id: String, pos: [f32; 2], size: [f32; 2]) -> Self {
        Self {
            id: Uuid::new_v4(),
            asset_id,
            pos,
            size: [size[0].max(16.0), size[1].max(16.0)],
            opacity: 1.0,
        }
    }

    pub fn bounds(&self) -> ([f32; 2], [f32; 2]) {
        (
            self.pos,
            [self.pos[0] + self.size[0], self.pos[1] + self.size[1]],
        )
    }

    pub fn contains_point(&self, world_pos: [f32; 2]) -> bool {
        let (min, max) = self.bounds();
        world_pos[0] >= min[0]
            && world_pos[0] <= max[0]
            && world_pos[1] >= min[1]
            && world_pos[1] <= max[1]
    }

    pub fn translate(&mut self, delta: [f32; 2]) {
        self.pos[0] += delta[0];
        self.pos[1] += delta[1];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_image_roundtrip_and_bounds() {
        let mut img = CanvasImage::new("abc123.png".to_string(), [10.0, 20.0], [200.0, 100.0]);
        img.opacity = 0.85;

        let json = serde_json::to_string(&img).expect("serialize");
        let parsed: CanvasImage = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed, img);

        assert_eq!(img.bounds(), ([10.0, 20.0], [210.0, 120.0]));
        assert!(img.contains_point([100.0, 70.0]));
        assert!(!img.contains_point([250.0, 70.0]));

        img.translate([-5.0, 15.0]);
        assert_eq!(img.pos, [5.0, 35.0]);
    }
}
