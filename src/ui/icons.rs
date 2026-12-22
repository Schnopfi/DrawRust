use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};

use crate::model::{BackgroundStyle, ShapeKind};

/// Clean open book / journal emblem.
pub fn paint_book_emblem(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let w = rect.width() * 0.42;
    let h = rect.height() * 0.34;
    let s = Stroke::new(1.5, color);

    // Left page
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x, c.y - h + 1.5),
            Pos2::new(c.x - w, c.y - h),
            Pos2::new(c.x - w, c.y + h - 1.5),
            Pos2::new(c.x, c.y + h),
        ],
        s,
    ));
    // Right page
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x, c.y - h + 1.5),
            Pos2::new(c.x + w, c.y - h),
            Pos2::new(c.x + w, c.y + h - 1.5),
            Pos2::new(c.x, c.y + h),
        ],
        s,
    ));
    // Center spine
    painter.line_segment([Pos2::new(c.x, c.y - h + 1.5), Pos2::new(c.x, c.y + h)], s);
}

/// Clean sidebar toggle icon (rectangle with left divider).
pub fn paint_sidebar_icon(painter: &Painter, rect: Rect, color: Color32) {
    let r = rect.shrink(rect.width() * 0.16);
    painter.rect_stroke(
        r,
        CornerRadius::same(2),
        Stroke::new(1.4, color),
        StrokeKind::Inside,
    );
    let div_x = r.left() + r.width() * 0.36;
    painter.line_segment(
        [Pos2::new(div_x, r.top()), Pos2::new(div_x, r.bottom())],
        Stroke::new(1.4, color),
    );
}

/// Clean angled pen / stylus icon.
pub fn paint_pen_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width() * 0.34;
    let stroke = Stroke::new(1.5, color);

    let tip = Pos2::new(c.x - s, c.y + s);
    let body_bl = Pos2::new(c.x - s * 0.65, c.y + s * 0.1);
    let body_tr = Pos2::new(c.x + s * 0.55, c.y - s);
    let body_br = Pos2::new(c.x + s, c.y - s * 0.55);
    let body_mid = Pos2::new(c.x - s * 0.1, c.y + s * 0.65);

    painter.add(Shape::closed_line(
        vec![tip, body_bl, body_tr, body_br, body_mid],
        stroke,
    ));
    painter.line_segment([body_bl, body_mid], Stroke::new(1.2, color));
}

/// Clean angled eraser icon.
pub fn paint_eraser_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width() * 0.34;
    let stroke = Stroke::new(1.5, color);

    let p0 = Pos2::new(c.x - s * 0.85, c.y + s * 0.35);
    let p1 = Pos2::new(c.x + s * 0.25, c.y - s * 0.75);
    let p2 = Pos2::new(c.x + s * 0.9, c.y - s * 0.1);
    let p3 = Pos2::new(c.x - s * 0.2, c.y + s * 0.95);
    let p4 = Pos2::new(c.x - s * 0.85, c.y + s * 0.35);

    painter.add(Shape::line(vec![p0, p1, p2, p3, p4], stroke));
    painter.line_segment(
        [
            Pos2::new(c.x - s * 0.32, c.y - s * 0.18),
            Pos2::new(c.x + s * 0.33, c.y + s * 0.45),
        ],
        Stroke::new(1.2, color),
    );
    // Baseline swipe
    painter.line_segment(
        [
            Pos2::new(c.x - s * 0.2, c.y + s * 0.95),
            Pos2::new(c.x + s * 0.9, c.y + s * 0.95),
        ],
        Stroke::new(1.4, color),
    );
}

