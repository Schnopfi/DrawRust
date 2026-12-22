use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Painter, Pos2, Rect,
    Stroke, StrokeKind, Vec2,
};

use crate::model::TextFont;

pub const FONT_FAMILY_CASCADIA: &str = "cascadia_code";
pub const FONT_FAMILY_SERIF: &str = "serif";

/// Registers bundled Cascadia Code and an optional system Serif font alongside egui defaults.
pub fn register_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        FONT_FAMILY_CASCADIA.to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../assets/fonts/CascadiaCode-Regular.ttf"
        ))),
    );
    let mut cascadia_chain = vec![FONT_FAMILY_CASCADIA.to_owned()];
    if let Some(mono_fallbacks) = fonts.families.get(&FontFamily::Monospace) {
        cascadia_chain.extend(mono_fallbacks.iter().cloned());
    }
    fonts.families.insert(
        FontFamily::Name(FONT_FAMILY_CASCADIA.into()),
        cascadia_chain,
    );

    let mut serif_chain = Vec::new();
    #[cfg(target_os = "windows")]
    let serif_candidates = [
        r"C:\Windows\Fonts\georgia.ttf",
        r"C:\Windows\Fonts\times.ttf",
    ];
    #[cfg(not(target_os = "windows"))]
    let serif_candidates = [
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSerif.ttf",
    ];
    for candidate in serif_candidates {
        if let Ok(bytes) = std::fs::read(candidate) {
            fonts.font_data.insert(
                "system_serif".to_owned(),
                Arc::new(FontData::from_owned(bytes)),
            );
            serif_chain.push("system_serif".to_owned());
            break;
        }
    }
    if let Some(prop_fallbacks) = fonts.families.get(&FontFamily::Proportional) {
        serif_chain.extend(prop_fallbacks.iter().cloned());
    }
    fonts
        .families
        .insert(FontFamily::Name(FONT_FAMILY_SERIF.into()), serif_chain);

    ctx.set_fonts(fonts);
}

/// Maps a document `TextFont` choice to the matching egui `FontId`.
pub fn text_font_id(font: TextFont, size: f32) -> FontId {
    match font {
        TextFont::Sans => FontId::proportional(size),
        TextFont::CascadiaCode => FontId::new(size, FontFamily::Name(FONT_FAMILY_CASCADIA.into())),
        TextFont::Mono => FontId::monospace(size),
        TextFont::Serif => FontId::new(size, FontFamily::Name(FONT_FAMILY_SERIF.into())),
    }
}

/// Complete theme color palette supporting both Warm Journal (Light) and Catppuccin Mocha (Dark).
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub titlebar_bg: Color32,
    pub toolbar_bg: Color32,
    pub sidebar_bg: Color32,
    pub statusbar_bg: Color32,

    pub surface: Color32,
    pub surface_hover: Color32,

    pub border_subtle: Color32,
    pub border_strong: Color32,

    pub accent: Color32,
    pub accent_soft: Color32,
    pub accent_border: Color32,

    pub text_primary: Color32,
    pub text_secondary: Color32,

    pub status_ok: Color32,
    pub status_warn: Color32,
    pub status_err: Color32,

    pub close_hover_bg: Color32,

    pub scroll_cap_wood: Color32,
    pub scroll_cap_paper: Color32,
    pub text_edit_bg: Color32,
    pub shadow_color: Color32,

    pub bookmark_colors: [Color32; 6],
}

