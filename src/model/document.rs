use serde::{Deserialize, Serialize};

use super::{CanvasImage, Stroke, TextBox};

pub const CURRENT_SCHEMA_VERSION: u32 = 1;
/// Clean warm ivory paper color (#FDFCF9).
pub const DEFAULT_PAPER_COLOR: [f32; 4] = [0.992, 0.988, 0.978, 1.0];
/// Soft warm light stone background behind the book / scroll (#F1F0ED).
pub const DESK_BG_COLOR: [f32; 4] = [0.945, 0.941, 0.930, 1.0];

pub const A4_WIDTH: f32 = 794.0;
pub const A4_HEIGHT: f32 = 1123.0;
pub const A4_PAGE_GAP: f32 = 44.0;
pub const A4_SPINE_GAP: f32 = 16.0;
pub const MAX_A4_PAGES: u32 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum InfiniteWidth {
    #[default]
    Unbounded,
    A4Width,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BookViewMode {
    /// Two A4 pages side-by-side with page-flipping.
    #[default]
    Spread,
    /// All A4 pages stacked vertically.
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum PageLayout {
    Infinite {
        #[serde(default)]
        width: InfiniteWidth,
    },
    FixedA4 {
        page_count: u32,
        #[serde(default)]
        view_mode: BookViewMode,
    },
}

impl Default for PageLayout {
    fn default() -> Self {
        Self::Infinite {
            width: InfiniteWidth::Unbounded,
        }
    }
}

impl PageLayout {
    /// Returns `(min, max)` canonical world coordinates for the given 0-based A4 page.
    pub fn a4_page_rect(page_index: u32) -> ([f32; 2], [f32; 2]) {
        let y = page_index as f32 * (A4_HEIGHT + A4_PAGE_GAP);
        ([-A4_WIDTH * 0.5, y], [A4_WIDTH * 0.5, y + A4_HEIGHT])
    }

    /// Returns the number of 2-page spreads needed for `page_count` pages.
    pub fn a4_spread_count(page_count: u32) -> u32 {
        page_count.max(1).div_ceil(2)
    }

    /// Returns the display-space `(min, max)` rect for `page_index` in the given book view mode.
    /// Returns `None` if `page_index` is not visible on `active_spread` in `Spread` mode.
    pub fn a4_display_rect(
        page_index: u32,
        view_mode: BookViewMode,
        active_spread: u32,
    ) -> Option<([f32; 2], [f32; 2])> {
        match view_mode {
            BookViewMode::Vertical => Some(Self::a4_page_rect(page_index)),
            BookViewMode::Spread => {
                let left_idx = active_spread.saturating_mul(2);
                if page_index == left_idx {
                    Some((
                        [-A4_WIDTH - A4_SPINE_GAP * 0.5, 0.0],
                        [-A4_SPINE_GAP * 0.5, A4_HEIGHT],
                    ))
                } else if page_index == left_idx + 1 {
                    Some((
                        [A4_SPINE_GAP * 0.5, 0.0],
                        [A4_WIDTH + A4_SPINE_GAP * 0.5, A4_HEIGHT],
                    ))
                } else {
                    None
                }
            }
        }
    }

    /// Returns the `[dx, dy]` translation from canonical page coordinates to display coordinates.
    pub fn a4_display_offset(
        page_index: u32,
        view_mode: BookViewMode,
        active_spread: u32,
    ) -> Option<[f32; 2]> {
        let (dmin, _) = Self::a4_display_rect(page_index, view_mode, active_spread)?;
        let (cmin, _) = Self::a4_page_rect(page_index);
        Some([dmin[0] - cmin[0], dmin[1] - cmin[1]])
    }

    /// Returns the 0-based A4 page index closest to `world_y` (canonical vertical coordinates).
    pub fn a4_page_index_at_y(world_y: f32, page_count: u32) -> u32 {
        if page_count <= 1 {
            return 0;
        }
        let stride = A4_HEIGHT + A4_PAGE_GAP;
        let idx = ((world_y + A4_PAGE_GAP * 0.5) / stride).floor() as i64;
        idx.clamp(0, (page_count - 1) as i64) as u32
    }

    /// Returns the 0-based A4 page index containing `display_world` (strictly inside X & Y bounds).
    pub fn a4_page_at_display_point(
        display_world: [f32; 2],
        page_count: u32,
        view_mode: BookViewMode,
        active_spread: u32,
    ) -> Option<u32> {
        if page_count == 0 {
            return None;
        }
        match view_mode {
            BookViewMode::Spread => {
                let left_idx = active_spread.saturating_mul(2);
                for page_idx in [left_idx, left_idx + 1] {
                    if page_idx >= page_count {
                        continue;
                    }
                    if let Some((min, max)) =
                        Self::a4_display_rect(page_idx, view_mode, active_spread)
                    {
                        if point_in_rect(display_world, min, max) {
                            return Some(page_idx);
                        }
                    }
                }
                None
            }
            BookViewMode::Vertical => {
                let candidate = Self::a4_page_index_at_y(display_world[1], page_count);
                let (min, max) = Self::a4_page_rect(candidate);
                if point_in_rect(display_world, min, max) {
                    Some(candidate)
                } else {
                    None
                }
            }
        }
    }

    /// Returns the canonical A4 page index that `stroke` belongs to.
    pub fn stroke_a4_page_index(stroke: &Stroke, page_count: u32) -> u32 {
        let Some(first) = stroke.points.first() else {
            return 0;
        };
        Self::a4_page_index_at_y(first.y, page_count)
    }

    /// Returns the canonical A4 page index that `tb` belongs to.
    pub fn textbox_a4_page_index(tb: &TextBox, page_count: u32) -> u32 {
        Self::a4_page_index_at_y(tb.pos[1], page_count)
    }

    /// Returns the canonical A4 page index that `img` belongs to (by vertical center).
    pub fn image_a4_page_index(img: &CanvasImage, page_count: u32) -> u32 {
        Self::a4_page_index_at_y(img.pos[1] + img.size[1] * 0.5, page_count)
    }
}

fn point_in_rect(p: [f32; 2], min: [f32; 2], max: [f32; 2]) -> bool {
    p[0] >= min[0] && p[0] <= max[0] && p[1] >= min[1] && p[1] <= max[1]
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
    #[serde(default)]
    pub text_boxes: Vec<TextBox>,
    #[serde(default)]
    pub images: Vec<CanvasImage>,
}

fn default_background_color() -> [f32; 4] {
    DEFAULT_PAPER_COLOR
}

impl Default for Document {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            layout: PageLayout::default(),
            background: BackgroundStyle::Grid,
            background_color: DEFAULT_PAPER_COLOR,
            strokes: Vec::new(),
            text_boxes: Vec::new(),
            images: Vec::new(),
        }
    }
}