/// Clean 4-way move / pan icon.
pub fn paint_pan_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width() * 0.36;
    let a = r * 0.36;
    let s = Stroke::new(1.4, color);

    // Crosshairs
    painter.line_segment([Pos2::new(c.x - r, c.y), Pos2::new(c.x + r, c.y)], s);
    painter.line_segment([Pos2::new(c.x, c.y - r), Pos2::new(c.x, c.y + r)], s);

    // Arrow heads
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x - a, c.y - r + a),
            Pos2::new(c.x, c.y - r),
            Pos2::new(c.x + a, c.y - r + a),
        ],
        s,
    ));
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x - a, c.y + r - a),
            Pos2::new(c.x, c.y + r),
            Pos2::new(c.x + a, c.y + r - a),
        ],
        s,
    ));
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x - r + a, c.y - a),
            Pos2::new(c.x - r, c.y),
            Pos2::new(c.x - r + a, c.y + a),
        ],
        s,
    ));
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x + r - a, c.y - a),
            Pos2::new(c.x + r, c.y),
            Pos2::new(c.x + r - a, c.y + a),
        ],
        s,
    ));
}

/// Crisp curved Undo arrow.
pub fn paint_undo_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width() * 0.32;
    let stroke = Stroke::new(1.5, color);

    painter.add(Shape::line(
        vec![
            Pos2::new(c.x - s, c.y - s * 0.15),
            Pos2::new(c.x + s * 0.25, c.y - s * 0.15),
            Pos2::new(c.x + s * 0.85, c.y + s * 0.2),
            Pos2::new(c.x + s * 0.85, c.y + s * 0.65),
            Pos2::new(c.x + s * 0.25, c.y + s * 0.9),
        ],
        stroke,
    ));
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x - s * 0.4, c.y - s * 0.72),
            Pos2::new(c.x - s, c.y - s * 0.15),
            Pos2::new(c.x - s * 0.4, c.y + s * 0.42),
        ],
        stroke,
    ));
}

/// Crisp curved Redo arrow.
pub fn paint_redo_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width() * 0.32;
    let stroke = Stroke::new(1.5, color);

    painter.add(Shape::line(
        vec![
            Pos2::new(c.x + s, c.y - s * 0.15),
            Pos2::new(c.x - s * 0.25, c.y - s * 0.15),
            Pos2::new(c.x - s * 0.85, c.y + s * 0.2),
            Pos2::new(c.x - s * 0.85, c.y + s * 0.65),
            Pos2::new(c.x - s * 0.25, c.y + s * 0.9),
        ],
        stroke,
    ));
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x + s * 0.4, c.y - s * 0.72),
            Pos2::new(c.x + s, c.y - s * 0.15),
            Pos2::new(c.x + s * 0.4, c.y + s * 0.42),
        ],
        stroke,
    ));
}

/// Clean folder outline icon.
pub fn paint_folder_icon(painter: &Painter, rect: Rect, color: Color32) {
    let r = rect.shrink2(Vec2::new(rect.width() * 0.12, rect.height() * 0.2));
    let tab_x = r.left() + r.width() * 0.42;
    let tab_y = r.top() + r.height() * 0.26;
    let pts = vec![
        Pos2::new(r.left(), r.bottom()),
        Pos2::new(r.left(), r.top()),
        Pos2::new(tab_x - 1.5, r.top()),
        Pos2::new(tab_x + 1.5, tab_y),
        Pos2::new(r.right(), tab_y),
        Pos2::new(r.right(), r.bottom()),
    ];
    painter.add(Shape::closed_line(pts, Stroke::new(1.4, color)));
}

/// Crisp `+` icon.
pub fn paint_plus_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width() * 0.28;
    let s = Stroke::new(1.6, color);
    painter.line_segment([Pos2::new(c.x - r, c.y), Pos2::new(c.x + r, c.y)], s);
    painter.line_segment([Pos2::new(c.x, c.y - r), Pos2::new(c.x, c.y + r)], s);
}

/// Crisp mini pencil icon for rename buttons.
pub fn paint_pencil_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width() * 0.3;
    let s = Stroke::new(1.3, color);
    painter.line_segment(
        [Pos2::new(c.x - r, c.y + r), Pos2::new(c.x + r, c.y - r)],
        s,
    );
    painter.line_segment(
        [
            Pos2::new(c.x - r, c.y + r),
            Pos2::new(c.x - r * 0.3, c.y + r * 0.85),
        ],
        s,
    );
    painter.line_segment(
        [
            Pos2::new(c.x - r, c.y + r),
            Pos2::new(c.x - r * 0.85, c.y + r * 0.3),
        ],
        s,
    );
}

