use std::path::{Path, PathBuf};

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Order, PointerButton,
    Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use uuid::Uuid;

use crate::model::{BackgroundStyle, BookViewMode, InfiniteWidth, PageLayout, ShapeKind, TextFont};
use crate::storage::workspace::SectionEntry;
use crate::storage::NotebookEntry;
use crate::storage::{
    inspect_excalidraw_file, preview_pdf_export, ExcalidrawImportMode, ExcalidrawPlacement,
    ExcalidrawSizeMode, PdfExportOptions, PdfOrientation, PdfPageMode,
};
use crate::ui::actions::{ActiveTool, UiCommand, COLOR_SWATCHES, HIGHLIGHTER_SWATCHES};
use crate::ui::icons;
use crate::ui::theme::{self, Palette};
use crate::ui::view_model::{SaveStatus, UiViewModel};

pub const TITLEBAR_HEIGHT: f32 = 42.0;
pub const TOOLBAR_HEIGHT: f32 = 48.0;
pub const TOP_CHROME_HEIGHT: f32 = TITLEBAR_HEIGHT + TOOLBAR_HEIGHT;
pub const STATUSBAR_HEIGHT: f32 = 34.0;
pub const SIDEBAR_DEFAULT_WIDTH: f32 = 248.0;

#[derive(Debug, Clone, PartialEq, Eq)]
enum RenameKind {
    Notebook,
    Section,
    Page,
}

#[derive(Debug, Clone)]
struct RenameState {
    kind: RenameKind,
    path: PathBuf,
    buffer: String,
}

#[derive(Debug, Clone)]
enum CreateTarget {
    Notebook,
    Section(PathBuf),
    Page(PathBuf),
}

#[derive(Debug, Clone)]
struct CreateState {
    target: CreateTarget,
    buffer: String,
    page_layout: PageLayout,
}

impl CreateState {
    fn new(target: CreateTarget, page_layout: PageLayout) -> Self {
        Self {
            target,
            buffer: String::new(),
            page_layout,
        }
    }
}

/// Clean, theme-aware UI state supporting both Warm Journal (Light) and Catppuccin Mocha (Dark).
pub struct UiState {
    workspace_input: String,
    synced_workspace_root: Option<PathBuf>,
    folder_popup_open: bool,
    custom_color_open: bool,
    export_popup_open: bool,
    export_path_input: String,
    pdf_options: PdfExportOptions,
    synced_export_page: Option<PathBuf>,
    import_popup_open: bool,
    import_path_input: String,
    import_images_dir_input: String,
    synced_images_dir: Option<PathBuf>,
    import_mode: ExcalidrawImportMode,
    import_layout: PageLayout,
    import_size_mode: ExcalidrawSizeMode,
    import_scale_percent: f32,
    import_placement_current: ExcalidrawPlacement,
    import_placement_new: ExcalidrawPlacement,
    import_preview_key: Option<(String, String)>,
    import_preview_result: Option<Result<String, String>>,
    image_drag_active: Option<(Uuid, [f32; 2], [f32; 2])>,
    selection_scale_drag: Option<([f32; 2], [f32; 2])>,
    last_shape_kind: ShapeKind,

    synced_active_page: Option<PathBuf>,
    selected_notebook: Option<PathBuf>,
    selected_section: Option<PathBuf>,

    rename: Option<RenameState>,
    create: Option<CreateState>,
    dialog_focused: bool,
    focused_text_id: Option<Uuid>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            workspace_input: String::new(),
            synced_workspace_root: None,
            folder_popup_open: false,
            custom_color_open: false,
            export_popup_open: false,
            export_path_input: String::new(),
            pdf_options: PdfExportOptions::default(),
            synced_export_page: None,
            import_popup_open: false,
            import_path_input: String::new(),
            import_images_dir_input: String::new(),
            synced_images_dir: None,
            import_mode: ExcalidrawImportMode::default(),
            import_layout: PageLayout::default(),
            import_size_mode: ExcalidrawSizeMode::FitWidth,
            import_scale_percent: 100.0,
            import_placement_current: ExcalidrawPlacement::Interactive,
            import_placement_new: ExcalidrawPlacement::Top,
            import_preview_key: None,
            import_preview_result: None,
            image_drag_active: None,
            selection_scale_drag: None,
            last_shape_kind: ShapeKind::default(),
            synced_active_page: None,
            selected_notebook: None,
            selected_section: None,
            rename: None,
            create: None,
            dialog_focused: false,
            focused_text_id: None,
        }
    }
}

impl UiState {
    pub fn is_export_popup_open(&self) -> bool {
        self.export_popup_open
    }

    pub fn set_import_path(&mut self, path: PathBuf) {
        self.import_path_input = path.to_string_lossy().to_string();
        self.import_popup_open = true;
        self.import_preview_key = None;
        self.import_preview_result = None;
    }

    pub fn draw(&mut self, ui: &mut Ui, vm: &UiViewModel<'_>) -> Vec<UiCommand> {
        let mut commands = Vec::new();
        let ctx = ui.ctx().clone();
        let pal = theme::palette(vm.dark_mode);

        if self.synced_workspace_root.as_deref() != Some(vm.workspace_root) {
            self.workspace_input = vm.workspace_root.to_string_lossy().to_string();
            self.synced_workspace_root = Some(vm.workspace_root.to_path_buf());
        }
        if self.synced_images_dir.as_deref() != vm.excalidraw_images_dir {
            self.import_images_dir_input = vm
                .excalidraw_images_dir
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            self.synced_images_dir = vm.excalidraw_images_dir.map(Path::to_path_buf);
            self.import_preview_key = None;
        }

        if vm.editing_text_id != self.focused_text_id && vm.editing_text_id.is_none() {
            self.focused_text_id = None;
        }
        if self.create.is_none() && self.rename.is_none() {
            self.dialog_focused = false;
        }

        let popup_state_before = (
            self.folder_popup_open,
            self.custom_color_open,
            self.export_popup_open,
            self.import_popup_open,
            self.create.is_some(),
            self.rename.is_some(),
        );

        self.sync_selection(vm);

        // 1. Custom App Titlebar (with Notebook tabs, Dark-Mode toggle, Ordner, Window controls)
        self.draw_custom_titlebar(ui, vm, &pal, &mut commands);

        // 2. Clean, contextual Toolbar
        self.draw_toolbar(ui, vm, &pal, &mut commands);

        // 3. Bottom Status Bar
        self.draw_bottom_bar(ui, vm, &pal, &mut commands);

        // 4. Collapsible Left Sidebar (Sections + Pages)
        if vm.sidebar_open {
            self.draw_sidebar(ui, vm, &pal, &mut commands);
        }

        // 5. Scroll edge bars & canvas overlays (TextBoxes, Lasso, Selection)
        let canvas_rect = ui.available_rect_before_wrap();
        if let (
            PageLayout::Infinite {
                width: InfiniteWidth::A4Width,
            },
            Some([sx0, sx1]),
        ) = (vm.layout, vm.scroll_screen_x)
        {
            let painter = ctx
                .layer_painter(egui::LayerId::new(
                    Order::Background,
                    ui.make_persistent_id("scroll_edge_bars"),
                ))
                .with_clip_rect(canvas_rect);
            theme::paint_scroll_edge_bar(&painter, sx0, sx1, canvas_rect.top() + 2.0, true, &pal);
            theme::paint_scroll_edge_bar(
                &painter,
                sx0,
                sx1,
                canvas_rect.bottom() - 2.0,
                false,
                &pal,
            );
        }

        self.draw_canvas_overlays(&ctx, canvas_rect, vm, &pal, &mut commands);

        // 6. Floating popups (Folder picker, Custom ink color, Export, Create, Rename)
        self.draw_popups(&ctx, vm, &pal, &mut commands);
        let popup_state_after = (
            self.folder_popup_open,
            self.custom_color_open,
            self.export_popup_open,
            self.import_popup_open,
            self.create.is_some(),
            self.rename.is_some(),
        );
        if popup_state_after != popup_state_before {
            ctx.request_repaint();
        }

        // 7. Crisp 1px window border when unmaximized
        if !vm.is_maximized {
            let content_rect = ctx.content_rect();
            let border_painter = ctx.layer_painter(egui::LayerId::new(
                Order::Foreground,
                ui.make_persistent_id("window_frame_border"),
            ));
            border_painter.rect_stroke(
                content_rect,
                CornerRadius::ZERO,
                Stroke::new(1.0, pal.border_strong),
                StrokeKind::Inside,
            );
        }

        commands
    }

    fn sync_selection(&mut self, vm: &UiViewModel<'_>) {
        if self.synced_active_page.as_deref() != vm.active_page {
            self.synced_active_page = vm.active_page.map(Path::to_path_buf);
            if let Some(active) = vm.active_page {
                if let Some((nb_path, sec_path)) = find_page_parents(vm.notebooks, active) {
                    self.selected_notebook = Some(nb_path);
                    self.selected_section = Some(sec_path);
                }
            }
        }

        let nb_exists = self
            .selected_notebook
            .as_ref()
            .is_some_and(|p| vm.notebooks.iter().any(|nb| &nb.path == p));
        if !nb_exists {
            self.selected_notebook = vm.notebooks.first().map(|nb| nb.path.clone());
            self.selected_section = None;
        }

        if let Some(nb) = self.active_notebook(vm.notebooks) {
            let sec_exists = self
                .selected_section
                .as_ref()
                .is_some_and(|p| nb.sections.iter().any(|s| &s.path == p));
            if !sec_exists {
                self.selected_section = nb.sections.first().map(|s| s.path.clone());
            }
        } else {
            self.selected_section = None;
        }
    }