impl Palette {
    /// Calm, modern, subtly warm journal light palette.
    pub fn light() -> Self {
        Self {
            titlebar_bg: Color32::from_rgb(234, 229, 219), // #EAE5DB
            toolbar_bg: Color32::from_rgb(245, 242, 236),  // #F5F2EC
            sidebar_bg: Color32::from_rgb(247, 244, 238),  // #F7F4EE
            statusbar_bg: Color32::from_rgb(242, 239, 233), // #F2EFE9

            surface: Color32::from_rgb(252, 251, 248), // #FCFBF8
            surface_hover: Color32::from_rgb(239, 233, 221), // #EFE9DD

            border_subtle: Color32::from_rgb(220, 213, 200), // #DCD5C8
            border_strong: Color32::from_rgb(196, 185, 166), // #C4B9A6

            accent: Color32::from_rgb(181, 110, 43), // #B56E2B
            accent_soft: Color32::from_rgb(242, 228, 206), // #F2E4CE
            accent_border: Color32::from_rgb(201, 138, 70), // #C98A46

            text_primary: Color32::from_rgb(36, 33, 29), // #24211D
            text_secondary: Color32::from_rgb(107, 100, 90), // #6B645A

            status_ok: Color32::from_rgb(47, 133, 90), // #2F855A
            status_warn: Color32::from_rgb(196, 127, 23), // #C47F17
            status_err: Color32::from_rgb(197, 48, 48), // #C53030

            close_hover_bg: Color32::from_rgb(217, 68, 68), // #D94444

            scroll_cap_wood: Color32::from_rgb(158, 123, 86), // #9E7B56
            scroll_cap_paper: Color32::from_rgb(243, 237, 226), // #F3EDE2
            text_edit_bg: Color32::from_rgba_unmultiplied(255, 255, 252, 238),
            shadow_color: Color32::from_rgba_unmultiplied(36, 33, 29, 26),

            bookmark_colors: [
                Color32::from_rgb(192, 86, 75),  // #C0564B
                Color32::from_rgb(74, 119, 163), // #4A77A3
                Color32::from_rgb(78, 140, 87),  // #4E8C57
                Color32::from_rgb(126, 92, 160), // #7E5CA0
                Color32::from_rgb(196, 136, 53), // #C48835
                Color32::from_rgb(63, 135, 130), // #3F8782
            ],
        }
    }

    /// Official Catppuccin Mocha dark palette.
    pub fn mocha() -> Self {
        Self {
            titlebar_bg: Color32::from_rgb(17, 17, 27), // Crust #11111B
            toolbar_bg: Color32::from_rgb(30, 30, 46),  // Base #1E1E2E
            sidebar_bg: Color32::from_rgb(24, 24, 37),  // Mantle #181825
            statusbar_bg: Color32::from_rgb(24, 24, 37), // Mantle #181825

            surface: Color32::from_rgb(49, 50, 68), // Surface0 #313244
            surface_hover: Color32::from_rgb(69, 71, 90), // Surface1 #45475A

            border_subtle: Color32::from_rgb(49, 50, 68), // Surface0 #313244
            border_strong: Color32::from_rgb(88, 91, 112), // Surface2 #585B70

            accent: Color32::from_rgb(203, 166, 247), // Mauve #CBA6F7
            accent_soft: Color32::from_rgb(50, 43, 70), // subtle Mauve tint #322B46
            accent_border: Color32::from_rgb(180, 146, 228), // #B492E4

            text_primary: Color32::from_rgb(205, 214, 244), // Text #CDD6F4
            text_secondary: Color32::from_rgb(166, 173, 200), // Subtext0 #A6ADC8

            status_ok: Color32::from_rgb(166, 227, 161), // Green #A6E3A1
            status_warn: Color32::from_rgb(249, 226, 175), // Yellow #F9E2AF
            status_err: Color32::from_rgb(243, 139, 168), // Red #F38BA8

            close_hover_bg: Color32::from_rgb(224, 90, 114), // #E05A72

            scroll_cap_wood: Color32::from_rgb(88, 91, 112), // Surface2 #585B70
            scroll_cap_paper: Color32::from_rgb(49, 50, 68), // Surface0 #313244
            text_edit_bg: Color32::from_rgba_unmultiplied(255, 255, 252, 242),
            shadow_color: Color32::from_rgba_unmultiplied(10, 10, 18, 95),

            bookmark_colors: [
                Color32::from_rgb(243, 139, 168), // Red #F38BA8
                Color32::from_rgb(137, 180, 250), // Blue #89B4FA
                Color32::from_rgb(166, 227, 161), // Green #A6E3A1
                Color32::from_rgb(203, 166, 247), // Mauve #CBA6F7
                Color32::from_rgb(250, 179, 135), // Peach #FAB387
                Color32::from_rgb(148, 226, 213), // Teal #94E2D5
            ],
        }
    }
}

pub fn palette(dark_mode: bool) -> Palette {
    if dark_mode {
        Palette::mocha()
    } else {
        Palette::light()
    }
}

