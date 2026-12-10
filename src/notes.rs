//! Sticky-note board: data operations, independent of rendering.

use crate::engine::ArrangeOp;
use crate::model::{StickyNote, NOTE_COLORS};
use chrono::Utc;
use uuid::Uuid;

pub const NOTE_DEFAULT_SIZE: f32 = 220.0;
pub const NOTE_MIN_W: f32 = 140.0;
pub const NOTE_MIN_H: f32 = 110.0;
pub const NOTE_MAX_SIZE: f32 = 1200.0;
const SPOT_GAP: f32 = 24.0;

#[derive(Debug, Default)]
pub struct NoteBoard {
    pub notes: Vec<StickyNote>,
    top_z: u32,
}

/// World-space size a note is drawn at (its text may make it taller than `h`).
pub type SizeOf<'a> = &'a dyn Fn(&StickyNote) -> (f32, f32);

impl NoteBoard {
    pub fn new(notes: Vec<StickyNote>) -> Self {
        let mut board = Self::default();
        board.set_notes(notes);
        board
    }

    pub fn set_notes(&mut self, notes: Vec<StickyNote>) {
        self.top_z = notes.iter().map(|n| n.z_index).max().unwrap_or(0);
        self.notes = notes;
    }


    pub fn get(&self, id: &str) -> Option<&StickyNote> {
        self.notes.iter().find(|n| n.id == id)
    }

    pub fn active(&self) -> impl Iterator<Item = &StickyNote> {
        self.notes.iter().filter(|n| !n.archived)
    }

    pub fn archived(&self) -> Vec<&StickyNote> {
        let mut list: Vec<&StickyNote> = self.notes.iter().filter(|n| n.archived).collect();
        list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        list
    }

    pub fn count_by_color(&self, color: &str) -> usize {
        self.active().filter(|n| n.color == color).count()
    }

    /// Adds an empty note whose top-left is as close to (x, y) as possible without
    /// covering another note. Returns the new note's id.
    pub fn add(&mut self, x: f32, y: f32, color: &str) -> String {
        let color = if NOTE_COLORS.iter().any(|(k, _, _)| *k == color) {
            color.to_string()
        } else {
            NOTE_COLORS[0].0.to_string()
        };
        let (x, y) = self.find_free_spot(x, y, NOTE_DEFAULT_SIZE, NOTE_DEFAULT_SIZE, None);
        let now = Utc::now();
        self.top_z += 1;
        let id = Uuid::new_v4().to_string();
        self.notes.push(StickyNote {
            id: id.clone(),
            text: String::new(),
            color,
            x,
            y,
            w: NOTE_DEFAULT_SIZE,
            h: NOTE_DEFAULT_SIZE,
            z_index: self.top_z,
            archived: false,
            created_at: now,
            updated_at: now,
        });
        id
    }

