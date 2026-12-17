//! Conflict-free sync for boxes (cards) and sticky notes.
//!
//! Every change is an [`Op`]: "set these fields of this item, at this time". Each Mac
//! appends its ops to its *own* log file (`ops/<month>/<device>.jsonl`) and never
//! writes anybody else's, so cloud drives can't produce conflicts or overwrite data.
//!
//! A [`Replica`] folds all ops from all Macs into the current state with a simple
//! rule: for each item and each field, the op with the highest `(ts, dev)` wins.
//! That rule doesn't care about order, delays or duplicates, so every Mac that has
//! read the same ops shows exactly the same state. Deletes are ops too
//! (`deleted: true`), never inferred from something being missing, and timestamps
//! come from a hybrid clock that always moves past everything already seen, so a
//! Mac whose clock runs ahead can't shadow newer edits.

use crate::model::{Invoice, ProjectCard, StickyNote};
use chrono::{DateTime, TimeZone, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;

pub const KIND_CARD: &str = "card";
pub const KIND_NOTE: &str = "note";
pub const KIND_INVOICE: &str = "invoice";
pub const KIND_META: &str = "meta";
/// Meta op written once the old `workspace.json` / `notes.json` were imported.
pub const META_LEGACY_IMPORT: &str = "legacy-import";

/// Fields that are derived, never synced.
const DERIVED: [&str; 2] = ["id", "updated_at"];

/// One change, as stored in a log line.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Op {
    pub kind: String,
    pub id: String,
    /// Hybrid-clock timestamp in milliseconds.
    pub ts: i64,
    /// Device that made the change (breaks ties between equal timestamps).
    pub dev: String,
    #[serde(default)]
    pub set: Map<String, Value>,
}

#[derive(Debug, Clone)]
struct Field {
    value: Value,
    ts: i64,
    dev: String,
}

fn wins(ts: i64, dev: &str, than: &Field) -> bool {
    (ts, dev) > (than.ts, than.dev.as_str())
}

/// Value equality where numbers that differ only in the last few binary digits
/// (float text round-trips) count as equal, so they never cause needless writes.
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0),
            _ => x == y,
        },
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same_value(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same_value(v, w)))
        }
        _ => a == b,
    }
}

/// The merged state of every op read so far.
#[derive(Debug, Default)]
pub struct Replica {
    device: String,
    items: HashMap<(String, String), HashMap<String, Field>>,
    max_ts: i64,
}

impl Replica {
    pub fn new(device: &str) -> Self {
        Self {
            device: device.to_string(),
            ..Self::default()
        }
    }

    /// Folds one op in. Returns true when the visible state changed.
    pub fn apply(&mut self, op: &Op) -> bool {
        self.max_ts = self.max_ts.max(op.ts);
        let item = self
            .items
            .entry((op.kind.clone(), op.id.clone()))
            .or_default();
        let mut changed = false;
        for (key, value) in &op.set {
            match item.get_mut(key) {
                Some(field) if !wins(op.ts, &op.dev, field) => {}
                Some(field) => {
                    changed |= !same_value(&field.value, value);
                    *field = Field {
                        value: value.clone(),
                        ts: op.ts,
                        dev: op.dev.clone(),
                    };
                }
                None => {
                    item.insert(
                        key.clone(),
                        Field {
                            value: value.clone(),
                            ts: op.ts,
                            dev: op.dev.clone(),
                        },
                    );
                    changed = true;
                }
            }
        }
        changed
    }

    /// A timestamp later than now and than anything seen (hybrid logical clock).
    pub fn next_ts(&mut self) -> i64 {
        let ts = Utc::now().timestamp_millis().max(self.max_ts + 1);
        self.max_ts = ts;
        ts
    }

    /// The whole state as ops: applying them to an empty replica (in any order)
    /// rebuilds exactly this state, deleted items and import markers included.
    /// Each field keeps the time and device of the change that set it.
    pub fn snapshot_ops(&self) -> Vec<Op> {
        let mut ops: Vec<Op> = Vec::new();
        for ((kind, id), fields) in &self.items {
            let mut by_change: HashMap<(i64, &str), Map<String, Value>> = HashMap::new();
            for (key, f) in fields {
                by_change
                    .entry((f.ts, f.dev.as_str()))
                    .or_default()
                    .insert(key.clone(), f.value.clone());
            }
            ops.extend(by_change.into_iter().map(|((ts, dev), set)| Op {
                kind: kind.clone(),
                id: id.clone(),
                ts,
                dev: dev.to_string(),
                set,
            }));
        }
        ops.sort_by(|a, b| (a.ts, &a.kind, &a.id, &a.dev).cmp(&(b.ts, &b.kind, &b.id, &b.dev)));
        ops
    }