/// Configures egui visuals for the active Light (Warm Journal) or Dark (Catppuccin Mocha) theme.
pub fn apply_theme(ctx: &egui::Context, dark_mode: bool) {
    let pal = palette(dark_mode);
    let mut visuals = if dark_mode {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.override_text_color = Some(pal.text_primary);
    visuals.panel_fill = pal.toolbar_bg;
    visuals.window_fill = pal.surface;
    visuals.extreme_bg_color = if dark_mode {
        pal.sidebar_bg
    } else {
        pal.surface
    };
    visuals.faint_bg_color = pal.surface_hover;
    visuals.window_stroke = Stroke::new(1.0, pal.border_strong);
    visuals.window_corner_radius = CornerRadius::same(7);
    visuals.menu_corner_radius = CornerRadius::same(6);
    visuals.window_shadow = egui::Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: pal.shadow_color,
    };
    visuals.popup_shadow = egui::Shadow {
        offset: [0, 3],
        blur: 10,
        spread: 0,
        color: pal.shadow_color,
    };

    visuals.widgets.noninteractive.bg_fill = pal.toolbar_bg;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(5);

    visuals.widgets.inactive.bg_fill = pal.surface;
    visuals.widgets.inactive.weak_bg_fill = pal.surface;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.border_strong);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(5);

    visuals.widgets.hovered.bg_fill = pal.surface_hover;
    visuals.widgets.hovered.weak_bg_fill = pal.surface_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.accent_border);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(5);

    visuals.widgets.active.bg_fill = pal.accent_soft;
    visuals.widgets.active.weak_bg_fill = pal.accent_soft;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, pal.accent_border);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(5);

    visuals.selection.bg_fill = pal.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0, pal.accent_border);

    ctx.set_visuals(visuals);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        ctx.style_mut_of(theme, |s| {
            s.animation_time = 0.06;
            s.text_styles
                .insert(egui::TextStyle::Small, egui::FontId::proportional(11.5));
            s.text_styles
                .insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
            s.text_styles
                .insert(egui::TextStyle::Button, egui::FontId::proportional(13.5));
            s.text_styles
                .insert(egui::TextStyle::Heading, egui::FontId::proportional(18.0));
            s.text_styles
                .insert(egui::TextStyle::Monospace, egui::FontId::monospace(13.5));
            s.spacing.interact_size.y = 24.0;
            s.spacing.button_padding = egui::Vec2::new(10.0, 5.0);
            s.spacing.item_spacing = egui::Vec2::new(8.0, 6.0);
            s.spacing.window_margin = egui::Margin::same(14);
        });
    }
}

/// Paints a sleek, minimal anti-aliased scroll cap bar along `[x_min, x_max]`.
pub fn paint_scroll_edge_bar(
    painter: &Painter,
    x_min: f32,
    x_max: f32,
    y_edge: f32,
    is_top: bool,
    pal: &Palette,
) {
    if x_max - x_min < 40.0 {
        return;
    }
    let bar_h = 8.0;
    let y0 = if is_top { y_edge } else { y_edge - bar_h };
    let y1 = y0 + bar_h;

    let shadow_rect = if is_top {
        Rect::from_min_max(Pos2::new(x_min, y1), Pos2::new(x_max, y1 + 4.0))
    } else {
        Rect::from_min_max(Pos2::new(x_min, y0 - 4.0), Pos2::new(x_max, y0))
    };
    painter.rect_filled(shadow_rect, CornerRadius::ZERO, pal.shadow_color);

    let rod_rect = Rect::from_min_max(Pos2::new(x_min - 4.0, y0), Pos2::new(x_max + 4.0, y1));
    painter.rect_filled(rod_rect, CornerRadius::same(3), pal.scroll_cap_paper);
    painter.rect_stroke(
        rod_rect,
        CornerRadius::same(3),
        Stroke::new(1.0, pal.border_strong),
        StrokeKind::Inside,
    );

    for cap_x in [rod_rect.left() - 6.0, rod_rect.right() - 2.0] {
        let cap_rect = Rect::from_min_size(Pos2::new(cap_x, y0 - 1.0), Vec2::new(8.0, bar_h + 2.0));
        painter.rect_filled(cap_rect, CornerRadius::same(3), pal.scroll_cap_wood);
    }
}
