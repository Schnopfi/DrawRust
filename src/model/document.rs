use serde::{Deserialize, Serialize};

use super::Stroke;

pub const CURRENT_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_PAPER_COLOR: [f32; 4] = [0.98, 0.98, 0.97, 1.0];
pub const DESK_BG_COLOR: [f32; 4] = [0.86, 0.87, 0.89, 1.0];

pub const A4_WIDTH: f32 = 794.0;
pub const A4_HEIGHT: f32 = 1123.0;
pub const A4_PAGE_GAP: f32 = 40.0;
pub const MAX_A4_PAGES: u32 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "type")]
pub enum PageLayout {
    #[default]
    Infinite,
    FixedA4 {
        page_count: u32,
    },
}

impl PageLayout {
    /// Returns `(min, max)` world coordinates for the given 0-based A4 page.
    pub fn a4_page_rect(page_index: u32) -> ([f32; 2], [f32; 2]) {
        let y = page_index as f32 * (A4_HEIGHT + A4_PAGE_GAP);
        ([-A4_WIDTH * 0.5, y], [A4_WIDTH * 0.5, y + A4_HEIGHT])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BackgroundStyle {
    Blank,
    #[default]
    Grid,
    Lined,
    Dots,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub schema_version: u32,
    #[serde(default)]
    pub layout: PageLayout,
    #[serde(default)]
    pub background: BackgroundStyle,
    #[serde(default = "default_background_color")]
    pub background_color: [f32; 4],
    #[serde(default)]
    pub strokes: Vec<Stroke>,
}

fn default_background_color() -> [f32; 4] {
    DEFAULT_PAPER_COLOR
}

impl Default for Document {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            layout: PageLayout::Infinite,
            background: BackgroundStyle::Grid,
            background_color: DEFAULT_PAPER_COLOR,
            strokes: Vec::new(),
        }
    }
}

impl Document {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_a4_page(&mut self) -> bool {
        if let PageLayout::FixedA4 { page_count } = &mut self.layout {
            if *page_count < MAX_A4_PAGES {
                *page_count += 1;
                return true;
            }
        }
        false
    }

    pub fn remove_a4_page(&mut self) -> bool {
        if let PageLayout::FixedA4 { page_count } = &mut self.layout {
            if *page_count > 1 {
                *page_count -= 1;
                return true;
            }
        }
        false
    }

    pub fn canvas_clear_color(&self) -> [f32; 4] {
        match self.layout {
            PageLayout::Infinite => self.background_color,
            PageLayout::FixedA4 { .. } => DESK_BG_COLOR,
        }
    }
}