    /// Nearest free top-left for a `w` x `h` note, searching outward in rings.
    pub fn find_free_spot(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        exclude_id: Option<&str>,
    ) -> (f32, f32) {
        let overlaps = |cx: f32, cy: f32| {
            self.active()
                .filter(|n| Some(n.id.as_str()) != exclude_id)
                .any(|n| {
                    cx < n.x + n.w + 8.0
                        && cx + w + 8.0 > n.x
                        && cy < n.y + n.h + 8.0
                        && cy + h + 8.0 > n.y
                })
        };
        if !overlaps(x, y) {
            return (x, y);
        }
        let (sx, sy) = (w + SPOT_GAP, h + SPOT_GAP);
        for r in 1..=12i32 {
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dy.abs() != r {
                        continue;
                    }
                    let (cx, cy) = (x + dx as f32 * sx, y + dy as f32 * sy);
                    if !overlaps(cx, cy) {
                        return (cx, cy);
                    }
                }
            }
        }
        (x + sx, y)
    }

    /// Copies notes (text, colour, size and their layout as a group) into new notes
    /// placed beside the group, clear of other notes. Returns the new ids.
    pub fn duplicate(&mut self, sources: &[StickyNote]) -> Vec<String> {
        if sources.is_empty() {
            return Vec::new();
        }
        let min_x = sources.iter().map(|n| n.x).fold(f32::MAX, f32::min);
        let min_y = sources.iter().map(|n| n.y).fold(f32::MAX, f32::min);
        let max_x = sources.iter().map(|n| n.x + n.w).fold(f32::MIN, f32::max);
        let max_y = sources.iter().map(|n| n.y + n.h).fold(f32::MIN, f32::max);
        let (bw, bh) = (max_x - min_x, max_y - min_y);
        let (nx, ny) = self.find_free_spot(min_x + bw + SPOT_GAP, min_y, bw, bh, None);
        let (dx, dy) = (nx - min_x, ny - min_y);

        let mut ordered: Vec<&StickyNote> = sources.iter().collect();
        ordered.sort_by_key(|n| n.z_index);
        let now = Utc::now();
        let mut ids = Vec::with_capacity(ordered.len());
        for src in ordered {
            self.top_z += 1;
            let id = Uuid::new_v4().to_string();
            self.notes.push(StickyNote {
                id: id.clone(),
                text: src.text.clone(),
                color: src.color.clone(),
                x: src.x + dx,
                y: src.y + dy,
                w: src.w,
                h: src.h,
                z_index: self.top_z,
                archived: false,
                created_at: now,
                updated_at: now,
            });
            ids.push(id);
        }
        ids
    }

    pub fn bring_to_front(&mut self, id: &str) {
        self.top_z += 1;
        let z = self.top_z;
        if let Some(n) = self.notes.iter_mut().find(|n| n.id == id) {
            n.z_index = z;
        }
    }

    /// Lifts a group above everything else, keeping its internal stacking order.
    pub fn bring_group_to_front(&mut self, ids: &[String]) {
        let mut order: Vec<(String, u32)> = self
            .notes
            .iter()
            .filter(|n| ids.contains(&n.id))
            .map(|n| (n.id.clone(), n.z_index))
            .collect();
        order.sort_by_key(|(_, z)| *z);
        for (id, _) in order {
            self.bring_to_front(&id);
        }
    }

    /// Returns true when the text actually changed.
    pub fn set_text(&mut self, id: &str, text: &str) -> bool {
        let Some(n) = self.notes.iter_mut().find(|n| n.id == id) else {
            return false;
        };
        if n.text == text {
            return false;
        }
        n.text = text.to_string();
        n.updated_at = Utc::now();
        true
    }

    pub fn set_color(&mut self, ids: &[String], color: &str) -> usize {
        let now = Utc::now();
        let mut n_changed = 0;
        for n in self.notes.iter_mut().filter(|n| ids.contains(&n.id)) {
            if n.color != color {
                n.color = color.to_string();
                n.updated_at = now;
                n_changed += 1;
            }
        }
        n_changed
    }

    pub fn move_by(&mut self, ids: &[String], dx: f32, dy: f32) {
        let now = Utc::now();
        for n in self.notes.iter_mut().filter(|n| ids.contains(&n.id)) {
            n.x += dx;
            n.y += dy;
            n.updated_at = now;
        }
    }

    pub fn resize(&mut self, id: &str, w: f32, h: f32) {
        if let Some(n) = self.notes.iter_mut().find(|n| n.id == id) {
            n.w = w.clamp(NOTE_MIN_W, NOTE_MAX_SIZE);
            n.h = h.clamp(NOTE_MIN_H, NOTE_MAX_SIZE);
            n.updated_at = Utc::now();
        }
    }

    pub fn archive(&mut self, ids: &[String]) -> usize {
        let now = Utc::now();
        let mut count = 0;
        for n in self
            .notes
            .iter_mut()
            .filter(|n| !n.archived && ids.contains(&n.id))
        {
            n.archived = true;
            n.updated_at = now;
            count += 1;
        }
        count
    }

    /// Un-archives a note, moving it only if its old spot is now taken.
    pub fn restore(&mut self, id: &str) -> bool {
        let Some((x, y, w, h)) = self
            .notes
            .iter()
            .find(|n| n.id == id && n.archived)
            .map(|n| (n.x, n.y, n.w, n.h))
        else {
            return false;
        };
        let (nx, ny) = self.find_free_spot(x, y, w, h, Some(id));
        self.top_z += 1;
        let z = self.top_z;
        if let Some(n) = self.notes.iter_mut().find(|n| n.id == id) {
            n.archived = false;
            n.x = nx;
            n.y = ny;
            n.z_index = z;
            n.updated_at = Utc::now();
        }
        true
    }

    /// Permanently removes notes, returning them so the caller can offer undo.
    pub fn delete(&mut self, ids: &[String]) -> Vec<StickyNote> {
        let (removed, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.notes)
            .into_iter()
            .partition(|n| ids.contains(&n.id));
        self.notes = kept;
        removed
    }

    /// Puts previously deleted notes back (undo).
    pub fn reinsert(&mut self, notes: Vec<StickyNote>) {
        for n in notes {
            if self.get(&n.id).is_none() {
                self.top_z = self.top_z.max(n.z_index);
                self.notes.push(n);
            }
        }
    }

    /// Align or distribute notes of differing sizes. Distributing leaves equal gaps
    /// between neighbours (never less than `min_gap`), anchored at the first note.
    /// Returns true when anything moved.
    pub fn arrange(&mut self, ids: &[String], op: ArrangeOp, size_of: SizeOf, min_gap: f32) -> bool {
        let mut group: Vec<(usize, f32, f32, f32, f32)> = self
            .notes
            .iter()
            .enumerate()
            .filter(|(_, n)| !n.archived && ids.contains(&n.id))
            .map(|(i, n)| {
                let (w, h) = size_of(n);
                (i, n.x, n.y, w, h)
            })
            .collect();
        let min_n = match op {
            ArrangeOp::DistributeH | ArrangeOp::DistributeV => 3,
            _ => 2,
        };
        if group.len() < min_n {
            return false;
        }
        let min_x = group.iter().map(|g| g.1).fold(f32::MAX, f32::min);
        let min_y = group.iter().map(|g| g.2).fold(f32::MAX, f32::min);
        let max_r = group.iter().map(|g| g.1 + g.3).fold(f32::MIN, f32::max);
        let max_b = group.iter().map(|g| g.2 + g.4).fold(f32::MIN, f32::max);

        let mut targets: Vec<(usize, f32, f32)> = Vec::with_capacity(group.len());
        match op {
            ArrangeOp::Left => targets.extend(group.iter().map(|g| (g.0, min_x, g.2))),
            ArrangeOp::Right => targets.extend(group.iter().map(|g| (g.0, max_r - g.3, g.2))),
            ArrangeOp::CenterH => {
                let c = (min_x + max_r) * 0.5;
                targets.extend(group.iter().map(|g| (g.0, c - g.3 * 0.5, g.2)));
            }
            ArrangeOp::Top => targets.extend(group.iter().map(|g| (g.0, g.1, min_y))),
            ArrangeOp::Bottom => targets.extend(group.iter().map(|g| (g.0, g.1, max_b - g.4))),
            ArrangeOp::CenterV => {
                let c = (min_y + max_b) * 0.5;
                targets.extend(group.iter().map(|g| (g.0, g.1, c - g.4 * 0.5)));
            }
            ArrangeOp::DistributeH => {
                group.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
                let sum: f32 = group.iter().map(|g| g.3).sum();
                let gap = ((max_r - min_x - sum) / (group.len() - 1) as f32).max(min_gap);
                let mut cursor = min_x;
                for g in &group {
                    targets.push((g.0, cursor, g.2));
                    cursor += g.3 + gap;
                }
            }
            ArrangeOp::DistributeV => {
                group.sort_by(|a, b| a.2.total_cmp(&b.2).then(a.1.total_cmp(&b.1)));
                let sum: f32 = group.iter().map(|g| g.4).sum();
                let gap = ((max_b - min_y - sum) / (group.len() - 1) as f32).max(min_gap);
                let mut cursor = min_y;
                for g in &group {
                    targets.push((g.0, g.1, cursor));
                    cursor += g.4 + gap;
                }
            }
        }

        let now = Utc::now();
        let mut moved = false;
        for (i, x, y) in targets {
            let n = &mut self.notes[i];
            if (n.x - x).abs() > 0.01 || (n.y - y).abs() > 0.01 {
                n.x = x;
                n.y = y;
                n.updated_at = now;
                moved = true;
            }
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn natural(n: &StickyNote) -> (f32, f32) {
        (n.w, n.h)
    }

    #[test]
    fn add_avoids_overlap_and_validates_color() {
        let mut b = NoteBoard::default();
        let a = b.add(0.0, 0.0, "pink");
        let c = b.add(0.0, 0.0, "not-a-color");
        let (na, nc) = (b.get(&a).unwrap(), b.get(&c).unwrap());
        assert_eq!((na.x, na.y), (0.0, 0.0));
        assert_ne!((nc.x, nc.y), (0.0, 0.0));
        assert_eq!(nc.color, "yellow");
        assert!(nc.z_index > na.z_index);
    }

    #[test]
    fn archive_restore_delete_and_undo() {
        let mut b = NoteBoard::default();
        let a = b.add(0.0, 0.0, "blue");
        let c = b.add(500.0, 0.0, "blue");
        assert_eq!(b.archive(&[a.clone()]), 1);
        assert_eq!(b.active().count(), 1);
        assert_eq!(b.archived().len(), 1);
        // Something new takes the archived note's spot; restoring must not overlap it
        let d = b.add(0.0, 0.0, "green");
        assert_eq!((b.get(&d).unwrap().x, b.get(&d).unwrap().y), (0.0, 0.0));
        assert!(b.restore(&a));
        assert_ne!((b.get(&a).unwrap().x, b.get(&a).unwrap().y), (0.0, 0.0));

        let removed = b.delete(&[a.clone(), c.clone()]);
        assert_eq!(removed.len(), 2);
        assert!(b.get(&a).is_none());
        b.reinsert(removed);
        assert!(b.get(&a).is_some() && b.get(&c).is_some());
        assert_eq!(b.notes.len(), 3);
    }

    #[test]
    fn arrange_handles_mixed_sizes() {
        let mut b = NoteBoard::default();
        let ids: Vec<String> = [(0.0, 0.0), (900.0, 50.0), (300.0, 400.0)]
            .iter()
            .map(|(x, y)| b.add(*x, *y, "yellow"))
            .collect();
        b.resize(&ids[1], 300.0, 300.0);

        b.arrange(&ids, ArrangeOp::Right, &natural, 24.0);
        let right = |b: &NoteBoard, id: &str| {
            let n = b.get(id).unwrap();
            n.x + n.w
        };
        assert!(ids.iter().all(|id| right(&b, id) == 1200.0));

        b.arrange(&ids, ArrangeOp::Top, &natural, 24.0);
        b.arrange(&ids, ArrangeOp::DistributeH, &natural, 24.0);
        let mut xs: Vec<(f32, f32)> = ids
            .iter()
            .map(|id| {
                let n = b.get(id).unwrap();
                (n.x, n.w)
            })
            .collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let gap1 = xs[1].0 - (xs[0].0 + xs[0].1);
        let gap2 = xs[2].0 - (xs[1].0 + xs[1].1);
        assert!((gap1 - gap2).abs() < 0.01 && gap1 >= 24.0);
    }

    #[test]
    fn resize_is_clamped() {
        let mut b = NoteBoard::default();
        let a = b.add(0.0, 0.0, "yellow");
        b.resize(&a, 10.0, 5000.0);
        let n = b.get(&a).unwrap();
        assert_eq!((n.w, n.h), (NOTE_MIN_W, NOTE_MAX_SIZE));
    }

    #[test]
    fn duplicate_copies_content_beside_without_overlap() {
        let mut board = NoteBoard::default();
        let a = board.add(0.0, 0.0, "yellow");
        board.set_text(&a, "hello");
        let b = board.add(300.0, 0.0, "blue");
        let src: Vec<StickyNote> = board.active().cloned().collect();
        let ids = board.duplicate(&src);
        assert_eq!(ids.len(), 2);
        let copy_a = board.notes.iter().find(|n| n.id == ids[0]).unwrap().clone();
        let orig_a = board.get(&a).unwrap().clone();
        let copy_b = board.notes.iter().find(|n| n.id == ids[1]).unwrap().clone();
        let orig_b = board.get(&b).unwrap().clone();
        assert_eq!(copy_a.text, "hello");
        assert_eq!(copy_a.color, orig_a.color);
        // Group layout is preserved
        assert_eq!(copy_b.x - copy_a.x, orig_b.x - orig_a.x);
        assert_eq!(copy_b.y - copy_a.y, orig_b.y - orig_a.y);
        // Copies don't sit on top of the originals
        for c in [&copy_a, &copy_b] {
            for o in [&orig_a, &orig_b] {
                assert!(c.x >= o.x + o.w || c.x + c.w <= o.x || c.y >= o.y + o.h || c.y + c.h <= o.y);
            }
        }
    }
}
