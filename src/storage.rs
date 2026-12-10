//! Where data lives, and how Macs share it through a synced folder.
//!
//! Sync folder layout (every file has exactly one writer, so cloud drives can never
//! produce conflicting versions or overwrite another Mac's data):
//!
//! ```text
//! <folder>/
//!   ops/<YYYY-MM>/<device>.jsonl       boxes & notes changes   (see `sync.rs`)
//!   sessions/<YYYY-MM>/<device>.jsonl  time sessions
//!   active/<device>.json               this Mac's running timers
//!   workspace.json, notes.json         old format: imported once, then left alone
//! ```
//!
//! Logs are append-only, so changes are picked up by reading only the bytes added
//! since last time. A line is used only once its newline has arrived, and a file
//! that vanishes or shrinks mid-sync removes nothing: state only ever grows from ops.

use crate::model::{
    ActiveTimerState, DeviceActiveFile, LocalConfig, NotesData, ProjectCard, RoundingRule,
    SessionEvent, StickyNote, ThemeMode, WorkspaceData,
};
use crate::sync::{Op, Replica, KIND_CARD, KIND_META, KIND_NOTE, META_LEGACY_IMPORT};
use chrono::{Duration, Utc};
use directories::ProjectDirs;
use notify_debouncer_mini::{
    new_debouncer,
    notify::{RecommendedWatcher, RecursiveMode},
    Debouncer,
};
use serde::de::DeserializeOwned;
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, MutexGuard};
use uuid::Uuid;

const OPS_DIR: &str = "ops";
const SESSIONS_DIR: &str = "sessions";

pub fn local_config_dir() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from("", "", "my-work-logger") {
        dirs.config_dir().to_path_buf()
    } else if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".config").join("my-work-logger")
    } else {
        PathBuf::from(".my-work-logger")
    }
}

pub fn local_config_path() -> PathBuf {
    local_config_dir().join("config.toml")
}

fn default_device_identity() -> (String, String) {
    let raw_host = hostname::get()
        .ok()
        .and_then(|s| s.into_string().ok())
        .unwrap_or_else(|| "mac".to_string());
    let clean_name = raw_host
        .trim_end_matches(".local")
        .trim()
        .to_string();
    let display_name = if clean_name.is_empty() {
        "My Mac".to_string()
    } else {
        clean_name.clone()
    };
    let slug: String = clean_name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    let short_id = &Uuid::new_v4().simple().to_string()[..6];
    let device_id = if slug.is_empty() {
        format!("device-{short_id}")
    } else {
        format!("{slug}-{short_id}")
    };
    (device_id, display_name)
}

/// This Mac's hardware UUID. It never changes on one Mac and differs on every other
/// Mac, so it tells us when a config was carried over (e.g. by Migration Assistant).
#[cfg(target_os = "macos")]
fn hardware_uuid() -> Option<String> {
    let out = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().find(|l| l.contains("\"IOPlatformUUID\""))?;
    let uuid = line.split('"').nth(3)?.trim().to_string();
    (!uuid.is_empty()).then_some(uuid)
}

#[cfg(not(target_os = "macos"))]
fn hardware_uuid() -> Option<String> {
    None
}

pub fn load_or_create_local_config() -> LocalConfig {
    let path = local_config_path();
    if let Ok(contents) = fs::read_to_string(&path) {
        if let Ok(mut cfg) = toml::from_str::<LocalConfig>(&contents) {
            if let Some(hw) = hardware_uuid() {
                if cfg.machine_id.is_empty() {
                    cfg.machine_id = hw;
                    let _ = save_local_config(&cfg);
                } else if cfg.machine_id != hw {
                    // Settings copied from another Mac: this Mac needs its own device
                    // id, or both would write to the same session and timer files.
                    let (device_id, device_name) = default_device_identity();
                    cfg.device_id = device_id;
                    cfg.device_name = device_name;
                    cfg.machine_id = hw;
                    let _ = save_local_config(&cfg);
                }
            }
            return cfg;
        }
    }

    let (device_id, device_name) = default_device_identity();
    let default_data_dir = local_config_dir().join("data");
    let cfg = LocalConfig {
        data_dir: default_data_dir,
        device_id,
        device_name,
        theme: ThemeMode::Dark,
        currency_symbol: "$".to_string(),
        default_rounding: RoundingRule::Exact,
        recovery_gap_mins: 5,
        snap_to_grid: true,
        pan_x: 0.0,
        pan_y: 0.0,
        zoom: 1.0,
        notes_pan_x: 0.0,
        notes_pan_y: 0.0,
        notes_zoom: 1.0,
        dock_badge: true,
        machine_id: hardware_uuid().unwrap_or_default(),
    };
    let _ = save_local_config(&cfg);
    cfg
}