    fn active_notebook<'a>(&self, notebooks: &'a [NotebookEntry]) -> Option<&'a NotebookEntry> {
        let sel = self.selected_notebook.as_ref()?;
        notebooks.iter().find(|nb| &nb.path == sel)
    }

    fn active_section<'a>(&self, notebooks: &'a [NotebookEntry]) -> Option<&'a SectionEntry> {
        let nb = self.active_notebook(notebooks)?;
        let sel = self.selected_section.as_ref()?;
        nb.sections.iter().find(|s| &s.path == sel)
    }

    fn draw_custom_titlebar(
        &mut self,
        ui: &mut Ui,
        vm: &UiViewModel<'_>,
        pal: &Palette,
        out: &mut Vec<UiCommand>,
    ) {
        let bar_h = TITLEBAR_HEIGHT;
        let frame = Frame::NONE.fill(pal.titlebar_bg).inner_margin(Margin::ZERO);

        egui::Panel::top("custom_titlebar")
            .frame(frame)
            .exact_size(bar_h)
            .show_separator_line(false)
            .show(ui, |ui| {
                let (row_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), bar_h), Sense::hover());

                ui.painter().line_segment(
                    [
                        Pos2::new(row_rect.left(), row_rect.bottom() - 0.5),
                        Pos2::new(row_rect.right(), row_rect.bottom() - 0.5),
                    ],
                    Stroke::new(1.0, pal.border_subtle),
                );

                // --- Right-aligned window controls + Ordner + Dark Mode toggle ---
                let win_btn_w = 42.0;
                let controls_w = win_btn_w * 3.0;
                let folder_btn_w = 88.0;
                let theme_btn_w = 32.0;
                let right_reserved = controls_w + folder_btn_w + theme_btn_w + 26.0;

                // Close button
                let close_rect = Rect::from_min_size(
                    Pos2::new(row_rect.right() - win_btn_w, row_rect.top()),
                    Vec2::new(win_btn_w, bar_h),
                );
                let close_resp = ui.interact(
                    close_rect,
                    ui.make_persistent_id("win_close"),
                    Sense::click(),
                );
                if close_resp.hovered() {
                    ui.painter()
                        .rect_filled(close_rect, CornerRadius::ZERO, pal.close_hover_bg);
                }
                icons::paint_win_close(
                    ui.painter(),
                    close_rect,
                    if close_resp.hovered() {
                        Color32::WHITE
                    } else {
                        pal.text_primary
                    },
                );
                if close_resp.clicked() {
                    out.push(UiCommand::WindowClose);
                }
                close_resp.on_hover_text("Schließen");

                // Maximize / Restore button
                let max_rect = Rect::from_min_size(
                    Pos2::new(close_rect.left() - win_btn_w, row_rect.top()),
                    Vec2::new(win_btn_w, bar_h),
                );
                let max_resp =
                    ui.interact(max_rect, ui.make_persistent_id("win_max"), Sense::click());
                if max_resp.hovered() {
                    ui.painter()
                        .rect_filled(max_rect, CornerRadius::ZERO, pal.surface_hover);
                }
                if vm.is_maximized {
                    icons::paint_win_restore(ui.painter(), max_rect, pal.text_primary);
                } else {
                    icons::paint_win_maximize(ui.painter(), max_rect, pal.text_primary);
                }
                if max_resp.clicked() {
                    out.push(UiCommand::WindowToggleMaximize);
                }
                max_resp.on_hover_text(if vm.is_maximized {
                    "Wiederherstellen"
                } else {
                    "Maximieren"
                });

                // Minimize button
                let min_rect = Rect::from_min_size(
                    Pos2::new(max_rect.left() - win_btn_w, row_rect.top()),
                    Vec2::new(win_btn_w, bar_h),
                );
                let min_resp =
                    ui.interact(min_rect, ui.make_persistent_id("win_min"), Sense::click());
                if min_resp.hovered() {
                    ui.painter()
                        .rect_filled(min_rect, CornerRadius::ZERO, pal.surface_hover);
                }
                icons::paint_win_minimize(ui.painter(), min_rect, pal.text_primary);
                if min_resp.clicked() {
                    out.push(UiCommand::WindowMinimize);
                }
                min_resp.on_hover_text("Minimieren");

                // Subtle separator before window controls
                let sep_x = min_rect.left() - 6.0;
                ui.painter().line_segment(
                    [
                        Pos2::new(sep_x, row_rect.top() + 9.0),
                        Pos2::new(sep_x, row_rect.bottom() - 9.0),
                    ],
                    Stroke::new(1.0, pal.border_strong),
                );

                // Ordner (Workspace root) button
                let folder_rect = Rect::from_center_size(
                    Pos2::new(sep_x - 6.0 - folder_btn_w * 0.5, row_rect.center().y),
                    Vec2::new(folder_btn_w, 28.0),
                );
                let folder_resp = ui.interact(
                    folder_rect,
                    ui.make_persistent_id("titlebar_folder_btn"),
                    Sense::click(),
                );
                if self.folder_popup_open {
                    ui.painter()
                        .rect_filled(folder_rect, CornerRadius::same(5), pal.accent_soft);
                    ui.painter().rect_stroke(
                        folder_rect,
                        CornerRadius::same(5),
                        Stroke::new(1.0, pal.accent_border),
                        StrokeKind::Inside,
                    );
                } else if folder_resp.hovered() {
                    ui.painter()
                        .rect_filled(folder_rect, CornerRadius::same(5), pal.surface_hover);
                }
                icons::paint_folder_icon(
                    ui.painter(),
                    Rect::from_center_size(
                        Pos2::new(folder_rect.left() + 15.0, folder_rect.center().y),
                        Vec2::splat(18.0),
                    ),
                    pal.text_primary,
                );
                ui.painter().text(
                    Pos2::new(folder_rect.left() + 29.0, folder_rect.center().y),
                    Align2::LEFT_CENTER,
                    "Ordner",
                    FontId::proportional(13.0),
                    pal.text_primary,
                );
                if folder_resp.clicked() {
                    self.folder_popup_open = !self.folder_popup_open;
                }
                folder_resp.on_hover_text(format!(
                    "Notizbuch-Ordner öffnen: {}",
                    vm.workspace_root.display()
                ));

                // Theme toggle button (Sun in Mocha dark mode, Moon in light mode)
                let theme_rect = Rect::from_center_size(
                    Pos2::new(
                        folder_rect.left() - 6.0 - theme_btn_w * 0.5,
                        row_rect.center().y,
                    ),
                    Vec2::new(theme_btn_w, 28.0),
                );
                let theme_resp = ui.interact(
                    theme_rect,
                    ui.make_persistent_id("titlebar_theme_btn"),
                    Sense::click(),
                );
                if theme_resp.hovered() {
                    ui.painter()
                        .rect_filled(theme_rect, CornerRadius::same(5), pal.surface_hover);
                }
                let icon_box = Rect::from_center_size(theme_rect.center(), Vec2::splat(18.0));
                if vm.dark_mode {
                    icons::paint_sun_icon(ui.painter(), icon_box, pal.accent);
                } else {
                    icons::paint_moon_icon(ui.painter(), icon_box, pal.text_secondary);
                }
                if theme_resp.clicked() {
                    out.push(UiCommand::ToggleDarkMode);
                }
                theme_resp.on_hover_text(if vm.dark_mode {
                    "Heller Modus"
                } else {
                    "Dark Mode (Mocha)"
                });

                // --- Left: Brand Emblem + "DrawRust" (draggable) ---
                let brand_rect = Rect::from_min_max(
                    row_rect.min,
                    Pos2::new(row_rect.left() + 118.0, row_rect.bottom()),
                );
                let brand_resp = ui.interact(
                    brand_rect,
                    ui.make_persistent_id("titlebar_brand_drag"),
                    Sense::click_and_drag(),
                );
                icons::paint_book_emblem(
                    ui.painter(),
                    Rect::from_center_size(
                        Pos2::new(row_rect.left() + 21.0, row_rect.center().y),
                        Vec2::splat(20.0),
                    ),
                    pal.accent,
                );
                ui.painter().text(
                    Pos2::new(row_rect.left() + 38.0, row_rect.center().y),
                    Align2::LEFT_CENTER,
                    "DrawRust",
                    FontId::proportional(14.5),
                    pal.text_primary,
                );
                if brand_resp.double_clicked() {
                    out.push(UiCommand::WindowToggleMaximize);
                } else if brand_resp.drag_started_by(PointerButton::Primary) {
                    out.push(UiCommand::WindowDrag);
                }

                // --- Notebook Tabs integrated right into the titlebar ---
                let mut x = brand_rect.right() + 6.0;
                let max_tabs_x = row_rect.right() - right_reserved - 44.0;
                let tab_top = row_rect.top() + 5.0;
                let tab_bottom = row_rect.bottom();

                let tab_radius = CornerRadius {
                    nw: 6,
                    ne: 6,
                    sw: 0,
                    se: 0,
                };

                for nb in vm.notebooks {
                    let is_active = self.selected_notebook.as_deref() == Some(nb.path.as_path());
                    let label = truncate_label(&nb.name, 18);
                    let text_w = (label.chars().count() as f32 * 7.4).clamp(40.0, 144.0);
                    let tab_w = text_w + 28.0;
                    if x + tab_w > max_tabs_x {
                        break;
                    }

                    let tab_rect = Rect::from_min_max(
                        Pos2::new(x, if is_active { tab_top } else { tab_top + 2.0 }),
                        Pos2::new(x + tab_w, tab_bottom),
                    );
                    let resp = ui.interact(
                        tab_rect,
                        ui.make_persistent_id(("nb_tab", &nb.path)),
                        Sense::click(),
                    );

                    if is_active {
                        ui.painter()
                            .rect_filled(tab_rect, tab_radius, pal.toolbar_bg);
                        ui.painter().rect_filled(
                            Rect::from_min_max(
                                Pos2::new(tab_rect.left() + 8.0, tab_rect.top()),
                                Pos2::new(tab_rect.right() - 8.0, tab_rect.top() + 2.0),
                            ),
                            CornerRadius::same(1),
                            pal.accent,
                        );
                        let s = Stroke::new(1.0, pal.border_subtle);
                        ui.painter().line_segment(
                            [
                                Pos2::new(tab_rect.left() + 0.5, tab_rect.bottom()),
                                Pos2::new(tab_rect.left() + 0.5, tab_rect.top() + 5.0),
                            ],
                            s,
                        );
                        ui.painter().line_segment(
                            [
                                Pos2::new(tab_rect.left() + 5.0, tab_rect.top() + 0.5),
                                Pos2::new(tab_rect.right() - 5.0, tab_rect.top() + 0.5),
                            ],
                            s,
                        );
                        ui.painter().line_segment(
                            [
                                Pos2::new(tab_rect.right() - 0.5, tab_rect.top() + 5.0),
                                Pos2::new(tab_rect.right() - 0.5, tab_rect.bottom()),
                            ],
                            s,
                        );
                    } else if resp.hovered() {
                        ui.painter()
                            .rect_filled(tab_rect, tab_radius, pal.surface_hover);
                    }

                    ui.painter().text(
                        tab_rect.center() + Vec2::new(0.0, 0.5),
                        Align2::CENTER_CENTER,
                        &label,
                        FontId::proportional(13.0),
                        if is_active {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        },
                    );

                    if resp.clicked() {
                        self.selected_notebook = Some(nb.path.clone());
                        let first_sec = nb.sections.first();
                        self.selected_section = first_sec.map(|s| s.path.clone());
                        if let Some(first_page) = first_sec.and_then(|s| s.pages.first()) {
                            out.push(UiCommand::SelectPage(first_page.path.clone()));
                        }
                    }

                    resp.context_menu(|ui| {
                        if ui.button("+ Abschnitt").clicked() {
                            self.create = Some(CreateState::new(
                                CreateTarget::Section(nb.path.clone()),
                                vm.layout,
                            ));
                            self.rename = None;
                            self.dialog_focused = false;
                            ui.close();
                        }
                        if ui.button("Umbenennen").clicked() {
                            self.rename = Some(RenameState {
                                kind: RenameKind::Notebook,
                                path: nb.path.clone(),
                                buffer: nb.name.clone(),
                            });
                            self.create = None;
                            self.dialog_focused = false;
                            ui.close();
                        }
                        if ui.button("Löschen").clicked() {
                            out.push(UiCommand::DeleteNotebook(nb.path.clone()));
                            ui.close();
                        }
                    });

                    resp.on_hover_text(format!(
                        "Notizbuch: {} (Rechtsklick für Optionen)",
                        nb.name
                    ));

                    x += tab_w + 3.0;
                }

                // "+" button to add a new Notebook
                let plus_rect = Rect::from_center_size(
                    Pos2::new(x + 15.0, row_rect.center().y + 1.0),
                    Vec2::splat(28.0),
                );
                let plus_resp = ui.interact(
                    plus_rect,
                    ui.make_persistent_id("nb_tab_add"),
                    Sense::click(),
                );
                if plus_resp.hovered() {
                    ui.painter()
                        .rect_filled(plus_rect, CornerRadius::same(5), pal.surface_hover);
                }
                icons::paint_plus_icon(
                    ui.painter(),
                    plus_rect,
                    if plus_resp.hovered() {
                        pal.text_primary
                    } else {
                        pal.text_secondary
                    },
                );
                if plus_resp.clicked() {
                    self.create = Some(CreateState::new(CreateTarget::Notebook, vm.layout));
                    self.rename = None;
                    self.dialog_focused = false;
                }
                plus_resp.on_hover_text("Neues Notizbuch erstellen");

                // --- Flexible middle drag strip ---
                let drag_left = plus_rect.right() + 4.0;
                let drag_right = theme_rect.left() - 6.0;
                if drag_right > drag_left {
                    let drag_rect = Rect::from_min_max(
                        Pos2::new(drag_left, row_rect.top()),
                        Pos2::new(drag_right, row_rect.bottom()),
                    );
                    let drag_resp = ui.interact(
                        drag_rect,
                        ui.make_persistent_id("titlebar_drag_strip"),
                        Sense::click_and_drag(),
                    );
                    if drag_resp.double_clicked() {
                        out.push(UiCommand::WindowToggleMaximize);
                    } else if drag_resp.drag_started_by(PointerButton::Primary) {
                        out.push(UiCommand::WindowDrag);
                    }
                }
            });
    }

    fn draw_toolbar(
        &mut self,
        ui: &mut Ui,
        vm: &UiViewModel<'_>,
        pal: &Palette,
        out: &mut Vec<UiCommand>,
    ) {
        let bar_h = TOOLBAR_HEIGHT;
        let frame = Frame::NONE.fill(pal.toolbar_bg).inner_margin(Margin::ZERO);

        egui::Panel::top("main_toolbar")
            .frame(frame)
            .exact_size(bar_h)
            .show_separator_line(false)
            .show(ui, |ui| {
                let (bar_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), bar_h), Sense::hover());

                ui.painter().line_segment(
                    [
                        Pos2::new(bar_rect.left(), bar_rect.bottom() - 0.5),
                        Pos2::new(bar_rect.right(), bar_rect.bottom() - 0.5),
                    ],
                    Stroke::new(1.0, pal.border_subtle),
                );

                let inner = bar_rect.shrink2(Vec2::new(10.0, 6.0));
                let mut child_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                child_ui.spacing_mut().item_spacing.x = 4.0;

                // 1. Sidebar toggle
                let sb_resp = draw_icon_button(
                    &mut child_ui,
                    vm.sidebar_open,
                    true,
                    32.0,
                    pal,
                    icons::paint_sidebar_icon,
                );
                if sb_resp.clicked() {
                    out.push(UiCommand::ToggleSidebar);
                }
                sb_resp.on_hover_text("Seitenleiste ein-/ausklappen");

                paint_divider(&mut child_ui, pal);

                // 2. Primary tools
                type IconPainter = fn(&egui::Painter, Rect, Color32);
                let shape_active = matches!(vm.active_tool, ActiveTool::Shape(_));
                if let ActiveTool::Shape(k) = vm.active_tool {
                    self.last_shape_kind = k;
                }
                let tools: [(&str, &str, bool, ActiveTool, IconPainter); 7] = [
                    (
                        "Stift",
                        "Stift (Taste 1)",
                        vm.active_tool == ActiveTool::Pen,
                        ActiveTool::Pen,
                        icons::paint_pen_icon,
                    ),
                    (
                        "Marker",
                        "Textmarker (Taste H)",
                        vm.active_tool == ActiveTool::Highlighter,
                        ActiveTool::Highlighter,
                        icons::paint_highlighter_icon,
                    ),
                    (
                        "Radierer",
                        "Radierer (Taste 2)",
                        vm.active_tool == ActiveTool::Eraser,
                        ActiveTool::Eraser,
                        icons::paint_eraser_icon,
                    ),
                    (
                        "Form",
                        "Formen: Linie, Pfeil, Rechteck, Kreis, Achsen (Taste F)",
                        shape_active,
                        ActiveTool::Shape(self.last_shape_kind),
                        |p, r, c| icons::paint_shape_icon(p, r, ShapeKind::Rectangle, c),
                    ),
                    (
                        "Lasso",
                        "Lasso-Auswahl (Taste L)",
                        vm.active_tool == ActiveTool::Lasso,
                        ActiveTool::Lasso,
                        icons::paint_lasso_icon,
                    ),
                    (
                        "Text",
                        "Textfeld (Taste T)",
                        vm.active_tool == ActiveTool::Text,
                        ActiveTool::Text,
                        icons::paint_text_icon,
                    ),
                    (
                        "Pan",
                        "Verschieben / Pan (Taste 3 oder Space)",
                        vm.active_tool == ActiveTool::Pan,
                        ActiveTool::Pan,
                        icons::paint_pan_icon,
                    ),
                ];
                for (label, tip, active, tool, icon_fn) in tools {
                    let resp = draw_tool_button(&mut child_ui, label, active, pal, icon_fn);
                    if resp.clicked() {
                        out.push(UiCommand::SetTool(tool));
                    }
                    resp.on_hover_text(tip);
                }

                paint_divider(&mut child_ui, pal);

                // 3. Undo / Redo
                let undo_resp = draw_icon_button(
                    &mut child_ui,
                    false,
                    vm.can_undo,
                    30.0,
                    pal,
                    icons::paint_undo_icon,
                );
                if vm.can_undo && undo_resp.clicked() {
                    out.push(UiCommand::Undo);
                }
                undo_resp.on_hover_text("Rückgängig (Taste 4 / Ctrl+Z)");

                let redo_resp = draw_icon_button(
                    &mut child_ui,
                    false,
                    vm.can_redo,
                    30.0,
                    pal,
                    icons::paint_redo_icon,
                );
                if vm.can_redo && redo_resp.clicked() {
                    out.push(UiCommand::Redo);
                }
                redo_resp.on_hover_text("Wiederholen (Taste 5 / Ctrl+Y)");

                paint_divider(&mut child_ui, pal);

                // 4. Contextual tool controls
                match vm.active_tool {
                    ActiveTool::Highlighter => {
                        let mut matched_swatch = false;
                        for (idx, &swatch) in HIGHLIGHTER_SWATCHES.iter().enumerate() {
                            let selected = colors_close(vm.highlighter_color, swatch);
                            if selected {
                                matched_swatch = true;
                            }
                            let (rect, resp) =
                                child_ui.allocate_exact_size(Vec2::splat(23.0), Sense::click());
                            let center = rect.center();
                            if selected {
                                child_ui.painter().circle_stroke(
                                    center,
                                    10.5,
                                    Stroke::new(2.0, pal.accent),
                                );
                            } else if resp.hovered() {
                                child_ui.painter().circle_stroke(
                                    center,
                                    10.5,
                                    Stroke::new(1.2, pal.border_strong),
                                );
                            }
                            let solid = [swatch[0], swatch[1], swatch[2], 0.9];
                            child_ui
                                .painter()
                                .circle_filled(center, 8.0, rgba_to_color32(solid));
                            if resp.clicked() {
                                out.push(UiCommand::SetHighlighterColor(swatch));
                            }
                            resp.on_hover_text(highlighter_name(idx));
                        }

                        draw_custom_color_circle(
                            &mut child_ui,
                            !matched_swatch || self.custom_color_open,
                            vm.highlighter_color,
                            pal,
                            &mut self.custom_color_open,
                        );

                        let mut w = vm.highlighter_width;
                        if child_ui
                            .add_sized(
                                [74.0, 24.0],
                                egui::Slider::new(&mut w, 8.0..=48.0).show_value(false),
                            )
                            .on_hover_text("Textmarker-Breite anpassen")
                            .changed()
                        {
                            out.push(UiCommand::SetHighlighterWidth(w));
                        }
                        child_ui.label(
                            RichText::new(format!("{:.0} px", vm.highlighter_width))
                                .size(12.5)
                                .color(pal.text_secondary),
                        );
                    }
                    ActiveTool::Eraser => {
                        let (dot_rect, _) =
                            child_ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                        let r = (vm.eraser_radius * 0.25).clamp(2.5, 8.0);
                        child_ui.painter().circle_stroke(
                            dot_rect.center(),
                            r,
                            Stroke::new(1.4, pal.text_secondary),
                        );
                        let mut rad = vm.eraser_radius;
                        if child_ui
                            .add_sized(
                                [88.0, 24.0],
                                egui::Slider::new(&mut rad, 6.0..=48.0).show_value(false),
                            )
                            .on_hover_text("Radierer-Größe anpassen")
                            .changed()
                        {
                            out.push(UiCommand::SetEraserRadius(rad));
                        }
                        child_ui.label(
                            RichText::new(format!("{:.0} px", vm.eraser_radius))
                                .size(12.5)
                                .color(pal.text_secondary),
                        );
                    }
                    ActiveTool::Lasso => {
                        if vm.has_selection {
                            let copy_r = draw_tool_button(
                                &mut child_ui,
                                "Kopieren",
                                false,
                                pal,
                                icons::paint_copy_icon,
                            );
                            if copy_r.clicked() {
                                out.push(UiCommand::CopySelection);
                            }
                            let dup_r = draw_tool_button(
                                &mut child_ui,
                                "Duplizieren",
                                false,
                                pal,
                                icons::paint_plus_icon,
                            );
                            if dup_r.clicked() {
                                out.push(UiCommand::DuplicateSelection);
                            }
                            let del_r = draw_tool_button(
                                &mut child_ui,
                                "Löschen",
                                false,
                                pal,
                                icons::paint_trash_icon,
                            );
                            if del_r.clicked() {
                                out.push(UiCommand::DeleteSelection);
                            }
                        } else {
                            child_ui.label(
                                RichText::new("Kreise Striche oder Text zum Auswählen ein")
                                    .size(12.5)
                                    .color(pal.text_secondary),
                            );
                        }
                    }
                    tool => {
                        if let ActiveTool::Shape(current_kind) = tool {
                            for kind in ShapeKind::ALL {
                                let active = kind == current_kind;
                                let resp = draw_icon_button(
                                    &mut child_ui,
                                    active,
                                    true,
                                    30.0,
                                    pal,
                                    |p, r, c| icons::paint_shape_icon(p, r, kind, c),
                                );
                                if resp.clicked() {
                                    self.last_shape_kind = kind;
                                    out.push(UiCommand::SetTool(ActiveTool::Shape(kind)));
                                }
                                resp.on_hover_text(format!("{} (Shift = Einrasten)", kind.label()));
                            }
                            paint_divider(&mut child_ui, pal);
                        }

                        let mut matched_swatch = false;
                        for (idx, &swatch) in COLOR_SWATCHES.iter().enumerate() {
                            let selected = colors_close(vm.pen_color, swatch);
                            if selected {
                                matched_swatch = true;
                            }
                            let (rect, resp) =
                                child_ui.allocate_exact_size(Vec2::splat(23.0), Sense::click());
                            let center = rect.center();
                            if selected {
                                child_ui.painter().circle_stroke(
                                    center,
                                    10.5,
                                    Stroke::new(2.0, pal.accent),
                                );
                            } else if resp.hovered() {
                                child_ui.painter().circle_stroke(
                                    center,
                                    10.5,
                                    Stroke::new(1.2, pal.border_strong),
                                );
                            }
                            child_ui
                                .painter()
                                .circle_filled(center, 8.0, rgba_to_color32(swatch));
                            if resp.clicked() {
                                out.push(UiCommand::SetPenColor(swatch));
                            }
                            resp.on_hover_text(swatch_name(idx));
                        }

                        draw_custom_color_circle(
                            &mut child_ui,
                            !matched_swatch || self.custom_color_open,
                            vm.pen_color,
                            pal,
                            &mut self.custom_color_open,
                        );

                        if matches!(tool, ActiveTool::Text) {
                            let mut selected_font = vm.text_font;
                            egui::ComboBox::from_id_salt("text_font_selector")
                                .width(132.0)
                                .selected_text(selected_font.label())
                                .show_ui(&mut child_ui, |ui| {
                                    for font in TextFont::ALL {
                                        let label = RichText::new(font.label())
                                            .font(theme::text_font_id(font, 13.5));
                                        if ui
                                            .selectable_value(&mut selected_font, font, label)
                                            .changed()
                                        {
                                            out.push(UiCommand::SetTextFont(font));
                                        }
                                    }
                                });
                            paint_divider(&mut child_ui, pal);

                            let mut fs = vm.text_font_size;
                            if child_ui
                                .add_sized(
                                    [74.0, 24.0],
                                    egui::Slider::new(&mut fs, 10.0..=48.0).show_value(false),
                                )
                                .on_hover_text("Schriftgröße anpassen")
                                .changed()
                            {
                                out.push(UiCommand::SetTextFontSize(fs));
                            }
                            child_ui.label(
                                RichText::new(format!("{:.0} pt", vm.text_font_size))
                                    .size(12.5)
                                    .color(pal.text_secondary),
                            );
                        } else {
                            let (dot_rect, _) =
                                child_ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                            let dot_r = (vm.pen_width * 0.36).clamp(1.5, 6.8);
                            child_ui.painter().circle_filled(
                                dot_rect.center(),
                                dot_r,
                                rgba_to_color32(vm.pen_color),
                            );

                            let mut width = vm.pen_width;
                            if child_ui
                                .add_sized(
                                    [74.0, 24.0],
                                    egui::Slider::new(&mut width, 1.0..=24.0).show_value(false),
                                )
                                .on_hover_text("Strichbreite anpassen")
                                .changed()
                            {
                                out.push(UiCommand::SetPenWidth(width));
                            }
                            child_ui.label(
                                RichText::new(format!("{:.1}", vm.pen_width))
                                    .size(12.5)
                                    .color(pal.text_secondary),
                            );

                            if matches!(tool, ActiveTool::Pen) {
                                let sm_resp = draw_icon_button(
                                    &mut child_ui,
                                    vm.smoothing_enabled,
                                    true,
                                    30.0,
                                    pal,
                                    icons::paint_smooth_icon,
                                );
                                if sm_resp.clicked() {
                                    out.push(UiCommand::SetSmoothing(!vm.smoothing_enabled));
                                }
                                sm_resp.on_hover_text(if vm.smoothing_enabled {
                                    "Strich-Glättung: An (für ruhigere Kurven)"
                                } else {
                                    "Strich-Glättung: Aus"
                                });

                                let scr_resp = draw_icon_button(
                                    &mut child_ui,
                                    vm.scribble_to_erase,
                                    true,
                                    30.0,
                                    pal,
                                    icons::paint_scribble_erase_icon,
                                );
                                if scr_resp.clicked() {
                                    out.push(UiCommand::SetScribbleToErase(!vm.scribble_to_erase));
                                }
                                scr_resp.on_hover_text(if vm.scribble_to_erase {
                                    "Durchstreichen zum Löschen: An (schnell hin & her streichen)"
                                } else {
                                    "Durchstreichen zum Löschen: Aus"
                                });
                            }
                        }
                    }
                }

                // 5. Right-aligned Background pattern buttons + Export button
                child_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;

                    let exp_resp = draw_tool_button(
                        ui,
                        "Export",
                        self.export_popup_open,
                        pal,
                        icons::paint_export_icon,
                    );
                    if exp_resp.clicked() {
                        self.export_popup_open = !self.export_popup_open;
                    }
                    exp_resp.on_hover_text("Seite als PDF oder PNG exportieren");

                    let imp_resp = draw_tool_button(
                        ui,
                        "Import",
                        self.import_popup_open,
                        pal,
                        icons::paint_import_icon,
                    );
                    if imp_resp.clicked() {
                        self.import_popup_open = !self.import_popup_open;
                    }
                    imp_resp.on_hover_text(
                        "Excalidraw-Zeichnung (.excalidraw / .md / .json) importieren",
                    );

                    paint_divider(ui, pal);

                    for (style, label) in [
                        (BackgroundStyle::Dots, "Punkte"),
                        (BackgroundStyle::Lined, "Liniert"),
                        (BackgroundStyle::Grid, "Kariert"),
                        (BackgroundStyle::Blank, "Blanko"),
                    ] {
                        let active = vm.background == style;
                        let resp = draw_icon_button(ui, active, true, 30.0, pal, |p, r, c| {
                            icons::paint_pattern_icon(p, r, style, c)
                        });
                        if resp.clicked() && !active {
                            out.push(UiCommand::SetBackground(style));
                        }
                        resp.on_hover_text(format!("Hintergrund: {label}"));
                    }
                });
            });
    }

    fn draw_sidebar(
        &mut self,
        ui: &mut Ui,
        vm: &UiViewModel<'_>,
        pal: &Palette,
        out: &mut Vec<UiCommand>,
    ) {
        let frame = Frame::NONE
            .fill(pal.sidebar_bg)
            .inner_margin(Margin::symmetric(10, 10));

        egui::Panel::left("workspace_sidebar")
            .resizable(true)
            .default_size(SIDEBAR_DEFAULT_WIDTH)
            .min_size(190.0)
            .max_size(360.0)
            .frame(frame)
            .show_separator_line(false)
            .show(ui, |ui| {
                let panel_rect = ui.max_rect();
                ui.painter().line_segment(
                    [
                        Pos2::new(panel_rect.right() + 9.5, panel_rect.top() - 10.0),
                        Pos2::new(panel_rect.right() + 9.5, panel_rect.bottom() + 10.0),
                    ],
                    Stroke::new(1.0, pal.border_subtle),
                );

                let active_nb = self.active_notebook(vm.notebooks).cloned();
                let active_sec = self.active_section(vm.notebooks).cloned();

                // --- ABSCHNITTE ---
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("ABSCHNITTE")
                            .strong()
                            .size(11.5)
                            .color(pal.text_secondary),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(nb) = &active_nb {
                            let add_resp = draw_mini_icon_btn(
                                ui,
                                icons::paint_plus_icon,
                                pal.text_secondary,
                                pal,
                            );
                            if add_resp.clicked() {
                                self.create = Some(CreateState::new(
                                    CreateTarget::Section(nb.path.clone()),
                                    vm.layout,
                                ));
                                self.rename = None;
                                self.dialog_focused = false;
                            }
                            add_resp.on_hover_text("Neuer Abschnitt");
                        }
                    });
                });
                ui.add_space(4.0);

                if let Some(nb) = &active_nb {
                    let sec_list_h = (ui.available_height() * 0.36).clamp(72.0, 220.0);
                    egui::ScrollArea::vertical()
                        .id_salt("sections_scroll")
                        .max_height(sec_list_h)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            for (idx, sec) in nb.sections.iter().enumerate() {
                                let is_active =
                                    self.selected_section.as_deref() == Some(sec.path.as_path());
                                let color = pal.bookmark_colors[idx % pal.bookmark_colors.len()];
                                let row_w = ui.available_width();
                                let (rect, resp) =
                                    ui.allocate_exact_size(Vec2::new(row_w, 32.0), Sense::click());
                                let hovered = ui.rect_contains_pointer(rect);

                                if is_active {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(5),
                                        pal.accent_soft,
                                    );
                                } else if hovered {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(5),
                                        pal.surface_hover,
                                    );
                                }

                                let bar_rect = Rect::from_min_size(
                                    Pos2::new(rect.left() + 3.0, rect.top() + 5.0),
                                    Vec2::new(4.0, rect.height() - 10.0),
                                );
                                ui.painter()
                                    .rect_filled(bar_rect, CornerRadius::same(2), color);

                                let max_chars = if hovered { 15 } else { 22 };
                                ui.painter().text(
                                    Pos2::new(rect.left() + 13.0, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    truncate_label(&sec.name, max_chars),
                                    FontId::proportional(13.5),
                                    if is_active {
                                        pal.text_primary
                                    } else {
                                        pal.text_secondary
                                    },
                                );

                                if hovered {
                                    let del_rect = Rect::from_center_size(
                                        Pos2::new(rect.right() - 13.0, rect.center().y),
                                        Vec2::splat(20.0),
                                    );
                                    let ren_rect = Rect::from_center_size(
                                        Pos2::new(rect.right() - 35.0, rect.center().y),
                                        Vec2::splat(20.0),
                                    );
                                    let del_r = ui.interact(
                                        del_rect,
                                        ui.make_persistent_id(("sec_del", &sec.path)),
                                        Sense::click(),
                                    );
                                    let ren_r = ui.interact(
                                        ren_rect,
                                        ui.make_persistent_id(("sec_ren", &sec.path)),
                                        Sense::click(),
                                    );
                                    icons::paint_pencil_icon(
                                        ui.painter(),
                                        ren_rect,
                                        if ren_r.hovered() {
                                            pal.text_primary
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    icons::paint_trash_icon(
                                        ui.painter(),
                                        del_rect,
                                        if del_r.hovered() {
                                            pal.status_err
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    if ren_r.clicked() {
                                        self.rename = Some(RenameState {
                                            kind: RenameKind::Section,
                                            path: sec.path.clone(),
                                            buffer: sec.name.clone(),
                                        });
                                        self.create = None;
                                        self.dialog_focused = false;
                                    } else if del_r.clicked() {
                                        out.push(UiCommand::DeleteSection(sec.path.clone()));
                                    }
                                    ren_r.on_hover_text("Umbenennen");
                                    del_r.on_hover_text("Abschnitt löschen");
                                }

                                if resp.clicked() && !is_active {
                                    self.selected_section = Some(sec.path.clone());
                                    if let Some(first_page) = sec.pages.first() {
                                        out.push(UiCommand::SelectPage(first_page.path.clone()));
                                    }
                                }
                                resp.context_menu(|ui| {
                                    if ui.button("+ Seite").clicked() {
                                        self.create = Some(CreateState::new(
                                            CreateTarget::Page(sec.path.clone()),
                                            vm.layout,
                                        ));
                                        self.rename = None;
                                        self.dialog_focused = false;
                                        ui.close();
                                    }
                                    if ui.button("Umbenennen").clicked() {
                                        self.rename = Some(RenameState {
                                            kind: RenameKind::Section,
                                            path: sec.path.clone(),
                                            buffer: sec.name.clone(),
                                        });
                                        self.create = None;
                                        self.dialog_focused = false;
                                        ui.close();
                                    }
                                    if ui.button("Löschen").clicked() {
                                        out.push(UiCommand::DeleteSection(sec.path.clone()));
                                        ui.close();
                                    }
                                });
                            }
                        });
                } else {
                    ui.label(
                        RichText::new("Kein Notizbuch")
                            .italics()
                            .size(12.0)
                            .color(pal.text_secondary),
                    );
                }

                ui.add_space(10.0);
                let (div_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                ui.painter().line_segment(
                    [
                        Pos2::new(div_rect.left(), div_rect.center().y),
                        Pos2::new(div_rect.right(), div_rect.center().y),
                    ],
                    Stroke::new(1.0, pal.border_subtle),
                );
                ui.add_space(10.0);

                // --- SEITEN ---
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("SEITEN")
                            .strong()
                            .size(11.5)
                            .color(pal.text_secondary),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(sec) = &active_sec {
                            let add_resp = draw_mini_icon_btn(
                                ui,
                                icons::paint_plus_icon,
                                pal.text_secondary,
                                pal,
                            );
                            if add_resp.clicked() {
                                self.create = Some(CreateState::new(
                                    CreateTarget::Page(sec.path.clone()),
                                    vm.layout,
                                ));
                                self.rename = None;
                                self.dialog_focused = false;
                            }
                            add_resp.on_hover_text("Neue Seite");
                        }
                    });
                });
                ui.add_space(4.0);

                let page_list_h = (ui.available_height() - 48.0).max(60.0);
                egui::ScrollArea::vertical()
                    .id_salt("pages_scroll")
                    .max_height(page_list_h)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        if let Some(sec) = &active_sec {
                            for page in &sec.pages {
                                let is_active = vm.active_page.is_some_and(|ap| ap == page.path);
                                let row_w = ui.available_width();
                                let (rect, resp) =
                                    ui.allocate_exact_size(Vec2::new(row_w, 32.0), Sense::click());
                                let hovered = ui.rect_contains_pointer(rect);

                                if is_active {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(5),
                                        pal.accent_soft,
                                    );
                                    ui.painter().rect_stroke(
                                        rect,
                                        CornerRadius::same(5),
                                        Stroke::new(1.0, pal.accent_border),
                                        StrokeKind::Inside,
                                    );
                                } else if hovered {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(5),
                                        pal.surface_hover,
                                    );
                                }

                                let max_chars = if hovered { 16 } else { 23 };
                                ui.painter().text(
                                    Pos2::new(rect.left() + 10.0, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    truncate_label(&page.name, max_chars),
                                    FontId::proportional(13.5),
                                    pal.text_primary,
                                );

                                if hovered {
                                    let del_rect = Rect::from_center_size(
                                        Pos2::new(rect.right() - 13.0, rect.center().y),
                                        Vec2::splat(20.0),
                                    );
                                    let ren_rect = Rect::from_center_size(
                                        Pos2::new(rect.right() - 35.0, rect.center().y),
                                        Vec2::splat(20.0),
                                    );
                                    let del_r = ui.interact(
                                        del_rect,
                                        ui.make_persistent_id(("pg_del", &page.path)),
                                        Sense::click(),
                                    );
                                    let ren_r = ui.interact(
                                        ren_rect,
                                        ui.make_persistent_id(("pg_ren", &page.path)),
                                        Sense::click(),
                                    );
                                    icons::paint_pencil_icon(
                                        ui.painter(),
                                        ren_rect,
                                        if ren_r.hovered() {
                                            pal.text_primary
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    icons::paint_trash_icon(
                                        ui.painter(),
                                        del_rect,
                                        if del_r.hovered() {
                                            pal.status_err
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    if ren_r.clicked() {
                                        self.rename = Some(RenameState {
                                            kind: RenameKind::Page,
                                            path: page.path.clone(),
                                            buffer: page.name.clone(),
                                        });
                                        self.create = None;
                                        self.dialog_focused = false;
                                    } else if del_r.clicked() {
                                        out.push(UiCommand::DeletePage(page.path.clone()));
                                    }
                                    ren_r.on_hover_text("Umbenennen");
                                    del_r.on_hover_text("Seite löschen");
                                }

                                if resp.clicked() && !is_active {
                                    out.push(UiCommand::SelectPage(page.path.clone()));
                                }
                                resp.context_menu(|ui| {
                                    if ui.button("Umbenennen").clicked() {
                                        self.rename = Some(RenameState {
                                            kind: RenameKind::Page,
                                            path: page.path.clone(),
                                            buffer: page.name.clone(),
                                        });
                                        self.create = None;
                                        self.dialog_focused = false;
                                        ui.close();
                                    }
                                    if ui.button("Löschen").clicked() {
                                        out.push(UiCommand::DeletePage(page.path.clone()));
                                        ui.close();
                                    }
                                });
                            }

                            ui.add_space(4.0);
                            let (add_rect, add_resp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 30.0),
                                Sense::click(),
                            );
                            if add_resp.hovered() {
                                ui.painter().rect_filled(
                                    add_rect,
                                    CornerRadius::same(5),
                                    pal.surface_hover,
                                );
                            }
                            ui.painter().text(
                                Pos2::new(add_rect.left() + 10.0, add_rect.center().y),
                                Align2::LEFT_CENTER,
                                "+ Neue Seite",
                                FontId::proportional(13.0),
                                pal.text_secondary,
                            );
                            if add_resp.clicked() {
                                self.create = Some(CreateState::new(
                                    CreateTarget::Page(sec.path.clone()),
                                    vm.layout,
                                ));
                                self.rename = None;
                                self.dialog_focused = false;
                            }
                        } else {
                            ui.label(
                                RichText::new("Kein Abschnitt ausgewählt")
                                    .italics()
                                    .size(12.0)
                                    .color(pal.text_secondary),
                            );
                        }
                    });

                // Bottom utility footer inside sidebar
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    let clear_enabled =
                        vm.stroke_count > 0 || !vm.text_boxes.is_empty() || vm.image_count > 0;
                    let (btn_rect, btn_resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), 34.0),
                        if clear_enabled {
                            Sense::click()
                        } else {
                            Sense::hover()
                        },
                    );
                    if clear_enabled && btn_resp.hovered() {
                        ui.painter().rect_filled(
                            btn_rect,
                            CornerRadius::same(5),
                            pal.surface_hover,
                        );
                    }
                    ui.painter().rect_stroke(
                        btn_rect,
                        CornerRadius::same(5),
                        Stroke::new(1.0, pal.border_subtle),
                        StrokeKind::Inside,
                    );
                    let fg = if clear_enabled {
                        if btn_resp.hovered() {
                            pal.status_err
                        } else {
                            pal.text_primary
                        }
                    } else {
                        pal.text_secondary
                    };
                    icons::paint_trash_icon(
                        ui.painter(),
                        Rect::from_center_size(
                            Pos2::new(btn_rect.left() + 17.0, btn_rect.center().y),
                            Vec2::splat(18.0),
                        ),
                        fg,
                    );
                    ui.painter().text(
                        Pos2::new(btn_rect.left() + 33.0, btn_rect.center().y),
                        Align2::LEFT_CENTER,
                        "Seite leeren",
                        FontId::proportional(13.0),
                        fg,
                    );
                    if clear_enabled && btn_resp.clicked() {
                        out.push(UiCommand::Clear);
                    }
                });
            });
    }

    fn draw_bottom_bar(
        &self,
        ui: &mut Ui,
        vm: &UiViewModel<'_>,
        pal: &Palette,
        out: &mut Vec<UiCommand>,
    ) {
        let bar_h = STATUSBAR_HEIGHT;
        let frame = Frame::NONE
            .fill(pal.statusbar_bg)
            .inner_margin(Margin::ZERO);

        egui::Panel::bottom("status_bar")
            .frame(frame)
            .exact_size(bar_h)
            .show_separator_line(false)
            .show(ui, |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), bar_h), Sense::hover());
                ui.painter().line_segment(
                    [
                        Pos2::new(rect.left(), rect.top() + 0.5),
                        Pos2::new(rect.right(), rect.top() + 0.5),
                    ],
                    Stroke::new(1.0, pal.border_subtle),
                );

                let inner = rect.shrink2(Vec2::new(10.0, 2.0));
                let mut bar_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                bar_ui.spacing_mut().item_spacing.x = 6.0;

                if bar_ui
                    .add(
                        egui::Button::new(RichText::new("−").size(13.0).color(pal.text_primary))
                            .frame(false),
                    )
                    .on_hover_text("Herauszoomen (Taste 6)")
                    .clicked()
                {
                    out.push(UiCommand::ZoomOut);
                }
                if bar_ui
                    .add(
                        egui::Button::new(
                            RichText::new(format!("{:.0}%", vm.zoom * 100.0))
                                .size(12.5)
                                .color(pal.text_primary),
                        )
                        .frame(false),
                    )
                    .on_hover_text("Zoom zurücksetzen (Taste 0)")
                    .clicked()
                {
                    out.push(UiCommand::ResetZoom);
                }
                if bar_ui
                    .add(
                        egui::Button::new(RichText::new("+").size(13.0).color(pal.text_primary))
                            .frame(false),
                    )
                    .on_hover_text("Hineinzoomen (Taste 7)")
                    .clicked()
                {
                    out.push(UiCommand::ZoomIn);
                }

                bar_ui.label(RichText::new("·").color(pal.border_strong));

                let tablet_label = if !vm.tablet_connected {
                    "Wacom: Maus"
                } else if vm.tablet_hw_eraser {
                    "Wacom: Radierer"
                } else if vm.tablet_in_proximity {
                    "Wacom: Aktiv"
                } else {
                    "Wacom: Bereit"
                };
                bar_ui
                    .label(
                        RichText::new(tablet_label)
                            .size(12.5)
                            .color(pal.text_secondary),
                    )
                    .on_hover_text(format!("Aktiver Modus: {}", vm.effective_mode));

                let (gauge_rect, _) =
                    bar_ui.allocate_exact_size(Vec2::new(48.0, 7.0), Sense::hover());
                bar_ui
                    .painter()
                    .rect_filled(gauge_rect, CornerRadius::same(3), pal.border_subtle);
                let fill_w = gauge_rect.width() * vm.tablet_pressure.clamp(0.0, 1.0);
                if fill_w > 1.0 {
                    bar_ui.painter().rect_filled(
                        Rect::from_min_size(gauge_rect.min, Vec2::new(fill_w, gauge_rect.height())),
                        CornerRadius::same(3),
                        pal.accent,
                    );
                }

                bar_ui.label(RichText::new("·").color(pal.border_strong));
                bar_ui.label(
                    RichText::new(format!("Striche: {}", vm.stroke_count))
                        .size(12.5)
                        .color(pal.text_secondary),
                );

                if let Some(msg) = vm.status_message {
                    bar_ui.label(RichText::new("·").color(pal.border_strong));
                    bar_ui.label(RichText::new(msg).size(12.5).color(pal.status_err));
                }

                bar_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (save_label, dot_color, text_color) = match vm.save_status {
                        SaveStatus::Saved => {
                            ("Gespeichert".to_string(), pal.status_ok, pal.text_secondary)
                        }
                        SaveStatus::AutoSaved => {
                            ("Auto-Save".to_string(), pal.status_ok, pal.text_secondary)
                        }
                        SaveStatus::Unsaved => (
                            "Ungespeichert…".to_string(),
                            pal.status_warn,
                            pal.status_warn,
                        ),
                        SaveStatus::Error(err) => {
                            (format!("Fehler: {err}"), pal.status_err, pal.status_err)
                        }
                    };

                    let save_resp = ui.add(
                        egui::Button::new(RichText::new(save_label).size(12.5).color(text_color))
                            .frame(false),
                    );
                    let (dot_rect, dot_resp) =
                        ui.allocate_exact_size(Vec2::splat(12.0), Sense::click());
                    ui.painter()
                        .circle_filled(dot_rect.center(), 4.5, dot_color);
                    if save_resp.clicked() || dot_resp.clicked() {
                        out.push(UiCommand::Save);
                    }
                    save_resp.on_hover_text("Jetzt speichern (Ctrl+S)");
                    dot_resp.on_hover_text("Jetzt speichern (Ctrl+S)");
                });

                let center_rect = Rect::from_center_size(
                    Pos2::new(rect.center().x, rect.center().y + 0.5),
                    Vec2::new(380.0, 26.0),
                );
                let mut center_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(center_rect)
                        .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
                );
                center_ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    match vm.layout {
                        PageLayout::FixedA4 {
                            page_count,
                            view_mode,
                        } => {
                            match view_mode {
                                BookViewMode::Spread => {
                                    let spread_count = PageLayout::a4_spread_count(page_count);
                                    let cur_spread =
                                        vm.active_book_spread.min(spread_count.saturating_sub(1));
                                    let left_num = cur_spread * 2 + 1;
                                    let right_num = (left_num + 1).min(page_count);
                                    let label = if right_num > left_num {
                                        format!("S. {left_num}–{right_num} / {page_count}")
                                    } else {
                                        format!("S. {left_num} / {page_count}")
                                    };

                                    if ui
                                        .add_enabled(
                                            cur_spread > 0,
                                            egui::Button::new("◀").frame(false),
                                        )
                                        .on_hover_text("Vorherige Doppelseite umblättern")
                                        .clicked()
                                    {
                                        out.push(UiCommand::SetBookSpread(cur_spread - 1));
                                    }
                                    ui.label(
                                        RichText::new(label).size(12.5).color(pal.text_primary),
                                    );
                                    if ui
                                        .add_enabled(
                                            cur_spread + 1 < spread_count,
                                            egui::Button::new("▶").frame(false),
                                        )
                                        .on_hover_text("Nächste Doppelseite umblättern")
                                        .clicked()
                                    {
                                        out.push(UiCommand::SetBookSpread(cur_spread + 1));
                                    }
                                }
                                BookViewMode::Vertical => {
                                    let cur = vm.current_a4_page.min(page_count.saturating_sub(1));
                                    if ui
                                        .add_enabled(cur > 0, egui::Button::new("◀").frame(false))
                                        .clicked()
                                    {
                                        out.push(UiCommand::JumpToA4Page(cur - 1));
                                    }
                                    ui.label(
                                        RichText::new(format!(
                                            "Seite {} / {}",
                                            cur + 1,
                                            page_count
                                        ))
                                        .size(12.5)
                                        .color(pal.text_primary),
                                    );
                                    if ui
                                        .add_enabled(
                                            cur + 1 < page_count,
                                            egui::Button::new("▶").frame(false),
                                        )
                                        .clicked()
                                    {
                                        out.push(UiCommand::JumpToA4Page(cur + 1));
                                    }
                                }
                            }
                            if ui
                                .add(egui::Button::new("+").frame(false))
                                .on_hover_text("Neue A4-Seite anhängen")
                                .clicked()
                            {
                                out.push(UiCommand::AddA4Page);
                            }
                            if page_count > 1
                                && ui
                                    .add(egui::Button::new("−").frame(false))
                                    .on_hover_text("Letzte A4-Seite entfernen")
                                    .clicked()
                            {
                                out.push(UiCommand::RemoveA4Page);
                            }

                            ui.separator();
                            let (mode_label, next_mode, tip) = match view_mode {
                                BookViewMode::Spread => (
                                    "2-Seiten",
                                    BookViewMode::Vertical,
                                    "Auf Seiten untereinander umschalten",
                                ),
                                BookViewMode::Vertical => (
                                    "Untereinander",
                                    BookViewMode::Spread,
                                    "Auf 2 Seiten nebeneinander (Umblättern) umschalten",
                                ),
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(mode_label)
                                            .size(12.5)
                                            .color(pal.text_primary),
                                    )
                                    .frame(true),
                                )
                                .on_hover_text(tip)
                                .clicked()
                            {
                                out.push(UiCommand::SetBookViewMode(next_mode));
                            }
                        }
                        PageLayout::Infinite {
                            width: InfiniteWidth::A4Width,
                        } => {
                            ui.label(
                                RichText::new("Rolle (A4-Breite)")
                                    .size(12.5)
                                    .color(pal.text_secondary),
                            );
                        }
                        PageLayout::Infinite {
                            width: InfiniteWidth::Unbounded,
                        } => {
                            ui.label(
                                RichText::new("Endlose Fläche")
                                    .size(12.5)
                                    .color(pal.text_secondary),
                            );
                        }
                    }
                });
            });
    }

    fn draw_popups(
        &mut self,
        ctx: &egui::Context,
        vm: &UiViewModel<'_>,
        pal: &Palette,
        out: &mut Vec<UiCommand>,
    ) {
        if self.folder_popup_open {
            let mut open = self.folder_popup_open;
            egui::Window::new("Notizbuch-Ordner")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::RIGHT_TOP, Vec2::new(-12.0, TITLEBAR_HEIGHT + 8.0))
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new("Lokaler Ordner (z. B. Tailscale/Homeserver-Sync):")
                            .size(13.0)
                            .color(pal.text_secondary),
                    );
                    ui.horizontal(|ui| {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.workspace_input)
                                .desired_width(340.0),
                        );
                        let enter =
                            resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if ui.button("Öffnen").clicked() || enter {
                            let trimmed = self.workspace_input.trim();
                            if !trimmed.is_empty() {
                                out.push(UiCommand::OpenWorkspaceRoot(PathBuf::from(trimmed)));
                                self.folder_popup_open = false;
                            }
                        }
                        if ui.button("Neu laden").clicked() {
                            out.push(UiCommand::RefreshWorkspace);
                        }
                    });
                });
            self.folder_popup_open = open;
        }

        if self.custom_color_open {
            let mut open = self.custom_color_open;
            let is_hl = vm.active_tool == ActiveTool::Highlighter;
            let title = if is_hl {
                "Eigene Textmarker-Farbe"
            } else {
                "Eigene Tintenfarbe"
            };
            egui::Window::new(title)
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_TOP, Vec2::new(0.0, TOP_CHROME_HEIGHT + 6.0))
                .show(ctx, |ui| {
                    let mut color = if is_hl {
                        vm.highlighter_color
                    } else {
                        vm.pen_color
                    };
                    if ui.color_edit_button_rgba_unmultiplied(&mut color).changed() {
                        if is_hl {
                            out.push(UiCommand::SetHighlighterColor(color));
                        } else {
                            out.push(UiCommand::SetPenColor(color));
                        }
                    }
                    ui.label(
                        RichText::new("Klicke auf das Farbfeld, um eine freie Farbe zu wählen.")
                            .size(12.5)
                            .color(pal.text_secondary),
                    );
                });
            self.custom_color_open = open;
        }

        if self.export_popup_open {
            let active_page_buf = vm.active_page.map(Path::to_path_buf);
            if self.synced_export_page != active_page_buf {
                self.synced_export_page = active_page_buf.clone();
                let default_base = active_page_buf
                    .as_deref()
                    .and_then(|p| {
                        let parent = p.parent()?;
                        let stem = p.file_stem()?.to_str()?;
                        Some(parent.join(stem))
                    })
                    .unwrap_or_else(|| vm.workspace_root.join("export"));
                self.export_path_input = default_base.to_string_lossy().to_string();
            }

            let mut open = self.export_popup_open;
            let mut close_after = false;
            egui::Window::new("Exportieren (PDF / PNG)")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::RIGHT_TOP, Vec2::new(-12.0, TOP_CHROME_HEIGHT + 6.0))
                .show(ctx, |ui| {
                    ui.set_min_width(400.0);
                    ui.label(
                        RichText::new("Dateipfad ohne Endung (`.pdf` / `.png` wird ergänzt):")
                            .size(13.0)
                            .color(pal.text_secondary),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut self.export_path_input)
                            .desired_width(380.0),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("PDF-Optionen")
                            .size(13.5)
                            .strong()
                            .color(pal.text_primary),
                    );
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Aufteilung:")
                                .size(13.0)
                                .color(pal.text_secondary),
                        );
                        ui.selectable_value(
                            &mut self.pdf_options.page_mode,
                            PdfPageMode::SplitA4Vertical,
                            "A4-Seiten",
                        );
                        ui.selectable_value(
                            &mut self.pdf_options.page_mode,
                            PdfPageMode::SinglePage,
                            "Lange Seite",
                        );
                        ui.selectable_value(
                            &mut self.pdf_options.page_mode,
                            PdfPageMode::SplitA4Grid,
                            "A4-Raster",
                        );
                    });
                    if self.pdf_options.page_mode != PdfPageMode::SinglePage {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Ausrichtung:")
                                    .size(13.0)
                                    .color(pal.text_secondary),
                            );
                            ui.selectable_value(
                                &mut self.pdf_options.orientation,
                                PdfOrientation::Portrait,
                                "Hochformat",
                            );
                            ui.selectable_value(
                                &mut self.pdf_options.orientation,
                                PdfOrientation::Landscape,
                                "Querformat",
                            );
                        });
                    }
                    ui.checkbox(
                        &mut self.pdf_options.include_background,
                        "Hintergrundmuster mitexportieren",
                    );
                    let preview =
                        preview_pdf_export(vm.layout, vm.doc_content_bounds, &self.pdf_options);
                    ui.label(
                        RichText::new(format!("Vorschau: {preview}"))
                            .size(13.0)
                            .color(pal.accent),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let base = self.export_path_input.trim().to_string();
                        if ui.button("Als PDF exportieren").clicked() && !base.is_empty() {
                            out.push(UiCommand::ExportPdf {
                                path: ensure_ext(&base, "pdf"),
                                options: self.pdf_options,
                            });
                            close_after = true;
                        }
                        if ui.button("Als PNG exportieren").clicked() && !base.is_empty() {
                            out.push(UiCommand::ExportPng(ensure_ext(&base, "png")));
                            close_after = true;
                        }
                    });
                });
            self.export_popup_open = open && !close_after;
        }

        if self.import_popup_open {
            let mut open = self.import_popup_open;
            let mut close_after = false;

            let trimmed = self.import_path_input.trim().to_string();
            let imgs_trimmed = self.import_images_dir_input.trim().to_string();
            let images_dir_opt = if imgs_trimmed.is_empty() {
                None
            } else {
                Some(PathBuf::from(&imgs_trimmed))
            };
            let preview_key = (trimmed.clone(), imgs_trimmed.clone());
            if self.import_preview_key.as_ref() != Some(&preview_key) {
                self.import_preview_key = Some(preview_key);
                self.import_preview_result = if trimmed.is_empty() {
                    None
                } else {
                    let p = Path::new(&trimmed);
                    if p.is_file() {
                        Some(inspect_excalidraw_file(p, images_dir_opt.as_deref()))
                    } else {
                        Some(Err("Datei wurde nicht gefunden.".to_string()))
                    }
                };
            }

            egui::Window::new("Excalidraw importieren")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.set_min_width(500.0);

                    egui::Frame::NONE
                        .fill(pal.sidebar_bg)
                        .stroke(Stroke::new(1.0, pal.accent_border))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(16, 14))
                        .show(ui, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("Excalidraw-Datei hier ins Fenster ziehen")
                                        .size(14.5)
                                        .strong()
                                        .color(pal.text_primary),
                                );
                                ui.label(
                                    RichText::new(
                                        "oder über den Dateidialog auswählen (.excalidraw / .md / .json)",
                                    )
                                    .size(12.5)
                                    .color(pal.text_secondary),
                                );
                                ui.add_space(8.0);
                                let btn_label = if vm.import_picker_busy {
                                    "Dateidialog geöffnet…"
                                } else {
                                    "Datei wählen…"
                                };
                                if ui
                                    .add_enabled(
                                        !vm.import_picker_busy,
                                        egui::Button::new(btn_label),
                                    )
                                    .clicked()
                                {
                                    out.push(UiCommand::BrowseExcalidrawFile);
                                }
                            });
                        });

                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("Dateipfad:")
                            .size(13.0)
                            .color(pal.text_secondary),
                    );
                    let path_resp = ui.add(
                        egui::TextEdit::singleline(&mut self.import_path_input)
                            .hint_text("/pfad/zu/zeichnung.excalidraw oder .md")
                            .desired_width(460.0),
                    );

                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Bilder-Ordner (optional, inkl. Unterordner):")
                            .size(13.0)
                            .color(pal.text_secondary),
                    );
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.import_images_dir_input)
                                .hint_text("z. B. /pfad/zum/Obsidian-Vault")
                                .desired_width(310.0),
                        );
                        let dir_btn_label = if vm.images_dir_picker_busy {
                            "Dialog…"
                        } else {
                            "Ordner wählen…"
                        };
                        if ui
                            .add_enabled(!vm.images_dir_picker_busy, egui::Button::new(dir_btn_label))
                            .clicked()
                        {
                            out.push(UiCommand::BrowseExcalidrawImagesDir);
                        }
                        if !self.import_images_dir_input.is_empty()
                            && ui
                                .small_button("×")
                                .on_hover_text("Bilder-Ordner leeren")
                                .clicked()
                        {
                            self.import_images_dir_input.clear();
                            out.push(UiCommand::SetExcalidrawImagesDir(None));
                        }
                    });

                    if let Some(ref res) = self.import_preview_result {
                        ui.add_space(6.0);
                        match res {
                            Ok(summary) => {
                                ui.label(
                                    RichText::new(format!("Vorschau: {summary}"))
                                        .size(13.0)
                                        .color(pal.status_ok),
                                );
                            }
                            Err(err) => {
                                ui.label(RichText::new(err).size(13.0).color(pal.status_err));
                            }
                        }
                    }

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Ziel:").size(13.0).color(pal.text_secondary));
                        ui.selectable_value(
                            &mut self.import_mode,
                            ExcalidrawImportMode::InsertOnCurrentPage,
                            "Auf aktueller Seite einfügen",
                        );
                        ui.selectable_value(
                            &mut self.import_mode,
                            ExcalidrawImportMode::NewPage,
                            "Als neue Seite anlegen",
                        );
                    });

                    if self.import_mode == ExcalidrawImportMode::NewPage {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Seitenart:")
                                    .size(13.0)
                                    .color(pal.text_secondary),
                            );
                            let inf_active = matches!(
                                self.import_layout,
                                PageLayout::Infinite {
                                    width: InfiniteWidth::Unbounded
                                }
                            );
                            let scroll_active = matches!(
                                self.import_layout,
                                PageLayout::Infinite {
                                    width: InfiniteWidth::A4Width
                                }
                            );
                            let book_active =
                                matches!(self.import_layout, PageLayout::FixedA4 { .. });

                            if ui.selectable_label(inf_active, "Endlos").clicked() {
                                self.import_layout = PageLayout::Infinite {
                                    width: InfiniteWidth::Unbounded,
                                };
                            }
                            if ui.selectable_label(scroll_active, "Rolle A4").clicked() {
                                self.import_layout = PageLayout::Infinite {
                                    width: InfiniteWidth::A4Width,
                                };
                            }
                            if ui.selectable_label(book_active, "Buch A4").clicked() {
                                self.import_layout = PageLayout::FixedA4 {
                                    page_count: 2,
                                    view_mode: BookViewMode::Spread,
                                };
                            }
                        });
                        match self.import_layout {
                            PageLayout::Infinite {
                                width: InfiniteWidth::A4Width,
                            } => {
                                ui.label(
                                    RichText::new("Breite wird automatisch auf A4 eingepasst.")
                                        .size(12.0)
                                        .color(pal.text_secondary),
                                );
                            }
                            PageLayout::FixedA4 { .. } => {
                                ui.label(
                                    RichText::new(
                                        "Breite wird auf A4 eingepasst; benötigte Seiten werden automatisch angelegt.",
                                    )
                                    .size(12.0)
                                    .color(pal.text_secondary),
                                );
                            }
                            PageLayout::Infinite {
                                width: InfiniteWidth::Unbounded,
                            } => {}
                        }
                    }

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Größe:")
                                .size(13.0)
                                .color(pal.text_secondary),
                        );
                        ui.selectable_value(
                            &mut self.import_size_mode,
                            ExcalidrawSizeMode::FitWidth,
                            "Breite einpassen",
                        );
                        ui.selectable_value(
                            &mut self.import_size_mode,
                            ExcalidrawSizeMode::Original,
                            "Original (1:1)",
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Skalierung:")
                                .size(13.0)
                                .color(pal.text_secondary),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.import_scale_percent, 25.0..=300.0)
                                .step_by(5.0)
                                .suffix(" %"),
                        );
                        for pct in [75.0_f32, 100.0, 150.0, 200.0] {
                            let label = format!("{pct:.0}%");
                            if ui.small_button(label).clicked() {
                                self.import_scale_percent = pct;
                            }
                        }
                    });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Position:")
                                .size(13.0)
                                .color(pal.text_secondary),
                        );
                        if self.import_mode == ExcalidrawImportMode::InsertOnCurrentPage {
                            ui.selectable_value(
                                &mut self.import_placement_current,
                                ExcalidrawPlacement::Interactive,
                                "Auf Seite wählen (Klick/Ziehen)",
                            );
                            ui.selectable_value(
                                &mut self.import_placement_current,
                                ExcalidrawPlacement::Center,
                                "Mitte",
                            );
                            ui.selectable_value(
                                &mut self.import_placement_current,
                                ExcalidrawPlacement::Top,
                                "Oben",
                            );
                        } else {
                            ui.selectable_value(
                                &mut self.import_placement_new,
                                ExcalidrawPlacement::Top,
                                "Oben (Seitenanfang)",
                            );
                            ui.selectable_value(
                                &mut self.import_placement_new,
                                ExcalidrawPlacement::Center,
                                "Zentriert",
                            );
                        }
                    });

                    ui.add_space(12.0);
                    let enter =
                        path_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    let can_import =
                        !trimmed.is_empty() && !matches!(self.import_preview_result, Some(Err(_)));
                    let active_placement =
                        if self.import_mode == ExcalidrawImportMode::InsertOnCurrentPage {
                            self.import_placement_current
                        } else {
                            self.import_placement_new
                        };
                    let submit_label = if self.import_mode
                        == ExcalidrawImportMode::InsertOnCurrentPage
                        && self.import_placement_current == ExcalidrawPlacement::Interactive
                    {
                        "Auf Seite platzieren…"
                    } else {
                        "Importieren"
                    };
                    ui.horizontal(|ui| {
                        if (ui
                            .add_enabled(can_import, egui::Button::new(submit_label))
                            .clicked()
                            || (enter && can_import))
                            && !trimmed.is_empty()
                        {
                            out.push(UiCommand::ImportExcalidraw {
                                path: PathBuf::from(&trimmed),
                                mode: self.import_mode,
                                layout: self.import_layout,
                                size_mode: self.import_size_mode,
                                scale_percent: self.import_scale_percent,
                                placement: active_placement,
                                images_dir: images_dir_opt.clone(),
                            });
                            close_after = true;
                        }
                        if ui.button("Abbrechen").clicked() || esc {
                            close_after = true;
                        }
                    });
                });

            self.import_popup_open = open && !close_after;
        }

        if let Some(state) = self.create.as_mut() {
            let title = match state.target {
                CreateTarget::Notebook => "Neues Notizbuch",
                CreateTarget::Section(_) => "Neuer Abschnitt",
                CreateTarget::Page(_) => "Neue Seite",
            };
            let is_page = matches!(state.target, CreateTarget::Page(_));
            let mut submitted: Option<(CreateTarget, String, PageLayout)> = None;
            let mut close = false;
            let need_focus = !self.dialog_focused;

            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    if is_page {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Art:").size(13.0).color(pal.text_secondary));
                            let inf_active = matches!(
                                state.page_layout,
                                PageLayout::Infinite {
                                    width: InfiniteWidth::Unbounded
                                }
                            );
                            let scroll_active = matches!(
                                state.page_layout,
                                PageLayout::Infinite {
                                    width: InfiniteWidth::A4Width
                                }
                            );
                            let book_active =
                                matches!(state.page_layout, PageLayout::FixedA4 { .. });

                            if ui.selectable_label(inf_active, "Endlos").clicked() {
                                state.page_layout = PageLayout::Infinite {
                                    width: InfiniteWidth::Unbounded,
                                };
                            }
                            if ui.selectable_label(scroll_active, "Rolle A4").clicked() {
                                state.page_layout = PageLayout::Infinite {
                                    width: InfiniteWidth::A4Width,
                                };
                            }
                            if ui.selectable_label(book_active, "Buch A4").clicked() {
                                state.page_layout = PageLayout::FixedA4 {
                                    page_count: 2,
                                    view_mode: BookViewMode::Spread,
                                };
                            }
                        });
                        ui.add_space(6.0);
                    }
                    ui.horizontal(|ui| {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut state.buffer)
                                .hint_text("Name eingeben…")
                                .desired_width(260.0),
                        );
                        if need_focus {
                            resp.request_focus();
                        }
                        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                        if ui.button("Erstellen").clicked() || enter {
                            let trimmed = state.buffer.trim().to_string();
                            if !trimmed.is_empty() {
                                submitted =
                                    Some((state.target.clone(), trimmed, state.page_layout));
                            }
                            close = true;
                        }
                        if ui.button("Abbrechen").clicked() || esc {
                            close = true;
                        }
                    });
                });
            self.dialog_focused = true;

            if let Some((target, name, layout)) = submitted {
                match target {
                    CreateTarget::Notebook => out.push(UiCommand::CreateNotebook(name)),
                    CreateTarget::Section(notebook) => {
                        out.push(UiCommand::CreateSection { notebook, name })
                    }
                    CreateTarget::Page(section) => out.push(UiCommand::CreatePage {
                        section,
                        name,
                        layout,
                    }),
                }
            }
            if close {
                self.create = None;
                self.dialog_focused = false;
            }
        }

        if let Some(state) = self.rename.as_mut() {
            let title = match state.kind {
                RenameKind::Notebook => "Notizbuch umbenennen",
                RenameKind::Section => "Abschnitt umbenennen",
                RenameKind::Page => "Seite umbenennen",
            };
            let mut submitted: Option<(RenameKind, PathBuf, String)> = None;
            let mut close = false;
            let need_focus = !self.dialog_focused;

            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut state.buffer).desired_width(260.0),
                        );
                        if need_focus {
                            resp.request_focus();
                        }
                        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                        if ui.button("Speichern").clicked() || enter {
                            let trimmed = state.buffer.trim().to_string();
                            if !trimmed.is_empty() {
                                submitted = Some((state.kind.clone(), state.path.clone(), trimmed));
                            }
                            close = true;
                        }
                        if ui.button("Abbrechen").clicked() || esc {
                            close = true;
                        }
                    });
                });
            self.dialog_focused = true;

            if let Some((kind, path, new_name)) = submitted {
                match kind {
                    RenameKind::Notebook => out.push(UiCommand::RenameNotebook { path, new_name }),
                    RenameKind::Section => out.push(UiCommand::RenameSection { path, new_name }),
                    RenameKind::Page => out.push(UiCommand::RenamePage { path, new_name }),
                }
            }
            if close {
                self.rename = None;
                self.dialog_focused = false;
            }
        }
    }

    fn draw_canvas_overlays(
        &mut self,
        ctx: &egui::Context,
        canvas_rect: Rect,
        vm: &UiViewModel<'_>,
        pal: &Palette,
        out: &mut Vec<UiCommand>,
    ) {
        let bg_painter = ctx
            .layer_painter(egui::LayerId::new(
                Order::Background,
                egui::Id::unique("canvas_overlays"),
            ))
            .with_clip_rect(canvas_rect);

        // 1. Committed & inline-edited TextBoxes
        for tb in vm.text_boxes {
            let offset = match vm.layout {
                PageLayout::FixedA4 {
                    page_count,
                    view_mode: BookViewMode::Spread,
                } => {
                    let page = PageLayout::textbox_a4_page_index(tb, page_count);
                    let Some(off) = PageLayout::a4_display_offset(
                        page,
                        BookViewMode::Spread,
                        vm.active_book_spread,
                    ) else {
                        continue;
                    };
                    off
                }
                _ => [0.0, 0.0],
            };

            let display_pos = [tb.pos[0] + offset[0], tb.pos[1] + offset[1]];
            let sp = vm.camera.world_to_screen(display_pos, vm.logical_viewport);
            let screen_pos = Pos2::new(sp[0], sp[1]);
            let screen_w = (tb.width * vm.camera.zoom).max(48.0);
            let screen_font = (tb.font_size * vm.camera.zoom).clamp(8.0, 96.0);
            let font_id = theme::text_font_id(tb.font, screen_font);
            let display_color = rgba_to_color32(tb.color);

            if vm.editing_text_id == Some(tb.id) {
                let mut text_buf = tb.text.clone();
                let mut font_size = tb.font_size;
                let mut width = tb.width;
                let mut font = tb.font;
                let mut changed = false;
                let mut finish = false;
                let mut delete = false;
                let need_focus = self.focused_text_id != Some(tb.id);

                egui::Area::new(egui::Id::unique(("tb_edit", tb.id)))
                    .order(Order::Middle)
                    .fixed_pos(screen_pos - Vec2::splat(4.0))
                    .show(ctx, |ui| {
                        egui::Frame::NONE
                            .fill(pal.text_edit_bg)
                            .stroke(Stroke::new(1.5, pal.accent))
                            .corner_radius(CornerRadius::same(4))
                            .inner_margin(Margin::same(4))
                            .show(ui, |ui| {
                                let prev_extreme = ui.visuals().extreme_bg_color;
                                let prev_selection = ui.visuals().selection;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    {
                                        let visuals = ui.visuals_mut();
                                        visuals.extreme_bg_color = Color32::TRANSPARENT;
                                        visuals.selection.bg_fill =
                                            Color32::from_rgba_unmultiplied(181, 110, 43, 64);
                                        visuals.selection.stroke =
                                            Stroke::new(1.0, pal.accent_border);
                                    }
                                    let resp = ui.add(
                                        egui::TextEdit::multiline(&mut text_buf)
                                            .font(font_id.clone())
                                            .text_color(display_color)
                                            .frame(Frame::NONE)
                                            .desired_width(screen_w)
                                            .desired_rows(1),
                                    );
                                    {
                                        let visuals = ui.visuals_mut();
                                        visuals.extreme_bg_color = prev_extreme;
                                        visuals.selection = prev_selection;
                                    }
                                    if need_focus {
                                        resp.request_focus();
                                    }
                                    if resp.changed() {
                                        changed = true;
                                    }

                                    // Right-edge resize handle for widening / narrowing the text box.
                                    let handle_h = resp.rect.height().max(24.0);
                                    let (h_rect, h_resp) = ui.allocate_exact_size(
                                        Vec2::new(12.0, handle_h),
                                        Sense::drag(),
                                    );
                                    let active_grip = h_resp.hovered() || h_resp.dragged();
                                    let grip_color = if active_grip {
                                        pal.accent
                                    } else {
                                        pal.border_strong
                                    };
                                    let grip_rect = Rect::from_center_size(
                                        h_rect.center(),
                                        Vec2::new(3.0, 20.0_f32.min(handle_h - 4.0).max(8.0)),
                                    );
                                    ui.painter().rect_filled(
                                        grip_rect,
                                        CornerRadius::same(2),
                                        grip_color,
                                    );
                                    let h_resp = h_resp
                                        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
                                        .on_hover_text(
                                            "Ziehen, um Textfeld breiter/schmaler zu machen",
                                        );
                                    if h_resp.dragged() {
                                        let dx_world =
                                            h_resp.drag_delta().x / vm.camera.zoom.max(0.05);
                                        let new_w = (width + dx_world).clamp(60.0, 1600.0);
                                        if (new_w - width).abs() > 0.01 {
                                            width = new_w;
                                            changed = true;
                                        }
                                    }
                                });
                                ui.add_space(2.0);
                                egui::Frame::NONE
                                    .fill(pal.surface)
                                    .stroke(Stroke::new(1.0, pal.border_subtle))
                                    .corner_radius(CornerRadius::same(4))
                                    .inner_margin(Margin::symmetric(4, 2))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            if ui
                                                .small_button(font.short_label())
                                                .on_hover_text(format!(
                                                    "Schriftart: {} (klicken zum Wechseln)",
                                                    font.label()
                                                ))
                                                .clicked()
                                            {
                                                font = font.next();
                                                changed = true;
                                            }
                                            if ui
                                                .small_button("A−")
                                                .on_hover_text("Schrift kleiner")
                                                .clicked()
                                            {
                                                font_size = (font_size - 2.0).max(8.0);
                                                changed = true;
                                            }
                                            if ui
                                                .small_button("A+")
                                                .on_hover_text("Schrift größer")
                                                .clicked()
                                            {
                                                font_size = (font_size + 2.0).min(72.0);
                                                changed = true;
                                            }
                                            if ui
                                                .small_button("Fertig")
                                                .on_hover_text("Textfeld übernehmen (Escape)")
                                                .clicked()
                                            {
                                                finish = true;
                                            }
                                            if ui
                                                .small_button("Löschen")
                                                .on_hover_text("Textfeld entfernen")
                                                .clicked()
                                            {
                                                delete = true;
                                            }
                                        });
                                    });
                            });
                    });
                self.focused_text_id = Some(tb.id);

                if delete {
                    self.focused_text_id = None;
                    out.push(UiCommand::DeleteTextBox(tb.id));
                } else {
                    if changed {
                        out.push(UiCommand::UpdateTextBox {
                            id: tb.id,
                            text: text_buf,
                            font_size,
                            width,
                            font,
                        });
                    }
                    if finish {
                        self.focused_text_id = None;
                        out.push(UiCommand::FinishEditingTextBox);
                    }
                }
            } else if !tb.text.is_empty() {
                let cull_rect = canvas_rect.expand(160.0);
                let approx_lines = (tb.text.lines().count().max(1) as f32)
                    + (tb.text.len() as f32 * screen_font * 0.55 / screen_w).ceil();
                let est_h = (approx_lines * screen_font * 1.45).max(screen_font * 1.8);
                let est_rect = Rect::from_min_size(screen_pos, Vec2::new(screen_w, est_h));
                if !cull_rect.intersects(est_rect) {
                    continue;
                }
                let galley =
                    ctx.fonts_mut(|f| f.layout(tb.text.clone(), font_id, display_color, screen_w));
                bg_painter.galley(screen_pos, galley, display_color);
            }
        }

        // 2. Active Lasso polygon (outline only — freehand lassos can be concave)
        if vm.lasso_screen_polygon.len() >= 2 {
            let pts: Vec<Pos2> = vm
                .lasso_screen_polygon
                .iter()
                .map(|p| Pos2::new(p[0], p[1]))
                .collect();
            for pair in pts.windows(2) {
                bg_painter.line_segment([pair[0], pair[1]], Stroke::new(1.6, pal.accent));
            }
            if pts.len() >= 3 {
                let closing = Color32::from_rgba_unmultiplied(
                    pal.accent.r(),
                    pal.accent.g(),
                    pal.accent.b(),
                    175,
                );
                paint_dashed_segment(&bg_painter, *pts.last().unwrap(), pts[0], closing);
            }
        }

        // 3. Selection bounding box + floating quick action pill
        if let Some((smin, smax)) = vm.selection_screen_rect {
            let rect = Rect::from_min_max(
                Pos2::new(smin[0] - 6.0, smin[1] - 6.0),
                Pos2::new(smax[0] + 6.0, smax[1] + 6.0),
            );
            paint_dashed_rect(&bg_painter, rect, pal.accent);

            let pill_pos = Pos2::new(
                rect.left().max(canvas_rect.left() + 8.0),
                (rect.top() - 32.0).max(canvas_rect.top() + 8.0),
            );
            egui::Area::new(egui::Id::unique("selection_actions_pill"))
                .order(Order::Middle)
                .fixed_pos(pill_pos)
                .show(ctx, |ui| {
                    egui::Frame::NONE
                        .fill(pal.surface)
                        .stroke(Stroke::new(1.0, pal.border_strong))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(6, 3))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if ui.small_button("Kopieren").clicked() {
                                    out.push(UiCommand::CopySelection);
                                }
                                if ui.small_button("Duplizieren").clicked() {
                                    out.push(UiCommand::DuplicateSelection);
                                }
                                if ui.small_button("Löschen").clicked() {
                                    out.push(UiCommand::DeleteSelection);
                                }
                                if ui
                                    .small_button("×")
                                    .on_hover_text("Auswahl aufheben")
                                    .clicked()
                                {
                                    out.push(UiCommand::ClearSelection);
                                }
                            });
                        });
                });
        }

        // 3b. Bottom-right resize handle when a single image is selected
        if let Some((img_id, smin, smax)) = vm.selected_single_image_rect {
            let handle_size = 14.0;
            let handle_pos = Pos2::new(
                smax[0] + 6.0 - handle_size * 0.5,
                smax[1] + 6.0 - handle_size * 0.5,
            );
            egui::Area::new(egui::Id::unique(("img_resize_handle", img_id)))
                .order(Order::Foreground)
                .fixed_pos(handle_pos)
                .show(ctx, |ui| {
                    let (h_rect, h_resp) =
                        ui.allocate_exact_size(Vec2::splat(handle_size), Sense::drag());
                    let active = h_resp.hovered() || h_resp.dragged();
                    ui.painter().rect_filled(
                        h_rect,
                        CornerRadius::same(3),
                        if active { pal.accent } else { pal.surface },
                    );
                    ui.painter().rect_stroke(
                        h_rect,
                        CornerRadius::same(3),
                        Stroke::new(1.5, pal.accent),
                        StrokeKind::Inside,
                    );
                    let h_resp = h_resp
                        .on_hover_cursor(egui::CursorIcon::ResizeNwSe)
                        .on_hover_text("Ziehen zum Skalieren (Shift = Seitenverhältnis frei)");

                    if h_resp.drag_started() {
                        let w_size = [
                            ((smax[0] - smin[0]) / vm.camera.zoom.max(0.05)).max(16.0),
                            ((smax[1] - smin[1]) / vm.camera.zoom.max(0.05)).max(16.0),
                        ];
                        let w_pos = vm.camera.screen_to_world(smin, vm.logical_viewport);
                        self.image_drag_active = Some((img_id, w_pos, w_size));
                    }
                    if h_resp.dragged() {
                        if let Some((active_id, _, start_size)) = self.image_drag_active {
                            if active_id == img_id {
                                let shift = ui.input(|i| i.modifiers.shift);
                                let zoom = vm.camera.zoom.max(0.05);
                                let ptr = h_resp
                                    .interact_pointer_pos()
                                    .unwrap_or(Pos2::new(smax[0], smax[1]));
                                let raw_w = ((ptr.x - smin[0]) / zoom).max(24.0);
                                let raw_h = ((ptr.y - smin[1]) / zoom).max(24.0);
                                let new_size = if shift {
                                    [raw_w, raw_h]
                                } else {
                                    let aspect = (start_size[0] / start_size[1].max(1.0)).max(0.05);
                                    let scale = (raw_w / start_size[0].max(1.0))
                                        .max(raw_h / start_size[1].max(1.0));
                                    let w = (start_size[0] * scale).max(24.0);
                                    let h = (w / aspect).max(24.0);
                                    [w, h]
                                };
                                out.push(UiCommand::ResizeImage {
                                    id: img_id,
                                    size: new_size,
                                    commit: false,
                                });
                            }
                        }
                    }
                    if h_resp.drag_stopped() {
                        self.image_drag_active = None;
                        let w_size = [
                            ((smax[0] - smin[0]) / vm.camera.zoom.max(0.05)).max(16.0),
                            ((smax[1] - smin[1]) / vm.camera.zoom.max(0.05)).max(16.0),
                        ];
                        out.push(UiCommand::ResizeImage {
                            id: img_id,
                            size: w_size,
                            commit: true,
                        });
                    }
                });
        } else {
            self.image_drag_active = None;
        }

        // 3c. Bottom-right resize handle for any multi-element selection (strokes/text/images)
        if let Some((smin, smax)) = vm.selection_screen_rect {
            if vm.selected_single_image_rect.is_none() {
                let handle_size = 14.0;
                let handle_pos = Pos2::new(
                    smax[0] + 6.0 - handle_size * 0.5,
                    smax[1] + 6.0 - handle_size * 0.5,
                );
                egui::Area::new(egui::Id::unique("selection_resize_handle"))
                    .order(Order::Foreground)
                    .fixed_pos(handle_pos)
                    .show(ctx, |ui| {
                        let (h_rect, h_resp) =
                            ui.allocate_exact_size(Vec2::splat(handle_size), Sense::drag());
                        let active = h_resp.hovered() || h_resp.dragged();
                        ui.painter().rect_filled(
                            h_rect,
                            CornerRadius::same(3),
                            if active { pal.accent } else { pal.surface },
                        );
                        ui.painter().rect_stroke(
                            h_rect,
                            CornerRadius::same(3),
                            Stroke::new(1.5, pal.accent),
                            StrokeKind::Inside,
                        );
                        let h_resp = h_resp
                            .on_hover_cursor(egui::CursorIcon::ResizeNwSe)
                            .on_hover_text("Ziehen zum Skalieren der Auswahl");

                        if h_resp.drag_started() {
                            self.selection_scale_drag = Some((
                                smin,
                                [(smax[0] - smin[0]).max(12.0), (smax[1] - smin[1]).max(12.0)],
                            ));
                        }
                        if h_resp.dragged() {
                            if let Some((start_min, start_size)) = self.selection_scale_drag {
                                let ptr = h_resp
                                    .interact_pointer_pos()
                                    .unwrap_or(Pos2::new(smax[0], smax[1]));
                                let raw_w = (ptr.x - start_min[0]).max(16.0);
                                let raw_h = (ptr.y - start_min[1]).max(16.0);
                                let scale = (raw_w / start_size[0])
                                    .max(raw_h / start_size[1])
                                    .clamp(0.1, 8.0);
                                out.push(UiCommand::ScaleSelection {
                                    scale,
                                    commit: false,
                                });
                            }
                        }
                        if h_resp.drag_stopped() {
                            let scale = self
                                .selection_scale_drag
                                .take()
                                .map(|(_, start_size)| {
                                    let cur_w = (smax[0] - smin[0]).max(12.0);
                                    let cur_h = (smax[1] - smin[1]).max(12.0);
                                    (cur_w / start_size[0])
                                        .max(cur_h / start_size[1])
                                        .clamp(0.1, 8.0)
                                })
                                .unwrap_or(1.0);
                            out.push(UiCommand::ScaleSelection {
                                scale,
                                commit: true,
                            });
                        }
                    });
            } else {
                self.selection_scale_drag = None;
            }
        } else {
            self.selection_scale_drag = None;
        }

        // 4a. Interactive Excalidraw placement preview overlay
        if let Some(preview) = vm.pending_import_preview {
            let fg_painter = ctx.layer_painter(egui::LayerId::new(
                Order::Middle,
                egui::Id::unique("pending_import_overlay"),
            ));
            let rect = Rect::from_min_max(
                Pos2::new(preview.rect_min[0], preview.rect_min[1]),
                Pos2::new(preview.rect_max[0], preview.rect_max[1]),
            );
            let tint =
                Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), 26);
            fg_painter.rect_filled(rect, CornerRadius::same(2), tint);
            if preview.is_dragging {
                fg_painter.rect_stroke(
                    rect,
                    CornerRadius::same(2),
                    Stroke::new(2.0, pal.accent),
                    StrokeKind::Inside,
                );
            } else {
                paint_dashed_rect(&fg_painter, rect, pal.accent);
            }
            for corner in [
                rect.left_top(),
                rect.right_top(),
                rect.left_bottom(),
                rect.right_bottom(),
            ] {
                fg_painter.circle_filled(corner, 3.5, pal.accent);
            }
            let badge_pos = Pos2::new(
                rect.left().clamp(
                    canvas_rect.left() + 8.0,
                    (canvas_rect.right() - 180.0).max(canvas_rect.left() + 8.0),
                ),
                (rect.top() - 26.0).max(canvas_rect.top() + 52.0),
            );
            let pill_rect = Rect::from_min_size(
                badge_pos,
                Vec2::new(preview.label.chars().count() as f32 * 7.2 + 16.0, 22.0),
            );
            fg_painter.rect_filled(pill_rect, CornerRadius::same(5), pal.surface);
            fg_painter.rect_stroke(
                pill_rect,
                CornerRadius::same(5),
                Stroke::new(1.0, pal.accent_border),
                StrokeKind::Inside,
            );
            fg_painter.text(
                pill_rect.center(),
                Align2::CENTER_CENTER,
                &preview.label,
                FontId::proportional(12.0),
                pal.text_primary,
            );

            let banner_y = canvas_rect.top() + 10.0;
            egui::Area::new(egui::Id::unique("pending_import_banner"))
                .order(Order::Foreground)
                .anchor(Align2::CENTER_TOP, Vec2::new(canvas_rect.center().x - ctx.content_rect().center().x, banner_y - ctx.content_rect().top()))
                .show(ctx, |ui| {
                    egui::Frame::NONE
                        .fill(pal.surface)
                        .stroke(Stroke::new(1.5, pal.accent))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                ui.label(
                                    RichText::new("Excalidraw platzieren: Klicken (aktuelle Größe) oder Rechteck ziehen (Wunschgröße) · +/− Größe · Esc Abbrechen")
                                        .size(12.5)
                                        .color(pal.text_primary),
                                );
                                if ui.small_button("Abbrechen").clicked() {
                                    out.push(UiCommand::CancelPendingImport);
                                }
                            });
                        });
                });
        }

        // 3d. Compact floating pill to jump to start / end of page content
        if vm.stroke_count > 0 || vm.image_count > 0 || !vm.text_boxes.is_empty() {
            let pill_pos = Pos2::new(canvas_rect.right() - 48.0, canvas_rect.bottom() - 80.0);
            egui::Area::new(egui::Id::unique("content_jump_pill"))
                .order(Order::Middle)
                .fixed_pos(pill_pos)
                .show(ctx, |ui| {
                    egui::Frame::NONE
                        .fill(pal.surface)
                        .stroke(Stroke::new(1.0, pal.border_strong))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::same(3))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let top_resp = draw_icon_button(
                                ui,
                                false,
                                true,
                                28.0,
                                pal,
                                icons::paint_jump_top_icon,
                            );
                            if top_resp.clicked() {
                                out.push(UiCommand::JumpToContentStart);
                            }
                            top_resp.on_hover_text("Zum Anfang des Inhalts (Pos1)");

                            let bot_resp = draw_icon_button(
                                ui,
                                false,
                                true,
                                28.0,
                                pal,
                                icons::paint_jump_bottom_icon,
                            );
                            if bot_resp.clicked() {
                                out.push(UiCommand::JumpToContentEnd);
                            }
                            bot_resp.on_hover_text("Zum Ende des Inhalts (Ende)");
                        });
                });
        }

        // 4. Full-canvas highlight when dragging a file over the window
        if vm.file_drop_hovered {
            let fg_painter = ctx.layer_painter(egui::LayerId::new(
                Order::Foreground,
                egui::Id::unique("file_drop_overlay"),
            ));
            let tint =
                Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), 36);
            fg_painter.rect_filled(canvas_rect, CornerRadius::same(4), tint);
            paint_dashed_rect(&fg_painter, canvas_rect.shrink(12.0), pal.accent);
            let badge_rect = Rect::from_center_size(canvas_rect.center(), Vec2::new(320.0, 64.0));
            fg_painter.rect_filled(badge_rect, CornerRadius::same(10), pal.surface);
            fg_painter.rect_stroke(
                badge_rect,
                CornerRadius::same(10),
                Stroke::new(2.0, pal.accent),
                StrokeKind::Inside,
            );
            fg_painter.text(
                badge_rect.center(),
                Align2::CENTER_CENTER,
                "Datei hier ablegen (Bild oder Excalidraw)…",
                FontId::proportional(15.0),
                pal.text_primary,
            );
        }
    }
}

