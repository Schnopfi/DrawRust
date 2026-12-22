use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use super::{CanvasImage, Document, Stroke, TextBox};

#[derive(Debug, Clone)]
pub enum HistoryAction {
    AddStroke(Stroke),
    AddStrokes(Vec<Stroke>),
    RemoveStrokes(Vec<(usize, Stroke)>),
    Clear {
        strokes: Vec<Stroke>,
        text_boxes: Vec<TextBox>,
        images: Vec<CanvasImage>,
    },
    MoveSelection {
        stroke_ids: Vec<Uuid>,
        text_ids: Vec<Uuid>,
        image_ids: Vec<Uuid>,
        delta: [f32; 2],
    },
    DeleteSelection {
        strokes: Vec<(usize, Stroke)>,
        text_boxes: Vec<(usize, TextBox)>,
        images: Vec<(usize, CanvasImage)>,
    },
    AddSelection {
        strokes: Vec<Stroke>,
        text_boxes: Vec<TextBox>,
        images: Vec<CanvasImage>,
    },
    AddTextBox(TextBox),
    EditTextBox {
        before: TextBox,
        after: TextBox,
    },
    RemoveTextBox {
        index: usize,
        text_box: TextBox,
    },
    ResizeImage {
        id: Uuid,
        before_pos: [f32; 2],
        before_size: [f32; 2],
        after_pos: [f32; 2],
        after_size: [f32; 2],
    },
    ScaleSelection {
        before_strokes: Vec<Stroke>,
        after_strokes: Vec<Stroke>,
        before_text_boxes: Vec<TextBox>,
        after_text_boxes: Vec<TextBox>,
        before_images: Vec<CanvasImage>,
        after_images: Vec<CanvasImage>,
    },
}

