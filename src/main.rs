mod input;
mod model;
mod render;
mod storage;
mod ui;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use uuid::Uuid;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::{CursorIcon, ResizeDirection, Window, WindowId};

use crate::input::{Camera, StylusAction, TabletState};
use crate::model::document::{A4_HEIGHT, A4_PAGE_GAP, A4_SPINE_GAP, A4_WIDTH, MAX_A4_PAGES};
use crate::model::{
    lasso, scribble, shapes, stroke::smooth_stroke_points, BookViewMode, CanvasImage, Document,
    History, HistoryAction, InfiniteWidth, PageLayout, ShapeKind, Stroke, StrokeKind, StrokePoint,
    StrokeSpatialIndex, TextBox,
};
use crate::render::GpuState;
use crate::storage::config::default_workspace_root;
use crate::storage::{
    export_pdf, export_png, import_excalidraw_file_with_images, load_document,
    pick_directory_blocking, pick_excalidraw_file_blocking, save_atomic, store_image_file,
    store_rgba_image, AppConfig, ExcalidrawImportMode, ExcalidrawPlacement, ExcalidrawSizeMode,
    ImportedExcalidraw, Workspace,
};
use crate::ui::{
    ActiveTool, PendingImportPreview, SaveStatus, UiCommand, UiState, UiViewModel, COLOR_SWATCHES,
    HIGHLIGHTER_SWATCHES, SIDEBAR_DEFAULT_WIDTH, STATUSBAR_HEIGHT, TOP_CHROME_HEIGHT,
};

const AUTOSAVE_DEBOUNCE: Duration = Duration::from_secs(2);

struct PendingImportPlacement {
    imported: ImportedExcalidraw,
    src_center: [f32; 2],
    src_w: f32,
    src_h: f32,
    default_scale: f32,
    drag_start_display: Option<[f32; 2]>,
    drag_current_display: Option<[f32; 2]>,
    target_page: Option<u32>,
}

struct ScalingSelectionState {
    anchor: [f32; 2],
    before_strokes: Vec<(usize, Stroke)>,
    before_text_boxes: Vec<(usize, TextBox)>,
    before_images: Vec<(usize, CanvasImage)>,
    last_scale: f32,
}

struct RunningApp {
    window: Arc<Window>,
    gpu: GpuState,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    tablet: TabletState,

    config: AppConfig,
    workspace: Workspace,
    active_page: Option<PathBuf>,

    doc: Document,
    active_book_spread: u32,
    spatial_index: StrokeSpatialIndex,
    history: History,
    camera: Camera,
    ui: UiState,

    active_tool: ActiveTool,
    pen_color: [f32; 4],
    pen_width: f32,
    highlighter_color: [f32; 4],
    highlighter_width: f32,
    eraser_radius: f32,
    smoothing_enabled: bool,
    last_shape_kind: ShapeKind,
    text_font_size: f32,

    editing_text_id: Option<Uuid>,
    editing_text_original: Option<TextBox>,

    doc_dirty: bool,
    last_edit_at: Option<Instant>,
    save_status: SaveStatus,
    status_message: Option<String>,

    active_stroke: Option<Stroke>,
    active_stroke_page: Option<u32>,
    active_stroke_started_at: Option<Instant>,
    active_preview_strokes: Vec<Stroke>,
    shape_drag_start: Option<[f32; 2]>,

    lasso_polygon: Vec<[f32; 2]>,
    lasso_page: Option<u32>,
    selected_stroke_ids: Vec<Uuid>,
    selected_text_ids: Vec<Uuid>,
    selected_image_ids: Vec<Uuid>,
    dragging_selection: bool,
    selection_drag_start: Option<[f32; 2]>,
    selection_drag_page: Option<u32>,
    selection_drag_accum: [f32; 2],
    selection_drag_indices: (Vec<usize>, Vec<usize>, Vec<usize>),
    clipboard_strokes: Vec<Stroke>,
    clipboard_texts: Vec<TextBox>,
    clipboard_images: Vec<CanvasImage>,
    internal_clipboard_active: bool,
    resizing_image_original: Option<(Uuid, [f32; 2], [f32; 2])>,
    scaling_selection: Option<ScalingSelectionState>,
    pending_import: Option<PendingImportPlacement>,

    erased_in_gesture: Vec<(usize, Stroke)>,
    is_erasing: bool,
    is_panning: bool,
    last_pan_pos: Option<[f32; 2]>,

    mouse_pos: [f32; 2],
    mouse_left_down: bool,
    mouse_middle_down: bool,
    space_held: bool,
    ctrl_held: bool,
    shift_held: bool,

    stylus_over_ui: bool,
    pending_egui_events: Vec<egui::Event>,
    egui_wants_pointer: bool,
    egui_wants_keyboard: bool,

    strokes_dirty: bool,
    active_stroke_dirty: bool,
    images_dirty: bool,
    images_clear_failed: bool,
    needs_redraw: bool,
    egui_repaint_at: Option<Instant>,

    resize_hover_dir: Option<ResizeDirection>,
    file_drop_hovered: bool,
    import_picker_rx: Option<std::sync::mpsc::Receiver<Result<Option<PathBuf>, String>>>,
    images_dir_picker_rx: Option<std::sync::mpsc::Receiver<Result<Option<PathBuf>, String>>>,
    should_exit: bool,
}

impl RunningApp {
    fn logical_viewport(&self) -> [f32; 2] {
        let size = self.window.inner_size();
        let scale = self.window.scale_factor() as f32;
        [size.width as f32 / scale, size.height as f32 / scale]
    }

    fn effective_pan_active(&self) -> bool {
        self.tablet.side_btn_pan
            || self.mouse_middle_down
            || self.space_held
            || self.active_tool == ActiveTool::Pan
    }

    fn effective_eraser_active(&self) -> bool {
        self.tablet.side_btn_erase
            || self.tablet.hardware_eraser
            || self.active_tool == ActiveTool::Eraser
    }