    pub fn has_meta(&self, id: &str) -> bool {
        self.items
            .contains_key(&(KIND_META.to_string(), id.to_string()))
    }

    pub fn has_kind(&self, kind: &str) -> bool {
        self.items.keys().any(|(k, _)| k == kind)
    }

    fn is_deleted(fields: &HashMap<String, Field>) -> bool {
        fields
            .get("deleted")
            .is_some_and(|f| f.value == Value::Bool(true))
    }

    /// Items of `kind` that aren't deleted, built from their fields. `id` and
    /// `updated_at` (time of the latest change) are filled in. Items still missing
    /// a required field (e.g. their creating op hasn't arrived yet) are skipped.
    fn materialize<T: DeserializeOwned>(&self, kind: &str) -> Vec<T> {
        let mut out: Vec<(i64, String, T)> = Vec::new();
        for ((k, id), fields) in &self.items {
            if k != kind || Self::is_deleted(fields) {
                continue;
            }
            let mut map: Map<String, Value> = fields
                .iter()
                .filter(|(key, _)| key.as_str() != "deleted")
                .map(|(key, f)| (key.clone(), f.value.clone()))
                .collect();
            let latest = fields.values().map(|f| f.ts).max().unwrap_or(0);
            let first = fields.values().map(|f| f.ts).min().unwrap_or(0);
            map.insert("id".into(), Value::String(id.clone()));
            map.insert("updated_at".into(), json_time(latest));
            if let Ok(item) = serde_json::from_value::<T>(Value::Object(map)) {
                out.push((first, id.clone(), item));
            }
        }
        // Stable order: creation time, then id
        out.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        out.into_iter().map(|(_, _, item)| item).collect()
    }

    pub fn cards(&self) -> Vec<ProjectCard> {
        self.materialize(KIND_CARD)
    }

    pub fn notes(&self) -> Vec<StickyNote> {
        self.materialize(KIND_NOTE)
    }

    pub fn invoices(&self) -> Vec<Invoice> {
        self.materialize(KIND_INVOICE)
    }

    /// Ops that bring the replica in line with `local` (this Mac's current items):
    /// only fields that differ are written. Items missing from `local` are left
    /// alone — removing something always takes an explicit [`Replica::delete_op`].
    pub fn diff<T: Serialize>(&mut self, kind: &str, local: &[T], id_of: impl Fn(&T) -> &str) -> Vec<Op> {
        let mut ops = Vec::new();
        for item in local {
            let Ok(Value::Object(fields)) = serde_json::to_value(item) else {
                continue;
            };
            let id = id_of(item).to_string();
            let current = self.items.get(&(kind.to_string(), id.clone()));
            let mut set = Map::new();
            for (key, value) in fields {
                if DERIVED.contains(&key.as_str()) {
                    continue;
                }
                if current.and_then(|c| c.get(&key)).is_none_or(|f| !same_value(&f.value, &value)) {
                    set.insert(key, value);
                }
            }
            // Present locally but deleted in the replica: it was restored (undo)
            if current.is_some_and(Self::is_deleted) {
                set.insert("deleted".into(), Value::Bool(false));
            }
            if !set.is_empty() {
                ops.push(Op {
                    kind: kind.to_string(),
                    id,
                    ts: self.next_ts(),
                    dev: self.device.clone(),
                    set,
                });
            }
        }
        ops
    }

    pub fn delete_op(&mut self, kind: &str, id: &str) -> Op {
        let mut set = Map::new();
        set.insert("deleted".into(), Value::Bool(true));
        Op {
            kind: kind.to_string(),
            id: id.to_string(),
            ts: self.next_ts(),
            dev: self.device.clone(),
            set,
        }
    }

    pub fn meta_op(&mut self, id: &str) -> Op {
        let mut set = Map::new();
        set.insert("at".into(), Value::from(Utc::now().to_rfc3339()));
        Op {
            kind: KIND_META.to_string(),
            id: id.to_string(),
            ts: self.next_ts(),
            dev: self.device.clone(),
            set,
        }
    }

    /// Ops recreating items from the old whole-file format. They carry each item's
    /// own `updated_at`, so anything edited since always wins over them.
    pub fn import_ops<T: Serialize>(
        &mut self,
        kind: &str,
        items: &[T],
        id_of: impl Fn(&T) -> &str,
        updated: impl Fn(&T) -> DateTime<Utc>,
    ) -> Vec<Op> {
        items
            .iter()
            .filter_map(|item| {
                let Ok(Value::Object(mut set)) = serde_json::to_value(item) else {
                    return None;
                };
                for key in DERIVED {
                    set.remove(key);
                }
                let ts = updated(item).timestamp_millis().max(1);
                self.max_ts = self.max_ts.max(ts);
                Some(Op {
                    kind: kind.to_string(),
                    id: id_of(item).to_string(),
                    ts,
                    dev: self.device.clone(),
                    set,
                })
            })
            .collect()
    }
}