/// Crisp mini trash can icon for delete / clear buttons.
pub fn paint_trash_icon(painter: &Painter, rect: Rect, color: Color32) {
    let r = rect.shrink2(Vec2::new(rect.width() * 0.2, rect.height() * 0.16));
    let s = Stroke::new(1.3, color);
    let lid_y = r.top() + r.height() * 0.22;
    painter.line_segment(
        [
            Pos2::new(r.left() - 1.0, lid_y),
            Pos2::new(r.right() + 1.0, lid_y),
        ],
        s,
    );
    painter.line_segment(
        [
            Pos2::new(r.center().x - 2.0, r.top()),
            Pos2::new(r.center().x + 2.0, r.top()),
        ],
        s,
    );
    let body = Rect::from_min_max(
        Pos2::new(r.left() + 0.5, lid_y + 1.0),
        Pos2::new(r.right() - 0.5, r.bottom()),
    );
    painter.rect_stroke(body, CornerRadius::same(1), s, StrokeKind::Inside);
}

/// Crisp mini preview icon for document background styles.
pub fn paint_pattern_icon(painter: &Painter, rect: Rect, style: BackgroundStyle, color: Color32) {
    let r = rect.shrink(5.0);
    let s = Stroke::new(1.1, color);

    match style {
        BackgroundStyle::Blank => {
            painter.rect_stroke(r, CornerRadius::same(1), s, StrokeKind::Inside);
        }
        BackgroundStyle::Grid => {
            painter.rect_stroke(r, CornerRadius::same(1), s, StrokeKind::Inside);
            for frac in [1.0 / 3.0, 2.0 / 3.0] {
                let x = r.left() + r.width() * frac;
                let y = r.top() + r.height() * frac;
                painter.line_segment([Pos2::new(x, r.top()), Pos2::new(x, r.bottom())], s);
                painter.line_segment([Pos2::new(r.left(), y), Pos2::new(r.right(), y)], s);
            }
        }
        BackgroundStyle::Lined => {
            for frac in [0.22, 0.5, 0.78] {
                let y = r.top() + r.height() * frac;
                painter.line_segment([Pos2::new(r.left(), y), Pos2::new(r.right(), y)], s);
            }
        }
        BackgroundStyle::Dots => {
            for fx in [0.2, 0.5, 0.8] {
                for fy in [0.2, 0.5, 0.8] {
                    painter.circle_filled(
                        Pos2::new(r.left() + r.width() * fx, r.top() + r.height() * fy),
                        1.2,
                        color,
                    );
                }
            }
        }
    }
}

/// Standard minimize glyph (`—`).
pub fn paint_win_minimize(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    painter.line_segment(
        [
            Pos2::new(c.x - 5.0, c.y + 0.5),
            Pos2::new(c.x + 5.0, c.y + 0.5),
        ],
        Stroke::new(1.3, color),
    );
}

/// Standard maximize glyph (`□`).
pub fn paint_win_maximize(painter: &Painter, rect: Rect, color: Color32) {
    let r = Rect::from_center_size(rect.center(), Vec2::splat(9.5));
    painter.rect_stroke(
        r,
        CornerRadius::ZERO,
        Stroke::new(1.3, color),
        StrokeKind::Inside,
    );
}

/// Standard restore glyph (two overlapping squares).
pub fn paint_win_restore(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = Stroke::new(1.2, color);
    let front = Rect::from_center_size(Pos2::new(c.x - 1.2, c.y + 1.2), Vec2::splat(7.5));
    painter.rect_stroke(front, CornerRadius::ZERO, s, StrokeKind::Inside);
    let back_top_left = Pos2::new(c.x - 2.0, c.y - 4.8);
    let back_top_right = Pos2::new(c.x + 4.8, c.y - 4.8);
    let back_bot_right = Pos2::new(c.x + 4.8, c.y + 2.0);
    painter.add(Shape::line(
        vec![back_top_left, back_top_right, back_bot_right],
        s,
    ));
}