pub fn save_local_config(cfg: &LocalConfig) -> io::Result<()> {
    let path = local_config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = toml::to_string_pretty(cfg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    atomic_write(&path, body.as_bytes())
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("data");
    let tmp_name = format!(".{file_name}.{}.tmp", Uuid::new_v4().simple());
    let tmp_path = path.with_file_name(tmp_name);

    {
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp_path, path)?;
    Ok(())
}

/// What a folder switch found, for the confirmation message.
#[derive(Debug, Default)]
pub struct RemoteTimers {
    /// card id -> device name, for timers running there
    pub cards: HashMap<String, String>,
    /// session id -> device name, for sessions still open there
    pub sessions: HashMap<String, String>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SwitchReport {
    pub target_had_data: bool,
}

/// What a refresh brought in from other Macs.
#[derive(Debug, Default, Clone, Copy)]
pub struct Refresh {
    /// Boxes or notes changed.
    pub items: bool,
    /// Session history changed.
    pub sessions: bool,
}

impl Refresh {
    pub fn any(self) -> bool {
        self.items || self.sessions
    }
}

/// Everything read from the logs so far.
struct SyncState {
    replica: Replica,
    sessions: Vec<SessionEvent>,
    /// Bytes of each log already read.
    offsets: HashMap<PathBuf, u64>,
}

pub struct StorageManager {
    pub data_dir: PathBuf,
    pub device_id: String,
    pub device_name: String,
    state: Mutex<SyncState>,
}

impl StorageManager {
    pub fn new(data_dir: PathBuf, device_id: String, device_name: String) -> Self {
        let state = Mutex::new(SyncState {
            replica: Replica::new(&device_id),
            sessions: Vec::new(),
            offsets: HashMap::new(),
        });
        Self {
            data_dir,
            device_id,
            device_name,
            state,
        }
    }

    fn state(&self) -> MutexGuard<'_, SyncState> {
        // A panic while holding the lock leaves plain data behind; keep using it
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn ensure_layout(&self) -> io::Result<()> {
        fs::create_dir_all(&self.data_dir)?;
        fs::create_dir_all(self.data_dir.join(OPS_DIR))?;
        fs::create_dir_all(self.data_dir.join(SESSIONS_DIR))?;
        fs::create_dir_all(self.data_dir.join("active"))?;
        Ok(())
    }

    pub fn workspace_path(&self) -> PathBuf {
        self.data_dir.join("workspace.json")
    }

    pub fn notes_path(&self) -> PathBuf {
        self.data_dir.join("notes.json")
    }

    pub fn local_active_path(&self) -> PathBuf {
        self.data_dir
            .join("active")
            .join(format!("{}.json", self.device_id))
    }

    fn own_log(&self, dir: &str, month: &str) -> PathBuf {
        self.data_dir
            .join(dir)
            .join(month)
            .join(format!("{}.jsonl", self.device_id))
    }

    // ---------------------------------------------------------------- reading

    /// Reads everything in the folder, then imports the old whole-file format once
    /// if no Mac has done so yet. Call at startup and after switching folders.
    pub fn load(&self) -> io::Result<()> {
        self.ensure_layout()?;
        self.refresh();
        let mut st = self.state();
        if st.replica.has_meta(META_LEGACY_IMPORT) {
            return Ok(());
        }
        let cards = read_json::<WorkspaceData>(&self.workspace_path()).map(|w| w.cards);
        let notes = read_json::<NotesData>(&self.notes_path()).map(|n| n.notes);
        if cards.is_none() && notes.is_none() {
            return Ok(()); // nothing to import (new folder)
        }
        let mut ops = st.replica.import_ops(
            KIND_CARD,
            &cards.unwrap_or_default(),
            |c| c.id.as_str(),
            |c| c.updated_at,
        );
        ops.extend(st.replica.import_ops(
            KIND_NOTE,
            &notes.unwrap_or_default(),
            |n| n.id.as_str(),
            |n| n.updated_at,
        ));
        ops.push(st.replica.meta_op(META_LEGACY_IMPORT));
        self.append_ops(&mut st, &ops)
    }

    /// Picks up whatever other Macs added since the last call. Only new bytes are
    /// read, so this is cheap to call every few seconds.
    pub fn refresh(&self) -> Refresh {
        let mut st = self.state();
        let mut out = Refresh::default();
        for path in log_files(&self.data_dir.join(OPS_DIR)) {
            for line in read_new_lines(&mut st.offsets, &path) {
                if let Ok(op) = serde_json::from_str::<Op>(&line) {
                    out.items |= st.replica.apply(&op) && op.kind != KIND_META;
                }
            }
        }
        for path in log_files(&self.data_dir.join(SESSIONS_DIR)) {
            for line in read_new_lines(&mut st.offsets, &path) {
                if let Ok(ev) = serde_json::from_str::<SessionEvent>(&line) {
                    st.sessions.push(ev);
                    out.sessions = true;
                }
            }
        }
        out
    }

    pub fn cards(&self) -> Vec<ProjectCard> {
        self.state().replica.cards()
    }

    pub fn notes(&self) -> Vec<StickyNote> {
        self.state().replica.notes()
    }

    pub fn has_any_cards(&self) -> bool {
        self.state().replica.has_kind(KIND_CARD)
    }

    pub fn session_events(&self) -> Vec<SessionEvent> {
        self.state().sessions.clone()
    }

    // ---------------------------------------------------------------- writing

    /// Records whatever differs between `local` and the synced state. Items missing
    /// from `local` are never treated as deleted.
    pub fn commit_cards(&self, local: &[ProjectCard]) -> io::Result<()> {
        let mut st = self.state();
        let ops = st.replica.diff(KIND_CARD, local, |c| c.id.as_str());
        self.append_ops(&mut st, &ops)
    }

    pub fn commit_notes(&self, local: &[StickyNote]) -> io::Result<()> {
        let mut st = self.state();
        let ops = st.replica.diff(KIND_NOTE, local, |n| n.id.as_str());
        self.append_ops(&mut st, &ops)
    }

    /// Explicitly deletes notes (the only way anything is ever removed).
    pub fn delete_notes(&self, ids: &[String]) -> io::Result<()> {
        let mut st = self.state();
        let ops: Vec<Op> = ids
            .iter()
            .map(|id| st.replica.delete_op(KIND_NOTE, id))
            .collect();
        self.append_ops(&mut st, &ops)
    }

    /// Appends ops to this Mac's log and folds them into the state.
    fn append_ops(&self, st: &mut SyncState, ops: &[Op]) -> io::Result<()> {
        if ops.is_empty() {
            return Ok(());
        }
        let mut text = String::new();
        for op in ops {
            text.push_str(
                &serde_json::to_string(op).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?,
            );
            text.push('\n');
        }
        let month = Utc::now().format("%Y-%m").to_string();
        append_own(&mut st.offsets, &self.own_log(OPS_DIR, &month), &text)?;
        for op in ops {
            st.replica.apply(op);
        }
        Ok(())
    }

    pub fn append_session_event(&self, event: &SessionEvent) -> io::Result<()> {
        self.ensure_layout()?;
        let ts = match event {
            SessionEvent::Logged(rec) => rec.ended_at,
            SessionEvent::Updated { updated_at, .. } => *updated_at,
            SessionEvent::Deleted { updated_at, .. } => *updated_at,
        };
        let mut line = serde_json::to_string(event)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        line.push('\n');
        let mut st = self.state();
        let path = self.own_log(SESSIONS_DIR, &ts.format("%Y-%m").to_string());
        append_own(&mut st.offsets, &path, &line)?;
        st.sessions.push(event.clone());
        Ok(())
    }

    /// Keeps one local copy per day of boxes and notes, outside the sync folder,
    /// for the last 30 days: a safety net no sync problem can reach.
    pub fn backup_snapshot(&self) {
        let (cards, notes) = {
            let st = self.state();
            (st.replica.cards(), st.replica.notes())
        };
        if cards.is_empty() && notes.is_empty() {
            return;
        }
        let root = local_config_dir().join("backups");
        let today = root.join(chrono::Local::now().format("%Y-%m-%d").to_string());
        if fs::create_dir_all(&today).is_err() {
            return;
        }
        if let Ok(json) = serde_json::to_vec_pretty(&WorkspaceData { version: 1, cards }) {
            let _ = atomic_write(&today.join("workspace.json"), &json);
        }
        if let Ok(json) = serde_json::to_vec_pretty(&NotesData { version: 1, notes }) {
            let _ = atomic_write(&today.join("notes.json"), &json);
        }
        if let Ok(entries) = fs::read_dir(&root) {
            let mut days: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            days.sort();
            let excess = days.len().saturating_sub(30);
            for old in days.into_iter().take(excess) {
                let _ = fs::remove_dir_all(old);
            }
        }
    }

    // ---------------------------------------------------------------- live timers

    pub fn save_active_timers(&self, timers: &[ActiveTimerState]) -> io::Result<()> {
        self.ensure_layout()?;
        let payload = DeviceActiveFile {
            device_id: self.device_id.clone(),
            device_name: self.device_name.clone(),
            updated_at: Utc::now(),
            timers: timers.to_vec(),
        };
        let bytes = serde_json::to_vec_pretty(&payload)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        atomic_write(&self.local_active_path(), &bytes)
    }

    pub fn load_local_active_timers(&self) -> io::Result<Vec<ActiveTimerState>> {
        Ok(read_json::<DeviceActiveFile>(&self.local_active_path())
            .map(|f| f.timers)
            .unwrap_or_default())
    }

    /// Timers open on other Macs: running ones per card, and every open session
    /// (running or paused), whose logged time is still growing there.
    pub fn load_remote_active_timers(&self) -> io::Result<RemoteTimers> {
        let mut remote = RemoteTimers::default();
        let Ok(entries) = fs::read_dir(self.data_dir.join("active")) else {
            return Ok(remote);
        };
        let cutoff = Utc::now() - Duration::hours(2);
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Some(file) = read_json::<DeviceActiveFile>(&path) {
                if file.device_id == self.device_id || file.updated_at < cutoff {
                    continue;
                }
                for t in file.timers {
                    remote.sessions.insert(t.session_id.clone(), file.device_name.clone());
                    if t.running {
                        remote.cards.insert(t.card_id, file.device_name.clone());
                    }
                }
            }
        }
        Ok(remote)
    }

    // ---------------------------------------------------------------- folders

    /// Switches to another data folder (e.g. inside Google Drive or Dropbox).
    ///
    /// This Mac's own logs are copied into the new folder (lines it already has are
    /// skipped), then everything there is read. Since the merge is a union, data
    /// another Mac keeps there and this Mac's data simply add up. `drop_ids` are
    /// items to leave behind (untouched sample boxes). The old folder isn't changed.
    pub fn switch_data_dir(&mut self, new_dir: PathBuf, drop_ids: &HashSet<String>) -> io::Result<SwitchReport> {
        fs::create_dir_all(&new_dir)?;
        if same_dir(&self.data_dir, &new_dir) {
            return Ok(SwitchReport { target_had_data: true });
        }
        let probe = new_dir.join(format!(".write-probe-{}.tmp", Uuid::new_v4().simple()));
        fs::write(&probe, b"ok")?;
        let _ = fs::remove_file(&probe);

        let target_had_data = new_dir.join("workspace.json").exists()
            || !log_files(&new_dir.join(OPS_DIR)).is_empty();

        // Own box/note changes, minus sample boxes and the import marker (the new
        // folder may hold old-format data of its own that still needs importing)
        copy_log_lines(&self.data_dir.join(OPS_DIR), &new_dir.join(OPS_DIR), &self.device_id, |line| {
            serde_json::from_str::<Op>(line)
                .is_ok_and(|op| op.kind != KIND_META && !drop_ids.contains(&op.id))
        })?;
        copy_log_lines(&self.data_dir.join(SESSIONS_DIR), &new_dir.join(SESSIONS_DIR), &self.device_id, |_| true)?;
        // Keep running timers visible to the other Mac right away
        let active = self.local_active_path();
        let new_active = new_dir.join("active").join(format!("{}.json", self.device_id));
        if active.exists() {
            fs::create_dir_all(new_dir.join("active"))?;
            fs::copy(&active, &new_active)?;
        }

        self.data_dir = new_dir;
        *self.state() = SyncState {
            replica: Replica::new(&self.device_id),
            sessions: Vec::new(),
            offsets: HashMap::new(),
        };
        self.load()?;
        Ok(SwitchReport { target_had_data })
    }

    pub fn start_watcher(
        &self,
        repaint_ctx: eframe::egui::Context,
    ) -> Option<(Debouncer<RecommendedWatcher>, Receiver<()>)> {
        let _ = self.ensure_layout();
        let (tx, rx) = mpsc::channel();
        let mut debouncer = new_debouncer(
            std::time::Duration::from_millis(400),
            move |res: Result<Vec<notify_debouncer_mini::DebouncedEvent>, _>| {
                if res.is_ok_and(|events| !events.is_empty()) {
                    let _ = tx.send(());
                    repaint_ctx.request_repaint();
                }
            },
        )
        .ok()?;
        debouncer
            .watcher()
            .watch(&self.data_dir, RecursiveMode::Recursive)
            .ok()?;
        Some((debouncer, rx))
    }
}

// -------------------------------------------------------------------- helpers

/// Reads a JSON file, or None if it's missing or not (yet) readable.
fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with('.'))
}