fn json_time(ms: i64) -> Value {
    let t = Utc
        .timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Utc::now);
    Value::String(t.to_rfc3339())
}

/// True when both lists hold the same items (by id), ignoring order and the
/// derived `updated_at`.
pub fn same_items<T: Serialize>(a: &[T], b: &[T]) -> bool {
    fn key_map<T: Serialize>(items: &[T]) -> Option<HashMap<String, Value>> {
        items
            .iter()
            .map(|item| match serde_json::to_value(item) {
                Ok(Value::Object(mut m)) => {
                    m.remove("updated_at");
                    let id = m.get("id")?.as_str()?.to_string();
                    Some((id, Value::Object(m)))
                }
                _ => None,
            })
            .collect()
    }
    match (key_map(a), key_map(b)) {
        (Some(x), Some(y)) => {
            x.len() == y.len() && x.iter().all(|(id, v)| y.get(id).is_some_and(|w| same_value(v, w)))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str, title: &str, x: f32) -> ProjectCard {
        ProjectCard {
            id: id.into(),
            title: title.into(),
            client: "Acme".into(),
            billable: true,
            hourly_rate: 25.0,
            color_hex: "#22c55e".into(),
            x,
            y: 0.0,
            z_index: 1,
            archived: false,
            current_desc: String::new(),
            icon: None,
            updated_at: Utc::now(),
        }
    }

    fn apply_all(r: &mut Replica, ops: &[Op]) {
        for op in ops {
            r.apply(op);
        }
    }

    #[test]
    fn all_macs_converge_regardless_of_order() {
        let mut a = Replica::new("mac-a");
        let mut b = Replica::new("mac-b");
        let mut ops = a.diff(KIND_CARD, &[card("1", "One", 0.0)], |c| c.id.as_str());
        apply_all(&mut a, &ops);
        apply_all(&mut b, &ops);
        // Concurrent edits: A moves it, B renames it
        let a_ops = a.diff(KIND_CARD, &[card("1", "One", 99.0)], |c| c.id.as_str());
        let b_ops = b.diff(KIND_CARD, &[card("1", "Renamed", 0.0)], |c| c.id.as_str());
        apply_all(&mut a, &a_ops); // each Mac applies its own ops as it writes them
        apply_all(&mut b, &b_ops);
        assert_eq!(a_ops[0].set.len(), 1, "only the changed field is written");
        ops.extend(a_ops.clone());
        ops.extend(b_ops.clone());

        // Three replicas see the ops in different orders, some twice
        let mut x = Replica::new("x");
        apply_all(&mut x, &ops);
        let mut y = Replica::new("y");
        let mut rev = ops.clone();
        rev.reverse();
        apply_all(&mut y, &rev);
        apply_all(&mut y, &ops);
        apply_all(&mut a, &b_ops);
        apply_all(&mut b, &a_ops);
        for r in [&x, &y, &a, &b] {
            let cards = r.cards();
            assert_eq!(cards.len(), 1);
            assert_eq!(cards[0].title, "Renamed", "B's rename survives");
            assert_eq!(cards[0].x, 99.0, "A's move survives");
        }
    }

    #[test]
    fn clock_running_ahead_cannot_shadow_later_edits() {
        let mut fast = Replica::new("imac");
        let mut slow = Replica::new("mbp");
        let mut op = fast.diff(KIND_CARD, &[card("1", "Fast", 0.0)], |c| c.id.as_str())[0].clone();
        op.ts += 10 * 60 * 1000; // iMac clock 10 minutes ahead
        fast.apply(&op);
        slow.apply(&op);
        // The slow Mac edits after seeing it: its op must be stamped later
        let later = slow.diff(KIND_CARD, &[card("1", "Slow but later", 0.0)], |c| c.id.as_str());
        assert!(later[0].ts > op.ts);
        fast.apply(&later[0]);
        assert_eq!(fast.cards()[0].title, "Slow but later");
    }

    #[test]
    fn missing_items_are_never_deleted_by_diff() {
        let mut r = Replica::new("a");
        let ops = r.diff(KIND_CARD, &[card("1", "One", 0.0), card("2", "Two", 0.0)], |c| c.id.as_str());
        apply_all(&mut r, &ops);
        // A Mac whose view got emptied produces no ops at all
        assert!(r.diff::<ProjectCard>(KIND_CARD, &[], |c| c.id.as_str()).is_empty());
        assert_eq!(r.cards().len(), 2);
    }

    #[test]
    fn deletes_and_undo_carry_across() {
        let mut a = Replica::new("a");
        let mut b = Replica::new("b");
        let n = StickyNote {
            id: "n".into(),
            text: "hi".into(),
            color: "yellow".into(),
            x: 0.0,
            y: 0.0,
            w: 200.0,
            h: 200.0,
            z_index: 1,
            archived: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        let create = a.diff(KIND_NOTE, std::slice::from_ref(&n), |n| n.id.as_str());
        apply_all(&mut a, &create);
        apply_all(&mut b, &create);
        let del = a.delete_op(KIND_NOTE, "n");
        a.apply(&del);
        b.apply(&del);
        assert!(b.notes().is_empty());
        // Undo on A: the note is present locally again
        let undo = a.diff(KIND_NOTE, std::slice::from_ref(&n), |n| n.id.as_str());
        apply_all(&mut b, &undo);
        assert_eq!(b.notes().len(), 1);
    }

    #[test]
    fn unchanged_items_write_nothing_and_round_trip_exactly() {
        let mut r = Replica::new("a");
        let local = vec![card("1", "One", 12.345), card("2", "Two", -7.5)];
        let ops = r.diff(KIND_CARD, &local, |c| c.id.as_str());
        // Round-trip through a log line, as on disk
        for op in &ops {
            let line = serde_json::to_string(op).unwrap();
            r.apply(&serde_json::from_str::<Op>(&line).unwrap());
        }
        assert!(same_items(&r.cards(), &local));
        assert!(r.diff(KIND_CARD, &r.cards(), |c| c.id.as_str()).is_empty());
    }

    #[test]
    fn float_text_round_trip_never_looks_like_a_change() {
        let mut r = Replica::new("a");
        let mut n = card("1", "One", 1397.886_5);
        n.y = -238.361_97;
        let ops = r.diff(KIND_CARD, std::slice::from_ref(&n), |c| c.id.as_str());
        for op in &ops {
            r.apply(&serde_json::from_str::<Op>(&serde_json::to_string(op).unwrap()).unwrap());
        }
        // Materialize and diff repeatedly: must settle immediately
        for _ in 0..3 {
            let cards = r.cards();
            assert!(r.diff(KIND_CARD, &cards, |c| c.id.as_str()).is_empty());
        }
        // A value off in the last digit (as some parsers produce) is the same value
        assert!(same_value(&serde_json::json!(-238.36196899414065), &serde_json::json!(-238.36196899414062)));
        assert!(!same_value(&serde_json::json!(10.0), &serde_json::json!(10.5)));
    }

    #[test]
    fn snapshot_ops_rebuild_the_same_state_in_any_order() {
        let mut a = Replica::new("mbp");
        let mut b = Replica::new("imac");
        let mut log = a.diff(KIND_CARD, &[card("1", "One", 0.0), card("2", "Two", 5.0)], |c| c.id.as_str());
        apply_all(&mut a, &log);
        apply_all(&mut b, &log);
        let edit = b.diff(KIND_CARD, &[card("1", "One renamed", 0.0)], |c| c.id.as_str());
        apply_all(&mut b, &edit);
        apply_all(&mut a, &edit);
        log.push(a.delete_op(KIND_CARD, "2"));
        apply_all(&mut a, &log);

        let mut snap = a.snapshot_ops();
        let mut fresh = Replica::new("new-mac");
        snap.reverse();
        apply_all(&mut fresh, &snap);
        assert!(same_items(&fresh.cards(), &a.cards()));
        assert_eq!(fresh.cards().len(), 1, "the deleted box stays deleted");
        // Restoring into the replica it came from changes nothing
        assert!(!snap.iter().any(|op| a.apply(op)));
    }

    #[test]
    fn legacy_import_never_beats_newer_edits() {
        let mut r = Replica::new("a");
        let mut old = card("1", "Old title", 0.0);
        old.updated_at = Utc::now() - chrono::Duration::days(3);
        let edit = r.diff(KIND_CARD, &[card("1", "New title", 0.0)], |c| c.id.as_str());
        apply_all(&mut r, &edit);
        let import = r.import_ops(KIND_CARD, &[old], |c| c.id.as_str(), |c| c.updated_at);
        apply_all(&mut r, &import);
        assert_eq!(r.cards()[0].title, "New title");
    }
}