/// Standard close glyph (`×`).
pub fn paint_win_close(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = 4.5;
    let s = Stroke::new(1.35, color);
    painter.line_segment(
        [Pos2::new(c.x - r, c.y - r), Pos2::new(c.x + r, c.y + r)],
        s,
    );
    painter.line_segment(
        [Pos2::new(c.x + r, c.y - r), Pos2::new(c.x - r, c.y + r)],
        s,
    );
}

/// Angled chisel-tip highlighter marker icon.
pub fn paint_highlighter_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width() * 0.34;
    let stroke = Stroke::new(1.4, color);

    let pts = vec![
        Pos2::new(c.x - s * 0.55, c.y + s * 0.2),
        Pos2::new(c.x + s * 0.25, c.y - s * 0.9),
        Pos2::new(c.x + s * 0.9, c.y - s * 0.3),
        Pos2::new(c.x + s * 0.1, c.y + s * 0.78),
    ];
    painter.add(Shape::closed_line(pts, stroke));
    // Chisel nib underline
    painter.line_segment(
        [
            Pos2::new(c.x - s * 0.88, c.y + s * 0.78),
            Pos2::new(c.x - s * 0.18, c.y + s * 0.78),
        ],
        Stroke::new(2.2, color),
    );
}

/// Crisp geometric shape icon (Line, Arrow, Rectangle, Ellipse, Axes).
pub fn paint_shape_icon(painter: &Painter, rect: Rect, kind: ShapeKind, color: Color32) {
    let c = rect.center();
    let r = rect.width() * 0.32;
    let s = Stroke::new(1.45, color);

    match kind {
        ShapeKind::Line => {
            painter.line_segment(
                [Pos2::new(c.x - r, c.y + r), Pos2::new(c.x + r, c.y - r)],
                s,
            );
        }
        ShapeKind::Arrow => {
            let tip = Pos2::new(c.x + r, c.y - r);
            painter.line_segment([Pos2::new(c.x - r, c.y + r), tip], s);
            painter.add(Shape::line(
                vec![
                    Pos2::new(tip.x - r * 0.8, tip.y),
                    tip,
                    Pos2::new(tip.x, tip.y + r * 0.8),
                ],
                s,
            ));
        }
        ShapeKind::Rectangle => {
            let box_r = Rect::from_center_size(c, Vec2::new(r * 2.0, r * 1.55));
            painter.rect_stroke(box_r, CornerRadius::same(1), s, StrokeKind::Inside);
        }
        ShapeKind::Ellipse => {
            painter.circle_stroke(c, r * 0.92, s);
        }
        ShapeKind::Axes => {
            // Horizontal X axis
            painter.line_segment([Pos2::new(c.x - r, c.y), Pos2::new(c.x + r, c.y)], s);
            // Vertical Y axis
            painter.line_segment([Pos2::new(c.x, c.y + r), Pos2::new(c.x, c.y - r)], s);
            // Small arrowheads
            let a = r * 0.36;
            painter.add(Shape::line(
                vec![
                    Pos2::new(c.x + r - a, c.y - a * 0.7),
                    Pos2::new(c.x + r, c.y),
                    Pos2::new(c.x + r - a, c.y + a * 0.7),
                ],
                s,
            ));
            painter.add(Shape::line(
                vec![
                    Pos2::new(c.x - a * 0.7, c.y - r + a),
                    Pos2::new(c.x, c.y - r),
                    Pos2::new(c.x + a * 0.7, c.y - r + a),
                ],
                s,
            ));
        }
    }
}

