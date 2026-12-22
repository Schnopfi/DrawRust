use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TextFont {
    #[default]
    Sans,
    CascadiaCode,
    Mono,
    Serif,
}

impl TextFont {
    pub const ALL: [TextFont; 4] = [
        TextFont::Sans,
        TextFont::CascadiaCode,
        TextFont::Mono,
        TextFont::Serif,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            TextFont::Sans => "Sans-Serif",
            TextFont::CascadiaCode => "Cascadia Code",
            TextFont::Mono => "Monospace",
            TextFont::Serif => "Serif",
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            TextFont::Sans => "Sans",
            TextFont::CascadiaCode => "Cascadia",
            TextFont::Mono => "Mono",
            TextFont::Serif => "Serif",
        }
    }

    pub fn next(self) -> Self {
        match self {
            TextFont::Sans => TextFont::CascadiaCode,
            TextFont::CascadiaCode => TextFont::Mono,
            TextFont::Mono => TextFont::Serif,
            TextFont::Serif => TextFont::Sans,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextBox {
    pub id: Uuid,
    pub pos: [f32; 2],
    pub text: String,
    pub color: [f32; 4],
    pub font_size: f32,
    pub width: f32,
    #[serde(default)]
    pub font: TextFont,
}

impl TextBox {
    #[cfg(test)]
    pub fn new(pos: [f32; 2], color: [f32; 4], font_size: f32) -> Self {
        Self::new_with_font(pos, color, font_size, TextFont::Sans)
    }

    pub fn new_with_font(pos: [f32; 2], color: [f32; 4], font_size: f32, font: TextFont) -> Self {
        Self {
            id: Uuid::new_v4(),
            pos,
            text: String::new(),
            color,
            font_size: font_size.clamp(8.0, 72.0),
            width: 260.0,
            font,
        }
    }

    /// Estimates world-space `(min, max)` bounds accounting for wrapped line count.
    pub fn estimated_bounds(&self) -> ([f32; 2], [f32; 2]) {
        let char_factor = match self.font {
            TextFont::CascadiaCode | TextFont::Mono => 0.62,
            TextFont::Sans | TextFont::Serif => 0.56,
        };
        let chars_per_line = (self.width / (self.font_size * char_factor).max(4.0))
            .floor()
            .max(1.0) as usize;
        let mut lines = 0usize;
        for raw_line in self.text.split('\n') {
            let len = raw_line.chars().count();
            lines += len.max(1).div_ceil(chars_per_line);
        }
        let line_count = lines.max(1) as f32;
        let height = (line_count * self.font_size * 1.35 + 8.0).max(self.font_size * 1.6);
        (self.pos, [self.pos[0] + self.width, self.pos[1] + height])
    }

    pub fn contains_point(&self, world_pos: [f32; 2]) -> bool {
        let (min, max) = self.estimated_bounds();
        world_pos[0] >= min[0] - 4.0
            && world_pos[0] <= max[0] + 4.0
            && world_pos[1] >= min[1] - 4.0
            && world_pos[1] <= max[1] + 4.0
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
    fn textbox_roundtrip_and_bounds() {
        let mut tb = TextBox::new([100.0, 50.0], [0.1, 0.1, 0.1, 1.0], 18.0);
        tb.text = "Zeile 1\nZeile 2\nZeile 3".to_string();

        let json = serde_json::to_string(&tb).expect("serialize");
        let parsed: TextBox = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed, tb);

        let (min, max) = tb.estimated_bounds();
        assert_eq!(min, [100.0, 50.0]);
        assert!(max[0] > 300.0);
        assert!(max[1] > 100.0);
        assert!(tb.contains_point([150.0, 80.0]));
        assert!(!tb.contains_point([500.0, 80.0]));

        tb.translate([-20.0, 30.0]);
        assert_eq!(tb.pos, [80.0, 80.0]);
    }

    #[test]
    fn text_font_legacy_default_and_roundtrip() {
        let legacy = r#"{
            "id": "00000000-0000-0000-0000-000000000001",
            "pos": [10.0, 20.0],
            "text": "Alt",
            "color": [0.1, 0.1, 0.1, 1.0],
            "font_size": 16.0,
            "width": 200.0
        }"#;
        let parsed: TextBox = serde_json::from_str(legacy).expect("legacy deserialize");
        assert_eq!(parsed.font, TextFont::Sans);

        let tb = TextBox::new_with_font(
            [10.0, 20.0],
            [0.1, 0.1, 0.1, 1.0],
            16.0,
            TextFont::CascadiaCode,
        );
        let json = serde_json::to_string(&tb).expect("serialize");
        let parsed_cascadia: TextBox = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed_cascadia.font, TextFont::CascadiaCode);
        assert_eq!(TextFont::CascadiaCode.next(), TextFont::Mono);
    }
}