impl Document {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_a4_page(&mut self) -> bool {
        if let PageLayout::FixedA4 { page_count, .. } = &mut self.layout {
            if *page_count < MAX_A4_PAGES {
                *page_count += 1;
                return true;
            }
        }
        false
    }

    pub fn remove_a4_page(&mut self) -> bool {
        if let PageLayout::FixedA4 { page_count, .. } = &mut self.layout {
            if *page_count > 1 {
                *page_count -= 1;
                return true;
            }
        }
        false
    }

    pub fn set_book_view_mode(&mut self, mode: BookViewMode) -> bool {
        if let PageLayout::FixedA4 { view_mode, .. } = &mut self.layout {
            if *view_mode != mode {
                *view_mode = mode;
                return true;
            }
        }
        false
    }

    pub fn canvas_clear_color(&self) -> [f32; 4] {
        match self.layout {
            PageLayout::Infinite {
                width: InfiniteWidth::Unbounded,
            } => self.background_color,
            PageLayout::Infinite {
                width: InfiniteWidth::A4Width,
            }
            | PageLayout::FixedA4 { .. } => DESK_BG_COLOR,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_infinite_layout_deserializes_to_unbounded() {
        let json = r#"{
            "schema_version": 1,
            "layout": { "type": "Infinite" },
            "background": "Grid",
            "background_color": [0.98, 0.98, 0.97, 1.0],
            "strokes": []
        }"#;
        let doc: Document = serde_json::from_str(json).expect("deserialize legacy doc");
        assert_eq!(
            doc.layout,
            PageLayout::Infinite {
                width: InfiniteWidth::Unbounded
            }
        );
    }

    #[test]
    fn legacy_fixed_a4_deserializes_to_spread_mode() {
        let json = r#"{
            "schema_version": 1,
            "layout": { "type": "FixedA4", "page_count": 3 },
            "background": "Grid",
            "background_color": [0.98, 0.98, 0.97, 1.0],
            "strokes": []
        }"#;
        let doc: Document = serde_json::from_str(json).expect("deserialize legacy a4 doc");
        assert_eq!(
            doc.layout,
            PageLayout::FixedA4 {
                page_count: 3,
                view_mode: BookViewMode::Spread,
            }
        );
    }

    #[test]
    fn a4_width_infinite_layout_roundtrips() {
        let mut doc = Document::new();
        doc.layout = PageLayout::Infinite {
            width: InfiniteWidth::A4Width,
        };
        let json = serde_json::to_string(&doc).expect("serialize");
        let parsed: Document = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed.layout, doc.layout);
    }

    #[test]
    fn a4_page_index_calculation() {
        assert_eq!(PageLayout::a4_page_index_at_y(-100.0, 3), 0);
        assert_eq!(PageLayout::a4_page_index_at_y(500.0, 3), 0);
        assert_eq!(PageLayout::a4_page_index_at_y(1200.0, 3), 1);
        assert_eq!(PageLayout::a4_page_index_at_y(5000.0, 3), 2);
    }

    #[test]
    fn spread_display_rect_and_hit_testing() {
        assert_eq!(PageLayout::a4_spread_count(1), 1);
        assert_eq!(PageLayout::a4_spread_count(2), 1);
        assert_eq!(PageLayout::a4_spread_count(3), 2);

        // Spread 0 shows pages 0 (left) and 1 (right), not page 2
        assert!(PageLayout::a4_display_rect(0, BookViewMode::Spread, 0).is_some());
        assert!(PageLayout::a4_display_rect(1, BookViewMode::Spread, 0).is_some());
        assert!(PageLayout::a4_display_rect(2, BookViewMode::Spread, 0).is_none());

        assert_eq!(
            PageLayout::a4_page_at_display_point([-200.0, 500.0], 4, BookViewMode::Spread, 0),
            Some(0)
        );
        assert_eq!(
            PageLayout::a4_page_at_display_point([200.0, 500.0], 4, BookViewMode::Spread, 0),
            Some(1)
        );
        // Spine gap and outside edges return None
        assert_eq!(
            PageLayout::a4_page_at_display_point([0.0, 500.0], 4, BookViewMode::Spread, 0),
            None
        );
        assert_eq!(
            PageLayout::a4_page_at_display_point([-1200.0, 500.0], 4, BookViewMode::Spread, 0),
            None
        );
    }
}
