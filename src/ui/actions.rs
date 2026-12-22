use std::path::PathBuf;
use uuid::Uuid;

use crate::model::{BackgroundStyle, BookViewMode, PageLayout, ShapeKind, TextFont};
use crate::storage::{
    ExcalidrawImportMode, ExcalidrawPlacement, ExcalidrawSizeMode, PdfExportOptions,
};

pub const COLOR_SWATCHES: &[[f32; 4]] = &[
    [0.10, 0.11, 0.13, 1.0], // Schwarz
    [0.10, 0.28, 0.65, 1.0], // Dunkelblau
    [0.78, 0.16, 0.16, 1.0], // Rot
    [0.12, 0.52, 0.25, 1.0], // Gruen
    [0.88, 0.44, 0.08, 1.0], // Orange
    [0.44, 0.20, 0.66, 1.0], // Lila
];

pub const HIGHLIGHTER_SWATCHES: &[[f32; 4]] = &[
    [0.98, 0.87, 0.22, 0.36], // Gelb
    [0.42, 0.88, 0.48, 0.34], // Gruen
    [0.97, 0.48, 0.72, 0.34], // Pink
    [0.38, 0.76, 0.98, 0.34], // Blau
    [0.99, 0.65, 0.26, 0.36], // Orange
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveTool {
    #[default]
    Pen,
    Highlighter,
    Eraser,
    Shape(ShapeKind),
    Lasso,
    Text,
    Pan,
}

#[derive(Debug, Clone)]
pub enum UiCommand {
    ToggleSidebar,
    ToggleDarkMode,
    SetTool(ActiveTool),
    SetPenColor([f32; 4]),
    SetPenWidth(f32),
    SetHighlighterColor([f32; 4]),
    SetHighlighterWidth(f32),
    SetEraserRadius(f32),
    SetSmoothing(bool),
    SetScribbleToErase(bool),
    SetTextFontSize(f32),
    SetTextFont(TextFont),
    SetBackground(BackgroundStyle),
    SetBookViewMode(BookViewMode),
    SetBookSpread(u32),
    AddA4Page,
    RemoveA4Page,
    JumpToA4Page(u32),
    Undo,
    Redo,
    Clear,
    Save,
    ResetZoom,
    ZoomIn,
    ZoomOut,
    UpdateTextBox {
        id: Uuid,
        text: String,
        font_size: f32,
        width: f32,
        font: TextFont,
    },
    FinishEditingTextBox,
    DeleteTextBox(Uuid),
    CopySelection,
    DuplicateSelection,
    DeleteSelection,
    ClearSelection,
    ExportPdf {
        path: PathBuf,
        options: PdfExportOptions,
    },
    ExportPng(PathBuf),
    BrowseExcalidrawFile,
    BrowseExcalidrawImagesDir,
    SetExcalidrawImagesDir(Option<PathBuf>),
    ImportExcalidraw {
        path: PathBuf,
        mode: ExcalidrawImportMode,
        layout: PageLayout,
        size_mode: ExcalidrawSizeMode,
        scale_percent: f32,
        placement: ExcalidrawPlacement,
        images_dir: Option<PathBuf>,
    },
    CancelPendingImport,
    ScaleSelection {
        scale: f32,
        commit: bool,
    },
    ResizeImage {
        id: Uuid,
        size: [f32; 2],
        commit: bool,
    },
    OpenWorkspaceRoot(PathBuf),
    RefreshWorkspace,
    SelectPage(PathBuf),
    CreateNotebook(String),
    RenameNotebook {
        path: PathBuf,
        new_name: String,
    },
    DeleteNotebook(PathBuf),
    CreateSection {
        notebook: PathBuf,
        name: String,
    },
    RenameSection {
        path: PathBuf,
        new_name: String,
    },
    DeleteSection(PathBuf),
    CreatePage {
        section: PathBuf,
        name: String,
        layout: PageLayout,
    },
    RenamePage {
        path: PathBuf,
        new_name: String,
    },
    DeletePage(PathBuf),
    JumpToContentStart,
    JumpToContentEnd,
    WindowDrag,
    WindowMinimize,
    WindowToggleMaximize,
    WindowClose,
}