fn draw_icon_button<F>(
    ui: &mut Ui,
    active: bool,
    enabled: bool,
    size: f32,
    pal: &Palette,
    paint_icon: F,
) -> Response
where
    F: FnOnce(&egui::Painter, Rect, Color32),
{
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::splat(size),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if active {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(5), pal.accent_soft);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(5),
            Stroke::new(1.0, pal.accent_border),
            StrokeKind::Inside,
        );
    } else if enabled && resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(5), pal.surface_hover);
    }
    let color = if !enabled {
        Color32::from_rgba_unmultiplied(
            pal.text_secondary.r(),
            pal.text_secondary.g(),
            pal.text_secondary.b(),
            95,
        )
    } else {
        pal.text_primary
    };
    paint_icon(ui.painter(), rect, color);
    resp
}

fn draw_tool_button<F>(
    ui: &mut Ui,
    label: &str,
    active: bool,
    pal: &Palette,
    paint_icon: F,
) -> Response
where
    F: FnOnce(&egui::Painter, Rect, Color32),
{
    let text_w = label.chars().count() as f32 * 6.8;
    let w = (26.0 + text_w + 8.0).max(58.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::click());

    if active {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(5), pal.accent_soft);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(5),
            Stroke::new(1.0, pal.accent_border),
            StrokeKind::Inside,
        );
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(5), pal.surface_hover);
    }

    let color = if active {
        pal.text_primary
    } else {
        pal.text_secondary
    };
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 14.0, rect.center().y),
        Vec2::splat(18.0),
    );
    paint_icon(ui.painter(), icon_rect, color);
    ui.painter().text(
        Pos2::new(rect.left() + 26.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        pal.text_primary,
    );
    resp
}