/// Dashed lasso selection loop icon.
pub fn paint_lasso_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let rx = rect.width() * 0.33;
    let ry = rect.height() * 0.27;
    let segs = 12usize;
    let s = Stroke::new(1.4, color);

    for i in (0..segs).step_by(2) {
        let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let a1 = ((i as f32 + 1.0) / segs as f32) * std::f32::consts::TAU;
        let p0 = Pos2::new(c.x + a0.cos() * rx, c.y - 1.0 + a0.sin() * ry);
        let p1 = Pos2::new(c.x + a1.cos() * rx, c.y - 1.0 + a1.sin() * ry);
        painter.line_segment([p0, p1], s);
    }
    // Small knot tail at bottom
    painter.circle_stroke(Pos2::new(c.x, c.y + ry + 0.5), 1.6, s);
}

/// Crisp capital `T` icon for text boxes.
pub fn paint_text_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let w = rect.width() * 0.3;
    let h = rect.height() * 0.31;
    let s = Stroke::new(1.55, color);

    painter.line_segment(
        [Pos2::new(c.x - w, c.y - h), Pos2::new(c.x + w, c.y - h)],
        s,
    );
    painter.line_segment([Pos2::new(c.x, c.y - h), Pos2::new(c.x, c.y + h)], s);
    painter.line_segment(
        [
            Pos2::new(c.x - w * 0.45, c.y + h),
            Pos2::new(c.x + w * 0.45, c.y + h),
        ],
        s,
    );
}

/// Smooth S-curve icon for handwriting smoothing toggle.
pub fn paint_smooth_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width() * 0.34;
    let pts = vec![
        Pos2::new(c.x - r, c.y + r * 0.55),
        Pos2::new(c.x - r * 0.45, c.y - r * 0.65),
        Pos2::new(c.x, c.y - r * 0.1),
        Pos2::new(c.x + r * 0.45, c.y + r * 0.65),
        Pos2::new(c.x + r, c.y - r * 0.55),
    ];
    painter.add(Shape::line(pts, Stroke::new(1.5, color)));
}

/// Clean export icon (tray with upward arrow).
pub fn paint_export_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width() * 0.32;
    let s = Stroke::new(1.4, color);

    // Tray
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x - r, c.y + r * 0.25),
            Pos2::new(c.x - r, c.y + r),
            Pos2::new(c.x + r, c.y + r),
            Pos2::new(c.x + r, c.y + r * 0.25),
        ],
        s,
    ));
    // Up arrow
    painter.line_segment([Pos2::new(c.x, c.y + r * 0.45), Pos2::new(c.x, c.y - r)], s);
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x - r * 0.55, c.y - r * 0.4),
            Pos2::new(c.x, c.y - r),
            Pos2::new(c.x + r * 0.55, c.y - r * 0.4),
        ],
        s,
    ));
}

/// Clean tray + downward arrow icon for importing `.excalidraw` files.
pub fn paint_import_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width() * 0.32;
    let s = Stroke::new(1.4, color);

    // Tray
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x - r, c.y + r * 0.25),
            Pos2::new(c.x - r, c.y + r),
            Pos2::new(c.x + r, c.y + r),
            Pos2::new(c.x + r, c.y + r * 0.25),
        ],
        s,
    ));
    // Down arrow
    painter.line_segment([Pos2::new(c.x, c.y - r), Pos2::new(c.x, c.y + r * 0.42)], s);
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x - r * 0.55, c.y - r * 0.12),
            Pos2::new(c.x, c.y + r * 0.42),
            Pos2::new(c.x + r * 0.55, c.y - r * 0.12),
        ],
        s,
    ));
}

/// Crisp overlapping rectangles copy icon.
pub fn paint_copy_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let sz = Vec2::new(rect.width() * 0.42, rect.height() * 0.46);
    let s = Stroke::new(1.3, color);
    let front = Rect::from_center_size(Pos2::new(c.x - 1.5, c.y + 1.5), sz);
    painter.rect_stroke(front, CornerRadius::same(1), s, StrokeKind::Inside);
    let back_min = Pos2::new(front.left() + 3.0, front.top() - 3.0);
    let back_max = Pos2::new(front.right() + 3.0, front.bottom() - 3.0);
    painter.add(Shape::line(
        vec![
            Pos2::new(back_min.x, front.top()),
            back_min,
            Pos2::new(back_max.x, back_min.y),
            back_max,
            Pos2::new(front.right(), back_max.y),
        ],
        s,
    ));
}