/// All `<month>/<device>.jsonl` logs under `root`, sorted.
fn log_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(months) = fs::read_dir(root) else {
        return files;
    };
    for month in months.flatten() {
        let Ok(entries) = fs::read_dir(month.path()) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("jsonl") && !is_hidden(&p) {
                files.push(p);
            }
        }
    }
    files.sort();
    files
}

/// Complete lines appended to `path` since the last call. A trailing partial line
/// (still arriving) is left for next time. If the file shrank (replaced by the
/// cloud drive), it's read again from the start; re-applying lines is harmless.
fn read_new_lines(offsets: &mut HashMap<PathBuf, u64>, path: &Path) -> Vec<String> {
    let Ok(meta) = fs::metadata(path) else {
        return Vec::new(); // briefly missing: keep the offset, nothing is undone
    };
    let len = meta.len();
    let mut from = offsets.get(path).copied().unwrap_or(0);
    if len < from {
        from = 0;
    }
    if len == from {
        return Vec::new();
    }
    let mut buf = Vec::new();
    let read = fs::File::open(path).and_then(|mut f| {
        f.seek(SeekFrom::Start(from))?;
        f.read_to_end(&mut buf)
    });
    if read.is_err() {
        return Vec::new();
    }
    let Some(end) = buf.iter().rposition(|&b| b == b'\n') else {
        return Vec::new();
    };
    offsets.insert(path.to_path_buf(), from + end as u64 + 1);
    String::from_utf8_lossy(&buf[..end])
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// Appends `text` (whole lines) to one of this Mac's own logs, and marks it read
/// so it isn't picked up again as news.
fn append_own(offsets: &mut HashMap<PathBuf, u64>, path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let before = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    // Never glue a line onto a partial one (e.g. after a crash mid-write)
    if before > 0 {
        let mut last = [0u8; 1];
        let mut r = fs::File::open(path)?;
        r.seek(SeekFrom::Start(before - 1))?;
        r.read_exact(&mut last)?;
        if last[0] != b'\n' {
            f.write_all(b"\n")?;
        }
    }
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    if offsets.get(path).copied().unwrap_or(0) == before {
        offsets.insert(path.to_path_buf(), fs::metadata(path)?.len());
    }
    Ok(())
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// Copies this device's log lines from `src` to `dst` (same month/file layout),
/// skipping lines `dst` already has and lines `keep` rejects. Safe to repeat.
fn copy_log_lines(src: &Path, dst: &Path, device: &str, keep: impl Fn(&str) -> bool) -> io::Result<()> {
    let own = format!("{device}.jsonl");
    for from in log_files(src) {
        if from.file_name().and_then(|n| n.to_str()) != Some(own.as_str()) {
            continue; // other Macs' logs belong to them
        }
        let Some(month) = from.parent().and_then(|p| p.file_name()) else {
            continue;
        };
        let to = dst.join(month).join(&own);
        let have: HashSet<String> = fs::read_to_string(&to)
            .unwrap_or_default()
            .lines()
            .map(|l| l.trim().to_string())
            .collect();
        let text: String = fs::read_to_string(&from)?
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !have.contains(*l) && keep(l))
            .map(|l| format!("{l}\n"))
            .collect();
        if !text.is_empty() {
            append_own(&mut HashMap::new(), &to, &text)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::WorkEngine;
    use crate::model::SessionRecord;
    use tempfile::tempdir;

    fn mac(dir: &Path, id: &str) -> StorageManager {
        let st = StorageManager::new(dir.to_path_buf(), id.into(), id.into());
        st.load().unwrap();
        st
    }

    fn card(id: &str, title: &str) -> ProjectCard {
        ProjectCard {
            id: id.into(),
            title: title.into(),
            client: "C".into(),
            billable: true,
            hourly_rate: 10.0,
            color_hex: "#22c55e".into(),
            x: 0.0,
            y: 0.0,
            z_index: 1,
            archived: false,
            current_desc: String::new(),
            updated_at: Utc::now(),
        }
    }

    fn note(id: &str, text: &str) -> StickyNote {
        StickyNote {
            id: id.into(),
            text: text.into(),
            color: "yellow".into(),
            x: 0.0,
            y: 0.0,
            w: 200.0,
            h: 200.0,
            z_index: 1,
            archived: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn logged(id: &str, card_id: &str, device: &str) -> SessionEvent {
        let now = Utc::now();
        SessionEvent::Logged(SessionRecord {
            id: id.into(),
            card_id: card_id.into(),
            description: "work".into(),
            started_at: now - Duration::minutes(10),
            ended_at: now,
            duration_secs: 600,
            manual: false,
            device_id: device.into(),
            updated_at: now,
            deleted: false,
        })
    }

    fn titles(st: &StorageManager) -> Vec<String> {
        let mut t: Vec<String> = st.cards().into_iter().map(|c| c.title).collect();
        t.sort();
        t
    }

    fn session_ids(st: &StorageManager) -> Vec<String> {
        let mut engine = WorkEngine::new();
        engine.apply_events(st.session_events());
        let mut ids: Vec<String> = engine.sessions.keys().cloned().collect();
        ids.sort();
        ids
    }

    #[test]
    fn two_macs_see_each_others_boxes_notes_and_sessions() {
        let shared = tempdir().unwrap();
        let mbp = mac(shared.path(), "mbp");
        let imac = mac(shared.path(), "imac");
        mbp.commit_cards(&[card("a", "From MBP")]).unwrap();
        mbp.commit_notes(&[note("n1", "MBP note")]).unwrap();
        mbp.append_session_event(&logged("s1", "a", "mbp")).unwrap();
        imac.commit_cards(&[card("b", "From iMac")]).unwrap();
        imac.append_session_event(&logged("s2", "b", "imac")).unwrap();

        assert!(imac.refresh().any());
        assert!(mbp.refresh().any());
        for st in [&mbp, &imac] {
            assert_eq!(titles(st), ["From MBP", "From iMac"]);
            assert_eq!(st.notes().len(), 1);
            assert_eq!(session_ids(st), ["s1", "s2"]);
        }
        // Each Mac only ever wrote its own files
        let month = Utc::now().format("%Y-%m").to_string();
        let ops = shared.path().join(OPS_DIR).join(&month);
        let mut names: Vec<_> = fs::read_dir(ops).unwrap().flatten().map(|e| e.file_name()).collect();
        names.sort();
        assert_eq!(names, ["imac.jsonl", "mbp.jsonl"]);
    }

    #[test]
    fn refresh_reads_only_new_lines_and_reports_nothing_when_idle() {
        let shared = tempdir().unwrap();
        let mbp = mac(shared.path(), "mbp");
        let imac = mac(shared.path(), "imac");
        mbp.commit_cards(&[card("a", "A")]).unwrap();
        assert!(!mbp.refresh().any(), "own writes are not news");
        assert!(imac.refresh().items);
        assert!(!imac.refresh().any());
        mbp.commit_cards(&[card("a", "A renamed")]).unwrap();
        assert!(imac.refresh().items);
        assert_eq!(titles(&imac), ["A renamed"]);
    }

    #[test]
    fn half_delivered_line_is_used_only_once_complete() {
        let shared = tempdir().unwrap();
        let imac = mac(shared.path(), "imac");
        let mbp = mac(shared.path(), "mbp");
        mbp.commit_cards(&[card("a", "A")]).unwrap();
        let month = Utc::now().format("%Y-%m").to_string();
        let log = shared.path().join(OPS_DIR).join(&month).join("mbp.jsonl");
        let full = fs::read_to_string(&log).unwrap();
        // The cloud drive has delivered only part of the file so far
        fs::write(&log, &full[..full.len() / 2]).unwrap();
        imac.refresh();
        assert!(imac.cards().is_empty());
        fs::write(&log, &full).unwrap();
        imac.refresh();
        assert_eq!(titles(&imac), ["A"]);
    }

    #[test]
    fn files_vanishing_or_being_replaced_never_lose_data() {
        let shared = tempdir().unwrap();
        let imac = mac(shared.path(), "imac");
        let mbp = mac(shared.path(), "mbp");
        mbp.commit_cards(&[card("a", "A"), card("b", "B")]).unwrap();
        mbp.append_session_event(&logged("s1", "a", "mbp")).unwrap();
        imac.refresh();
        let month = Utc::now().format("%Y-%m").to_string();
        let ops_log = shared.path().join(OPS_DIR).join(&month).join("mbp.jsonl");
        let ses_log = shared.path().join(SESSIONS_DIR).join(&month).join("mbp.jsonl");
        let (ops_body, ses_body) = (fs::read(&ops_log).unwrap(), fs::read(&ses_log).unwrap());

        // Google Drive removes both files while swapping in new copies
        fs::remove_file(&ops_log).unwrap();
        fs::remove_file(&ses_log).unwrap();
        imac.refresh();
        assert_eq!(titles(&imac), ["A", "B"]);
        assert_eq!(session_ids(&imac), ["s1"]);
        // ...then puts them back (even replaced with identical content)
        fs::write(&ops_log, ops_body).unwrap();
        fs::write(&ses_log, ses_body).unwrap();
        imac.refresh();
        assert_eq!(titles(&imac), ["A", "B"]);
        assert_eq!(session_ids(&imac), ["s1"]);
        // A Mac with an empty view writes nothing that could erase anything
        imac.commit_cards(&[]).unwrap();
        mbp.refresh();
        assert_eq!(titles(&mbp), ["A", "B"]);
    }

    #[test]
    fn legacy_files_are_imported_once_and_by_one_mac() {
        let shared = tempdir().unwrap();
        let ws = WorkspaceData { version: 1, cards: vec![card("a", "Old A"), card("b", "Old B")] };
        fs::write(shared.path().join("workspace.json"), serde_json::to_vec(&ws).unwrap()).unwrap();
        let notes = NotesData { version: 1, notes: vec![note("n", "old note")] };
        fs::write(shared.path().join("notes.json"), serde_json::to_vec(&notes).unwrap()).unwrap();

        let mbp = mac(shared.path(), "mbp");
        assert_eq!(titles(&mbp), ["Old A", "Old B"]);
        assert_eq!(mbp.notes().len(), 1);
        // The second Mac sees the import and doesn't repeat it
        let imac = mac(shared.path(), "imac");
        assert_eq!(titles(&imac), ["Old A", "Old B"]);
        let month = Utc::now().format("%Y-%m").to_string();
        assert!(!shared.path().join(OPS_DIR).join(&month).join("imac.jsonl").exists());
        // Restarting doesn't import again either
        let again = mac(shared.path(), "mbp");
        assert_eq!(again.cards().len(), 2);
        let lines = fs::read_to_string(shared.path().join(OPS_DIR).join(&month).join("mbp.jsonl")).unwrap();
        assert_eq!(lines.lines().count(), 4); // 2 cards + 1 note + marker
    }

    #[test]
    fn joining_a_folder_adds_up_both_macs_and_drops_sample_boxes() {
        let shared = tempdir().unwrap();
        let local = tempdir().unwrap();
        let mbp = mac(shared.path(), "mbp");
        mbp.commit_cards(&[card("a", "MBP box")]).unwrap();
        mbp.append_session_event(&logged("s1", "a", "mbp")).unwrap();

        let mut imac = mac(local.path(), "imac");
        imac.commit_cards(&[card("starter-x", "Sample"), card("b", "iMac box")]).unwrap();
        imac.commit_notes(&[note("n", "iMac note")]).unwrap();
        imac.append_session_event(&logged("s2", "b", "imac")).unwrap();

        let drop: HashSet<String> = ["starter-x".to_string()].into();
        let report = imac.switch_data_dir(shared.path().into(), &drop).unwrap();
        assert!(report.target_had_data);
        assert_eq!(titles(&imac), ["MBP box", "iMac box"]);
        assert_eq!(imac.notes().len(), 1);
        assert_eq!(session_ids(&imac), ["s1", "s2"]);
        mbp.refresh();
        assert_eq!(titles(&mbp), ["MBP box", "iMac box"]);
        assert_eq!(session_ids(&mbp), ["s1", "s2"]);
        // Switching back and forth adds nothing twice
        imac.switch_data_dir(local.path().into(), &HashSet::new()).unwrap();
        imac.switch_data_dir(shared.path().into(), &HashSet::new()).unwrap();
        let month = Utc::now().format("%Y-%m").to_string();
        let log = fs::read_to_string(shared.path().join(SESSIONS_DIR).join(&month).join("imac.jsonl")).unwrap();
        assert_eq!(log.lines().count(), 1);
    }

    #[test]
    fn moving_to_an_empty_folder_takes_everything_and_keeps_the_old_one() {
        let old = tempdir().unwrap();
        let new = tempdir().unwrap();
        let mut st = mac(old.path(), "mbp");
        st.commit_cards(&[card("a", "Alpha")]).unwrap();
        st.commit_notes(&[note("n", "remember")]).unwrap();
        st.append_session_event(&logged("s1", "a", "mbp")).unwrap();
        let report = st.switch_data_dir(new.path().into(), &HashSet::new()).unwrap();
        assert!(!report.target_had_data);
        assert_eq!(titles(&st), ["Alpha"]);
        assert_eq!(st.notes()[0].text, "remember");
        assert_eq!(session_ids(&st), ["s1"]);
        assert!(!log_files(&old.path().join(OPS_DIR)).is_empty());
    }

    #[test]
    fn note_delete_and_undo_reach_the_other_mac() {
        let shared = tempdir().unwrap();
        let mbp = mac(shared.path(), "mbp");
        let imac = mac(shared.path(), "imac");
        let n = note("n", "hi");
        mbp.commit_notes(std::slice::from_ref(&n)).unwrap();
        imac.refresh();
        mbp.delete_notes(&["n".to_string()]).unwrap();
        imac.refresh();
        assert!(imac.notes().is_empty());
        mbp.commit_notes(std::slice::from_ref(&n)).unwrap(); // undo
        imac.refresh();
        assert_eq!(imac.notes().len(), 1);
    }

    #[test]
    fn crash_mid_line_does_not_corrupt_the_next_write() {
        let shared = tempdir().unwrap();
        let st = mac(shared.path(), "mbp");
        st.commit_cards(&[card("a", "A")]).unwrap();
        let month = Utc::now().format("%Y-%m").to_string();
        let log = shared.path().join(OPS_DIR).join(&month).join("mbp.jsonl");
        let mut f = OpenOptions::new().append(true).open(&log).unwrap();
        f.write_all(br#"{"kind":"card","id":"b","ts":1"#).unwrap(); // torn write
        st.commit_cards(&[card("a", "A"), card("c", "C")]).unwrap();
        let fresh = mac(shared.path(), "reader");
        assert_eq!(titles(&fresh), ["A", "C"]);
    }
}