fn draw_mini_icon_btn<F>(ui: &mut Ui, paint_icon: F, color: Color32, pal: &Palette) -> Response
where
    F: FnOnce(&egui::Painter, Rect, Color32),
{
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), pal.surface_hover);
    }
    paint_icon(
        ui.painter(),
        rect,
        if resp.hovered() {
            pal.text_primary
        } else {
            color
        },
    );
    resp
}

fn paint_divider(ui: &mut Ui, pal: &Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(7.0, 26.0), Sense::hover());
    let x = rect.center().x;
    ui.painter().line_segment(
        [
            Pos2::new(x, rect.top() + 2.0),
            Pos2::new(x, rect.bottom() - 2.0),
        ],
        Stroke::new(1.0, pal.border_subtle),
    );
}

fn find_page_parents(notebooks: &[NotebookEntry], page_path: &Path) -> Option<(PathBuf, PathBuf)> {
    for nb in notebooks {
        for sec in &nb.sections {
            if sec.pages.iter().any(|p| p.path == page_path) {
                return Some((nb.path.clone(), sec.path.clone()));
            }
        }
    }
    None
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn draw_custom_color_circle(
    ui: &mut Ui,
    active: bool,
    current_color: [f32; 4],
    pal: &Palette,
    open_flag: &mut bool,
) {
    let (c_rect, c_resp) = ui.allocate_exact_size(Vec2::splat(23.0), Sense::click());
    let cc = c_rect.center();
    if active {
        ui.painter()
            .circle_stroke(cc, 10.5, Stroke::new(2.0, pal.accent));
    } else if c_resp.hovered() {
        ui.painter()
            .circle_stroke(cc, 10.5, Stroke::new(1.2, pal.border_strong));
    }
    let fill = if active {
        rgba_to_color32([current_color[0], current_color[1], current_color[2], 1.0])
    } else {
        pal.surface
    };
    ui.painter().circle_filled(cc, 8.0, fill);
    ui.painter()
        .circle_stroke(cc, 8.0, Stroke::new(1.0, pal.border_strong));
    if !active {
        icons::paint_plus_icon(
            ui.painter(),
            Rect::from_center_size(cc, Vec2::splat(11.0)),
            pal.text_secondary,
        );
    }
    if c_resp.clicked() {
        *open_flag = !*open_flag;
    }
    c_resp.on_hover_text("Eigene Farbe wählen");
}

fn paint_dashed_segment(painter: &egui::Painter, a: Pos2, b: Pos2, color: Color32) {
    let diff = b - a;
    let len = diff.length();
    if len < 1.0 {
        return;
    }
    let dir = diff / len;
    let mut d = 0.0_f32;
    let stroke = Stroke::new(1.4, color);
    while d < len {
        let end = (d + 5.0).min(len);
        painter.line_segment([a + dir * d, a + dir * end], stroke);
        d += 9.0;
    }
}

fn paint_dashed_rect(painter: &egui::Painter, rect: Rect, color: Color32) {
    paint_dashed_segment(painter, rect.left_top(), rect.right_top(), color);
    paint_dashed_segment(painter, rect.right_top(), rect.right_bottom(), color);
    paint_dashed_segment(painter, rect.right_bottom(), rect.left_bottom(), color);
    paint_dashed_segment(painter, rect.left_bottom(), rect.left_top(), color);
}

fn ensure_ext(base: &str, ext: &str) -> PathBuf {
    let path = PathBuf::from(base);
    if path.extension().and_then(|e| e.to_str()) == Some(ext) {
        path
    } else {
        PathBuf::from(format!("{base}.{ext}"))
    }
}

fn highlighter_name(idx: usize) -> &'static str {
    match idx {
        0 => "Textmarker: Gelb",
        1 => "Textmarker: Grün",
        2 => "Textmarker: Pink",
        3 => "Textmarker: Blau",
        4 => "Textmarker: Orange",
        _ => "Textmarker",
    }
}

fn swatch_name(idx: usize) -> &'static str {
    match idx {
        0 => "Schwarz",
        1 => "Dunkelblau",
        2 => "Rot",
        3 => "Grün",
        4 => "Orange",
        5 => "Lila",
        _ => "Farbe",
    }
}

fn rgba_to_color32(c: [f32; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

fn colors_close(a: [f32; 4], b: [f32; 4]) -> bool {
    (a[0] - b[0]).abs() < 0.02
        && (a[1] - b[1]).abs() < 0.02
        && (a[2] - b[2]).abs() < 0.02
        && (a[3] - b[3]).abs() < 0.02
}