#[derive(Debug, Default)]
pub struct History {
    undo_stack: Vec<HistoryAction>,
    redo_stack: Vec<HistoryAction>,
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, action: HistoryAction) {
        self.undo_stack.push(action);
        self.redo_stack.clear();
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self, doc: &mut Document) -> bool {
        let Some(action) = self.undo_stack.pop() else {
            return false;
        };

        match &action {
            HistoryAction::AddStroke(stroke) => {
                if let Some(pos) = doc.strokes.iter().rposition(|s| s.id == stroke.id) {
                    doc.strokes.remove(pos);
                }
            }
            HistoryAction::AddStrokes(strokes) => {
                for stroke in strokes.iter().rev() {
                    if let Some(pos) = doc.strokes.iter().rposition(|s| s.id == stroke.id) {
                        doc.strokes.remove(pos);
                    }
                }
            }
            HistoryAction::RemoveStrokes(removed) => {
                restore_strokes(&mut doc.strokes, removed);
            }
            HistoryAction::Clear {
                strokes,
                text_boxes,
                images,
            } => {
                doc.strokes = strokes.clone();
                doc.text_boxes = text_boxes.clone();
                doc.images = images.clone();
            }
            HistoryAction::MoveSelection {
                stroke_ids,
                text_ids,
                image_ids,
                delta,
            } => {
                let neg = [-delta[0], -delta[1]];
                translate_selection(doc, stroke_ids, text_ids, image_ids, neg);
            }
            HistoryAction::DeleteSelection {
                strokes,
                text_boxes,
                images,
            } => {
                restore_strokes(&mut doc.strokes, strokes);
                restore_text_boxes(&mut doc.text_boxes, text_boxes);
                restore_images(&mut doc.images, images);
            }
            HistoryAction::AddSelection {
                strokes,
                text_boxes,
                images,
            } => {
                if !strokes.is_empty() {
                    let ids: HashSet<Uuid> = strokes.iter().map(|s| s.id).collect();
                    doc.strokes.retain(|s| !ids.contains(&s.id));
                }
                if !text_boxes.is_empty() {
                    let ids: HashSet<Uuid> = text_boxes.iter().map(|t| t.id).collect();
                    doc.text_boxes.retain(|t| !ids.contains(&t.id));
                }
                if !images.is_empty() {
                    let ids: HashSet<Uuid> = images.iter().map(|i| i.id).collect();
                    doc.images.retain(|i| !ids.contains(&i.id));
                }
            }
            HistoryAction::AddTextBox(tb) => {
                if let Some(pos) = doc.text_boxes.iter().rposition(|t| t.id == tb.id) {
                    doc.text_boxes.remove(pos);
                }
            }
            HistoryAction::EditTextBox { before, .. } => {
                if let Some(tb) = doc.text_boxes.iter_mut().find(|t| t.id == before.id) {
                    *tb = before.clone();
                }
            }
            HistoryAction::RemoveTextBox { index, text_box } => {
                let at = (*index).min(doc.text_boxes.len());
                doc.text_boxes.insert(at, text_box.clone());
            }
            HistoryAction::ResizeImage {
                id,
                before_pos,
                before_size,
                ..
            } => {
                if let Some(img) = doc.images.iter_mut().find(|i| i.id == *id) {
                    img.pos = *before_pos;
                    img.size = *before_size;
                }
            }
            HistoryAction::ScaleSelection {
                before_strokes,
                before_text_boxes,
                before_images,
                ..
            } => {
                replace_selection_snapshots(doc, before_strokes, before_text_boxes, before_images);
            }
        }

        self.redo_stack.push(action);
        true
    }

    pub fn redo(&mut self, doc: &mut Document) -> bool {
        let Some(action) = self.redo_stack.pop() else {
            return false;
        };

        match &action {
            HistoryAction::AddStroke(stroke) => {
                doc.strokes.push(stroke.clone());
            }
            HistoryAction::AddStrokes(strokes) => {
                doc.strokes.extend(strokes.iter().cloned());
            }
            HistoryAction::RemoveStrokes(removed) => {
                for (_, stroke) in removed {
                    if let Some(pos) = doc.strokes.iter().rposition(|s| s.id == stroke.id) {
                        doc.strokes.remove(pos);
                    }
                }
            }
            HistoryAction::Clear { .. } => {
                doc.strokes.clear();
                doc.text_boxes.clear();
                doc.images.clear();
            }
            HistoryAction::MoveSelection {
                stroke_ids,
                text_ids,
                image_ids,
                delta,
            } => {
                translate_selection(doc, stroke_ids, text_ids, image_ids, *delta);
            }
            HistoryAction::DeleteSelection {
                strokes,
                text_boxes,
                images,
            } => {
                if !strokes.is_empty() {
                    let ids: HashSet<Uuid> = strokes.iter().map(|(_, s)| s.id).collect();
                    doc.strokes.retain(|s| !ids.contains(&s.id));
                }
                if !text_boxes.is_empty() {
                    let ids: HashSet<Uuid> = text_boxes.iter().map(|(_, t)| t.id).collect();
                    doc.text_boxes.retain(|t| !ids.contains(&t.id));
                }
                if !images.is_empty() {
                    let ids: HashSet<Uuid> = images.iter().map(|(_, i)| i.id).collect();
                    doc.images.retain(|i| !ids.contains(&i.id));
                }
            }
            HistoryAction::AddSelection {
                strokes,
                text_boxes,
                images,
            } => {
                doc.strokes.extend(strokes.iter().cloned());
                doc.text_boxes.extend(text_boxes.iter().cloned());
                doc.images.extend(images.iter().cloned());
            }
            HistoryAction::AddTextBox(tb) => {
                doc.text_boxes.push(tb.clone());
            }
            HistoryAction::EditTextBox { after, .. } => {
                if let Some(tb) = doc.text_boxes.iter_mut().find(|t| t.id == after.id) {
                    *tb = after.clone();
                }
            }
            HistoryAction::RemoveTextBox { text_box, .. } => {
                if let Some(pos) = doc.text_boxes.iter().rposition(|t| t.id == text_box.id) {
                    doc.text_boxes.remove(pos);
                }
            }
            HistoryAction::ResizeImage {
                id,
                after_pos,
                after_size,
                ..
            } => {
                if let Some(img) = doc.images.iter_mut().find(|i| i.id == *id) {
                    img.pos = *after_pos;
                    img.size = *after_size;
                }
            }
            HistoryAction::ScaleSelection {
                after_strokes,
                after_text_boxes,
                after_images,
                ..
            } => {
                replace_selection_snapshots(doc, after_strokes, after_text_boxes, after_images);
            }
        }

        self.undo_stack.push(action);
        true
    }
}

