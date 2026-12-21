use std::path::PathBuf;

use crate::model::{BackgroundStyle, PageLayout};

pub const COLOR_SWATCHES: &[[f32; 4]] = &[
    [0.10, 0.11, 0.13, 1.0], // Schwarz
    [0.10, 0.28, 0.65, 1.0], // Dunkelblau
    [0.78, 0.16, 0.16, 1.0], // Rot
    [0.12, 0.52, 0.25, 1.0], // Gruen
    [0.88, 0.44, 0.08, 1.0], // Orange
    [0.44, 0.20, 0.66, 1.0], // Lila
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveTool {
    #[default]
    Pen,
    Eraser,
    Pan,
}

#[derive(Debug, Clone)]
pub enum UiCommand {
    ToggleSidebar,
    SetTool(ActiveTool),
    SetPenColor([f32; 4]),
    SetPenWidth(f32),
    SetBackground(BackgroundStyle),
    SetLayout(PageLayout),
    AddA4Page,
    RemoveA4Page,
    Undo,
    Redo,
    Clear,
    Save,
    ResetZoom,
    ZoomIn,
    ZoomOut,
    OpenWorkspaceRoot(PathBuf),
    RefreshWorkspace,
    SelectPage(PathBuf),
    CreateNotebook(String),
    RenameNotebook { path: PathBuf, new_name: String },
    DeleteNotebook(PathBuf),
    CreateSection { notebook: PathBuf, name: String },
    RenameSection { path: PathBuf, new_name: String },
    DeleteSection(PathBuf),
    CreatePage { section: PathBuf, name: String },
    RenamePage { path: PathBuf, new_name: String },
    DeletePage(PathBuf),
}
