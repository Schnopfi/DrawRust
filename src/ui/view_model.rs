use std::path::Path;

use crate::model::{BackgroundStyle, PageLayout};
use crate::storage::NotebookEntry;
use crate::ui::actions::ActiveTool;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveStatus {
    Saved,
    Unsaved,
    AutoSaved,
    Error(String),
}

pub struct UiViewModel<'a> {
    pub sidebar_open: bool,
    pub workspace_root: &'a Path,
    pub notebooks: &'a [NotebookEntry],
    pub active_page: Option<&'a Path>,
    pub active_tool: ActiveTool,
    pub pen_color: [f32; 4],
    pub pen_width: f32,
    pub layout: PageLayout,
    pub background: BackgroundStyle,
    pub stroke_count: usize,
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
}
