use std::path::{Path, PathBuf};

use egui::{Color32, RichText, Stroke};

use crate::model::{BackgroundStyle, PageLayout};
use crate::ui::actions::{ActiveTool, UiCommand, COLOR_SWATCHES};
use crate::ui::view_model::{SaveStatus, UiViewModel};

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
}

/// Minimal, unstyled placeholder UI state holding only transient text-input buffers.
/// Designed so the UI layer can be swapped out cleanly once a mockup/design is provided.
#[derive(Default)]
pub struct UiState {
    workspace_input: String,
    synced_workspace_root: Option<PathBuf>,
    rename: Option<RenameState>,
    create: Option<CreateState>,
}

impl UiState {
    pub fn draw(&mut self, ui: &mut egui::Ui, vm: &UiViewModel<'_>) -> Vec<UiCommand> {
        let mut commands = Vec::new();

        if self.synced_workspace_root.as_deref() != Some(vm.workspace_root) {
            self.workspace_input = vm.workspace_root.to_string_lossy().to_string();
            self.synced_workspace_root = Some(vm.workspace_root.to_path_buf());
        }

        self.draw_top_bar(ui, vm, &mut commands);
        self.draw_bottom_bar(ui, vm, &mut commands);
        if vm.sidebar_open {
            self.draw_sidebar(ui, vm, &mut commands);
        }

        commands
    }

