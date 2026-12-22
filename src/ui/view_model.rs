use std::path::Path;
use uuid::Uuid;

use crate::input::Camera;
use crate::model::{BackgroundStyle, PageLayout, TextBox, TextFont};
use crate::storage::NotebookEntry;
use crate::ui::actions::ActiveTool;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveStatus {
    Saved,
    Unsaved,
    AutoSaved,
    Error(String),
}

#[derive(Debug, Clone)]
pub struct PendingImportPreview {
    pub rect_min: [f32; 2],
    pub rect_max: [f32; 2],
    pub label: String,
    pub is_dragging: bool,
}

pub struct UiViewModel<'a> {
    pub sidebar_open: bool,
    pub dark_mode: bool,
    pub workspace_root: &'a Path,
    pub notebooks: &'a [NotebookEntry],
    pub active_page: Option<&'a Path>,
    pub active_tool: ActiveTool,
    pub pen_color: [f32; 4],
    pub pen_width: f32,
    pub highlighter_color: [f32; 4],
    pub highlighter_width: f32,
    pub eraser_radius: f32,
    pub smoothing_enabled: bool,
    pub scribble_to_erase: bool,
    pub text_font_size: f32,
    pub text_font: TextFont,
    pub text_boxes: &'a [TextBox],
    pub editing_text_id: Option<Uuid>,
    pub lasso_screen_polygon: &'a [[f32; 2]],
    pub selection_screen_rect: Option<([f32; 2], [f32; 2])>,
    pub selected_single_image_rect: Option<(Uuid, [f32; 2], [f32; 2])>,
    pub has_selection: bool,
    pub camera: Camera,
    pub logical_viewport: [f32; 2],
    pub layout: PageLayout,
    pub current_a4_page: u32,
    pub active_book_spread: u32,
    pub scroll_screen_x: Option<[f32; 2]>,
    pub background: BackgroundStyle,
    pub stroke_count: usize,
    pub image_count: usize,
    pub doc_content_bounds: Option<([f32; 2], [f32; 2])>,
    pub zoom: f32,
    pub can_undo: bool,
    pub can_redo: bool,
    pub tablet_connected: bool,
    pub tablet_in_proximity: bool,
    pub tablet_pressure: f32,
    pub tablet_hw_eraser: bool,
    pub effective_mode: &'a str,
    pub save_status: &'a SaveStatus,
    pub status_message: Option<&'a str>,
    pub is_maximized: bool,
    pub file_drop_hovered: bool,
    pub import_picker_busy: bool,
    pub excalidraw_images_dir: Option<&'a Path>,
    pub images_dir_picker_busy: bool,
    pub pending_import_preview: Option<&'a PendingImportPreview>,
}