/// Clean sun icon for switching back to Light Mode.
pub fn paint_sun_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width() * 0.19;
    let s = Stroke::new(1.35, color);
    painter.circle_stroke(c, r, s);
    let inner = r + 2.2;
    let outer = r + 4.0;
    for i in 0..8 {
        let a = (i as f32 / 8.0) * std::f32::consts::TAU;
        let dir = Vec2::new(a.cos(), a.sin());
        painter.line_segment([c + dir * inner, c + dir * outer], s);
    }
}

/// Clean crescent moon icon for switching to Catppuccin Mocha Dark Mode.
pub fn paint_moon_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width() * 0.29;
    let mut pts = Vec::with_capacity(18);
    // Outer arc from 35° to 305°
    for i in 0..=10 {
        let t = i as f32 / 10.0;
        let a = (35.0_f32 + t * 270.0).to_radians();
        pts.push(Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r));
    }
    // Inner crescent curve back to start
    let ic = Pos2::new(c.x + r * 0.42, c.y - r * 0.12);
    let ir = r * 0.72;
    for i in 0..=8 {
        let t = i as f32 / 8.0;
        let a = (275.0_f32 - t * 210.0).to_radians();
        pts.push(Pos2::new(ic.x + a.cos() * ir, ic.y + a.sin() * ir));
    }
    painter.add(Shape::closed_line(pts, Stroke::new(1.35, color)));
}

/// Clean zigzag scribble-to-erase icon.
pub fn paint_scribble_erase_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width() * 0.31;
    let pts = vec![
        Pos2::new(c.x - r, c.y - r * 0.65),
        Pos2::new(c.x + r, c.y - r * 0.45),
        Pos2::new(c.x - r * 0.85, c.y + r * 0.05),
        Pos2::new(c.x + r * 0.85, c.y + r * 0.25),
        Pos2::new(c.x - r * 0.7, c.y + r * 0.75),
    ];
    painter.add(Shape::line(pts, Stroke::new(1.5, color)));
}

/// Up arrow to a top bar (jump to start of content).
pub fn paint_jump_top_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.30;
    let s = Stroke::new(1.6, color);
    painter.line_segment(
        [
            Pos2::new(c.x - r * 0.85, c.y - r * 0.78),
            Pos2::new(c.x + r * 0.85, c.y - r * 0.78),
        ],
        s,
    );
    painter.line_segment(
        [
            Pos2::new(c.x, c.y + r * 0.82),
            Pos2::new(c.x, c.y - r * 0.35),
        ],
        s,
    );
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x - r * 0.58, c.y + r * 0.22),
            Pos2::new(c.x, c.y - r * 0.35),
            Pos2::new(c.x + r * 0.58, c.y + r * 0.22),
        ],
        s,
    ));
}

/// Down arrow to a bottom bar (jump to end of content).
pub fn paint_jump_bottom_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.30;
    let s = Stroke::new(1.6, color);
    painter.line_segment(
        [
            Pos2::new(c.x - r * 0.85, c.y + r * 0.78),
            Pos2::new(c.x + r * 0.85, c.y + r * 0.78),
        ],
        s,
    );
    painter.line_segment(
        [
            Pos2::new(c.x, c.y - r * 0.82),
            Pos2::new(c.x, c.y + r * 0.35),
        ],
        s,
    );
    painter.add(Shape::line(
        vec![
            Pos2::new(c.x - r * 0.58, c.y - r * 0.22),
            Pos2::new(c.x, c.y + r * 0.35),
            Pos2::new(c.x + r * 0.58, c.y - r * 0.22),
        ],
        s,
    ));
}
