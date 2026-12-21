mod input;
mod model;
mod render;
mod storage;
mod ui;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::input::{Camera, StylusAction, TabletState};
use crate::model::{Document, History, HistoryAction, Stroke, StrokePoint, StrokeSpatialIndex};
use crate::render::GpuState;
use crate::storage::config::default_workspace_root;
use crate::storage::{load_document, save_atomic, AppConfig, Workspace};
use crate::ui::{ActiveTool, SaveStatus, UiCommand, UiState, UiViewModel, COLOR_SWATCHES};

const AUTOSAVE_DEBOUNCE: Duration = Duration::from_secs(2);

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
    spatial_index: StrokeSpatialIndex,
    history: History,
    camera: Camera,
    ui: UiState,

    active_tool: ActiveTool,
    pen_color: [f32; 4],
    pen_width: f32,
    eraser_radius: f32,

    doc_dirty: bool,
    last_edit_at: Option<Instant>,
    save_status: SaveStatus,
    status_message: Option<String>,

    active_stroke: Option<Stroke>,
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
    needs_redraw: bool,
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
        } else if self.active_tool == ActiveTool::Eraser {
            "Radierer"
        } else {
            "Stift"
        }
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
            self.flush_autosave_if_needed();
        }
        match load_document(&path) {
            Ok(doc) => {
                self.doc = doc;
                self.spatial_index.rebuild(&self.doc.strokes);
                self.history.clear();
                self.active_stroke = None;
                self.erased_in_gesture.clear();
                self.is_erasing = false;
                self.doc_dirty = false;
                self.last_edit_at = None;
                self.save_status = SaveStatus::Saved;
                self.status_message = None;
                self.active_page = Some(path.clone());
                self.config.last_page = Some(path);
                self.persist_config();
                self.camera.reset();
                self.strokes_dirty = true;
                self.active_stroke_dirty = true;
                self.needs_redraw = true;
            }
            Err(err) => {
                self.save_status = SaveStatus::Error(err.clone());
                self.status_message = Some(format!("Laden fehlgeschlagen: {err}"));
                self.needs_redraw = true;
            }
        }
    }

    fn begin_draw(&mut self, screen_pos: [f32; 2], pressure: f32) {
        let world = self
            .camera
            .screen_to_world(screen_pos, self.logical_viewport());
        let stroke = Stroke::new(
            self.pen_color,
            self.pen_width,
            StrokePoint::new(world[0], world[1], pressure),
        );
        self.active_stroke = Some(stroke);
        self.active_stroke_dirty = true;
        self.needs_redraw = true;
    }

    fn extend_draw(&mut self, screen_pos: [f32; 2], pressure: f32) {
        let viewport = self.logical_viewport();
        let world = self.camera.screen_to_world(screen_pos, viewport);
        let min_dist = 0.75 / self.camera.zoom;
        if let Some(stroke) = self.active_stroke.as_mut() {
            if let Some(last) = stroke.points.last() {
                let dx = world[0] - last.x;
                let dy = world[1] - last.y;
                if dx * dx + dy * dy < min_dist * min_dist {
                    return;
                }
            }
            stroke
                .points
                .push(StrokePoint::new(world[0], world[1], pressure));
            self.active_stroke_dirty = true;
            self.needs_redraw = true;
        }
    }

    fn end_draw(&mut self) {
        if let Some(stroke) = self.active_stroke.take() {
            let idx = self.doc.strokes.len();
            self.doc.strokes.push(stroke.clone());
            self.spatial_index.insert(idx, &self.doc.strokes[idx]);
            self.history.push(HistoryAction::AddStroke(stroke));
            self.strokes_dirty = true;
            self.active_stroke_dirty = true;
            self.mark_doc_dirty();
        }
    }

    fn erase_at(&mut self, screen_pos: [f32; 2]) {
        let world = self
            .camera
            .screen_to_world(screen_pos, self.logical_viewport());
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
                        if self.effective_eraser_active() {
                            if self.active_stroke.is_some() {
                                self.end_draw();
                            }
                            self.is_erasing = true;
                            self.erase_at(pos);
                        } else {
                            if self.is_erasing {
                                self.end_erase();
                            }
                            if self.active_stroke.is_none() {
                                self.begin_draw(pos, pressure);
                            } else {
                                self.extend_draw(pos, pressure);
                            }
                        }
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
                    } else if self.effective_pan_active() {
                        self.is_panning = true;
                        self.last_pan_pos = Some(pos);
                    } else if self.effective_eraser_active() {
                        self.is_erasing = true;
                        self.erase_at(pos);
                    } else {
                        self.begin_draw(pos, pressure);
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
                    self.end_draw();
                    self.end_erase();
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
                    self.end_draw();
                    self.end_erase();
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
            self.strokes_dirty = true;
            self.mark_doc_dirty();
        }
    }

    fn perform_redo(&mut self) {
        if self.history.redo(&mut self.doc) {
            self.spatial_index.rebuild(&self.doc.strokes);
            self.strokes_dirty = true;
            self.mark_doc_dirty();
        }
    }

    fn perform_clear(&mut self) {
        if !self.doc.strokes.is_empty() {
            let previous = std::mem::take(&mut self.doc.strokes);
            self.spatial_index.rebuild(&self.doc.strokes);
            self.history.push(HistoryAction::Clear(previous));
            self.strokes_dirty = true;
            self.mark_doc_dirty();
        }
    }

    fn open_workspace_root(&mut self, new_root: PathBuf) {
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
                    self.config.last_page = None;
                    self.persist_config();
                    self.strokes_dirty = true;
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
                self.config.last_page = None;
                self.persist_config();
                self.strokes_dirty = true;
            }
        }
    }

    fn apply_commands(&mut self, commands: Vec<UiCommand>) {
        for cmd in commands {
            match cmd {
                UiCommand::ToggleSidebar => {
                    self.config.sidebar_open = !self.config.sidebar_open;
                    self.persist_config();
                    self.needs_redraw = true;
                }
                UiCommand::SetTool(tool) => {
                    self.active_tool = tool;
                    self.needs_redraw = true;
                }
                UiCommand::SetPenColor(color) => {
                    self.pen_color = color;
                    self.needs_redraw = true;
                }
                UiCommand::SetPenWidth(width) => {
                    self.pen_width = width.clamp(0.5, 48.0);
                    self.needs_redraw = true;
                }
                UiCommand::SetBackground(bg) => {
                    if self.doc.background != bg {
                        self.doc.background = bg;
                        self.mark_doc_dirty();
                    }
                }
                UiCommand::SetLayout(layout) => {
                    if self.doc.layout != layout {
                        self.doc.layout = layout;
                        self.mark_doc_dirty();
                    }
                }
                UiCommand::AddA4Page => {
                    if self.doc.add_a4_page() {
                        self.mark_doc_dirty();
                    }
                }
                UiCommand::RemoveA4Page => {
                    if self.doc.remove_a4_page() {
                        self.mark_doc_dirty();
                    }
                }
                UiCommand::Undo => self.perform_undo(),
                UiCommand::Redo => self.perform_redo(),
                UiCommand::Clear => self.perform_clear(),
                UiCommand::Save => self.save_active_page(false),
                UiCommand::ResetZoom => {
                    self.camera.reset();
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
                UiCommand::CreatePage { section, name } => {
                    match self.workspace.create_page(&section, &name) {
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
            }
        }
    }

    fn render_frame(&mut self) {
        if self.strokes_dirty {
            self.gpu.rebuild_strokes(&self.doc);
            self.strokes_dirty = false;
        }
        if self.active_stroke_dirty {
            self.gpu.rebuild_active_stroke(self.active_stroke.as_ref());
            self.active_stroke_dirty = false;
        }

        let mut raw_input = self.egui_state.take_egui_input(&self.window);
        if !self.pending_egui_events.is_empty() {
            raw_input.events.append(&mut self.pending_egui_events);
        }

        let vm = UiViewModel {
            sidebar_open: self.config.sidebar_open,
            workspace_root: self.workspace.root(),
            notebooks: self.workspace.notebooks(),
            active_page: self.active_page.as_deref(),
            active_tool: self.active_tool,
            pen_color: self.pen_color,
            pen_width: self.pen_width,
            layout: self.doc.layout,
            background: self.doc.background,
            stroke_count: self.doc.strokes.len(),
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
        };

        let mut commands = Vec::new();
        let egui_output = self.egui_ctx.run_ui(raw_input, |ui| {
            commands = self.ui.draw(ui, &vm);
        });

        self.egui_state
            .handle_platform_output(&self.window, egui_output.platform_output.clone());
        self.egui_wants_pointer = self.egui_ctx.egui_wants_pointer_input();
        self.egui_wants_keyboard = self.egui_ctx.egui_wants_keyboard_input();

        self.apply_commands(commands);

        let logical_viewport = self.logical_viewport();
        let pixels_per_point = self.window.scale_factor() as f32;
        if let Err(err) = self.gpu.render(
            &self.doc,
            &self.camera,
            logical_viewport,
            pixels_per_point,
            &self.egui_ctx,
            egui_output,
        ) {
            eprintln!("[drawrust] render error: {err}");
        }
        self.needs_redraw = false;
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

        let attrs = Window::default_attributes()
            .with_title("DrawRust")
            .with_inner_size(LogicalSize::new(1280.0, 800.0));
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

        let egui_ctx = egui::Context::default();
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

        let mut config = AppConfig::load_or_default();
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

        self.running = Some(RunningApp {
            window,
            gpu,
            egui_ctx,
            egui_state,
            tablet,
            config,
            workspace,
            active_page,
            doc,
            spatial_index,
            history: History::new(),
            camera: Camera::default(),
            ui: UiState::default(),
            active_tool: ActiveTool::Pen,
            pen_color: COLOR_SWATCHES[0],
            pen_width: 3.5,
            eraser_radius: 14.0,
            doc_dirty: false,
            last_edit_at: None,
            save_status: SaveStatus::Saved,
            status_message,
            active_stroke: None,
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
            needs_redraw: true,
        });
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
                                _ => {}
                            }
                        } else {
                            match lower.as_str() {
                                "1" | "b" => {
                                    app.active_tool = ActiveTool::Pen;
                                    app.needs_redraw = true;
                                }
                                "2" | "e" => {
                                    app.active_tool = ActiveTool::Eraser;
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
                                    app.camera.reset();
                                    app.needs_redraw = true;
                                }
                                _ => {}
                            }
                        }
                    }
                    Key::Named(NamedKey::Escape) => {
                        app.end_draw();
                        app.end_erase();
                    }
                    _ => {}
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let logical = position.to_logical::<f32>(app.window.scale_factor());
                let pos = [logical.x, logical.y];
                app.mouse_pos = pos;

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
                    if app.effective_eraser_active() {
                        app.erase_at(pos);
                    } else {
                        app.extend_draw(pos, 0.7);
                    }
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
                        app.mouse_left_down = pressed;
                        if pressed && !egui_resp.consumed && !app.egui_wants_pointer {
                            if app.effective_pan_active() {
                                app.is_panning = true;
                                app.last_pan_pos = Some(app.mouse_pos);
                            } else if app.effective_eraser_active() {
                                app.is_erasing = true;
                                app.erase_at(app.mouse_pos);
                            } else {
                                app.begin_draw(app.mouse_pos, 0.7);
                            }
                        } else if !pressed {
                            app.end_draw();
                            app.end_erase();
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
                let scroll_y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(pos) => pos.y as f32 / 40.0,
                };
                if scroll_y.abs() > 1e-4 {
                    let factor = (scroll_y * 0.12).exp();
                    let anchor = if app.tablet.in_proximity {
                        app.tablet.position.unwrap_or(app.mouse_pos)
                    } else {
                        app.mouse_pos
                    };
                    app.camera.zoom_at(anchor, factor, app.logical_viewport());
                    app.needs_redraw = true;
                }
            }
            WindowEvent::RedrawRequested => {
                app.render_frame();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(app) = self.running.as_mut() else {
            return;
        };

        let stylus_actions = app.tablet.pump();
        app.handle_stylus_actions(stylus_actions);

        // Debounced autosave while idle after edits
        let mut next_autosave_deadline = None;
        if app.doc_dirty && app.active_stroke.is_none() && !app.is_erasing {
            if let Some(last_edit) = app.last_edit_at {
                let elapsed = last_edit.elapsed();
                if elapsed >= AUTOSAVE_DEBOUNCE {
                    app.save_active_page(true);
                } else {
                    next_autosave_deadline = Some(last_edit + AUTOSAVE_DEBOUNCE);
                }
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

        let deadline = match (poll_deadline, next_autosave_deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };

        if let Some(until) = deadline {
            event_loop.set_control_flow(ControlFlow::WaitUntil(until));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

fn main() {
    let event_loop = EventLoop::new().expect("EventLoop konnte nicht gestartet werden");
    let mut app = App::default();
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("[drawrust] event loop error: {err}");
    }
}