fn replace_selection_snapshots(
    doc: &mut Document,
    strokes: &[Stroke],
    text_boxes: &[TextBox],
    images: &[CanvasImage],
) {
    if !strokes.is_empty() {
        let map: HashMap<Uuid, &Stroke> = strokes.iter().map(|s| (s.id, s)).collect();
        for s in &mut doc.strokes {
            if let Some(&snap) = map.get(&s.id) {
                *s = snap.clone();
            }
        }
    }
    if !text_boxes.is_empty() {
        let map: HashMap<Uuid, &TextBox> = text_boxes.iter().map(|tb| (tb.id, tb)).collect();
        for tb in &mut doc.text_boxes {
            if let Some(&snap) = map.get(&tb.id) {
                *tb = snap.clone();
            }
        }
    }
    if !images.is_empty() {
        let map: HashMap<Uuid, &CanvasImage> = images.iter().map(|i| (i.id, i)).collect();
        for img in &mut doc.images {
            if let Some(&snap) = map.get(&img.id) {
                *img = snap.clone();
            }
        }
    }
}

fn restore_strokes(target: &mut Vec<Stroke>, removed: &[(usize, Stroke)]) {
    let mut entries: Vec<(usize, &Stroke)> = removed.iter().map(|(i, s)| (*i, s)).collect();
    entries.sort_by_key(|(i, _)| *i);
    for (idx, stroke) in entries {
        let insert_at = idx.min(target.len());
        target.insert(insert_at, stroke.clone());
    }
}

fn restore_text_boxes(target: &mut Vec<TextBox>, removed: &[(usize, TextBox)]) {
    let mut entries: Vec<(usize, &TextBox)> = removed.iter().map(|(i, t)| (*i, t)).collect();
    entries.sort_by_key(|(i, _)| *i);
    for (idx, tb) in entries {
        let insert_at = idx.min(target.len());
        target.insert(insert_at, tb.clone());
    }
}

fn restore_images(target: &mut Vec<CanvasImage>, removed: &[(usize, CanvasImage)]) {
    let mut entries: Vec<(usize, &CanvasImage)> =
        removed.iter().map(|(i, img)| (*i, img)).collect();
    entries.sort_by_key(|(i, _)| *i);
    for (idx, img) in entries {
        let insert_at = idx.min(target.len());
        target.insert(insert_at, img.clone());
    }
}