    fn effective_mode_label(&self) -> &'static str {
        if self.effective_pan_active() {
            "Pan"
        } else if self.tablet.hardware_eraser {
            "Radierer (HW)"
        } else if self.tablet.side_btn_erase {
            "Radierer (Taste)"
        } else {
            match self.active_tool {
                ActiveTool::Pen => "Stift",
                ActiveTool::Highlighter => "Textmarker",
                ActiveTool::Eraser => "Radierer",
                ActiveTool::Shape(k) => k.label(),
                ActiveTool::Lasso => "Lasso",
                ActiveTool::Text => "Text",
                ActiveTool::Pan => "Pan",
            }
        }
    }

    fn clear_selection(&mut self) {
        self.selected_stroke_ids.clear();
        self.selected_text_ids.clear();
        self.selected_image_ids.clear();
        self.resizing_image_original = None;
        self.scaling_selection = None;
        self.lasso_polygon.clear();
        self.lasso_page = None;
        self.dragging_selection = false;
        self.selection_drag_start = None;
        self.selection_drag_page = None;
        self.selection_drag_accum = [0.0, 0.0];
        self.selection_drag_indices.0.clear();
        self.selection_drag_indices.1.clear();
        self.selection_drag_indices.2.clear();
        self.needs_redraw = true;
    }

    fn reset_transient_interaction_state(&mut self) {
        self.active_stroke = None;
        self.active_stroke_page = None;
        self.active_stroke_started_at = None;
        self.active_preview_strokes.clear();
        self.shape_drag_start = None;
        self.editing_text_id = None;
        self.editing_text_original = None;
        self.erased_in_gesture.clear();
        self.is_erasing = false;
        self.pending_import = None;
        self.clear_selection();
        self.strokes_dirty = true;
        self.active_stroke_dirty = true;
        self.images_dirty = true;
        self.images_clear_failed = true;
    }

    fn cache_selection_drag_indices(&mut self) {
        self.selection_drag_indices.0.clear();
        self.selection_drag_indices.1.clear();
        self.selection_drag_indices.2.clear();
        if !self.selected_stroke_ids.is_empty() {
            let set: HashSet<Uuid> = self.selected_stroke_ids.iter().copied().collect();
            for (i, s) in self.doc.strokes.iter().enumerate() {
                if set.contains(&s.id) {
                    self.selection_drag_indices.0.push(i);
                }
            }
        }
        if !self.selected_text_ids.is_empty() {
            let set: HashSet<Uuid> = self.selected_text_ids.iter().copied().collect();
            for (i, t) in self.doc.text_boxes.iter().enumerate() {
                if set.contains(&t.id) {
                    self.selection_drag_indices.1.push(i);
                }
            }
        }
        if !self.selected_image_ids.is_empty() {
            let set: HashSet<Uuid> = self.selected_image_ids.iter().copied().collect();
            for (i, im) in self.doc.images.iter().enumerate() {
                if set.contains(&im.id) {
                    self.selection_drag_indices.2.push(i);
                }
            }
        }
    }

    fn prune_selection_and_editing(&mut self) {
        if !self.selected_stroke_ids.is_empty() {
            let present: HashSet<Uuid> = self.doc.strokes.iter().map(|s| s.id).collect();
            self.selected_stroke_ids.retain(|id| present.contains(id));
        }
        if !self.selected_text_ids.is_empty() {
            let present: HashSet<Uuid> = self.doc.text_boxes.iter().map(|t| t.id).collect();
            self.selected_text_ids.retain(|id| present.contains(id));
        }
        if !self.selected_image_ids.is_empty() {
            let present: HashSet<Uuid> = self.doc.images.iter().map(|i| i.id).collect();
            self.selected_image_ids.retain(|id| present.contains(id));
        }
        if let Some(eid) = self.editing_text_id {
            if !self.doc.text_boxes.iter().any(|t| t.id == eid) {
                self.editing_text_id = None;
                self.editing_text_original = None;
            }
        }
    }

    fn finish_editing_text_box(&mut self) {
        let Some(id) = self.editing_text_id.take() else {
            return;
        };
        let orig = self.editing_text_original.take();

        if let Some(pos) = self.doc.text_boxes.iter().position(|t| t.id == id) {
            let current = self.doc.text_boxes[pos].clone();
            if current.text.trim().is_empty() {
                let removed = self.doc.text_boxes.remove(pos);
                if let Some(before) = orig {
                    if !before.text.trim().is_empty() {
                        self.history.push(HistoryAction::RemoveTextBox {
                            index: pos,
                            text_box: removed,
                        });
                        self.mark_doc_dirty();
                    }
                }
            } else if let Some(before) = orig {
                if before != current {
                    self.history.push(HistoryAction::EditTextBox {
                        before,
                        after: current,
                    });
                    self.mark_doc_dirty();
                }
            } else {
                self.history.push(HistoryAction::AddTextBox(current));
                self.mark_doc_dirty();
            }
        }
        self.needs_redraw = true;
    }

    fn insert_image_at_view(&mut self, asset_id: String, pixel_w: u32, pixel_h: u32) {
        self.finish_editing_text_box();
        let raw_w = pixel_w.max(16) as f32;
        let raw_h = pixel_h.max(16) as f32;
        let (center, max_w, max_h) = match self.doc.layout {
            PageLayout::FixedA4 {
                page_count,
                view_mode,
            } => {
                let page_idx = match view_mode {
                    BookViewMode::Spread => self
                        .active_book_spread
                        .saturating_mul(2)
                        .min(page_count.saturating_sub(1)),
                    BookViewMode::Vertical => {
                        PageLayout::a4_page_index_at_y(self.camera.offset[1], page_count)
                    }
                };
                let (pmin, pmax) = PageLayout::a4_page_rect(page_idx);
                (
                    [(pmin[0] + pmax[0]) * 0.5, (pmin[1] + pmax[1]) * 0.5],
                    A4_WIDTH - 48.0,
                    A4_HEIGHT - 48.0,
                )
            }
            PageLayout::Infinite {
                width: InfiniteWidth::A4Width,
            } => ([0.0, self.camera.offset[1]], A4_WIDTH - 48.0, 1200.0),
            PageLayout::Infinite {
                width: InfiniteWidth::Unbounded,
            } => (self.camera.offset, 760.0, 760.0),
        };
        let scale = (max_w / raw_w).min(max_h / raw_h).min(1.0);
        let w = (raw_w * scale).max(24.0);
        let h = (raw_h * scale).max(24.0);
        let img = CanvasImage::new(asset_id, [center[0] - w * 0.5, center[1] - h * 0.5], [w, h]);
        let img_id = img.id;

        self.doc.images.push(img.clone());
        self.history.push(HistoryAction::AddSelection {
            strokes: Vec::new(),
            text_boxes: Vec::new(),
            images: vec![img],
        });
        self.selected_stroke_ids.clear();
        self.selected_text_ids.clear();
        self.selected_image_ids = vec![img_id];
        self.images_dirty = true;
        self.images_clear_failed = true;
        self.mark_doc_dirty();
    }

    fn commit_imported_on_current_page(
        &mut self,
        mut imported: ImportedExcalidraw,
        src_center: [f32; 2],
        dst_center: [f32; 2],
        scale: f32,
    ) {
        let element_count = imported.imported_elements;
        let imported_images = imported.imported_images;
        let missing_images = imported.missing_images;
        let skipped_unsupported = imported.skipped_unsupported;

        transform_imported(&mut imported, src_center, dst_center, scale);
        let stroke_ids: Vec<Uuid> = imported.strokes.iter().map(|s| s.id).collect();
        let text_ids: Vec<Uuid> = imported.text_boxes.iter().map(|t| t.id).collect();
        let image_ids: Vec<Uuid> = imported.images.iter().map(|i| i.id).collect();

        for s in &imported.strokes {
            let idx = self.doc.strokes.len();
            self.doc.strokes.push(s.clone());
            self.spatial_index.insert(idx, &self.doc.strokes[idx]);
        }
        self.doc
            .text_boxes
            .extend(imported.text_boxes.iter().cloned());
        self.doc.images.extend(imported.images.iter().cloned());

        self.history.push(HistoryAction::AddSelection {
            strokes: imported.strokes,
            text_boxes: imported.text_boxes,
            images: imported.images,
        });
        self.selected_stroke_ids = stroke_ids;
        self.selected_text_ids = text_ids;
        self.selected_image_ids = image_ids;
        self.strokes_dirty = true;
        self.images_dirty = true;
        self.images_clear_failed = true;
        self.mark_doc_dirty();

        self.status_message = Some(format_import_status(
            element_count,
            imported_images,
            missing_images,
            skipped_unsupported,
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn import_excalidraw(
        &mut self,
        path: PathBuf,
        mode: ExcalidrawImportMode,
        new_page_layout: PageLayout,
        size_mode: ExcalidrawSizeMode,
        scale_percent: f32,
        placement: ExcalidrawPlacement,
        images_dir: Option<PathBuf>,
    ) {
        if images_dir != self.config.excalidraw_images_dir {
            self.config.excalidraw_images_dir = images_dir.clone();
            self.persist_config();
        }
        let mut imported = match import_excalidraw_file_with_images(
            &path,
            self.workspace.root(),
            images_dir.as_deref(),
        ) {
            Ok(data) => data,
            Err(err) => {
                self.status_message = Some(format!("Import-Fehler: {err}"));
                self.needs_redraw = true;
                return;
            }
        };

        if imported.strokes.is_empty()
            && imported.text_boxes.is_empty()
            && imported.images.is_empty()
        {
            self.status_message =
                Some("Excalidraw-Datei enthält keine importierbaren Elemente.".to_string());
            self.needs_redraw = true;
            return;
        }

        let Some((bmin, bmax)) = imported.bounds else {
            return;
        };
        let src_center = [(bmin[0] + bmax[0]) * 0.5, (bmin[1] + bmax[1]) * 0.5];
        let src_w = (bmax[0] - bmin[0]).max(1.0);
        let src_h = (bmax[1] - bmin[1]).max(1.0);
        let element_count = imported.imported_elements;
        let imported_images = imported.imported_images;
        let missing_images = imported.missing_images;
        let skipped_unsupported = imported.skipped_unsupported;

        match mode {
            ExcalidrawImportMode::InsertOnCurrentPage => {
                self.finish_editing_text_box();
                let default_scale =
                    compute_import_scale(self.doc.layout, size_mode, scale_percent, src_w);
                if placement == ExcalidrawPlacement::Interactive {
                    self.clear_selection();
                    self.pending_import = Some(PendingImportPlacement {
                        imported,
                        src_center,
                        src_w,
                        src_h,
                        default_scale,
                        drag_start_display: None,
                        drag_current_display: None,
                        target_page: None,
                    });
                    self.status_message = Some(
                        "Klicke oder ziehe ein Rechteck auf der Seite zum Platzieren (Esc = Abbrechen)"
                            .to_string(),
                    );
                    self.needs_redraw = true;
                    return;
                }

                let scaled_h = src_h * default_scale;
                let margin_y = 24.0;
                let dst_center = match self.doc.layout {
                    PageLayout::FixedA4 {
                        page_count,
                        view_mode,
                    } => {
                        let page_idx = match view_mode {
                            BookViewMode::Spread => self
                                .active_book_spread
                                .saturating_mul(2)
                                .min(page_count.saturating_sub(1)),
                            BookViewMode::Vertical => {
                                PageLayout::a4_page_index_at_y(self.camera.offset[1], page_count)
                            }
                        };
                        let (pmin, pmax) = PageLayout::a4_page_rect(page_idx);
                        match placement {
                            ExcalidrawPlacement::Top => [
                                (pmin[0] + pmax[0]) * 0.5,
                                pmin[1] + margin_y + scaled_h * 0.5,
                            ],
                            _ => [(pmin[0] + pmax[0]) * 0.5, (pmin[1] + pmax[1]) * 0.5],
                        }
                    }
                    PageLayout::Infinite {
                        width: InfiniteWidth::A4Width,
                    } => match placement {
                        ExcalidrawPlacement::Top => [0.0, margin_y + scaled_h * 0.5],
                        _ => [0.0, self.camera.offset[1]],
                    },
                    PageLayout::Infinite {
                        width: InfiniteWidth::Unbounded,
                    } => match placement {
                        ExcalidrawPlacement::Top => {
                            let vp = self.logical_viewport();
                            let top_world_y = self.camera.offset[1]
                                - (vp[1] * 0.5) / self.camera.zoom.max(0.05)
                                + (TOP_CHROME_HEIGHT + 24.0) / self.camera.zoom.max(0.05);
                            [self.camera.offset[0], top_world_y + scaled_h * 0.5]
                        }
                        _ => self.camera.offset,
                    },
                };

                self.commit_imported_on_current_page(
                    imported,
                    src_center,
                    dst_center,
                    default_scale,
                );
                return;
            }
            ExcalidrawImportMode::NewPage => {
                self.finish_editing_text_box();
                self.flush_autosave_if_needed();

                let section_path = self
                    .active_page
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .map(PathBuf::from)
                    .or_else(|| {
                        self.workspace
                            .notebooks()
                            .first()
                            .and_then(|nb| nb.sections.first())
                            .map(|sec| sec.path.clone())
                    });

                let Some(section) = section_path else {
                    self.status_message =
                        Some("Kein Abschnitt für neue Seite gefunden.".to_string());
                    self.needs_redraw = true;
                    return;
                };

                let raw_stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(str::trim)
                    .map(|s| s.strip_suffix(".excalidraw").unwrap_or(s))
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Excalidraw Import");
                let base_name = Workspace::sanitize_name(raw_stem)
                    .unwrap_or_else(|_| "Excalidraw Import".to_string());

                let mut page_name = base_name.clone();
                let mut suffix = 2usize;
                while section.join(format!("{page_name}.draw")).exists() && suffix < 1000 {
                    page_name = format!("{base_name} ({suffix})");
                    suffix += 1;
                }

                let (final_layout, dst_center, scale) = compute_new_page_import_layout(
                    new_page_layout,
                    size_mode,
                    scale_percent,
                    placement,
                    src_w,
                    src_h,
                );
                let new_page_path =
                    match self
                        .workspace
                        .create_page_with_layout(&section, &page_name, final_layout)
                    {
                        Ok(p) => p,
                        Err(err) => {
                            self.status_message =
                                Some(format!("Seite konnte nicht erstellt werden: {err}"));
                            self.needs_redraw = true;
                            return;
                        }
                    };

                transform_imported(&mut imported, src_center, dst_center, scale);
                let mut new_doc = Document::new();
                new_doc.layout = final_layout;
                new_doc.strokes = imported.strokes;
                new_doc.text_boxes = imported.text_boxes;
                new_doc.images = imported.images;

                if let Err(err) = save_atomic(&new_page_path, &new_doc) {
                    self.status_message = Some(format!("Speichern fehlgeschlagen: {err}"));
                    self.needs_redraw = true;
                    return;
                }
                self.open_page(new_page_path, false);

                // Frame camera around the newly imported page layout.
                let vp = self.logical_viewport();
                let scaled_w = src_w * scale;
                let scaled_h = src_h * scale;
                match final_layout {
                    PageLayout::Infinite {
                        width: InfiniteWidth::Unbounded,
                    } => {
                        if placement == ExcalidrawPlacement::Top || scaled_h > scaled_w * 2.2 {
                            let zoom = ((vp[0] * 0.85) / scaled_w.max(1.0)).clamp(0.35, 1.2);
                            self.camera.zoom = zoom;
                            let top_y = dst_center[1] - scaled_h * 0.5;
                            self.camera.offset = [dst_center[0], top_y + (vp[1] * 0.42) / zoom];
                        } else {
                            let zoom_x = (vp[0] * 0.80) / scaled_w.max(1.0);
                            let zoom_y = (vp[1] * 0.72) / scaled_h.max(1.0);
                            self.camera.offset = dst_center;
                            self.camera.zoom = zoom_x.min(zoom_y).clamp(0.2, 1.5);
                        }
                    }
                    PageLayout::Infinite {
                        width: InfiniteWidth::A4Width,
                    } => {
                        let top_ui = TOP_CHROME_HEIGHT;
                        let bottom_ui = STATUSBAR_HEIGHT;
                        let avail_h = (vp[1] - top_ui - bottom_ui).max(240.0);
                        let zoom = self.camera.zoom;
                        let top_margin_world = 24.0 / zoom;
                        let canvas_center_y = top_ui + avail_h * 0.5;
                        let screen_center_offset_y = (canvas_center_y - vp[1] * 0.5) / zoom;
                        self.camera.offset[1] =
                            (avail_h * 0.5) / zoom - top_margin_world - screen_center_offset_y;
                    }
                    PageLayout::FixedA4 { .. } => {
                        // open_page already reset active_book_spread = 0 and ran frame_camera_for_layout().
                    }
                }
                self.needs_redraw = true;
            }
        }

        self.status_message = Some(format_import_status(
            element_count,
            imported_images,
            missing_images,
            skipped_unsupported,
        ));
        self.needs_redraw = true;
    }

    fn copy_selection(&mut self) {
        self.clipboard_strokes = if self.selected_stroke_ids.is_empty() {
            Vec::new()
        } else {
            let set: HashSet<Uuid> = self.selected_stroke_ids.iter().copied().collect();
            self.doc
                .strokes
                .iter()
                .filter(|s| set.contains(&s.id))
                .cloned()
                .collect()
        };
        self.clipboard_texts = if self.selected_text_ids.is_empty() {
            Vec::new()
        } else {
            let set: HashSet<Uuid> = self.selected_text_ids.iter().copied().collect();
            self.doc
                .text_boxes
                .iter()
                .filter(|t| set.contains(&t.id))
                .cloned()
                .collect()
        };
        self.clipboard_images = if self.selected_image_ids.is_empty() {
            Vec::new()
        } else {
            let set: HashSet<Uuid> = self.selected_image_ids.iter().copied().collect();
            self.doc
                .images
                .iter()
                .filter(|i| set.contains(&i.id))
                .cloned()
                .collect()
        };
        if !self.clipboard_strokes.is_empty()
            || !self.clipboard_texts.is_empty()
            || !self.clipboard_images.is_empty()
        {
            self.internal_clipboard_active = true;
            self.status_message = Some("Auswahl kopiert".to_string());
            self.needs_redraw = true;
        }
    }

    fn try_paste_os_clipboard_image(&mut self) -> bool {
        let Ok(mut cb) = arboard::Clipboard::new() else {
            return false;
        };
        let Ok(img_data) = cb.get_image() else {
            return false;
        };
        match store_rgba_image(
            self.workspace.root(),
            img_data.width as u32,
            img_data.height as u32,
            img_data.bytes.as_ref(),
        ) {
            Ok((asset_id, w, h)) => {
                self.insert_image_at_view(asset_id, w, h);
                self.status_message = Some("Bild aus Zwischenablage eingefügt".to_string());
                true
            }
            Err(err) => {
                self.status_message = Some(format!("Zwischenablage-Fehler: {err}"));
                self.needs_redraw = true;
                false
            }
        }
    }

    fn paste_selection(&mut self, offset: [f32; 2]) {
        let has_internal = !self.clipboard_strokes.is_empty()
            || !self.clipboard_texts.is_empty()
            || !self.clipboard_images.is_empty();
        if !self.internal_clipboard_active && self.try_paste_os_clipboard_image() {
            return;
        }
        if !has_internal {
            let _ = self.try_paste_os_clipboard_image();
            return;
        }
        let mut new_strokes = Vec::with_capacity(self.clipboard_strokes.len());
        let mut new_stroke_ids = Vec::with_capacity(self.clipboard_strokes.len());
        for s in &self.clipboard_strokes {
            let mut copy = s.clone();
            copy.id = Uuid::new_v4();
            copy.translate(offset);
            new_stroke_ids.push(copy.id);
            new_strokes.push(copy);
        }
        let mut new_texts = Vec::with_capacity(self.clipboard_texts.len());
        let mut new_text_ids = Vec::with_capacity(self.clipboard_texts.len());
        for tb in &self.clipboard_texts {
            let mut copy = tb.clone();
            copy.id = Uuid::new_v4();
            copy.translate(offset);
            new_text_ids.push(copy.id);
            new_texts.push(copy);
        }
        let mut new_images = Vec::with_capacity(self.clipboard_images.len());
        let mut new_image_ids = Vec::with_capacity(self.clipboard_images.len());
        for img in &self.clipboard_images {
            let mut copy = img.clone();
            copy.id = Uuid::new_v4();
            copy.translate(offset);
            new_image_ids.push(copy.id);
            new_images.push(copy);
        }

        self.doc.strokes.extend(new_strokes.iter().cloned());
        self.doc.text_boxes.extend(new_texts.iter().cloned());
        self.doc.images.extend(new_images.iter().cloned());
        self.spatial_index.rebuild(&self.doc.strokes);
        self.history.push(HistoryAction::AddSelection {
            strokes: new_strokes,
            text_boxes: new_texts,
            images: new_images,
        });
        self.selected_stroke_ids = new_stroke_ids;
        self.selected_text_ids = new_text_ids;
        self.selected_image_ids = new_image_ids;
        self.strokes_dirty = true;
        self.images_dirty = true;
        self.mark_doc_dirty();
    }

    fn delete_selection(&mut self) {
        if self.selected_stroke_ids.is_empty()
            && self.selected_text_ids.is_empty()
            && self.selected_image_ids.is_empty()
        {
            return;
        }
        let mut removed_strokes = Vec::new();
        if !self.selected_stroke_ids.is_empty() {
            let set: HashSet<Uuid> = self.selected_stroke_ids.iter().copied().collect();
            for idx in (0..self.doc.strokes.len()).rev() {
                if set.contains(&self.doc.strokes[idx].id) {
                    removed_strokes.push((idx, self.doc.strokes.remove(idx)));
                }
            }
        }
        let mut removed_texts = Vec::new();
        if !self.selected_text_ids.is_empty() {
            let set: HashSet<Uuid> = self.selected_text_ids.iter().copied().collect();
            for idx in (0..self.doc.text_boxes.len()).rev() {
                if set.contains(&self.doc.text_boxes[idx].id) {
                    removed_texts.push((idx, self.doc.text_boxes.remove(idx)));
                }
            }
        }
        let mut removed_images = Vec::new();
        if !self.selected_image_ids.is_empty() {
            let set: HashSet<Uuid> = self.selected_image_ids.iter().copied().collect();
            for idx in (0..self.doc.images.len()).rev() {
                if set.contains(&self.doc.images[idx].id) {
                    removed_images.push((idx, self.doc.images.remove(idx)));
                }
            }
        }
        if !removed_strokes.is_empty() || !removed_texts.is_empty() || !removed_images.is_empty() {
            self.spatial_index.rebuild(&self.doc.strokes);
            self.history.push(HistoryAction::DeleteSelection {
                strokes: removed_strokes,
                text_boxes: removed_texts,
                images: removed_images,
            });
            self.strokes_dirty = true;
            self.images_dirty = true;
            self.mark_doc_dirty();
        }
        self.clear_selection();
    }

    fn duplicate_selection(&mut self) {
        self.copy_selection();
        self.paste_selection([24.0, 24.0]);
    }

    fn mark_doc_dirty(&mut self) {
        self.doc_dirty = true;
        self.last_edit_at = Some(Instant::now());
        self.save_status = SaveStatus::Unsaved;
        self.needs_redraw = true;
    }

    fn persist_config(&mut self) {
        if let Err(err) = self.config.save() {
            self.status_message = Some(format!("Config-Fehler: {err}"));
        }
    }

    fn save_active_page(&mut self, is_auto: bool) {
        let Some(path) = self.active_page.clone() else {
            return;
        };
        match save_atomic(&path, &self.doc) {
            Ok(()) => {
                self.doc_dirty = false;
                self.last_edit_at = None;
                self.save_status = if is_auto {
                    SaveStatus::AutoSaved
                } else {
                    SaveStatus::Saved
                };
                self.status_message = None;
            }
            Err(err) => {
                self.save_status = SaveStatus::Error(err);
            }
        }
        self.needs_redraw = true;
    }

    fn flush_autosave_if_needed(&mut self) {
        if self.doc_dirty {
            self.save_active_page(true);
        }
    }

    fn open_page(&mut self, path: PathBuf, flush_current: bool) {
        if flush_current && self.active_page.as_deref() != Some(path.as_path()) {
            self.finish_editing_text_box();
            self.flush_autosave_if_needed();
        }
        match load_document(&path) {
            Ok(doc) => {
                self.doc = doc;
                self.active_book_spread = 0;
                self.spatial_index.rebuild(&self.doc.strokes);
                self.history.clear();
                self.reset_transient_interaction_state();
                self.doc_dirty = false;
                self.last_edit_at = None;
                self.save_status = SaveStatus::Saved;
                self.status_message = None;
                self.active_page = Some(path.clone());
                self.config.last_page = Some(path);
                self.persist_config();
                self.frame_camera_for_layout();
                self.needs_redraw = true;
            }
            Err(err) => {
                self.save_status = SaveStatus::Error(err.clone());
                self.status_message = Some(format!("Laden fehlgeschlagen: {err}"));
                self.needs_redraw = true;
            }
        }
    }

    /// Maps a display-space world point to canonical document coordinates if it lies
    /// inside the allowed drawing area (scroll width or visible A4 page).
    fn map_display_to_canonical(
        &self,
        display_world: [f32; 2],
        lock_page: Option<u32>,
    ) -> Option<([f32; 2], Option<u32>)> {
        match self.doc.layout {
            PageLayout::Infinite {
                width: InfiniteWidth::Unbounded,
            } => Some((display_world, None)),
            PageLayout::Infinite {
                width: InfiniteWidth::A4Width,
            } => {
                let half_w = A4_WIDTH * 0.5;
                if display_world[0] >= -half_w && display_world[0] <= half_w {
                    Some((display_world, None))
                } else {
                    None
                }
            }
            PageLayout::FixedA4 {
                page_count,
                view_mode,
            } => {
                let page_idx = if let Some(p) = lock_page {
                    if p >= page_count {
                        return None;
                    }
                    let (min, max) =
                        PageLayout::a4_display_rect(p, view_mode, self.active_book_spread)?;
                    if display_world[0] < min[0]
                        || display_world[0] > max[0]
                        || display_world[1] < min[1]
                        || display_world[1] > max[1]
                    {
                        return None;
                    }
                    p
                } else {
                    PageLayout::a4_page_at_display_point(
                        display_world,
                        page_count,
                        view_mode,
                        self.active_book_spread,
                    )?
                };
                let offset =
                    PageLayout::a4_display_offset(page_idx, view_mode, self.active_book_spread)?;
                Some((
                    [display_world[0] - offset[0], display_world[1] - offset[1]],
                    Some(page_idx),
                ))
            }
        }
    }

    /// Clamps `display_world` onto the boundary of the active drawing area and returns
    /// its canonical coordinates (used to finish a stroke cleanly at the paper edge).
    fn clamp_display_to_canonical_bounds(
        &self,
        display_world: [f32; 2],
        lock_page: Option<u32>,
    ) -> Option<[f32; 2]> {
        match self.doc.layout {
            PageLayout::Infinite {
                width: InfiniteWidth::Unbounded,
            } => Some(display_world),
            PageLayout::Infinite {
                width: InfiniteWidth::A4Width,
            } => {
                let half_w = A4_WIDTH * 0.5;
                Some([display_world[0].clamp(-half_w, half_w), display_world[1]])
            }
            PageLayout::FixedA4 {
                page_count,
                view_mode,
            } => {
                let p = lock_page?;
                if p >= page_count {
                    return None;
                }
                let (min, max) =
                    PageLayout::a4_display_rect(p, view_mode, self.active_book_spread)?;
                let offset = PageLayout::a4_display_offset(p, view_mode, self.active_book_spread)?;
                let clamped = [
                    display_world[0].clamp(min[0], max[0]),
                    display_world[1].clamp(min[1], max[1]),
                ];
                Some([clamped[0] - offset[0], clamped[1] - offset[1]])
            }
        }
    }

    fn begin_draw(&mut self, screen_pos: [f32; 2], pressure: f32) {
        let display_world = self
            .camera
            .screen_to_world(screen_pos, self.logical_viewport());
        let Some((world, page_idx)) = self.map_display_to_canonical(display_world, None) else {
            return;
        };
        let (kind, color, width) = if self.active_tool == ActiveTool::Highlighter {
            (
                StrokeKind::Highlighter,
                self.highlighter_color,
                self.highlighter_width,
            )
        } else {
            (StrokeKind::Pen, self.pen_color, self.pen_width)
        };
        let stroke = Stroke::new_with_kind(
            kind,
            color,
            width,
            StrokePoint::new(world[0], world[1], pressure),
        );
        self.active_stroke = Some(stroke);
        self.active_stroke_page = page_idx;
        self.active_stroke_started_at = Some(Instant::now());
        self.active_stroke_dirty = true;
        self.needs_redraw = true;
    }

    fn extend_draw(&mut self, screen_pos: [f32; 2], pressure: f32) {
        if self.active_stroke.is_none() {
            return;
        }
        let viewport = self.logical_viewport();
        let display_world = self.camera.screen_to_world(screen_pos, viewport);
        let min_dist = 0.75 / self.camera.zoom;

        if let Some((world, _)) =
            self.map_display_to_canonical(display_world, self.active_stroke_page)
        {
            if let Some(stroke) = self.active_stroke.as_mut() {
                let (mut nx, mut ny, mut np) = (world[0], world[1], pressure);
                if let Some(last) = stroke.points.last() {
                    let dx = nx - last.x;
                    let dy = ny - last.y;
                    if dx * dx + dy * dy < min_dist * min_dist {
                        return;
                    }
                    if self.smoothing_enabled {
                        let alpha = 0.55;
                        nx = last.x + (nx - last.x) * alpha;
                        ny = last.y + (ny - last.y) * alpha;
                        np = last.pressure + (np - last.pressure) * alpha;
                    }
                }
                stroke.points.push(StrokePoint::new(nx, ny, np));
                self.active_stroke_dirty = true;
                self.needs_redraw = true;
            }
        } else {
            // Pointer moved outside the page/scroll area: snap the final point to the paper edge
            // and end the stroke cleanly so nothing is drawn outside the bounds.
            if let Some(edge_world) =
                self.clamp_display_to_canonical_bounds(display_world, self.active_stroke_page)
            {
                if let Some(stroke) = self.active_stroke.as_mut() {
                    let should_push = stroke.points.last().is_none_or(|last| {
                        let dx = edge_world[0] - last.x;
                        let dy = edge_world[1] - last.y;
                        dx * dx + dy * dy >= (min_dist * 0.25) * (min_dist * 0.25)
                    });
                    if should_push {
                        stroke.points.push(StrokePoint::new(
                            edge_world[0],
                            edge_world[1],
                            pressure,
                        ));
                    }
                }
            }
            self.end_draw();
        }
    }

    fn end_draw(&mut self) {
        let page_filter = self.active_stroke_page.take();
        let started_at = self.active_stroke_started_at.take();
        if let Some(mut stroke) = self.active_stroke.take() {
            if self.config.scribble_to_erase && stroke.kind == StrokeKind::Pen {
                let duration_secs = started_at.map_or(0.0, |t| t.elapsed().as_secs_f32());
                if scribble::is_scribble_gesture(&stroke, duration_secs) {
                    let (stroke_idxs, text_idxs) = scribble::find_scribble_targets(
                        &self.doc,
                        &self.spatial_index,
                        &stroke,
                        page_filter,
                    );
                    if !stroke_idxs.is_empty() || !text_idxs.is_empty() {
                        let mut removed_strokes = Vec::with_capacity(stroke_idxs.len());
                        for idx in stroke_idxs.into_iter().rev() {
                            removed_strokes.push((idx, self.doc.strokes.remove(idx)));
                        }
                        let mut removed_texts = Vec::with_capacity(text_idxs.len());
                        for idx in text_idxs.into_iter().rev() {
                            removed_texts.push((idx, self.doc.text_boxes.remove(idx)));
                        }
                        let total_deleted = removed_strokes.len() + removed_texts.len();
                        self.spatial_index.rebuild(&self.doc.strokes);
                        self.prune_selection_and_editing();
                        self.history.push(HistoryAction::DeleteSelection {
                            strokes: removed_strokes,
                            text_boxes: removed_texts,
                            images: Vec::new(),
                        });
                        self.strokes_dirty = true;
                        self.active_stroke_dirty = true;
                        self.status_message =
                            Some(format!("Durchgestrichen: {total_deleted} gelöscht"));
                        self.mark_doc_dirty();
                        return;
                    }
                }
            }

            if self.smoothing_enabled && stroke.points.len() >= 4 {
                stroke.points = smooth_stroke_points(&stroke.points);
            }
            let idx = self.doc.strokes.len();
            self.doc.strokes.push(stroke.clone());
            self.spatial_index.insert(idx, &self.doc.strokes[idx]);
            self.history.push(HistoryAction::AddStroke(stroke));
            self.strokes_dirty = true;
            self.active_stroke_dirty = true;
            self.mark_doc_dirty();
        }
    }

    fn selection_hit_canonical(&self, display_world: [f32; 2]) -> Option<([f32; 2], Option<u32>)> {
        if self.selected_stroke_ids.is_empty()
            && self.selected_text_ids.is_empty()
            && self.selected_image_ids.is_empty()
        {
            return None;
        }
        let (smin, smax) = lasso::selection_bounds(
            &self.doc,
            &self.selected_stroke_ids,
            &self.selected_text_ids,
            &self.selected_image_ids,
        )?;
        let pad = 8.0 / self.camera.zoom.max(0.05);
        match self.doc.layout {
            PageLayout::FixedA4 {
                page_count,
                view_mode: BookViewMode::Spread,
            } => {
                let page = self
                    .selected_stroke_ids
                    .first()
                    .and_then(|id| self.doc.strokes.iter().find(|s| s.id == *id))
                    .map(|s| PageLayout::stroke_a4_page_index(s, page_count))
                    .or_else(|| {
                        self.selected_text_ids
                            .first()
                            .and_then(|id| self.doc.text_boxes.iter().find(|t| t.id == *id))
                            .map(|t| PageLayout::textbox_a4_page_index(t, page_count))
                    })
                    .or_else(|| {
                        self.selected_image_ids
                            .first()
                            .and_then(|id| self.doc.images.iter().find(|i| i.id == *id))
                            .map(|i| PageLayout::image_a4_page_index(i, page_count))
                    })?;
                let off = PageLayout::a4_display_offset(
                    page,
                    BookViewMode::Spread,
                    self.active_book_spread,
                )?;
                let world = [display_world[0] - off[0], display_world[1] - off[1]];
                if world[0] >= smin[0] - pad
                    && world[0] <= smax[0] + pad
                    && world[1] >= smin[1] - pad
                    && world[1] <= smax[1] + pad
                {
                    Some((world, Some(page)))
                } else {
                    None
                }
            }
            PageLayout::FixedA4 {
                page_count,
                view_mode: BookViewMode::Vertical,
            } => {
                if display_world[0] >= smin[0] - pad
                    && display_world[0] <= smax[0] + pad
                    && display_world[1] >= smin[1] - pad
                    && display_world[1] <= smax[1] + pad
                {
                    let page = PageLayout::a4_page_index_at_y(display_world[1], page_count);
                    Some((display_world, Some(page)))
                } else {
                    None
                }
            }
            PageLayout::Infinite { .. } => {
                if display_world[0] >= smin[0] - pad
                    && display_world[0] <= smax[0] + pad
                    && display_world[1] >= smin[1] - pad
                    && display_world[1] <= smax[1] + pad
                {
                    Some((display_world, None))
                } else {
                    None
                }
            }
        }
    }

    fn on_canvas_pointer_down(&mut self, screen_pos: [f32; 2], pressure: f32) {
        if self.pending_import.is_some() {
            let display_world = self
                .camera
                .screen_to_world(screen_pos, self.logical_viewport());
            let target_page = match self.doc.layout {
                PageLayout::FixedA4 {
                    page_count,
                    view_mode,
                } => self
                    .map_display_to_canonical(display_world, None)
                    .and_then(|(_, p)| p)
                    .or(match view_mode {
                        BookViewMode::Spread => Some(
                            self.active_book_spread
                                .saturating_mul(2)
                                .min(page_count.saturating_sub(1)),
                        ),
                        BookViewMode::Vertical => {
                            Some(PageLayout::a4_page_index_at_y(display_world[1], page_count))
                        }
                    }),
                _ => None,
            };
            if let Some(pending) = self.pending_import.as_mut() {
                pending.drag_start_display = Some(display_world);
                pending.drag_current_display = Some(display_world);
                pending.target_page = target_page;
            }
            self.needs_redraw = true;
            return;
        }

        if self.editing_text_id.is_some() && self.active_tool != ActiveTool::Text {
            self.finish_editing_text_box();
        }

        if self.effective_pan_active() {
            self.is_panning = true;
            self.last_pan_pos = Some(screen_pos);
            return;
        }
        if self.effective_eraser_active() {
            self.is_erasing = true;
            self.erase_at(screen_pos);
            return;
        }

        // Allow dragging an active selection (imported drawing, pasted image, lasso group)
        // regardless of which tool is currently selected.
        let has_selection = !self.selected_stroke_ids.is_empty()
            || !self.selected_text_ids.is_empty()
            || !self.selected_image_ids.is_empty();
        if has_selection {
            let display_world = self
                .camera
                .screen_to_world(screen_pos, self.logical_viewport());
            if let Some((world, page_idx)) = self.selection_hit_canonical(display_world) {
                self.dragging_selection = true;
                self.selection_drag_start = Some(world);
                self.selection_drag_page = page_idx;
                self.selection_drag_accum = [0.0, 0.0];
                self.cache_selection_drag_indices();
                self.needs_redraw = true;
                return;
            }
            if self.active_tool != ActiveTool::Lasso {
                self.clear_selection();
            }
        }

        match self.active_tool {
            ActiveTool::Pen | ActiveTool::Highlighter => self.begin_draw(screen_pos, pressure),
            ActiveTool::Shape(_) => {
                let display_world = self
                    .camera
                    .screen_to_world(screen_pos, self.logical_viewport());
                if let Some((world, page_idx)) = self.map_display_to_canonical(display_world, None)
                {
                    self.shape_drag_start = Some(world);
                    self.active_stroke_page = page_idx;
                    self.active_preview_strokes.clear();
                    self.active_stroke_dirty = true;
                    self.needs_redraw = true;
                }
            }
            ActiveTool::Lasso => {
                let display_world = self
                    .camera
                    .screen_to_world(screen_pos, self.logical_viewport());
                if let Some((world, page_idx)) = self.map_display_to_canonical(display_world, None)
                {
                    // Single-click directly on an image selects and starts dragging it immediately.
                    if let Some(hit_img) = self
                        .doc
                        .images
                        .iter()
                        .rev()
                        .find(|img| {
                            if let (Some(pf), PageLayout::FixedA4 { page_count, .. }) =
                                (page_idx, self.doc.layout)
                            {
                                if PageLayout::image_a4_page_index(img, page_count) != pf {
                                    return false;
                                }
                            }
                            img.contains_point(world)
                        })
                        .map(|img| img.id)
                    {
                        self.clear_selection();
                        self.selected_image_ids = vec![hit_img];
                        self.dragging_selection = true;
                        self.selection_drag_start = Some(world);
                        self.selection_drag_page = page_idx;
                        self.selection_drag_accum = [0.0, 0.0];
                        self.cache_selection_drag_indices();
                        self.needs_redraw = true;
                        return;
                    }

                    self.clear_selection();
                    self.lasso_polygon = vec![world];
                    self.lasso_page = page_idx;
                    self.needs_redraw = true;
                }
            }
            ActiveTool::Text => {
                self.finish_editing_text_box();
                let display_world = self
                    .camera
                    .screen_to_world(screen_pos, self.logical_viewport());
                if let Some((world, _)) = self.map_display_to_canonical(display_world, None) {
                    if let Some(existing) = self
                        .doc
                        .text_boxes
                        .iter()
                        .rev()
                        .find(|tb| tb.contains_point(world))
                        .cloned()
                    {
                        self.editing_text_id = Some(existing.id);
                        self.editing_text_original = Some(existing);
                    } else {
                        let tb = TextBox::new_with_font(
                            world,
                            self.pen_color,
                            self.text_font_size,
                            self.config.text_font,
                        );
                        let id = tb.id;
                        self.doc.text_boxes.push(tb);
                        self.editing_text_id = Some(id);
                        self.editing_text_original = None;
                    }
                    self.needs_redraw = true;
                }
            }
            ActiveTool::Eraser | ActiveTool::Pan => {}
        }
    }

    fn on_canvas_pointer_move(&mut self, screen_pos: [f32; 2], pressure: f32) {
        if self
            .pending_import
            .as_ref()
            .is_some_and(|p| p.drag_start_display.is_some())
        {
            let display_world = self
                .camera
                .screen_to_world(screen_pos, self.logical_viewport());
            if let Some(pending) = self.pending_import.as_mut() {
                pending.drag_current_display = Some(display_world);
            }
            self.needs_redraw = true;
            return;
        }

        if self.effective_eraser_active() {
            if self.active_stroke.is_some() {
                self.end_draw();
            }
            self.is_erasing = true;
            self.erase_at(screen_pos);
            return;
        }
        if self.is_erasing {
            self.end_erase();
        }

        if self.dragging_selection {
            let display_world = self
                .camera
                .screen_to_world(screen_pos, self.logical_viewport());
            let curr = match (self.doc.layout, self.selection_drag_page) {
                (
                    PageLayout::FixedA4 {
                        view_mode: BookViewMode::Spread,
                        ..
                    },
                    Some(page_idx),
                ) => {
                    let off = PageLayout::a4_display_offset(
                        page_idx,
                        BookViewMode::Spread,
                        self.active_book_spread,
                    )
                    .unwrap_or([0.0, 0.0]);
                    [display_world[0] - off[0], display_world[1] - off[1]]
                }
                _ => display_world,
            };
            if let Some(prev) = self.selection_drag_start {
                let delta = [curr[0] - prev[0], curr[1] - prev[1]];
                if delta[0].abs() > 0.01 || delta[1].abs() > 0.01 {
                    for &idx in &self.selection_drag_indices.0 {
                        if let Some(s) = self.doc.strokes.get_mut(idx) {
                            s.translate(delta);
                        }
                    }
                    for &idx in &self.selection_drag_indices.1 {
                        if let Some(tb) = self.doc.text_boxes.get_mut(idx) {
                            tb.translate(delta);
                        }
                    }
                    for &idx in &self.selection_drag_indices.2 {
                        if let Some(img) = self.doc.images.get_mut(idx) {
                            img.translate(delta);
                        }
                    }
                    self.selection_drag_start = Some(curr);
                    self.selection_drag_accum[0] += delta[0];
                    self.selection_drag_accum[1] += delta[1];
                    self.strokes_dirty = true;
                    self.needs_redraw = true;
                }
            }
            return;
        }

        match self.active_tool {
            ActiveTool::Pen | ActiveTool::Highlighter => {
                if self.active_stroke.is_none() {
                    self.begin_draw(screen_pos, pressure);
                } else {
                    self.extend_draw(screen_pos, pressure);
                }
            }
            ActiveTool::Shape(kind) => {
                if let Some(start) = self.shape_drag_start {
                    let display_world = self
                        .camera
                        .screen_to_world(screen_pos, self.logical_viewport());
                    if let Some(end) = self
                        .clamp_display_to_canonical_bounds(display_world, self.active_stroke_page)
                    {
                        self.active_preview_strokes = shapes::generate_shape_strokes(
                            kind,
                            start,
                            end,
                            self.shift_held,
                            self.pen_color,
                            self.pen_width,
                        );
                        self.active_stroke_dirty = true;
                        self.needs_redraw = true;
                    }
                }
            }
            ActiveTool::Lasso => {
                if !self.lasso_polygon.is_empty() {
                    let display_world = self
                        .camera
                        .screen_to_world(screen_pos, self.logical_viewport());
                    if let Some(world) =
                        self.clamp_display_to_canonical_bounds(display_world, self.lasso_page)
                    {
                        let min_d = 3.0 / self.camera.zoom;
                        if let Some(&last) = self.lasso_polygon.last() {
                            let dx = world[0] - last[0];
                            let dy = world[1] - last[1];
                            if dx * dx + dy * dy >= min_d * min_d {
                                self.lasso_polygon.push(world);
                                self.needs_redraw = true;
                            }
                        }
                    }
                }
            }
            ActiveTool::Text | ActiveTool::Eraser | ActiveTool::Pan => {}
        }
    }

    fn on_canvas_pointer_up(&mut self) {
        if self
            .pending_import
            .as_ref()
            .is_some_and(|p| p.drag_start_display.is_some())
        {
            let Some(pending) = self.pending_import.take() else {
                return;
            };
            let start = pending.drag_start_display.unwrap_or([0.0, 0.0]);
            let cur = pending.drag_current_display.unwrap_or(start);
            let vp = self.logical_viewport();
            let s0 = self.camera.world_to_screen(start, vp);
            let s1 = self.camera.world_to_screen(cur, vp);
            let drag_dist = ((s1[0] - s0[0]).powi(2) + (s1[1] - s0[1]).powi(2)).sqrt();

            let (display_center, scale) = if drag_dist >= 14.0 {
                let (_, _, center, sc) =
                    compute_drag_placement_box(start, cur, pending.src_w, pending.src_h);
                (center, sc)
            } else {
                (cur, pending.default_scale)
            };

            let dst_center = match (self.doc.layout, pending.target_page) {
                (
                    PageLayout::FixedA4 {
                        page_count,
                        view_mode,
                    },
                    Some(page_idx),
                ) if page_idx < page_count => {
                    let off =
                        PageLayout::a4_display_offset(page_idx, view_mode, self.active_book_spread)
                            .unwrap_or([0.0, 0.0]);
                    [display_center[0] - off[0], display_center[1] - off[1]]
                }
                _ => display_center,
            };

            self.commit_imported_on_current_page(
                pending.imported,
                pending.src_center,
                dst_center,
                scale,
            );
            return;
        }

        self.end_draw();
        self.end_erase();

        // Commit pending shape preview
        if self.shape_drag_start.take().is_some() {
            self.active_stroke_page = None;
            let committed = std::mem::take(&mut self.active_preview_strokes);
            if !committed.is_empty() {
                for s in &committed {
                    let idx = self.doc.strokes.len();
                    self.doc.strokes.push(s.clone());
                    self.spatial_index.insert(idx, &self.doc.strokes[idx]);
                }
                self.history.push(HistoryAction::AddStrokes(committed));
                self.strokes_dirty = true;
                self.mark_doc_dirty();
            }
            self.active_stroke_dirty = true;
            self.needs_redraw = true;
        }

        // Commit lasso selection or selection move
        if self.dragging_selection {
            self.dragging_selection = false;
            self.selection_drag_start = None;
            self.selection_drag_indices.0.clear();
            self.selection_drag_indices.1.clear();
            self.selection_drag_indices.2.clear();
            let d = self.selection_drag_accum;
            self.selection_drag_accum = [0.0, 0.0];
            if d[0].abs() > 0.01 || d[1].abs() > 0.01 {
                self.spatial_index.rebuild(&self.doc.strokes);
                self.history.push(HistoryAction::MoveSelection {
                    stroke_ids: self.selected_stroke_ids.clone(),
                    text_ids: self.selected_text_ids.clone(),
                    image_ids: self.selected_image_ids.clone(),
                    delta: d,
                });
                self.mark_doc_dirty();
            }
        } else if self.lasso_polygon.len() >= 3 {
            let poly = std::mem::take(&mut self.lasso_polygon);
            let page_filter = self.lasso_page.take();
            let a4_count = match self.doc.layout {
                PageLayout::FixedA4 { page_count, .. } => Some(page_count),
                _ => None,
            };

            self.selected_stroke_ids = self
                .doc
                .strokes
                .iter()
                .filter(|s| {
                    if let (Some(pf), Some(pc)) = (page_filter, a4_count) {
                        if PageLayout::stroke_a4_page_index(s, pc) != pf {
                            return false;
                        }
                    }
                    lasso::stroke_in_lasso(s, &poly)
                })
                .map(|s| s.id)
                .collect();

            self.selected_text_ids = self
                .doc
                .text_boxes
                .iter()
                .filter(|tb| {
                    if let (Some(pf), Some(pc)) = (page_filter, a4_count) {
                        if PageLayout::textbox_a4_page_index(tb, pc) != pf {
                            return false;
                        }
                    }
                    lasso::textbox_in_lasso(tb, &poly)
                })
                .map(|tb| tb.id)
                .collect();

            self.selected_image_ids = self
                .doc
                .images
                .iter()
                .filter(|img| {
                    if let (Some(pf), Some(pc)) = (page_filter, a4_count) {
                        if PageLayout::image_a4_page_index(img, pc) != pf {
                            return false;
                        }
                    }
                    lasso::image_in_lasso(img, &poly)
                })
                .map(|img| img.id)
                .collect();
            self.needs_redraw = true;
        } else {
            self.lasso_polygon.clear();
            self.lasso_page = None;
        }
    }

    fn erase_at(&mut self, screen_pos: [f32; 2]) {
        let display_world = self
            .camera
            .screen_to_world(screen_pos, self.logical_viewport());
        let Some((world, _)) = self.map_display_to_canonical(display_world, None) else {
            return;
        };
        let radius = self.eraser_radius / self.camera.zoom;

        let mut candidates = self.spatial_index.query_circle(world, radius);
        let mut removed_any = false;
        while let Some(idx) = candidates.pop() {
            if idx < self.doc.strokes.len() && self.doc.strokes[idx].hit_test(world, radius) {
                let removed = self.doc.strokes.remove(idx);
                self.erased_in_gesture.push((idx, removed));
                removed_any = true;
            }
        }
        if removed_any {
            self.spatial_index.rebuild(&self.doc.strokes);
            self.strokes_dirty = true;
            self.mark_doc_dirty();
        }
    }

    fn end_erase(&mut self) {
        self.is_erasing = false;
        if !self.erased_in_gesture.is_empty() {
            let batch = std::mem::take(&mut self.erased_in_gesture);
            self.history.push(HistoryAction::RemoveStrokes(batch));
        }
    }

    fn zoom_by(&mut self, factor: f32) {
        let viewport = self.logical_viewport();
        let anchor = if self.tablet.in_proximity {
            self.tablet
                .position
                .unwrap_or([viewport[0] * 0.5, viewport[1] * 0.5])
        } else if self.mouse_pos[0] > 0.0 || self.mouse_pos[1] > 0.0 {
            self.mouse_pos
        } else {
            [viewport[0] * 0.5, viewport[1] * 0.5]
        };
        self.camera.zoom_at(anchor, factor, viewport);
        self.needs_redraw = true;
    }

    fn handle_stylus_actions(&mut self, actions: Vec<StylusAction>) {
        if actions.is_empty() {
            return;
        }

        for action in actions {
            match action {
                StylusAction::Enter { pos } => {
                    self.pending_egui_events
                        .push(egui::Event::PointerMoved(egui::pos2(pos[0], pos[1])));
                    self.needs_redraw = true;
                }
                StylusAction::Move { pos, pressure } => {
                    self.pending_egui_events
                        .push(egui::Event::PointerMoved(egui::pos2(pos[0], pos[1])));

                    let should_pan_move = self.tablet.side_btn_pan
                        || (self.is_panning && (self.tablet.pen_down || self.space_held));
                    if should_pan_move {
                        if !self.is_panning {
                            self.is_panning = true;
                            self.last_pan_pos = Some(pos);
                        } else if let Some(prev) = self.last_pan_pos {
                            let delta = [pos[0] - prev[0], pos[1] - prev[1]];
                            self.camera.pan_screen_delta(delta);
                            self.last_pan_pos = Some(pos);
                            self.needs_redraw = true;
                        }
                        continue;
                    } else if self.is_panning
                        && !self.mouse_middle_down
                        && !self.space_held
                        && !self.tablet.pen_down
                    {
                        self.is_panning = false;
                        self.last_pan_pos = None;
                    }

                    if self.tablet.pen_down && !self.stylus_over_ui {
                        self.on_canvas_pointer_move(pos, pressure);
                    }
                    self.needs_redraw = true;
                }
                StylusAction::Down { pos, pressure } => {
                    let over_ui = self.egui_ctx.is_pointer_over_egui() || self.egui_wants_pointer;
                    self.stylus_over_ui = over_ui;

                    self.pending_egui_events
                        .push(egui::Event::PointerMoved(egui::pos2(pos[0], pos[1])));
                    if over_ui {
                        self.pending_egui_events.push(egui::Event::PointerButton {
                            pos: egui::pos2(pos[0], pos[1]),
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: self.egui_modifiers(),
                        });
                    } else {
                        self.on_canvas_pointer_down(pos, pressure);
                    }
                    self.needs_redraw = true;
                }
                StylusAction::Up => {
                    if self.stylus_over_ui {
                        let pos = self.tablet.position.unwrap_or([0.0, 0.0]);
                        self.pending_egui_events.push(egui::Event::PointerButton {
                            pos: egui::pos2(pos[0], pos[1]),
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            modifiers: self.egui_modifiers(),
                        });
                        self.stylus_over_ui = false;
                    }
                    self.on_canvas_pointer_up();
                    if !self.tablet.side_btn_pan && !self.mouse_middle_down && !self.space_held {
                        self.is_panning = false;
                        self.last_pan_pos = None;
                    }
                    self.needs_redraw = true;
                }
                StylusAction::ButtonChanged => {
                    if self.tablet.side_btn_pan {
                        self.end_draw();
                        self.end_erase();
                        self.is_panning = true;
                        self.last_pan_pos = self.tablet.position;
                    } else {
                        self.is_panning = false;
                        self.last_pan_pos = None;
                        if !self.effective_eraser_active() {
                            self.end_erase();
                        }
                    }
                    self.needs_redraw = true;
                }
                StylusAction::Out => {
                    self.on_canvas_pointer_up();
                    self.is_panning = false;
                    self.last_pan_pos = None;
                    self.stylus_over_ui = false;
                    self.pending_egui_events.push(egui::Event::PointerGone);
                    self.needs_redraw = true;
                }
            }
        }
    }

    fn egui_modifiers(&self) -> egui::Modifiers {
        egui::Modifiers {
            alt: false,
            ctrl: self.ctrl_held,
            shift: self.shift_held,
            mac_cmd: false,
            command: self.ctrl_held,
        }
    }

    fn perform_undo(&mut self) {
        if self.history.undo(&mut self.doc) {
            self.spatial_index.rebuild(&self.doc.strokes);
            self.prune_selection_and_editing();
            self.strokes_dirty = true;
            self.images_dirty = true;
            self.mark_doc_dirty();
        }
    }

    fn perform_redo(&mut self) {
        if self.history.redo(&mut self.doc) {
            self.spatial_index.rebuild(&self.doc.strokes);
            self.prune_selection_and_editing();
            self.strokes_dirty = true;
            self.images_dirty = true;
            self.mark_doc_dirty();
        }
    }

    fn perform_clear(&mut self) {
        if !self.doc.strokes.is_empty()
            || !self.doc.text_boxes.is_empty()
            || !self.doc.images.is_empty()
        {
            let strokes = std::mem::take(&mut self.doc.strokes);
            let text_boxes = std::mem::take(&mut self.doc.text_boxes);
            let images = std::mem::take(&mut self.doc.images);
            self.editing_text_id = None;
            self.editing_text_original = None;
            self.pending_import = None;
            self.clear_selection();
            self.spatial_index.rebuild(&self.doc.strokes);
            self.history.push(HistoryAction::Clear {
                strokes,
                text_boxes,
                images,
            });
            self.strokes_dirty = true;
            self.images_dirty = true;
            self.mark_doc_dirty();
        }
    }

    fn open_workspace_root(&mut self, new_root: PathBuf) {
        self.finish_editing_text_box();
        self.flush_autosave_if_needed();
        match Workspace::open_or_init(new_root.clone()) {
            Ok(ws) => {
                self.workspace = ws;
                self.config.workspace_root = new_root;
                let first = self.workspace.first_page();
                self.active_page = None;
                if let Some(page) = first {
                    self.open_page(page, false);
                } else {
                    self.doc = Document::new();
                    self.spatial_index.rebuild(&self.doc.strokes);
                    self.history.clear();
                    self.reset_transient_interaction_state();
                    self.config.last_page = None;
                    self.persist_config();
                }
                self.status_message = None;
            }
            Err(err) => {
                self.status_message = Some(format!("Ordner-Fehler: {err}"));
            }
        }
        self.needs_redraw = true;
    }

    fn remap_active_page_after_rename(&mut self, old_dir: &Path, new_dir: &Path) {
        if let Some(active) = self.active_page.clone() {
            if let Ok(rel) = active.strip_prefix(old_dir) {
                let updated = new_dir.join(rel);
                self.active_page = Some(updated.clone());
                self.config.last_page = Some(updated);
                self.persist_config();
            }
        }
    }

    fn clear_active_page_if_deleted(&mut self, deleted_path: &Path) {
        let affected = self
            .active_page
            .as_ref()
            .is_some_and(|ap| ap == deleted_path || ap.starts_with(deleted_path));
        if affected {
            self.doc_dirty = false;
            self.last_edit_at = None;
            self.active_page = None;
            if let Some(first) = self.workspace.first_page() {
                self.open_page(first, false);
            } else {
                self.doc = Document::new();
                self.spatial_index.rebuild(&self.doc.strokes);
                self.history.clear();
                self.reset_transient_interaction_state();
                self.config.last_page = None;
                self.persist_config();
            }
        }
    }

    fn frame_camera_for_layout(&mut self) {
        let viewport = self.logical_viewport();
        let left_ui = if self.config.sidebar_open {
            SIDEBAR_DEFAULT_WIDTH
        } else {
            0.0
        };
        let right_ui = 0.0;
        let top_ui = TOP_CHROME_HEIGHT;
        let bottom_ui = STATUSBAR_HEIGHT;
        let avail_w = (viewport[0] - left_ui - right_ui).max(320.0);
        let avail_h = (viewport[1] - top_ui - bottom_ui).max(240.0);

        match self.doc.layout {
            PageLayout::Infinite {
                width: InfiniteWidth::Unbounded,
            } => {
                self.camera.reset();
            }
            PageLayout::Infinite {
                width: InfiniteWidth::A4Width,
            } => {
                // Fill nearly the full available canvas width with a slim scroll margin
                let zoom = ((avail_w - 48.0) / A4_WIDTH).clamp(0.75, 1.35);
                let center_shift_x = ((left_ui - right_ui) * 0.5) / zoom;
                self.camera.zoom = zoom;
                self.camera.offset = [-center_shift_x, 0.0];
            }
            PageLayout::FixedA4 {
                view_mode: BookViewMode::Spread,
                ..
            } => {
                // Fit the full 2-page spread comfortably inside the available canvas area
                let spread_w = A4_WIDTH * 2.0 + A4_SPINE_GAP + 40.0;
                let spread_h = A4_HEIGHT + 40.0;
                let zoom = ((avail_w - 40.0) / spread_w)
                    .min((avail_h - 32.0) / spread_h)
                    .clamp(0.30, 1.25);
                let center_shift_x = ((left_ui - right_ui) * 0.5) / zoom;
                let canvas_center_y = top_ui + avail_h * 0.5;
                let screen_center_offset_y = (canvas_center_y - viewport[1] * 0.5) / zoom;
                self.camera.zoom = zoom;
                self.camera.offset = [-center_shift_x, A4_HEIGHT * 0.5 - screen_center_offset_y];
            }
            PageLayout::FixedA4 {
                view_mode: BookViewMode::Vertical,
                ..
            } => {
                // Fill nearly the full available canvas width with a slim book margin, top of page 0 visible
                let zoom = ((avail_w - 56.0) / A4_WIDTH).clamp(0.70, 1.30);
                let center_shift_x = ((left_ui - right_ui) * 0.5) / zoom;
                let top_margin_world = 24.0 / zoom;
                let canvas_center_y = top_ui + avail_h * 0.5;
                let screen_center_offset_y = (canvas_center_y - viewport[1] * 0.5) / zoom;
                let y_offset = (avail_h * 0.5) / zoom - top_margin_world - screen_center_offset_y;
                self.camera.zoom = zoom;
                self.camera.offset = [-center_shift_x, y_offset];
            }
        }
    }

    fn jump_to_a4_page(&mut self, page_idx: u32) {
        if let PageLayout::FixedA4 { page_count, .. } = self.doc.layout {
            let clamped = page_idx.min(page_count.saturating_sub(1));
            let viewport = self.logical_viewport();
            let top_ui = TOP_CHROME_HEIGHT;
            let bottom_ui = STATUSBAR_HEIGHT;
            let avail_h = (viewport[1] - top_ui - bottom_ui).max(240.0);
            let page_top = clamped as f32 * (A4_HEIGHT + A4_PAGE_GAP);
            let top_margin_world = 24.0 / self.camera.zoom;
            let canvas_center_y = top_ui + avail_h * 0.5;
            let screen_center_offset_y = (canvas_center_y - viewport[1] * 0.5) / self.camera.zoom;
            self.camera.offset[1] = page_top + (avail_h * 0.5) / self.camera.zoom
                - top_margin_world
                - screen_center_offset_y;
            self.needs_redraw = true;
        }
    }

    fn jump_to_content_edge(&mut self, to_end: bool) {
        let Some(bounds) = crate::storage::document_content_bounds(&self.doc) else {
            return;
        };
        if let PageLayout::FixedA4 {
            page_count,
            view_mode: BookViewMode::Spread,
        } = self.doc.layout
        {
            let target_y = if to_end { bounds.1[1] } else { bounds.0[1] };
            let page = PageLayout::a4_page_index_at_y(target_y, page_count);
            let max_spread = PageLayout::a4_spread_count(page_count).saturating_sub(1);
            self.active_book_spread = (page / 2).min(max_spread);
            self.strokes_dirty = true;
            self.frame_camera_for_layout();
            self.needs_redraw = true;
            return;
        }
        let left_ui = if self.config.sidebar_open {
            SIDEBAR_DEFAULT_WIDTH
        } else {
            0.0
        };
        self.camera.offset = compute_content_jump_offset(
            bounds,
            self.doc.layout,
            to_end,
            self.camera.zoom,
            self.logical_viewport(),
            left_ui,
            TOP_CHROME_HEIGHT,
            STATUSBAR_HEIGHT,
        );
        self.needs_redraw = true;
    }

    fn apply_commands(&mut self, commands: Vec<UiCommand>) {
        for cmd in commands {
            match cmd {
                UiCommand::ToggleSidebar => {
                    self.config.sidebar_open = !self.config.sidebar_open;
                    self.persist_config();
                    self.needs_redraw = true;
                }
                UiCommand::ToggleDarkMode => {
                    self.config.dark_mode = !self.config.dark_mode;
                    crate::ui::theme::apply_theme(&self.egui_ctx, self.config.dark_mode);
                    self.persist_config();
                    self.needs_redraw = true;
                }
                UiCommand::SetTool(tool) => {
                    if let ActiveTool::Shape(k) = tool {
                        self.last_shape_kind = k;
                    }
                    if tool != ActiveTool::Text {
                        self.finish_editing_text_box();
                    }
                    if tool != ActiveTool::Lasso {
                        self.lasso_polygon.clear();
                        self.lasso_page = None;
                    }
                    self.active_tool = tool;
                    self.needs_redraw = true;
                }
                UiCommand::SetPenColor(color) => {
                    self.pen_color = color;
                    if self.active_tool == ActiveTool::Text {
                        if let Some(id) = self.editing_text_id {
                            if let Some(tb) = self.doc.text_boxes.iter_mut().find(|t| t.id == id) {
                                tb.color = color;
                                self.mark_doc_dirty();
                            }
                        }
                    }
                    self.needs_redraw = true;
                }
                UiCommand::SetPenWidth(width) => {
                    self.pen_width = width.clamp(0.5, 48.0);
                    self.needs_redraw = true;
                }
                UiCommand::SetHighlighterColor(color) => {
                    self.highlighter_color = color;
                    self.needs_redraw = true;
                }
                UiCommand::SetHighlighterWidth(width) => {
                    self.highlighter_width = width.clamp(6.0, 64.0);
                    self.needs_redraw = true;
                }
                UiCommand::SetEraserRadius(radius) => {
                    self.eraser_radius = radius.clamp(4.0, 64.0);
                    self.needs_redraw = true;
                }
                UiCommand::SetSmoothing(enabled) => {
                    self.smoothing_enabled = enabled;
                    self.needs_redraw = true;
                }
                UiCommand::SetScribbleToErase(enabled) => {
                    self.config.scribble_to_erase = enabled;
                    self.persist_config();
                    self.needs_redraw = true;
                }
                UiCommand::SetTextFontSize(size) => {
                    let clamped = size.clamp(8.0, 72.0);
                    self.text_font_size = clamped;
                    if let Some(id) = self.editing_text_id {
                        if let Some(tb) = self.doc.text_boxes.iter_mut().find(|t| t.id == id) {
                            tb.font_size = clamped;
                            self.mark_doc_dirty();
                        }
                    }
                    self.needs_redraw = true;
                }
                UiCommand::SetTextFont(font) => {
                    self.config.text_font = font;
                    self.persist_config();
                    if let Some(id) = self.editing_text_id {
                        if let Some(tb) = self.doc.text_boxes.iter_mut().find(|t| t.id == id) {
                            tb.font = font;
                            self.mark_doc_dirty();
                        }
                    }
                    self.needs_redraw = true;
                }
                UiCommand::SetBackground(bg) => {
                    if self.doc.background != bg {
                        self.doc.background = bg;
                        self.mark_doc_dirty();
                    }
                }
                UiCommand::UpdateTextBox {
                    id,
                    text,
                    font_size,
                    width,
                    font,
                } => {
                    if let Some(tb) = self.doc.text_boxes.iter_mut().find(|t| t.id == id) {
                        tb.text = text;
                        tb.font_size = font_size.clamp(8.0, 72.0);
                        tb.width = width.clamp(60.0, 1600.0);
                        tb.font = font;
                        self.mark_doc_dirty();
                    }
                }
                UiCommand::FinishEditingTextBox => self.finish_editing_text_box(),
                UiCommand::DeleteTextBox(id) => {
                    if self.editing_text_id == Some(id) {
                        self.editing_text_id = None;
                        self.editing_text_original = None;
                    }
                    if let Some(pos) = self.doc.text_boxes.iter().position(|t| t.id == id) {
                        let removed = self.doc.text_boxes.remove(pos);
                        if !removed.text.trim().is_empty() {
                            self.history.push(HistoryAction::RemoveTextBox {
                                index: pos,
                                text_box: removed,
                            });
                            self.mark_doc_dirty();
                        }
                        self.needs_redraw = true;
                    }
                }
                UiCommand::CopySelection => self.copy_selection(),
                UiCommand::DuplicateSelection => self.duplicate_selection(),
                UiCommand::DeleteSelection => self.delete_selection(),
                UiCommand::ClearSelection => self.clear_selection(),
                UiCommand::ExportPdf { path, options } => {
                    match export_pdf(&path, &self.doc, self.workspace.root(), &options) {
                        Ok(()) => {
                            self.status_message =
                                Some(format!("PDF exportiert: {}", path.display()));
                            self.needs_redraw = true;
                        }
                        Err(err) => {
                            self.status_message = Some(format!("PDF-Fehler: {err}"));
                            self.needs_redraw = true;
                        }
                    }
                }
                UiCommand::ExportPng(path) => {
                    match export_png(&path, &self.doc, self.workspace.root()) {
                        Ok(()) => {
                            self.status_message =
                                Some(format!("PNG exportiert: {}", path.display()));
                            self.needs_redraw = true;
                        }
                        Err(err) => {
                            self.status_message = Some(format!("PNG-Fehler: {err}"));
                            self.needs_redraw = true;
                        }
                    }
                }
                UiCommand::BrowseExcalidrawFile => {
                    if self.import_picker_rx.is_none() {
                        let initial_dir = self
                            .active_page
                            .as_deref()
                            .and_then(std::path::Path::parent)
                            .map(PathBuf::from)
                            .or_else(|| Some(self.workspace.root().to_path_buf()));
                        let (tx, rx) = std::sync::mpsc::channel();
                        std::thread::spawn(move || {
                            let res = pick_excalidraw_file_blocking(initial_dir.as_deref());
                            let _ = tx.send(res);
                        });
                        self.import_picker_rx = Some(rx);
                        self.needs_redraw = true;
                    }
                }
                UiCommand::BrowseExcalidrawImagesDir => {
                    if self.images_dir_picker_rx.is_none() {
                        let initial_dir = self
                            .config
                            .excalidraw_images_dir
                            .clone()
                            .or_else(|| Some(self.workspace.root().to_path_buf()));
                        let (tx, rx) = std::sync::mpsc::channel();
                        std::thread::spawn(move || {
                            let res = pick_directory_blocking(initial_dir.as_deref());
                            let _ = tx.send(res);
                        });
                        self.images_dir_picker_rx = Some(rx);
                        self.needs_redraw = true;
                    }
                }
                UiCommand::SetExcalidrawImagesDir(dir) => {
                    self.config.excalidraw_images_dir = dir;
                    self.persist_config();
                    self.needs_redraw = true;
                }
                UiCommand::ImportExcalidraw {
                    path,
                    mode,
                    layout,
                    size_mode,
                    scale_percent,
                    placement,
                    images_dir,
                } => {
                    self.import_excalidraw(
                        path,
                        mode,
                        layout,
                        size_mode,
                        scale_percent,
                        placement,
                        images_dir,
                    );
                }
                UiCommand::CancelPendingImport => {
                    self.pending_import = None;
                    self.status_message = Some("Import abgebrochen".to_string());
                    self.needs_redraw = true;
                }
                UiCommand::ScaleSelection { scale, commit } => {
                    if self.scaling_selection.is_none() {
                        if let Some((bmin, _)) = lasso::selection_bounds(
                            &self.doc,
                            &self.selected_stroke_ids,
                            &self.selected_text_ids,
                            &self.selected_image_ids,
                        ) {
                            let s_set: HashSet<Uuid> =
                                self.selected_stroke_ids.iter().copied().collect();
                            let t_set: HashSet<Uuid> =
                                self.selected_text_ids.iter().copied().collect();
                            let i_set: HashSet<Uuid> =
                                self.selected_image_ids.iter().copied().collect();
                            let before_strokes: Vec<(usize, Stroke)> = self
                                .doc
                                .strokes
                                .iter()
                                .enumerate()
                                .filter(|(_, s)| s_set.contains(&s.id))
                                .map(|(i, s)| (i, s.clone()))
                                .collect();
                            let before_text_boxes: Vec<(usize, TextBox)> = self
                                .doc
                                .text_boxes
                                .iter()
                                .enumerate()
                                .filter(|(_, t)| t_set.contains(&t.id))
                                .map(|(i, t)| (i, t.clone()))
                                .collect();
                            let before_images: Vec<(usize, CanvasImage)> = self
                                .doc
                                .images
                                .iter()
                                .enumerate()
                                .filter(|(_, im)| i_set.contains(&im.id))
                                .map(|(i, im)| (i, im.clone()))
                                .collect();
                            self.scaling_selection = Some(ScalingSelectionState {
                                anchor: bmin,
                                before_strokes,
                                before_text_boxes,
                                before_images,
                                last_scale: 1.0,
                            });
                        }
                    }

                    if let Some(state) = self.scaling_selection.as_mut() {
                        let s = scale.clamp(0.1, 8.0);
                        let anchor = state.anchor;
                        for (idx, orig) in &state.before_strokes {
                            if let Some(dst) = self.doc.strokes.get_mut(*idx) {
                                dst.base_width = (orig.base_width * s).max(0.8);
                                for (dp, op) in dst.points.iter_mut().zip(orig.points.iter()) {
                                    dp.x = anchor[0] + (op.x - anchor[0]) * s;
                                    dp.y = anchor[1] + (op.y - anchor[1]) * s;
                                }
                            }
                        }
                        for (idx, orig) in &state.before_text_boxes {
                            if let Some(dst) = self.doc.text_boxes.get_mut(*idx) {
                                dst.pos[0] = anchor[0] + (orig.pos[0] - anchor[0]) * s;
                                dst.pos[1] = anchor[1] + (orig.pos[1] - anchor[1]) * s;
                                dst.width = (orig.width * s).max(60.0);
                                dst.font_size = (orig.font_size * s).clamp(8.0, 72.0);
                            }
                        }
                        for (idx, orig) in &state.before_images {
                            if let Some(dst) = self.doc.images.get_mut(*idx) {
                                dst.pos[0] = anchor[0] + (orig.pos[0] - anchor[0]) * s;
                                dst.pos[1] = anchor[1] + (orig.pos[1] - anchor[1]) * s;
                                dst.size[0] = (orig.size[0] * s).max(16.0);
                                dst.size[1] = (orig.size[1] * s).max(16.0);
                            }
                        }
                        state.last_scale = s;
                        self.strokes_dirty = true;
                        self.mark_doc_dirty();
                    }

                    if commit {
                        if let Some(state) = self.scaling_selection.take() {
                            self.spatial_index.rebuild(&self.doc.strokes);
                            if (state.last_scale - 1.0).abs() > 0.005 {
                                let after_strokes: Vec<Stroke> = state
                                    .before_strokes
                                    .iter()
                                    .filter_map(|(i, _)| self.doc.strokes.get(*i).cloned())
                                    .collect();
                                let after_text_boxes: Vec<TextBox> = state
                                    .before_text_boxes
                                    .iter()
                                    .filter_map(|(i, _)| self.doc.text_boxes.get(*i).cloned())
                                    .collect();
                                let after_images: Vec<CanvasImage> = state
                                    .before_images
                                    .iter()
                                    .filter_map(|(i, _)| self.doc.images.get(*i).cloned())
                                    .collect();
                                self.history.push(HistoryAction::ScaleSelection {
                                    before_strokes: state
                                        .before_strokes
                                        .into_iter()
                                        .map(|(_, s)| s)
                                        .collect(),
                                    after_strokes,
                                    before_text_boxes: state
                                        .before_text_boxes
                                        .into_iter()
                                        .map(|(_, t)| t)
                                        .collect(),
                                    after_text_boxes,
                                    before_images: state
                                        .before_images
                                        .into_iter()
                                        .map(|(_, im)| im)
                                        .collect(),
                                    after_images,
                                });
                            }
                        }
                    }
                }
                UiCommand::ResizeImage { id, size, commit } => {
                    if let Some(img) = self.doc.images.iter_mut().find(|i| i.id == id) {
                        if self.resizing_image_original.is_none() {
                            self.resizing_image_original = Some((id, img.pos, img.size));
                        }
                        img.size = [size[0].clamp(24.0, 4000.0), size[1].clamp(24.0, 4000.0)];
                        let after_pos = img.pos;
                        let after_size = img.size;
                        if commit {
                            if let Some((oid, bpos, bsize)) = self.resizing_image_original.take() {
                                if oid == id
                                    && ((bsize[0] - after_size[0]).abs() > 0.5
                                        || (bsize[1] - after_size[1]).abs() > 0.5)
                                {
                                    self.history.push(HistoryAction::ResizeImage {
                                        id,
                                        before_pos: bpos,
                                        before_size: bsize,
                                        after_pos,
                                        after_size,
                                    });
                                }
                            }
                        }
                        self.mark_doc_dirty();
                    }
                }
                UiCommand::SetBookViewMode(mode) => {
                    if self.doc.set_book_view_mode(mode) {
                        if let PageLayout::FixedA4 { page_count, .. } = self.doc.layout {
                            let max_spread =
                                PageLayout::a4_spread_count(page_count).saturating_sub(1);
                            self.active_book_spread = self.active_book_spread.min(max_spread);
                        }
                        self.strokes_dirty = true;
                        self.frame_camera_for_layout();
                        self.mark_doc_dirty();
                    }
                }
                UiCommand::SetBookSpread(spread) => {
                    if let PageLayout::FixedA4 { page_count, .. } = self.doc.layout {
                        let max_spread = PageLayout::a4_spread_count(page_count).saturating_sub(1);
                        let clamped = spread.min(max_spread);
                        if self.active_book_spread != clamped {
                            self.finish_editing_text_box();
                            self.clear_selection();
                            self.active_book_spread = clamped;
                            self.strokes_dirty = true;
                            self.frame_camera_for_layout();
                            self.needs_redraw = true;
                        }
                    }
                }
                UiCommand::AddA4Page => {
                    if self.doc.add_a4_page() {
                        self.strokes_dirty = true;
                        self.mark_doc_dirty();
                    }
                }
                UiCommand::RemoveA4Page => {
                    if self.doc.remove_a4_page() {
                        if let PageLayout::FixedA4 { page_count, .. } = self.doc.layout {
                            let max_spread =
                                PageLayout::a4_spread_count(page_count).saturating_sub(1);
                            self.active_book_spread = self.active_book_spread.min(max_spread);
                        }
                        self.strokes_dirty = true;
                        self.mark_doc_dirty();
                    }
                }
                UiCommand::JumpToA4Page(page_idx) => {
                    self.jump_to_a4_page(page_idx);
                }
                UiCommand::JumpToContentStart => self.jump_to_content_edge(false),
                UiCommand::JumpToContentEnd => self.jump_to_content_edge(true),
                UiCommand::Undo => self.perform_undo(),
                UiCommand::Redo => self.perform_redo(),
                UiCommand::Clear => self.perform_clear(),
                UiCommand::Save => self.save_active_page(false),
                UiCommand::ResetZoom => {
                    self.frame_camera_for_layout();
                    self.needs_redraw = true;
                }
                UiCommand::ZoomIn => self.zoom_by(1.2),
                UiCommand::ZoomOut => self.zoom_by(1.0 / 1.2),
                UiCommand::OpenWorkspaceRoot(root) => self.open_workspace_root(root),
                UiCommand::RefreshWorkspace => {
                    if let Err(err) = self.workspace.refresh() {
                        self.status_message = Some(format!("Aktualisierung fehlgeschlagen: {err}"));
                    }
                    self.needs_redraw = true;
                }
                UiCommand::SelectPage(path) => {
                    if self.active_page.as_deref() != Some(path.as_path()) {
                        self.open_page(path, true);
                    }
                }
                UiCommand::CreateNotebook(name) => {
                    if let Err(err) = self.workspace.create_notebook(&name) {
                        self.status_message = Some(err);
                    }
                    self.needs_redraw = true;
                }
                UiCommand::RenameNotebook { path, new_name } => {
                    match self.workspace.rename_notebook(&path, &new_name) {
                        Ok(new_path) => self.remap_active_page_after_rename(&path, &new_path),
                        Err(err) => self.status_message = Some(err),
                    }
                    self.needs_redraw = true;
                }
                UiCommand::DeleteNotebook(path) => {
                    match self.workspace.delete_notebook(&path) {
                        Ok(()) => self.clear_active_page_if_deleted(&path),
                        Err(err) => self.status_message = Some(err),
                    }
                    self.needs_redraw = true;
                }
                UiCommand::CreateSection { notebook, name } => {
                    if let Err(err) = self.workspace.create_section(&notebook, &name) {
                        self.status_message = Some(err);
                    }
                    self.needs_redraw = true;
                }
                UiCommand::RenameSection { path, new_name } => {
                    match self.workspace.rename_section(&path, &new_name) {
                        Ok(new_path) => self.remap_active_page_after_rename(&path, &new_path),
                        Err(err) => self.status_message = Some(err),
                    }
                    self.needs_redraw = true;
                }
                UiCommand::DeleteSection(path) => {
                    match self.workspace.delete_section(&path) {
                        Ok(()) => self.clear_active_page_if_deleted(&path),
                        Err(err) => self.status_message = Some(err),
                    }
                    self.needs_redraw = true;
                }
                UiCommand::CreatePage {
                    section,
                    name,
                    layout,
                } => {
                    match self
                        .workspace
                        .create_page_with_layout(&section, &name, layout)
                    {
                        Ok(new_page) => self.open_page(new_page, true),
                        Err(err) => self.status_message = Some(err),
                    }
                    self.needs_redraw = true;
                }
                UiCommand::RenamePage { path, new_name } => {
                    match self.workspace.rename_page(&path, &new_name) {
                        Ok(new_path) => {
                            if self.active_page.as_deref() == Some(path.as_path()) {
                                self.active_page = Some(new_path.clone());
                                self.config.last_page = Some(new_path);
                                self.persist_config();
                            }
                        }
                        Err(err) => self.status_message = Some(err),
                    }
                    self.needs_redraw = true;
                }
                UiCommand::DeletePage(path) => {
                    match self.workspace.delete_page(&path) {
                        Ok(()) => self.clear_active_page_if_deleted(&path),
                        Err(err) => self.status_message = Some(err),
                    }
                    self.needs_redraw = true;
                }
                UiCommand::WindowDrag => {
                    let _ = self.window.drag_window();
                }
                UiCommand::WindowMinimize => {
                    self.window.set_minimized(true);
                }
                UiCommand::WindowToggleMaximize => {
                    self.window.set_maximized(!self.window.is_maximized());
                    self.needs_redraw = true;
                }
                UiCommand::WindowClose => {
                    self.finish_editing_text_box();
                    self.flush_autosave_if_needed();
                    self.should_exit = true;
                }
            }
        }
    }

    fn sync_gpu_meshes(&mut self) {
        if self.images_dirty {
            self.gpu
                .sync_images(self.workspace.root(), &self.doc, self.images_clear_failed);
            self.images_dirty = false;
            self.images_clear_failed = false;
        }
        if self.strokes_dirty {
            self.gpu.rebuild_strokes(&self.doc, self.active_book_spread);
            self.strokes_dirty = false;
        }
        if self.active_stroke_dirty {
            if let Some(stroke) = &self.active_stroke {
                self.gpu.rebuild_active_strokes(
                    &self.doc,
                    self.active_book_spread,
                    std::slice::from_ref(stroke),
                );
            } else {
                self.gpu.rebuild_active_strokes(
                    &self.doc,
                    self.active_book_spread,
                    &self.active_preview_strokes,
                );
            }
            self.active_stroke_dirty = false;
        }
    }

    fn render_frame(&mut self) {
        self.sync_gpu_meshes();

        let mut raw_input = self.egui_state.take_egui_input(&self.window);
        if !self.pending_egui_events.is_empty() {
            raw_input.events.append(&mut self.pending_egui_events);
        }

        let logical_viewport = self.logical_viewport();
        let current_a4_page = match self.doc.layout {
            PageLayout::FixedA4 { page_count, .. } => {
                PageLayout::a4_page_index_at_y(self.camera.offset[1], page_count)
            }
            _ => 0,
        };
        let scroll_screen_x = match self.doc.layout {
            PageLayout::Infinite {
                width: InfiniteWidth::A4Width,
            } => {
                let left = self
                    .camera
                    .world_to_screen([-A4_WIDTH * 0.5, 0.0], logical_viewport)[0];
                let right = self
                    .camera
                    .world_to_screen([A4_WIDTH * 0.5, 0.0], logical_viewport)[0];
                Some([left, right])
            }
            _ => None,
        };

        let lasso_screen_polygon: Vec<[f32; 2]> = self
            .lasso_polygon
            .iter()
            .map(|&wp| {
                let off = match (self.doc.layout, self.lasso_page) {
                    (
                        PageLayout::FixedA4 {
                            view_mode: BookViewMode::Spread,
                            ..
                        },
                        Some(p),
                    ) => PageLayout::a4_display_offset(
                        p,
                        BookViewMode::Spread,
                        self.active_book_spread,
                    )
                    .unwrap_or([0.0, 0.0]),
                    _ => [0.0, 0.0],
                };
                self.camera
                    .world_to_screen([wp[0] + off[0], wp[1] + off[1]], logical_viewport)
            })
            .collect();

        let selection_screen_rect = lasso::selection_bounds(
            &self.doc,
            &self.selected_stroke_ids,
            &self.selected_text_ids,
            &self.selected_image_ids,
        )
        .map(|(min, max)| {
            let off = match self.doc.layout {
                PageLayout::FixedA4 {
                    page_count,
                    view_mode: BookViewMode::Spread,
                } => {
                    let page = self
                        .selected_stroke_ids
                        .first()
                        .and_then(|id| self.doc.strokes.iter().find(|s| s.id == *id))
                        .map(|s| PageLayout::stroke_a4_page_index(s, page_count))
                        .or_else(|| {
                            self.selected_text_ids
                                .first()
                                .and_then(|id| self.doc.text_boxes.iter().find(|t| t.id == *id))
                                .map(|t| PageLayout::textbox_a4_page_index(t, page_count))
                        })
                        .or_else(|| {
                            self.selected_image_ids
                                .first()
                                .and_then(|id| self.doc.images.iter().find(|i| i.id == *id))
                                .map(|i| PageLayout::image_a4_page_index(i, page_count))
                        });
                    page.and_then(|p| {
                        PageLayout::a4_display_offset(
                            p,
                            BookViewMode::Spread,
                            self.active_book_spread,
                        )
                    })
                    .unwrap_or([0.0, 0.0])
                }
                _ => [0.0, 0.0],
            };
            (
                self.camera
                    .world_to_screen([min[0] + off[0], min[1] + off[1]], logical_viewport),
                self.camera
                    .world_to_screen([max[0] + off[0], max[1] + off[1]], logical_viewport),
            )
        });

        let selected_single_image_rect = if self.selected_stroke_ids.is_empty()
            && self.selected_text_ids.is_empty()
            && self.selected_image_ids.len() == 1
        {
            let target_id = self.selected_image_ids[0];
            self.doc
                .images
                .iter()
                .find(|i| i.id == target_id)
                .and_then(|img| {
                    let off = match self.doc.layout {
                        PageLayout::FixedA4 {
                            page_count,
                            view_mode: BookViewMode::Spread,
                        } => {
                            let page = PageLayout::image_a4_page_index(img, page_count);
                            PageLayout::a4_display_offset(
                                page,
                                BookViewMode::Spread,
                                self.active_book_spread,
                            )?
                        }
                        _ => [0.0, 0.0],
                    };
                    let (min, max) = img.bounds();
                    Some((
                        img.id,
                        self.camera
                            .world_to_screen([min[0] + off[0], min[1] + off[1]], logical_viewport),
                        self.camera
                            .world_to_screen([max[0] + off[0], max[1] + off[1]], logical_viewport),
                    ))
                })
        } else {
            None
        };

        let has_selection = !self.selected_stroke_ids.is_empty()
            || !self.selected_text_ids.is_empty()
            || !self.selected_image_ids.is_empty();

        let pending_import_preview = self.pending_import.as_ref().map(|pending| {
            let is_dragging = pending.drag_start_display.is_some();
            let (bmin_w, bmax_w, scale) = if let Some(start) = pending.drag_start_display {
                let cur = pending.drag_current_display.unwrap_or(start);
                let (bmin, bmax, _, sc) =
                    compute_drag_placement_box(start, cur, pending.src_w, pending.src_h);
                (bmin, bmax, sc)
            } else {
                let cursor_screen = if self.tablet.in_proximity {
                    self.tablet.position.unwrap_or(self.mouse_pos)
                } else {
                    self.mouse_pos
                };
                let center = self.camera.screen_to_world(cursor_screen, logical_viewport);
                let hw = pending.src_w * pending.default_scale * 0.5;
                let hh = pending.src_h * pending.default_scale * 0.5;
                (
                    [center[0] - hw, center[1] - hh],
                    [center[0] + hw, center[1] + hh],
                    pending.default_scale,
                )
            };
            let smin = self.camera.world_to_screen(bmin_w, logical_viewport);
            let smax = self.camera.world_to_screen(bmax_w, logical_viewport);
            let w_px = (bmax_w[0] - bmin_w[0]).round();
            let h_px = (bmax_w[1] - bmin_w[1]).round();
            PendingImportPreview {
                rect_min: [smin[0].min(smax[0]), smin[1].min(smax[1])],
                rect_max: [smin[0].max(smax[0]), smin[1].max(smax[1])],
                label: format!("{w_px:.0} × {h_px:.0} ({:.0}%)", scale * 100.0),
                is_dragging,
            }
        });

        let vm = UiViewModel {
            sidebar_open: self.config.sidebar_open,
            dark_mode: self.config.dark_mode,
            workspace_root: self.workspace.root(),
            notebooks: self.workspace.notebooks(),
            active_page: self.active_page.as_deref(),
            active_tool: self.active_tool,
            pen_color: self.pen_color,
            pen_width: self.pen_width,
            highlighter_color: self.highlighter_color,
            highlighter_width: self.highlighter_width,
            eraser_radius: self.eraser_radius,
            smoothing_enabled: self.smoothing_enabled,
            scribble_to_erase: self.config.scribble_to_erase,
            text_font_size: self.text_font_size,
            text_font: self.config.text_font,
            text_boxes: &self.doc.text_boxes,
            editing_text_id: self.editing_text_id,
            lasso_screen_polygon: &lasso_screen_polygon,
            selection_screen_rect,
            selected_single_image_rect,
            has_selection,
            camera: self.camera,
            logical_viewport,
            layout: self.doc.layout,
            current_a4_page,
            active_book_spread: self.active_book_spread,
            scroll_screen_x,
            background: self.doc.background,
            stroke_count: self.doc.strokes.len(),
            image_count: self.doc.images.len(),
            doc_content_bounds: if self.ui.is_export_popup_open() {
                crate::storage::document_content_bounds(&self.doc)
            } else {
                None
            },
            zoom: self.camera.zoom,
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            tablet_connected: self.tablet.connected,
            tablet_in_proximity: self.tablet.in_proximity,
            tablet_pressure: self.tablet.pressure,
            tablet_hw_eraser: self.tablet.hardware_eraser,
            effective_mode: self.effective_mode_label(),
            save_status: &self.save_status,
            status_message: self.status_message.as_deref(),
            is_maximized: self.window.is_maximized(),
            file_drop_hovered: self.file_drop_hovered,
            import_picker_busy: self.import_picker_rx.is_some(),
            excalidraw_images_dir: self.config.excalidraw_images_dir.as_deref(),
            images_dir_picker_busy: self.images_dir_picker_rx.is_some(),
            pending_import_preview: pending_import_preview.as_ref(),
        };

        let mut commands = Vec::new();
        let mut egui_output = self.egui_ctx.run_ui(raw_input, |ui| {
            commands = self.ui.draw(ui, &vm);
        });

        self.egui_state.handle_platform_output(
            &self.window,
            std::mem::take(&mut egui_output.platform_output),
        );
        if let Some(dir) = self.resize_hover_dir {
            self.window.set_cursor(resize_dir_to_cursor(dir));
        }
        self.egui_wants_pointer = self.egui_ctx.egui_wants_pointer_input();
        self.egui_wants_keyboard = self.egui_ctx.egui_wants_keyboard_input();

        let egui_repaint_delay = egui_output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::MAX);

        self.needs_redraw = false;
        if egui_repaint_delay.is_zero() {
            self.needs_redraw = true;
            self.egui_repaint_at = None;
        } else if egui_repaint_delay < Duration::from_secs(60) {
            self.egui_repaint_at = Some(Instant::now() + egui_repaint_delay);
        } else {
            self.egui_repaint_at = None;
        }
        self.apply_commands(commands);
        self.sync_gpu_meshes();

        let logical_viewport = self.logical_viewport();
        let pixels_per_point = self.window.scale_factor() as f32;
        if let Err(err) = self.gpu.render(
            &self.doc,
            self.active_book_spread,
            &self.camera,
            logical_viewport,
            pixels_per_point,
            self.config.dark_mode,
            &self.egui_ctx,
            egui_output,
        ) {
            eprintln!("[drawrust] render error: {err}");
        }
    }
}

#[derive(Default)]
struct App {
    running: Option<RunningApp>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.running.is_some() {
            return;
        }

        let mut attrs = Window::default_attributes()
            .with_title("DrawRust")
            .with_inner_size(LogicalSize::new(1360.0, 860.0))
            .with_decorations(false);
        if let Some(icon) = load_window_icon() {
            attrs = attrs.with_window_icon(Some(icon));
        }
        #[cfg(target_os = "linux")]
        {
            use winit::platform::wayland::WindowAttributesExtWayland;
            use winit::platform::x11::WindowAttributesExtX11;
            attrs = WindowAttributesExtWayland::with_name(attrs, "rustdraw", "rustdraw");
            attrs = WindowAttributesExtX11::with_name(attrs, "rustdraw", "rustdraw");
        }
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                eprintln!("[drawrust] failed to create window: {err}");
                event_loop.exit();
                return;
            }
        };

        let gpu = match GpuState::new(window.clone()) {
            Ok(g) => g,
            Err(err) => {
                eprintln!("[drawrust] failed to init GPU: {err}");
                event_loop.exit();
                return;
            }
        };

        let mut config = AppConfig::load_or_default();

        let egui_ctx = egui::Context::default();
        crate::ui::theme::register_fonts(&egui_ctx);
        crate::ui::theme::apply_theme(&egui_ctx, config.dark_mode);
        let viewport_id = egui_ctx.viewport_id();
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            viewport_id,
            &window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );

        let tablet = TabletState::new(&window);
        let workspace = match Workspace::open_or_init(config.workspace_root.clone()) {
            Ok(ws) => ws,
            Err(err) => {
                eprintln!("[drawrust] workspace init error ({err}), falling back to default");
                let fallback = default_workspace_root();
                config.workspace_root = fallback.clone();
                let _ = config.save();
                Workspace::open_or_init(fallback)
                    .expect("Fallback-Ordner konnte nicht erstellt werden")
            }
        };

        let initial_page = config
            .last_page
            .clone()
            .filter(|p| p.exists())
            .or_else(|| workspace.first_page());

        let (doc, active_page, status_message) = if let Some(path) = initial_page {
            match load_document(&path) {
                Ok(doc) => (doc, Some(path), None),
                Err(err) => (
                    Document::new(),
                    Some(path),
                    Some(format!("Laden fehlgeschlagen: {err}")),
                ),
            }
        } else {
            (Document::new(), None, None)
        };

        if active_page != config.last_page {
            config.last_page = active_page.clone();
            let _ = config.save();
        }

        let mut spatial_index = StrokeSpatialIndex::new();
        spatial_index.rebuild(&doc.strokes);

        let mut running = RunningApp {
            window,
            gpu,
            egui_ctx,
            egui_state,
            tablet,
            config,
            workspace,
            active_page,
            doc,
            active_book_spread: 0,
            spatial_index,
            history: History::new(),
            camera: Camera::default(),
            ui: UiState::default(),
            active_tool: ActiveTool::Pen,
            pen_color: COLOR_SWATCHES[0],
            pen_width: 3.5,
            highlighter_color: HIGHLIGHTER_SWATCHES[0],
            highlighter_width: 18.0,
            eraser_radius: 14.0,
            smoothing_enabled: true,
            last_shape_kind: ShapeKind::Line,
            text_font_size: 18.0,
            editing_text_id: None,
            editing_text_original: None,
            doc_dirty: false,
            last_edit_at: None,
            save_status: SaveStatus::Saved,
            status_message,
            active_stroke: None,
            active_stroke_page: None,
            active_stroke_started_at: None,
            active_preview_strokes: Vec::new(),
            shape_drag_start: None,
            lasso_polygon: Vec::new(),
            lasso_page: None,
            selected_stroke_ids: Vec::new(),
            selected_text_ids: Vec::new(),
            selected_image_ids: Vec::new(),
            dragging_selection: false,
            selection_drag_start: None,
            selection_drag_page: None,
            selection_drag_accum: [0.0, 0.0],
            selection_drag_indices: (Vec::new(), Vec::new(), Vec::new()),
            clipboard_strokes: Vec::new(),
            clipboard_texts: Vec::new(),
            clipboard_images: Vec::new(),
            internal_clipboard_active: false,
            resizing_image_original: None,
            scaling_selection: None,
            pending_import: None,
            erased_in_gesture: Vec::new(),
            is_erasing: false,
            is_panning: false,
            last_pan_pos: None,
            mouse_pos: [0.0, 0.0],
            mouse_left_down: false,
            mouse_middle_down: false,
            space_held: false,
            ctrl_held: false,
            shift_held: false,
            stylus_over_ui: false,
            pending_egui_events: Vec::new(),
            egui_wants_pointer: false,
            egui_wants_keyboard: false,
            strokes_dirty: true,
            active_stroke_dirty: false,
            images_dirty: true,
            images_clear_failed: true,
            needs_redraw: true,
            egui_repaint_at: None,
            resize_hover_dir: None,
            file_drop_hovered: false,
            import_picker_rx: None,
            images_dir_picker_rx: None,
            should_exit: false,
        };
        running.frame_camera_for_layout();
        self.running = Some(running);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(app) = self.running.as_mut() else {
            return;
        };

        let egui_resp = app.egui_state.on_window_event(&app.window, &event);
        if egui_resp.repaint {
            app.needs_redraw = true;
        }

        match event {
            WindowEvent::CloseRequested => {
                app.finish_editing_text_box();
                app.flush_autosave_if_needed();
                event_loop.exit();
            }
            WindowEvent::Resized(new_size) => {
                app.gpu.resize(new_size);
                app.needs_redraw = true;
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                app.gpu.resize(app.window.inner_size());
                app.needs_redraw = true;
            }
            WindowEvent::ModifiersChanged(mods) => {
                app.ctrl_held = mods.state().control_key();
                app.shift_held = mods.state().shift_key();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let pressed = event.state == ElementState::Pressed;
                if event.physical_key == PhysicalKey::Code(KeyCode::Space) {
                    if !app.egui_wants_keyboard {
                        app.space_held = pressed;
                        if !pressed && !app.mouse_middle_down && !app.tablet.side_btn_pan {
                            app.is_panning = false;
                            app.last_pan_pos = None;
                        }
                        app.needs_redraw = true;
                    }
                    return;
                }

                if pressed
                    && event.logical_key == Key::Named(NamedKey::Escape)
                    && app.pending_import.is_some()
                {
                    app.pending_import = None;
                    app.status_message = Some("Import abgebrochen".to_string());
                    app.needs_redraw = true;
                    return;
                }

                if pressed
                    && event.logical_key == Key::Named(NamedKey::Escape)
                    && app.editing_text_id.is_some()
                {
                    app.finish_editing_text_box();
                    return;
                }

                if !pressed || app.egui_wants_keyboard {
                    return;
                }

                match &event.logical_key {
                    Key::Character(s) => {
                        let lower = s.to_ascii_lowercase();
                        if app.ctrl_held {
                            match lower.as_str() {
                                "z" if app.shift_held => app.perform_redo(),
                                "z" => app.perform_undo(),
                                "y" => app.perform_redo(),
                                "s" => app.save_active_page(false),
                                "c" => app.copy_selection(),
                                "v" => app.paste_selection([20.0, 20.0]),
                                _ => {}
                            }
                        } else if app.pending_import.is_some()
                            && matches!(lower.as_str(), "+" | "=" | "-")
                        {
                            if let Some(pending) = app.pending_import.as_mut() {
                                if matches!(lower.as_str(), "+" | "=") {
                                    pending.default_scale =
                                        (pending.default_scale * 1.15).clamp(0.05, 8.0);
                                } else {
                                    pending.default_scale =
                                        (pending.default_scale / 1.15).clamp(0.05, 8.0);
                                }
                            }
                            app.needs_redraw = true;
                        } else {
                            match lower.as_str() {
                                "1" | "b" => {
                                    app.active_tool = ActiveTool::Pen;
                                    app.needs_redraw = true;
                                }
                                "h" => {
                                    app.active_tool = ActiveTool::Highlighter;
                                    app.needs_redraw = true;
                                }
                                "2" | "e" => {
                                    app.active_tool = ActiveTool::Eraser;
                                    app.needs_redraw = true;
                                }
                                "f" => {
                                    app.active_tool = ActiveTool::Shape(app.last_shape_kind);
                                    app.needs_redraw = true;
                                }
                                "l" => {
                                    app.active_tool = ActiveTool::Lasso;
                                    app.needs_redraw = true;
                                }
                                "t" => {
                                    app.active_tool = ActiveTool::Text;
                                    app.needs_redraw = true;
                                }
                                "3" => {
                                    app.active_tool = ActiveTool::Pan;
                                    app.needs_redraw = true;
                                }
                                "4" if !event.repeat => app.perform_undo(),
                                "5" if !event.repeat => app.perform_redo(),
                                "6" => app.zoom_by(1.0 / 1.2),
                                "7" => app.zoom_by(1.2),
                                "0" => {
                                    app.frame_camera_for_layout();
                                    app.needs_redraw = true;
                                }
                                _ => {}
                            }
                        }
                    }
                    Key::Named(NamedKey::Delete | NamedKey::Backspace) => {
                        app.delete_selection();
                    }
                    Key::Named(NamedKey::Home) => {
                        app.jump_to_content_edge(false);
                    }
                    Key::Named(NamedKey::End) => {
                        app.jump_to_content_edge(true);
                    }
                    Key::Named(NamedKey::Escape) => {
                        app.finish_editing_text_box();
                        app.clear_selection();
                        app.on_canvas_pointer_up();
                    }
                    _ => {}
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let logical = position.to_logical::<f32>(app.window.scale_factor());
                let pos = [logical.x, logical.y];
                app.mouse_pos = pos;
                if app.pending_import.is_some() {
                    app.needs_redraw = true;
                }

                // Update resize hover cursor along frameless window edges
                if app.dragging_selection {
                    app.resize_hover_dir = None;
                    app.window.set_cursor(CursorIcon::Grabbing);
                } else if !app.window.is_maximized()
                    && !app.mouse_left_down
                    && !app.is_panning
                    && !app.is_erasing
                    && app.active_stroke.is_none()
                    && app.shape_drag_start.is_none()
                    && app.lasso_polygon.is_empty()
                {
                    let dir = detect_resize_direction(pos, app.logical_viewport());
                    app.resize_hover_dir = dir;
                    if let Some(d) = dir {
                        app.window.set_cursor(resize_dir_to_cursor(d));
                    } else if !app.egui_wants_pointer {
                        let display_world = app.camera.screen_to_world(pos, app.logical_viewport());
                        if app.selection_hit_canonical(display_world).is_some() {
                            app.window.set_cursor(CursorIcon::Grab);
                        }
                    }
                } else {
                    app.resize_hover_dir = None;
                }

                // Ignore mouse canvas dragging while Wacom stylus is in proximity.
                if app.tablet.in_proximity {
                    return;
                }

                if app.is_panning {
                    if let Some(prev) = app.last_pan_pos {
                        app.camera
                            .pan_screen_delta([pos[0] - prev[0], pos[1] - prev[1]]);
                        app.needs_redraw = true;
                    }
                    app.last_pan_pos = Some(pos);
                } else if app.mouse_left_down && !app.egui_wants_pointer {
                    app.on_canvas_pointer_move(pos, 0.7);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = state == ElementState::Pressed;
                if app.tablet.in_proximity {
                    return;
                }

                match button {
                    MouseButton::Middle => {
                        app.mouse_middle_down = pressed;
                        if pressed && !app.egui_wants_pointer {
                            app.is_panning = true;
                            app.last_pan_pos = Some(app.mouse_pos);
                        } else if !app.space_held && !app.tablet.side_btn_pan {
                            app.is_panning = false;
                            app.last_pan_pos = None;
                        }
                    }
                    MouseButton::Left => {
                        if pressed && !app.window.is_maximized() {
                            if let Some(dir) =
                                detect_resize_direction(app.mouse_pos, app.logical_viewport())
                            {
                                let _ = app.window.drag_resize_window(dir);
                                return;
                            }
                        }
                        app.mouse_left_down = pressed;
                        if pressed && !egui_resp.consumed && !app.egui_wants_pointer {
                            app.on_canvas_pointer_down(app.mouse_pos, 0.7);
                        } else if !pressed {
                            app.on_canvas_pointer_up();
                            if !app.mouse_middle_down && !app.tablet.side_btn_pan {
                                app.is_panning = false;
                                app.last_pan_pos = None;
                            }
                        }
                    }
                    _ => {}
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if app.egui_wants_pointer || egui_resp.consumed {
                    return;
                }
                let (scroll_x, scroll_y, zoom_y) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x * 48.0, y * 48.0, y),
                    MouseScrollDelta::PixelDelta(pos) => {
                        (pos.x as f32, pos.y as f32, pos.y as f32 / 40.0)
                    }
                };
                if app.ctrl_held {
                    if zoom_y.abs() > 1e-4 {
                        let factor = (zoom_y * 0.12).exp();
                        let anchor = if app.tablet.in_proximity {
                            app.tablet.position.unwrap_or(app.mouse_pos)
                        } else {
                            app.mouse_pos
                        };
                        app.camera.zoom_at(anchor, factor, app.logical_viewport());
                        app.needs_redraw = true;
                    }
                } else if scroll_x.abs() > 1e-4 || scroll_y.abs() > 1e-4 {
                    let pan_delta = if app.shift_held && scroll_x.abs() < 1e-4 {
                        [scroll_y, 0.0]
                    } else {
                        [scroll_x, scroll_y]
                    };
                    app.camera.pan_screen_delta(pan_delta);
                    app.needs_redraw = true;
                }
            }
            WindowEvent::HoveredFile(_) => {
                app.file_drop_hovered = true;
                app.needs_redraw = true;
            }
            WindowEvent::HoveredFileCancelled => {
                app.file_drop_hovered = false;
                app.needs_redraw = true;
            }
            WindowEvent::Focused(false) => {
                // Allow Ctrl+V to pick up a fresh screenshot taken outside DrawRust.
                app.internal_clipboard_active = false;
            }
            WindowEvent::DroppedFile(path) => {
                app.file_drop_hovered = false;
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase());
                match ext.as_deref() {
                    Some("excalidraw" | "md" | "json") => {
                        app.ui.set_import_path(path);
                    }
                    Some("png" | "jpg" | "jpeg" | "webp") => {
                        match store_image_file(app.workspace.root(), &path) {
                            Ok((asset_id, w, h)) => {
                                app.insert_image_at_view(asset_id, w, h);
                                app.status_message = Some(format!(
                                    "Bild eingefügt: {}",
                                    path.file_name().and_then(|n| n.to_str()).unwrap_or("Bild")
                                ));
                            }
                            Err(err) => {
                                app.status_message = Some(format!("Bild-Fehler: {err}"));
                            }
                        }
                    }
                    _ => {
                        app.status_message = Some(
                            "Unterstützt: .excalidraw, .md, .json, .png, .jpg, .webp".to_string(),
                        );
                    }
                }
                app.needs_redraw = true;
            }
            WindowEvent::RedrawRequested => {
                app.render_frame();
                if app.should_exit {
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(app) = self.running.as_mut() else {
            return;
        };
        if app.should_exit {
            event_loop.exit();
            return;
        }

        let stylus_actions = app.tablet.pump();
        app.handle_stylus_actions(stylus_actions);

        // Poll background OS file dialog result without blocking the UI loop.
        if let Some(rx) = &app.import_picker_rx {
            match rx.try_recv() {
                Ok(Ok(Some(path))) => {
                    app.ui.set_import_path(path);
                    app.import_picker_rx = None;
                    app.needs_redraw = true;
                }
                Ok(Ok(None)) => {
                    app.import_picker_rx = None;
                    app.needs_redraw = true;
                }
                Ok(Err(err)) => {
                    app.status_message = Some(err);
                    app.import_picker_rx = None;
                    app.needs_redraw = true;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    app.import_picker_rx = None;
                    app.needs_redraw = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(rx) = &app.images_dir_picker_rx {
            match rx.try_recv() {
                Ok(Ok(Some(dir))) => {
                    app.config.excalidraw_images_dir = Some(dir);
                    app.persist_config();
                    app.images_dir_picker_rx = None;
                    app.needs_redraw = true;
                }
                Ok(Ok(None)) => {
                    app.images_dir_picker_rx = None;
                    app.needs_redraw = true;
                }
                Ok(Err(err)) => {
                    app.status_message = Some(err);
                    app.images_dir_picker_rx = None;
                    app.needs_redraw = true;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    app.images_dir_picker_rx = None;
                    app.needs_redraw = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        // Debounced autosave while idle after edits
        let mut next_autosave_deadline = None;
        if app.doc_dirty
            && app.active_stroke.is_none()
            && !app.is_erasing
            && app.shape_drag_start.is_none()
            && !app.dragging_selection
        {
            if let Some(last_edit) = app.last_edit_at {
                let elapsed = last_edit.elapsed();
                if elapsed >= AUTOSAVE_DEBOUNCE {
                    app.save_active_page(true);
                } else {
                    next_autosave_deadline = Some(last_edit + AUTOSAVE_DEBOUNCE);
                }
            }
        }

        if let Some(repaint_at) = app.egui_repaint_at {
            if Instant::now() >= repaint_at {
                app.egui_repaint_at = None;
                app.needs_redraw = true;
            }
        }

        if app.needs_redraw {
            app.window.request_redraw();
        }

        let poll_deadline =
            if app.tablet.in_proximity || app.is_panning || app.active_stroke.is_some() {
                Some(Instant::now() + Duration::from_millis(4))
            } else if app.tablet.connected {
                Some(Instant::now() + Duration::from_millis(8))
            } else {
                None
            };

        let picker_deadline =
            if app.import_picker_rx.is_some() || app.images_dir_picker_rx.is_some() {
                Some(Instant::now() + Duration::from_millis(50))
            } else {
                None
            };

        let deadline = [
            poll_deadline,
            next_autosave_deadline,
            app.egui_repaint_at,
            picker_deadline,
        ]
        .into_iter()
        .flatten()
        .min();

        if let Some(until) = deadline {
            event_loop.set_control_flow(ControlFlow::WaitUntil(until));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

fn detect_resize_direction(pos: [f32; 2], viewport: [f32; 2]) -> Option<ResizeDirection> {
    const EDGE: f32 = 5.0;
    const CORNER: f32 = 10.0;

    let [x, y] = pos;
    let [w, h] = viewport;

    let near_left = x <= EDGE;
    let near_right = x >= w - EDGE;
    let near_top = y <= EDGE;
    let near_bottom = y >= h - EDGE;

    let corner_left = x <= CORNER;
    let corner_right = x >= w - CORNER;
    let corner_top = y <= CORNER;
    let corner_bottom = y >= h - CORNER;

    if (near_top && corner_left) || (near_left && corner_top) {
        Some(ResizeDirection::NorthWest)
    } else if (near_top && corner_right) || (near_right && corner_top) {
        Some(ResizeDirection::NorthEast)
    } else if (near_bottom && corner_left) || (near_left && corner_bottom) {
        Some(ResizeDirection::SouthWest)
    } else if (near_bottom && corner_right) || (near_right && corner_bottom) {
        Some(ResizeDirection::SouthEast)
    } else if near_top {
        Some(ResizeDirection::North)
    } else if near_bottom {
        Some(ResizeDirection::South)
    } else if near_left {
        Some(ResizeDirection::West)
    } else if near_right {
        Some(ResizeDirection::East)
    } else {
        None
    }
}

fn resize_dir_to_cursor(dir: ResizeDirection) -> CursorIcon {
    match dir {
        ResizeDirection::North => CursorIcon::NResize,
        ResizeDirection::South => CursorIcon::SResize,
        ResizeDirection::East => CursorIcon::EResize,
        ResizeDirection::West => CursorIcon::WResize,
        ResizeDirection::NorthEast => CursorIcon::NeResize,
        ResizeDirection::NorthWest => CursorIcon::NwResize,
        ResizeDirection::SouthEast => CursorIcon::SeResize,
        ResizeDirection::SouthWest => CursorIcon::SwResize,
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_content_jump_offset(
    bounds: ([f32; 2], [f32; 2]),
    layout: PageLayout,
    to_end: bool,
    zoom: f32,
    viewport: [f32; 2],
    left_ui: f32,
    top_ui: f32,
    bottom_ui: f32,
) -> [f32; 2] {
    let zoom = zoom.max(0.05);
    let avail_h = (viewport[1] - top_ui - bottom_ui).max(240.0);
    let target_y = if to_end { bounds.1[1] } else { bounds.0[1] };
    let desired_screen_y = if to_end {
        top_ui + avail_h * 0.72
    } else {
        top_ui + 36.0
    };
    let offset_y = target_y - (desired_screen_y - viewport[1] * 0.5) / zoom;
    let offset_x = match layout {
        PageLayout::Infinite {
            width: InfiniteWidth::Unbounded,
        } => {
            let content_cx = (bounds.0[0] + bounds.1[0]) * 0.5;
            let canvas_cx = left_ui + (viewport[0] - left_ui) * 0.5;
            content_cx - (canvas_cx - viewport[0] * 0.5) / zoom
        }
        _ => -(left_ui * 0.5) / zoom,
    };
    [offset_x, offset_y]
}

fn format_import_status(
    element_count: usize,
    imported_images: usize,
    missing_images: usize,
    skipped_unsupported: usize,
) -> String {
    let mut msg = format!("Excalidraw importiert: {element_count} Elemente");
    let mut notes = Vec::new();
    if imported_images > 0 {
        notes.push(format!("{imported_images} Bild(er)"));
    }
    if missing_images > 0 {
        notes.push(format!("{missing_images} Bild(er) nicht gefunden"));
    }
    if skipped_unsupported > 0 {
        notes.push(format!("{skipped_unsupported} nicht unterstützt"));
    }
    if !notes.is_empty() {
        msg.push_str(&format!(" ({})", notes.join(", ")));
    }
    msg
}

fn compute_import_scale(
    layout: PageLayout,
    size_mode: ExcalidrawSizeMode,
    scale_percent: f32,
    src_w: f32,
) -> f32 {
    let mult = (scale_percent / 100.0).clamp(0.1, 5.0);
    let safe_w = src_w.max(1.0);
    let base = match size_mode {
        ExcalidrawSizeMode::Original => 1.0,
        ExcalidrawSizeMode::FitWidth => match layout {
            PageLayout::Infinite {
                width: InfiniteWidth::Unbounded,
            } => 1.0,
            PageLayout::Infinite {
                width: InfiniteWidth::A4Width,
            }
            | PageLayout::FixedA4 { .. } => ((A4_WIDTH - 48.0) / safe_w).clamp(0.15, 2.5),
        },
    };
    (base * mult).clamp(0.05, 8.0)
}

fn compute_drag_placement_box(
    start: [f32; 2],
    cur: [f32; 2],
    src_w: f32,
    src_h: f32,
) -> ([f32; 2], [f32; 2], [f32; 2], f32) {
    let dx = (cur[0] - start[0]).abs();
    let dy = (cur[1] - start[1]).abs();
    let safe_w = src_w.max(1.0);
    let safe_h = src_h.max(1.0);
    let aspect = safe_w / safe_h;
    let w = dx.max(dy * aspect).max(24.0);
    let h = (w / aspect).max(24.0);
    let sx = if cur[0] < start[0] { -1.0 } else { 1.0 };
    let sy = if cur[1] < start[1] { -1.0 } else { 1.0 };
    let x0 = start[0];
    let x1 = start[0] + sx * w;
    let y0 = start[1];
    let y1 = start[1] + sy * h;
    let bmin = [x0.min(x1), y0.min(y1)];
    let bmax = [x0.max(x1), y0.max(y1)];
    let center = [(bmin[0] + bmax[0]) * 0.5, (bmin[1] + bmax[1]) * 0.5];
    let scale = (w / safe_w).clamp(0.05, 10.0);
    (bmin, bmax, center, scale)
}

fn compute_new_page_import_layout(
    requested: PageLayout,
    size_mode: ExcalidrawSizeMode,
    scale_percent: f32,
    placement: ExcalidrawPlacement,
    src_w: f32,
    src_h: f32,
) -> (PageLayout, [f32; 2], f32) {
    let safe_h = src_h.max(1.0);
    let scale = compute_import_scale(requested, size_mode, scale_percent, src_w);
    let scaled_h = safe_h * scale;
    let margin_y = 24.0;
    match requested {
        PageLayout::Infinite {
            width: InfiniteWidth::Unbounded,
        } => {
            let dst_center = if placement == ExcalidrawPlacement::Top {
                [0.0, margin_y + scaled_h * 0.5]
            } else {
                [0.0, 0.0]
            };
            (
                PageLayout::Infinite {
                    width: InfiniteWidth::Unbounded,
                },
                dst_center,
                scale,
            )
        }
        PageLayout::Infinite {
            width: InfiniteWidth::A4Width,
        } => {
            let dst_center = if placement == ExcalidrawPlacement::Top {
                [0.0, margin_y + scaled_h * 0.5]
            } else {
                [0.0, 0.0]
            };
            (
                PageLayout::Infinite {
                    width: InfiniteWidth::A4Width,
                },
                dst_center,
                scale,
            )
        }
        PageLayout::FixedA4 { view_mode, .. } => {
            let (page_count, dst_center) = if scaled_h <= A4_HEIGHT - 2.0 * margin_y {
                let cy = if placement == ExcalidrawPlacement::Top {
                    margin_y + scaled_h * 0.5
                } else {
                    A4_HEIGHT * 0.5
                };
                (2, [0.0, cy])
            } else {
                let stride = A4_HEIGHT + A4_PAGE_GAP;
                let mut pages = ((margin_y + scaled_h + margin_y) / stride).ceil().max(2.0) as u32;
                if view_mode == BookViewMode::Spread && pages % 2 == 1 {
                    pages += 1;
                }
                (
                    pages.clamp(2, MAX_A4_PAGES),
                    [0.0, margin_y + scaled_h * 0.5],
                )
            };
            (
                PageLayout::FixedA4 {
                    page_count,
                    view_mode,
                },
                dst_center,
                scale,
            )
        }
    }
}

fn transform_imported(
    imported: &mut ImportedExcalidraw,
    src_center: [f32; 2],
    dst_center: [f32; 2],
    scale: f32,
) {
    for s in &mut imported.strokes {
        s.base_width = (s.base_width * scale).max(0.8);
        for p in &mut s.points {
            p.x = dst_center[0] + (p.x - src_center[0]) * scale;
            p.y = dst_center[1] + (p.y - src_center[1]) * scale;
        }
    }
    for tb in &mut imported.text_boxes {
        tb.pos[0] = dst_center[0] + (tb.pos[0] - src_center[0]) * scale;
        tb.pos[1] = dst_center[1] + (tb.pos[1] - src_center[1]) * scale;
        tb.width = (tb.width * scale).max(60.0);
        tb.font_size = (tb.font_size * scale).clamp(8.0, 72.0);
    }
    for img in &mut imported.images {
        img.pos[0] = dst_center[0] + (img.pos[0] - src_center[0]) * scale;
        img.pos[1] = dst_center[1] + (img.pos[1] - src_center[1]) * scale;
        img.size[0] = (img.size[0] * scale).max(16.0);
        img.size[1] = (img.size[1] * scale).max(16.0);
    }
}

fn load_window_icon() -> Option<winit::window::Icon> {
    const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory(ICON_PNG).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    winit::window::Icon::from_rgba(img.into_raw(), w, h).ok()
}

fn main() {
    let event_loop = EventLoop::new().expect("EventLoop konnte nicht gestartet werden");
    let mut app = App::default();
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("[drawrust] event loop error: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_new_page_import_layout_handles_all_three_modes() {
        // 1. Unbounded keeps original scale and centers on [0, 0].
        let (layout, center, scale) = compute_new_page_import_layout(
            PageLayout::Infinite {
                width: InfiniteWidth::Unbounded,
            },
            ExcalidrawSizeMode::FitWidth,
            100.0,
            ExcalidrawPlacement::Center,
            1500.0,
            2400.0,
        );
        assert_eq!(
            layout,
            PageLayout::Infinite {
                width: InfiniteWidth::Unbounded
            }
        );
        assert_eq!(center, [0.0, 0.0]);
        assert!((scale - 1.0).abs() < 1e-5);

        // 2. A4Width scales down wide drawings to A4_WIDTH - 48 and starts top edge at y = 24.
        let (layout, center, scale) = compute_new_page_import_layout(
            PageLayout::Infinite {
                width: InfiniteWidth::A4Width,
            },
            ExcalidrawSizeMode::FitWidth,
            100.0,
            ExcalidrawPlacement::Top,
            (A4_WIDTH - 48.0) * 2.0,
            1000.0,
        );
        assert_eq!(
            layout,
            PageLayout::Infinite {
                width: InfiniteWidth::A4Width
            }
        );
        assert!((scale - 0.5).abs() < 1e-5);
        assert!((center[0] - 0.0).abs() < 1e-5);
        assert!((center[1] - (24.0 + 500.0 * 0.5)).abs() < 1e-5);

        // 3a. Compact FixedA4 with Original (1:1) centers on page 1 with default page_count == 2.
        let (layout, center, scale) = compute_new_page_import_layout(
            PageLayout::FixedA4 {
                page_count: 2,
                view_mode: BookViewMode::Spread,
            },
            ExcalidrawSizeMode::Original,
            100.0,
            ExcalidrawPlacement::Center,
            400.0,
            500.0,
        );
        assert_eq!(
            layout,
            PageLayout::FixedA4 {
                page_count: 2,
                view_mode: BookViewMode::Spread
            }
        );
        assert!((scale - 1.0).abs() < 1e-5);
        assert!((center[1] - A4_HEIGHT * 0.5).abs() < 1e-5);

        // 3b. Tall FixedA4 auto-expands to an even page_count in Spread mode.
        let (layout, center, scale) = compute_new_page_import_layout(
            PageLayout::FixedA4 {
                page_count: 2,
                view_mode: BookViewMode::Spread,
            },
            ExcalidrawSizeMode::FitWidth,
            100.0,
            ExcalidrawPlacement::Top,
            A4_WIDTH - 48.0,
            A4_HEIGHT * 2.6,
        );
        match layout {
            PageLayout::FixedA4 {
                page_count,
                view_mode,
            } => {
                assert_eq!(view_mode, BookViewMode::Spread);
                assert_eq!(page_count, 4);
            }
            _ => panic!("expected FixedA4 layout"),
        }
        assert!((scale - 1.0).abs() < 1e-5);
        assert!((center[1] - (24.0 + A4_HEIGHT * 1.3)).abs() < 1e-4);
    }

    #[test]
    fn compute_import_scale_and_drag_placement_box() {
        let a4_layout = PageLayout::Infinite {
            width: InfiniteWidth::A4Width,
        };
        // Small drawing gets scaled up to fill A4 width (capped at 2.5x base)
        let small_fit = compute_import_scale(a4_layout, ExcalidrawSizeMode::FitWidth, 100.0, 400.0);
        assert!((small_fit - ((A4_WIDTH - 48.0) / 400.0)).abs() < 1e-4);

        // Very tiny drawing hits the 2.5x base cap, then multiplies by scale_percent
        let tiny_fit = compute_import_scale(a4_layout, ExcalidrawSizeMode::FitWidth, 150.0, 100.0);
        assert!((tiny_fit - 3.75).abs() < 1e-4);

        // Original mode uses pure percentage multiplier
        let orig = compute_import_scale(a4_layout, ExcalidrawSizeMode::Original, 120.0, 400.0);
        assert!((orig - 1.2).abs() < 1e-4);

        // Drag placement box preserves aspect ratio and computes exact center/scale
        let (bmin, bmax, center, scale) =
            compute_drag_placement_box([100.0, 200.0], [500.0, 300.0], 200.0, 100.0);
        assert_eq!(bmin, [100.0, 200.0]);
        assert_eq!(bmax, [500.0, 400.0]);
        assert_eq!(center, [300.0, 300.0]);
        assert!((scale - 2.0).abs() < 1e-5);
    }

    #[test]
    fn compute_content_jump_offset_positions_start_and_end_accurately() {
        let vp = [1360.0, 860.0];
        let left_ui = SIDEBAR_DEFAULT_WIDTH;
        let top_ui = TOP_CHROME_HEIGHT;
        let bottom_ui = STATUSBAR_HEIGHT;
        let avail_h = vp[1] - top_ui - bottom_ui;
        let bounds = ([100.0, -50.0], [900.0, 4200.0]);
        let zoom = 1.2;

        // A4Width: start maps to top_ui + 36, end maps to top_ui + avail_h * 0.72
        let a4 = PageLayout::Infinite {
            width: InfiniteWidth::A4Width,
        };
        let off_start =
            compute_content_jump_offset(bounds, a4, false, zoom, vp, left_ui, top_ui, bottom_ui);
        let cam_start = Camera {
            offset: off_start,
            zoom,
        };
        let s_top = cam_start.world_to_screen([0.0, bounds.0[1]], vp);
        assert!((s_top[1] - (top_ui + 36.0)).abs() < 1e-3);

        let off_end =
            compute_content_jump_offset(bounds, a4, true, zoom, vp, left_ui, top_ui, bottom_ui);
        let cam_end = Camera {
            offset: off_end,
            zoom,
        };
        let s_bot = cam_end.world_to_screen([0.0, bounds.1[1]], vp);
        assert!((s_bot[1] - (top_ui + avail_h * 0.72)).abs() < 1e-3);

        // Unbounded also centers content horizontally inside the canvas area
        let inf = PageLayout::Infinite {
            width: InfiniteWidth::Unbounded,
        };
        let off_inf =
            compute_content_jump_offset(bounds, inf, false, zoom, vp, left_ui, top_ui, bottom_ui);
        let cam_inf = Camera {
            offset: off_inf,
            zoom,
        };
        let content_cx = (bounds.0[0] + bounds.1[0]) * 0.5;
        let s_center = cam_inf.world_to_screen([content_cx, bounds.0[1]], vp);
        let expected_cx = left_ui + (vp[0] - left_ui) * 0.5;
        assert!((s_center[0] - expected_cx).abs() < 1e-3);
        assert!((s_center[1] - (top_ui + 36.0)).abs() < 1e-3);
    }
}
