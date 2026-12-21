use super::{Document, Stroke};

#[derive(Debug, Clone)]
pub enum HistoryAction {
    AddStroke(Stroke),
    RemoveStrokes(Vec<(usize, Stroke)>),
    Clear(Vec<Stroke>),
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
            HistoryAction::RemoveStrokes(removed) => {
                let mut entries: Vec<(usize, &Stroke)> =
                    removed.iter().map(|(i, s)| (*i, s)).collect();
                entries.sort_by_key(|(i, _)| *i);
                for (idx, stroke) in entries {
                    let insert_at = idx.min(doc.strokes.len());
                    doc.strokes.insert(insert_at, stroke.clone());
                }
            }
            HistoryAction::Clear(previous) => {
                doc.strokes = previous.clone();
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
            HistoryAction::RemoveStrokes(removed) => {
                for (_, stroke) in removed {
                    if let Some(pos) = doc.strokes.iter().rposition(|s| s.id == stroke.id) {
                        doc.strokes.remove(pos);
                    }
                }
            }
            HistoryAction::Clear(_) => {
                doc.strokes.clear();
            }
        }

        self.undo_stack.push(action);
        true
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
        doc.strokes.push(s1.clone());
        let prev = std::mem::take(&mut doc.strokes);
        history.push(HistoryAction::Clear(prev));

        assert!(doc.strokes.is_empty());
        assert!(history.undo(&mut doc));
        assert_eq!(doc.strokes.len(), 1);
        assert_eq!(doc.strokes[0].id, s1.id);
        assert!(history.redo(&mut doc));
        assert!(doc.strokes.is_empty());
    }
}