    fn draw_top_bar(&mut self, ui: &mut egui::Ui, vm: &UiViewModel<'_>, out: &mut Vec<UiCommand>) {
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                if ui
                    .selectable_label(vm.sidebar_open, "Notizbuecher")
                    .clicked()
                {
                    out.push(UiCommand::ToggleSidebar);
                }

                ui.separator();

                if ui
                    .selectable_label(vm.active_tool == ActiveTool::Pen, "Stift (1)")
                    .clicked()
                {
                    out.push(UiCommand::SetTool(ActiveTool::Pen));
                }
                if ui
                    .selectable_label(vm.active_tool == ActiveTool::Eraser, "Radierer (2)")
                    .clicked()
                {
                    out.push(UiCommand::SetTool(ActiveTool::Eraser));
                }
                if ui
                    .selectable_label(vm.active_tool == ActiveTool::Pan, "Pan (3)")
                    .clicked()
                {
                    out.push(UiCommand::SetTool(ActiveTool::Pan));
                }

                ui.separator();

                for &swatch in COLOR_SWATCHES {
                    let c = rgba_to_color32(swatch);
                    let selected = colors_close(vm.pen_color, swatch);
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
                    ui.painter().rect_filled(rect, 4.0, c);
                    let stroke = if selected {
                        Stroke::new(2.0, Color32::from_rgb(30, 120, 255))
                    } else {
                        Stroke::new(1.0, Color32::from_gray(140))
                    };
                    ui.painter()
                        .rect_stroke(rect, 4.0, stroke, egui::StrokeKind::Inside);
                    if resp.clicked() {
                        out.push(UiCommand::SetPenColor(swatch));
                        out.push(UiCommand::SetTool(ActiveTool::Pen));
                    }
                }
                let mut color = vm.pen_color;
                if ui.color_edit_button_rgba_unmultiplied(&mut color).changed() {
                    out.push(UiCommand::SetPenColor(color));
                }

                ui.separator();

                let mut width = vm.pen_width;
                ui.label("Breite:");
                if ui
                    .add(egui::Slider::new(&mut width, 1.0..=24.0).fixed_decimals(1))
                    .changed()
                {
                    out.push(UiCommand::SetPenWidth(width));
                }

                ui.separator();

                let is_infinite = matches!(vm.layout, PageLayout::Infinite);
                ui.label("Seite:");
                if ui.selectable_label(is_infinite, "Endlos").clicked() && !is_infinite {
                    out.push(UiCommand::SetLayout(PageLayout::Infinite));
                }
                if ui.selectable_label(!is_infinite, "A4").clicked() && is_infinite {
                    out.push(UiCommand::SetLayout(PageLayout::FixedA4 { page_count: 1 }));
                }
                if let PageLayout::FixedA4 { page_count } = vm.layout {
                    if ui
                        .add_enabled(page_count > 1, egui::Button::new("-S"))
                        .clicked()
                    {
                        out.push(UiCommand::RemoveA4Page);
                    }
                    ui.label(format!("{page_count}"));
                    if ui.button("+S").clicked() {
                        out.push(UiCommand::AddA4Page);
                    }
                }

                ui.separator();

                ui.label("Muster:");
                for (style, label) in [
                    (BackgroundStyle::Blank, "Blanko"),
                    (BackgroundStyle::Grid, "Kariert"),
                    (BackgroundStyle::Lined, "Liniert"),
                    (BackgroundStyle::Dots, "Punkte"),
                ] {
                    if ui.selectable_label(vm.background == style, label).clicked()
                        && vm.background != style
                    {
                        out.push(UiCommand::SetBackground(style));
                    }
                }

                ui.separator();

                if ui
                    .add_enabled(vm.can_undo, egui::Button::new("Undo (4)"))
                    .clicked()
                {
                    out.push(UiCommand::Undo);
                }
                if ui
                    .add_enabled(vm.can_redo, egui::Button::new("Redo (5)"))
                    .clicked()
                {
                    out.push(UiCommand::Redo);
                }
                if ui
                    .add_enabled(vm.stroke_count > 0, egui::Button::new("Leeren"))
                    .clicked()
                {
                    out.push(UiCommand::Clear);
                }
                if ui.button("Speichern").clicked() {
                    out.push(UiCommand::Save);
                }
            });
        });
    }

    fn draw_sidebar(&mut self, ui: &mut egui::Ui, vm: &UiViewModel<'_>, out: &mut Vec<UiCommand>) {
        egui::Panel::left("notebooks_sidebar")
            .resizable(true)
            .default_size(240.0)
            .min_size(170.0)
            .show(ui, |ui| {
                ui.label("Ordner:");
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.workspace_input)
                            .desired_width(ui.available_width() - 80.0),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.button("Oeffnen").clicked() || enter {
                        let trimmed = self.workspace_input.trim();
                        if !trimmed.is_empty() {
                            out.push(UiCommand::OpenWorkspaceRoot(PathBuf::from(trimmed)));
                        }
                    }
                    if ui.button("R").clicked() {
                        out.push(UiCommand::RefreshWorkspace);
                    }
                });

                ui.separator();

                ui.horizontal(|ui| {
                    ui.strong("Notizbuecher");
                    if ui.small_button("+NB").clicked() {
                        self.create = Some(CreateState {
                            target: CreateTarget::Notebook,
                            buffer: String::new(),
                        });
                        self.rename = None;
                    }
                });

                if matches!(
                    self.create.as_ref().map(|c| &c.target),
                    Some(CreateTarget::Notebook)
                ) {
                    if let Some(name) = self.draw_create_input(ui, "Neues Notizbuch") {
                        out.push(UiCommand::CreateNotebook(name));
                    }
                }

                ui.separator();

                egui::ScrollArea::vertical().show(ui, |ui| {
                    for nb in vm.notebooks {
                        ui.push_id(&nb.path, |ui| {
                            self.draw_notebook(ui, nb, vm.active_page, out);
                        });
                    }
                });
            });
    }

    fn draw_notebook(
        &mut self,
        ui: &mut egui::Ui,
        nb: &crate::storage::NotebookEntry,
        active_page: Option<&Path>,
        out: &mut Vec<UiCommand>,
    ) {
        let is_renaming = self
            .rename
            .as_ref()
            .is_some_and(|r| r.kind == RenameKind::Notebook && r.path == nb.path);

        if is_renaming {
            if let Some(new_name) = self.draw_rename_input(ui) {
                out.push(UiCommand::RenameNotebook {
                    path: nb.path.clone(),
                    new_name,
                });
            }
            return;
        }

        let header = egui::CollapsingHeader::new(&nb.name)
            .id_salt(&nb.path)
            .default_open(true);
        let _ = header.show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.small_button("+Abschnitt").clicked() {
                    self.create = Some(CreateState {
                        target: CreateTarget::Section(nb.path.clone()),
                        buffer: String::new(),
                    });
                    self.rename = None;
                }
                if ui.small_button("Umb").clicked() {
                    self.rename = Some(RenameState {
                        kind: RenameKind::Notebook,
                        path: nb.path.clone(),
                        buffer: nb.name.clone(),
                    });
                    self.create = None;
                }
                if ui.small_button("X").clicked() {
                    out.push(UiCommand::DeleteNotebook(nb.path.clone()));
                }
            });

            if matches!(
                self.create.as_ref().map(|c| &c.target),
                Some(CreateTarget::Section(p)) if p == &nb.path
            ) {
                if let Some(name) = self.draw_create_input(ui, "Neuer Abschnitt") {
                    out.push(UiCommand::CreateSection {
                        notebook: nb.path.clone(),
                        name,
                    });
                }
            }

            for sec in &nb.sections {
                ui.push_id(&sec.path, |ui| {
                    self.draw_section(ui, sec, active_page, out);
                });
            }
        });
    }

    fn draw_section(
        &mut self,
        ui: &mut egui::Ui,
        sec: &crate::storage::workspace::SectionEntry,
        active_page: Option<&Path>,
        out: &mut Vec<UiCommand>,
    ) {
        let is_renaming = self
            .rename
            .as_ref()
            .is_some_and(|r| r.kind == RenameKind::Section && r.path == sec.path);

        if is_renaming {
            if let Some(new_name) = self.draw_rename_input(ui) {
                out.push(UiCommand::RenameSection {
                    path: sec.path.clone(),
                    new_name,
                });
            }
            return;
        }

        let header = egui::CollapsingHeader::new(&sec.name)
            .id_salt(&sec.path)
            .default_open(true);
        let _ = header.show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.small_button("+Seite").clicked() {
                    self.create = Some(CreateState {
                        target: CreateTarget::Page(sec.path.clone()),
                        buffer: String::new(),
                    });
                    self.rename = None;
                }
                if ui.small_button("Umb").clicked() {
                    self.rename = Some(RenameState {
                        kind: RenameKind::Section,
                        path: sec.path.clone(),
                        buffer: sec.name.clone(),
                    });
                    self.create = None;
                }
                if ui.small_button("X").clicked() {
                    out.push(UiCommand::DeleteSection(sec.path.clone()));
                }
            });

            if matches!(
                self.create.as_ref().map(|c| &c.target),
                Some(CreateTarget::Page(p)) if p == &sec.path
            ) {
                if let Some(name) = self.draw_create_input(ui, "Neue Seite") {
                    out.push(UiCommand::CreatePage {
                        section: sec.path.clone(),
                        name,
                    });
                }
            }

            for page in &sec.pages {
                let is_page_renaming = self
                    .rename
                    .as_ref()
                    .is_some_and(|r| r.kind == RenameKind::Page && r.path == page.path);
                if is_page_renaming {
                    if let Some(new_name) = self.draw_rename_input(ui) {
                        out.push(UiCommand::RenamePage {
                            path: page.path.clone(),
                            new_name,
                        });
                    }
                    continue;
                }

                let is_active = active_page.is_some_and(|ap| ap == page.path);
                ui.push_id(&page.path, |ui| {
                    ui.horizontal(|ui| {
                        if ui.selectable_label(is_active, &page.name).clicked() {
                            out.push(UiCommand::SelectPage(page.path.clone()));
                        }
                        if ui.small_button("Umb").clicked() {
                            self.rename = Some(RenameState {
                                kind: RenameKind::Page,
                                path: page.path.clone(),
                                buffer: page.name.clone(),
                            });
                            self.create = None;
                        }
                        if ui.small_button("X").clicked() {
                            out.push(UiCommand::DeletePage(page.path.clone()));
                        }
                    });
                });
            }
        });
    }

    fn draw_create_input(&mut self, ui: &mut egui::Ui, hint: &str) -> Option<String> {
        let mut submitted = None;
        let mut cancel = false;

        if let Some(state) = self.create.as_mut() {
            ui.horizontal(|ui| {
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.buffer)
                        .hint_text(hint)
                        .desired_width(110.0),
                );
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.small_button("OK").clicked() || enter {
                    let trimmed = state.buffer.trim().to_string();
                    if !trimmed.is_empty() {
                        submitted = Some(trimmed);
                    }
                    cancel = true;
                }
                if ui.small_button("Abb").clicked() {
                    cancel = true;
                }
            });
        }

        if cancel {
            self.create = None;
        }
        submitted
    }

    fn draw_rename_input(&mut self, ui: &mut egui::Ui) -> Option<String> {
        let mut submitted = None;
        let mut cancel = false;

        if let Some(state) = self.rename.as_mut() {
            ui.horizontal(|ui| {
                let resp =
                    ui.add(egui::TextEdit::singleline(&mut state.buffer).desired_width(110.0));
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.small_button("OK").clicked() || enter {
                    let trimmed = state.buffer.trim().to_string();
                    if !trimmed.is_empty() {
                        submitted = Some(trimmed);
                    }
                    cancel = true;
                }
                if ui.small_button("Abb").clicked() {
                    cancel = true;
                }
            });
        }

        if cancel {
            self.rename = None;
        }
        submitted
    }

    fn draw_bottom_bar(&self, ui: &mut egui::Ui, vm: &UiViewModel<'_>, out: &mut Vec<UiCommand>) {
        egui::Panel::bottom("status_bar").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("- (6)").clicked() {
                    out.push(UiCommand::ZoomOut);
                }
                if ui
                    .button(format!("Zoom: {:.0}% (0)", vm.zoom * 100.0))
                    .clicked()
                {
                    out.push(UiCommand::ResetZoom);
                }
                if ui.button("+ (7)").clicked() {
                    out.push(UiCommand::ZoomIn);
                }
                ui.separator();
                ui.label(format!("Striche: {}", vm.stroke_count));
                ui.separator();
                ui.label(format!("Modus: {}", vm.effective_mode));
                ui.separator();

                let tablet_label = if !vm.tablet_connected {
                    "Nicht erkannt"
                } else if vm.tablet_in_proximity {
                    "Aktiv"
                } else {
                    "Bereit"
                };
                let mut status =
                    format!("Tablet: {tablet_label} | Druck: {:.2}", vm.tablet_pressure);
                if vm.tablet_hw_eraser {
                    status.push_str(" | HW-Radierer");
                }
                ui.label(status);

                if let Some(page) = vm.active_page {
                    if let Some(name) = page.file_stem().and_then(|s| s.to_str()) {
                        ui.separator();
                        ui.label(format!("Seite: {name}"));
                    }
                }

                ui.separator();
                let (save_text, save_color) = match vm.save_status {
                    SaveStatus::Saved => {
                        ("Gespeichert".to_string(), Color32::from_rgb(30, 120, 45))
                    }
                    SaveStatus::AutoSaved => (
                        "Auto-gespeichert".to_string(),
                        Color32::from_rgb(30, 120, 45),
                    ),
                    SaveStatus::Unsaved => (
                        "Ungespeichert...".to_string(),
                        Color32::from_rgb(175, 115, 20),
                    ),
                    SaveStatus::Error(err) => {
                        (format!("Fehler: {err}"), Color32::from_rgb(190, 45, 45))
                    }
                };
                ui.label(RichText::new(save_text).color(save_color));

                if let Some(msg) = vm.status_message {
                    ui.separator();
                    ui.label(msg);
                }
            });
        });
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