fn translate_selection(
    doc: &mut Document,
    stroke_ids: &[Uuid],
    text_ids: &[Uuid],
    image_ids: &[Uuid],
    delta: [f32; 2],
) {
    if !stroke_ids.is_empty() {
        let set: HashSet<Uuid> = stroke_ids.iter().copied().collect();
        for stroke in &mut doc.strokes {
            if set.contains(&stroke.id) {
                stroke.translate(delta);
            }
        }
    }
    if !text_ids.is_empty() {
        let set: HashSet<Uuid> = text_ids.iter().copied().collect();
        for tb in &mut doc.text_boxes {
            if set.contains(&tb.id) {
                tb.translate(delta);
            }
        }
    }
    if !image_ids.is_empty() {
        let set: HashSet<Uuid> = image_ids.iter().copied().collect();
        for img in &mut doc.images {
            if set.contains(&img.id) {
                img.translate(delta);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::StrokePoint;

    fn sample_stroke(x: f32) -> Stroke {
        Stroke::new([0.0, 0.0, 0.0, 1.0], 3.0, StrokePoint::new(x, 0.0, 0.8))
    }

    #[test]
    fn undo_redo_add_and_remove() {
        let mut doc = Document::new();
        let mut history = History::new();

        let s1 = sample_stroke(1.0);
        let s2 = sample_stroke(2.0);
        let s3 = sample_stroke(3.0);

        doc.strokes.push(s1.clone());
        history.push(HistoryAction::AddStroke(s1.clone()));
        doc.strokes.push(s2.clone());
        history.push(HistoryAction::AddStroke(s2.clone()));
        doc.strokes.push(s3.clone());
        history.push(HistoryAction::AddStroke(s3.clone()));

        // Remove s1 (index 0) and s3 (index 2) in one swipe
        doc.strokes.remove(2);
        doc.strokes.remove(0);
        history.push(HistoryAction::RemoveStrokes(vec![
            (2, s3.clone()),
            (0, s1.clone()),
        ]));
        assert_eq!(doc.strokes.len(), 1);
        assert_eq!(doc.strokes[0].id, s2.id);

        assert!(history.undo(&mut doc));
        assert_eq!(
            doc.strokes.iter().map(|s| s.id).collect::<Vec<_>>(),
            vec![s1.id, s2.id, s3.id]
        );

        assert!(history.redo(&mut doc));
        assert_eq!(doc.strokes.len(), 1);
        assert_eq!(doc.strokes[0].id, s2.id);
    }

    #[test]
    fn undo_redo_clear() {
        let mut doc = Document::new();
        let mut history = History::new();
        let s1 = sample_stroke(1.0);
        let tb = TextBox::new([10.0, 20.0], [0.0, 0.0, 0.0, 1.0], 16.0);
        doc.strokes.push(s1.clone());
        doc.text_boxes.push(tb.clone());
        let prev_s = std::mem::take(&mut doc.strokes);
        let prev_t = std::mem::take(&mut doc.text_boxes);
        let prev_i = std::mem::take(&mut doc.images);
        history.push(HistoryAction::Clear {
            strokes: prev_s,
            text_boxes: prev_t,
            images: prev_i,
        });

        assert!(doc.strokes.is_empty());
        assert!(doc.text_boxes.is_empty());
        assert!(history.undo(&mut doc));
        assert_eq!(doc.strokes.len(), 1);
        assert_eq!(doc.text_boxes.len(), 1);
        assert_eq!(doc.strokes[0].id, s1.id);
        assert_eq!(doc.text_boxes[0].id, tb.id);
        assert!(history.redo(&mut doc));
        assert!(doc.strokes.is_empty());
        assert!(doc.text_boxes.is_empty());
    }

    #[test]
    fn undo_redo_move_delete_and_textbox_edit() {
        let mut doc = Document::new();
        let mut history = History::new();

        let s1 = sample_stroke(10.0);
        let s2 = sample_stroke(20.0);
        let s1_id = s1.id;
        doc.strokes.extend([s1.clone(), s2.clone()]);
        history.push(HistoryAction::AddStrokes(vec![s1, s2]));

        let mut tb = TextBox::new([5.0, 5.0], [0.0, 0.0, 0.0, 1.0], 16.0);
        tb.text = "Alt".to_string();
        let tb_id = tb.id;
        doc.text_boxes.push(tb.clone());
        history.push(HistoryAction::AddTextBox(tb.clone()));

        let mut after = tb.clone();
        after.text = "Neu".to_string();
        doc.text_boxes[0] = after.clone();
        history.push(HistoryAction::EditTextBox { before: tb, after });

        doc.strokes[0].translate([15.0, -5.0]);
        doc.text_boxes[0].translate([15.0, -5.0]);
        history.push(HistoryAction::MoveSelection {
            stroke_ids: vec![s1_id],
            text_ids: vec![tb_id],
            image_ids: Vec::new(),
            delta: [15.0, -5.0],
        });

        assert!(history.undo(&mut doc));
        assert_eq!(doc.strokes[0].points[0].pos(), [10.0, 0.0]);
        assert_eq!(doc.text_boxes[0].pos, [5.0, 5.0]);

        assert!(history.undo(&mut doc));
        assert_eq!(doc.text_boxes[0].text, "Alt");

        assert!(history.redo(&mut doc));
        assert_eq!(doc.text_boxes[0].text, "Neu");

        assert!(history.redo(&mut doc));
        assert_eq!(doc.strokes[0].points[0].pos(), [25.0, -5.0]);
        assert_eq!(doc.text_boxes[0].pos, [20.0, 0.0]);

        let del_s = doc.strokes.remove(0);
        let del_t = doc.text_boxes.remove(0);
        history.push(HistoryAction::DeleteSelection {
            strokes: vec![(0, del_s)],
            text_boxes: vec![(0, del_t)],
            images: Vec::new(),
        });
        assert!(history.undo(&mut doc));
        assert_eq!(doc.strokes.len(), 2);
        assert_eq!(doc.text_boxes.len(), 1);
        assert!(history.redo(&mut doc));
        assert_eq!(doc.strokes.len(), 1);
        assert!(doc.text_boxes.is_empty());
    }

    #[test]
    fn undo_redo_image_add_move_resize_delete() {
        let mut doc = Document::new();
        let mut history = History::new();

        let img = CanvasImage::new("test.png".to_string(), [10.0, 20.0], [100.0, 80.0]);
        let img_id = img.id;
        doc.images.push(img.clone());
        history.push(HistoryAction::AddSelection {
            strokes: Vec::new(),
            text_boxes: Vec::new(),
            images: vec![img],
        });

        doc.images[0].translate([30.0, -10.0]);
        history.push(HistoryAction::MoveSelection {
            stroke_ids: Vec::new(),
            text_ids: Vec::new(),
            image_ids: vec![img_id],
            delta: [30.0, -10.0],
        });

        doc.images[0].size = [200.0, 160.0];
        history.push(HistoryAction::ResizeImage {
            id: img_id,
            before_pos: [40.0, 10.0],
            before_size: [100.0, 80.0],
            after_pos: [40.0, 10.0],
            after_size: [200.0, 160.0],
        });

        assert!(history.undo(&mut doc));
        assert_eq!(doc.images[0].size, [100.0, 80.0]);
        assert!(history.undo(&mut doc));
        assert_eq!(doc.images[0].pos, [10.0, 20.0]);
        assert!(history.undo(&mut doc));
        assert!(doc.images.is_empty());

        assert!(history.redo(&mut doc));
        assert!(history.redo(&mut doc));
        assert!(history.redo(&mut doc));
        assert_eq!(doc.images[0].pos, [40.0, 10.0]);
        assert_eq!(doc.images[0].size, [200.0, 160.0]);
    }

    #[test]
    fn undo_redo_scale_selection() {
        let mut doc = Document::new();
        let mut history = History::new();

        let s_before = sample_stroke(10.0);
        let mut s_after = s_before.clone();
        s_after.base_width *= 2.0;
        s_after.points[0].x = 10.0;
        s_after.points[0].y = 20.0;
        s_after.points.push(StrokePoint::new(50.0, 60.0, 0.5));

        let mut tb_before = TextBox::new([10.0, 20.0], [0.0, 0.0, 0.0, 1.0], 16.0);
        tb_before.width = 200.0;
        let mut tb_after = tb_before.clone();
        tb_after.pos = [30.0, 40.0];
        tb_after.width = 400.0;
        tb_after.font_size = 32.0;

        let img_before = CanvasImage::new("a.png".to_string(), [10.0, 20.0], [100.0, 80.0]);
        let mut img_after = img_before.clone();
        img_after.pos = [10.0, 20.0];
        img_after.size = [200.0, 160.0];

        doc.strokes.push(s_after.clone());
        doc.text_boxes.push(tb_after.clone());
        doc.images.push(img_after.clone());

        history.push(HistoryAction::ScaleSelection {
            before_strokes: vec![s_before.clone()],
            after_strokes: vec![s_after.clone()],
            before_text_boxes: vec![tb_before.clone()],
            after_text_boxes: vec![tb_after.clone()],
            before_images: vec![img_before.clone()],
            after_images: vec![img_after.clone()],
        });

        assert!(history.undo(&mut doc));
        assert_eq!(doc.strokes[0].base_width, s_before.base_width);
        assert_eq!(doc.strokes[0].points.len(), s_before.points.len());
        assert_eq!(doc.text_boxes[0].pos, tb_before.pos);
        assert_eq!(doc.text_boxes[0].width, tb_before.width);
        assert_eq!(doc.text_boxes[0].font_size, tb_before.font_size);
        assert_eq!(doc.images[0].size, img_before.size);

        assert!(history.redo(&mut doc));
        assert_eq!(doc.strokes[0].base_width, s_after.base_width);
        assert_eq!(doc.strokes[0].points.len(), s_after.points.len());
        assert_eq!(doc.text_boxes[0].pos, tb_after.pos);
        assert_eq!(doc.text_boxes[0].width, tb_after.width);
        assert_eq!(doc.text_boxes[0].font_size, tb_after.font_size);
        assert_eq!(doc.images[0].size, img_after.size);
    }
}
