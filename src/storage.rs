//! Internal storage: where the app keeps its data on this Mac.
//!
//! The app only ever reads and writes this folder, so it works the same with the
//! cloud drive offline, slow or closed. Sharing with other Macs is a separate step
//! (`mirror.rs`) that copies log lines between here and a synced folder.
//!
//! ```text
//! <folder>/
//!   ops/<YYYY-MM>/<device>.jsonl       boxes & notes changes   (see `sync.rs`)
//!   sessions/<YYYY-MM>/<device>.jsonl  time sessions
//!   active/<device>.json               that Mac's running timers
//!   workspace.json, notes.json         old format: imported once, then left alone
//! ```
//!
//! This Mac appends only to its own `<device>.jsonl` logs; other Macs' logs here are
//! copies kept up to date by the mirror. Logs are append-only, so changes are picked
//! up by reading only the bytes added since last time. A line is used only once its
//! newline has arrived, and nothing is ever removed: state only grows from ops.

use crate::model::{
    ActiveTimerState, DeviceActiveFile, Invoice, LocalConfig, NotesData, ProjectCard,
    RoundingRule, SessionEvent, StickyNote, ThemeMode, WorkspaceData,
};
use crate::sync::{Op, Replica, KIND_CARD, KIND_INVOICE, KIND_META, KIND_NOTE, META_LEGACY_IMPORT};
use chrono::{DateTime, Duration, Utc};
use directories::ProjectDirs;
use notify_debouncer_mini::{
    new_debouncer,
    notify::{RecommendedWatcher, RecursiveMode},
    Debouncer,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, MutexGuard};
use uuid::Uuid;

pub(crate) const OPS_DIR: &str = "ops";
pub(crate) const SESSIONS_DIR: &str = "sessions";
pub(crate) const ACTIVE_DIR: &str = "active";

pub fn local_config_dir() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from("", "", "my-work-logger") {
        dirs.config_dir().to_path_buf()
    } else if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".config").join("my-work-logger")
    } else {
        PathBuf::from(".my-work-logger")
    }
}

/// Internal storage folder (fixed, on this Mac's own disk).
pub fn internal_data_dir() -> PathBuf {
    local_config_dir().join("data")
}

/// Versions before internal storage kept everything directly in the sync folder.
/// Switches such a setup over: the sync folder becomes `sync_dir`, and internal
/// storage starts empty, to be filled from it. Whatever was left in the internal
/// folder (data from before the sync folder was chosen) is set aside, not deleted.
/// Returns true if this happened. The sync folder itself is never changed.
pub fn adopt_internal_storage(cfg: &mut LocalConfig, internal: &Path, set_aside: &Path) -> io::Result<bool> {
    if cfg.sync_dir.is_some() || same_dir(&cfg.data_dir, internal) {
        if cfg.data_dir != internal {
            cfg.data_dir = internal.to_path_buf();
        }
        return Ok(false);
    }
    if internal.exists() {
        fs::rename(internal, set_aside)?;
    }
    fs::create_dir_all(internal)?;
    cfg.sync_dir = Some(std::mem::replace(&mut cfg.data_dir, internal.to_path_buf()));
    Ok(true)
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
    let cfg = LocalConfig {
        data_dir: internal_data_dir(),
        sync_dir: None,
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
        min_session_mins: crate::model::default_min_session_mins(),
        day_zone: Default::default(),
        day_start_hour: 0,
        invoice_rounding: Default::default(),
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
    /// card id -> device name, for timers running there right now (heard from
    /// within `REMOTE_LOCK_MINS`): these boxes are read-only here
    pub cards: HashMap<String, String>,
    /// session id -> device name, for sessions still open there
    pub sessions: HashMap<String, String>,
}

/// How long a box stays locked here after the last sign of life from the Mac
/// running its timer.
pub const REMOTE_LOCK_MINS: i64 = 5;

/// Name of the full backup inside each day's folder under `backups/`.
pub const DAILY_BACKUP_FILE: &str = "backup.json";
const BACKUP_FORMAT: &str = "my-work-logger-backup";
const BACKUP_VERSION: u32 = 1;

/// Everything the app knows, in one file: boxes and notes (as their change
/// history's winning ops, deleted items included) and every time session event,
/// from all Macs. Restoring merges it in; it can never remove or overwrite data.
#[derive(Debug, Serialize, Deserialize)]
pub struct BackupFile {
    pub format: String,
    pub version: u32,
    pub exported_at: DateTime<Utc>,
    pub device_name: String,
    pub ops: Vec<Op>,
    pub sessions: Vec<SessionEvent>,
}

/// What a backup held, or what restoring one added.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BackupCounts {
    /// Box and note changes.
    pub changes: usize,
    /// Time session events.
    pub sessions: usize,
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
        fs::create_dir_all(self.data_dir.join(ACTIVE_DIR))?;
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
    ///
    /// Never waits for the cloud drive: files it hasn't downloaded yet are left to
    /// the background scan, so the app opens with what's on this Mac even when the
    /// drive is offline or its app is closed.
    pub fn load(&self) -> io::Result<()> {
        self.ensure_layout()?;
        let scan = scan_folder(&self.data_dir, self.read_offsets(), Downloads::Skip);
        let waiting = scan.cloud_only > 0;
        self.apply_scan(scan);
        let mut st = self.state();
        if st.replica.has_meta(META_LEGACY_IMPORT) {
            return Ok(());
        }
        // A log still in the cloud may already hold the import; decide next launch
        if waiting || is_cloud_only(&self.workspace_path()) || is_cloud_only(&self.notes_path()) {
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

    /// Picks up what the mirror added to other Macs' logs since the last call.
    /// Only new bytes are read, and only from this Mac's own disk.
    pub fn refresh(&self) -> Refresh {
        let scan = scan_folder(&self.data_dir, self.read_offsets(), Downloads::Wait);
        self.apply_scan(scan)
    }

    /// How far each log has been read.
    pub fn read_offsets(&self) -> HashMap<PathBuf, u64> {
        self.state().offsets.clone()
    }

    /// Folds in what a `scan_folder` found. Only memory work, so it's safe on the UI
    /// thread. Results for another folder, or for a log that moved on meanwhile
    /// (this Mac appended to it), are dropped; the next scan picks them up.
    pub fn apply_scan(&self, scan: Scan) -> Refresh {
        let mut out = Refresh::default();
        if scan.dir != self.data_dir {
            return out;
        }
        let mut st = self.state();
        for chunk in scan.ops {
            if !take_chunk(&mut st.offsets, &chunk) {
                continue;
            }
            for line in &chunk.lines {
                if let Ok(op) = serde_json::from_str::<Op>(line) {
                    out.items |= st.replica.apply(&op) && op.kind != KIND_META;
                }
            }
        }
        for chunk in scan.sessions {
            if !take_chunk(&mut st.offsets, &chunk) {
                continue;
            }
            for line in &chunk.lines {
                if let Ok(ev) = serde_json::from_str::<SessionEvent>(line) {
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

    pub fn invoices(&self) -> Vec<Invoice> {
        self.state().replica.invoices()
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

    pub fn commit_invoices(&self, local: &[Invoice]) -> io::Result<()> {
        let mut st = self.state();
        let ops = st.replica.diff(KIND_INVOICE, local, |i| i.id.as_str());
        self.append_ops(&mut st, &ops)
    }

    /// Explicitly deletes invoices (only drafts are ever deleted).
    pub fn delete_invoices(&self, ids: &[String]) -> io::Result<()> {
        let mut st = self.state();
        let ops: Vec<Op> = ids
            .iter()
            .map(|id| st.replica.delete_op(KIND_INVOICE, id))
            .collect();
        self.append_ops(&mut st, &ops)
    }

    /// Explicitly deletes boxes: used only for untouched sample boxes, so they
    /// don't land on a board shared with another Mac.
    pub fn delete_cards(&self, ids: &[String]) -> io::Result<()> {
        let mut st = self.state();
        let ops: Vec<Op> = ids
            .iter()
            .map(|id| st.replica.delete_op(KIND_CARD, id))
            .collect();
        self.append_ops(&mut st, &ops)
    }

    /// Explicitly deletes notes (items are never removed any other way).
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
        let ts = session_event_time(event);
        let mut line = serde_json::to_string(event)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        line.push('\n');
        let mut st = self.state();
        let path = self.own_log(SESSIONS_DIR, &ts.format("%Y-%m").to_string());
        append_own(&mut st.offsets, &path, &line)?;
        st.sessions.push(event.clone());
        Ok(())
    }

    // ---------------------------------------------------------------- backups

    /// Everything known right now, as a backup.
    pub fn backup(&self) -> BackupFile {
        let st = self.state();
        let mut seen = HashSet::new();
        let sessions = st
            .sessions
            .iter()
            .filter(|ev| serde_json::to_string(ev).is_ok_and(|line| seen.insert(line)))
            .cloned()
            .collect();
        BackupFile {
            format: BACKUP_FORMAT.to_string(),
            version: BACKUP_VERSION,
            exported_at: Utc::now(),
            device_name: self.device_name.clone(),
            ops: st.replica.snapshot_ops(),
            sessions,
        }
    }

    /// Writes a full backup to `path` (any folder: a USB stick, another drive).
    pub fn export_backup(&self, path: &Path) -> io::Result<BackupCounts> {
        let backup = self.backup();
        let bytes = serde_json::to_vec_pretty(&backup)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        atomic_write(path, &bytes)?;
        Ok(BackupCounts {
            changes: backup.ops.len(),
            sessions: backup.sessions.len(),
        })
    }

    /// Merges a backup file into the current data. Only what's missing is added
    /// (to this Mac's own logs, so it also reaches the other Mac); nothing already
    /// here is removed or replaced by older data. Restoring twice adds nothing.
    pub fn restore_backup(&self, path: &Path) -> io::Result<BackupCounts> {
        let invalid = |msg: &str| io::Error::new(io::ErrorKind::InvalidData, msg.to_string());
        let raw = fs::read(path)?;
        let backup: BackupFile = serde_json::from_slice(&raw)
            .map_err(|_| invalid("this file isn't a My Work Logger backup"))?;
        if backup.format != BACKUP_FORMAT {
            return Err(invalid("this file isn't a My Work Logger backup"));
        }
        if backup.version > BACKUP_VERSION {
            return Err(invalid("this backup was made by a newer version of the app"));
        }

        let mut st = self.state();
        // Box and note changes that actually alter something here
        let mut probe = Replica::new(&self.device_id);
        for op in st.replica.snapshot_ops() {
            probe.apply(&op);
        }
        let new_ops: Vec<Op> = backup.ops.into_iter().filter(|op| probe.apply(op)).collect();
        self.append_ops(&mut st, &new_ops)?;

        // Session events not seen before, appended once per month file
        let mut have: HashSet<String> = st
            .sessions
            .iter()
            .filter_map(|ev| serde_json::to_string(ev).ok())
            .collect();
        let mut by_month: Vec<(String, String)> = Vec::new();
        let mut added = Vec::new();
        for ev in backup.sessions {
            let Ok(line) = serde_json::to_string(&ev) else {
                continue;
            };
            if !have.insert(line.clone()) {
                continue;
            }
            let month = session_event_time(&ev).format("%Y-%m").to_string();
            match by_month.iter_mut().find(|(m, _)| *m == month) {
                Some((_, text)) => {
                    text.push_str(&line);
                    text.push('\n');
                }
                None => by_month.push((month, line + "\n")),
            }
            added.push(ev);
        }
        for (month, text) in &by_month {
            append_own(&mut st.offsets, &self.own_log(SESSIONS_DIR, month), text)?;
        }
        let counts = BackupCounts {
            changes: new_ops.len(),
            sessions: added.len(),
        };
        st.sessions.extend(added);
        Ok(counts)
    }

    /// Keeps one full local backup per day, outside the sync folder, for the last
    /// 30 days: a safety net no sync problem can reach. Today's is rewritten each
    /// call, so it stays current while the app runs for days.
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
        // The full, restorable backup, time sessions included
        let _ = self.export_backup(&today.join(DAILY_BACKUP_FILE));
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
    /// Skips files the cloud drive hasn't downloaded; the background scan gets those.
    pub fn load_remote_active_timers(&self) -> io::Result<RemoteTimers> {
        Ok(read_remote_timers(&self.data_dir, &self.device_id, Downloads::Skip))
    }
}

/// Watches the sync folder, so changes from other Macs are fetched as soon as the
/// cloud drive delivers them. None if the folder can't be watched (e.g. missing).
pub fn start_watcher(
    dir: &Path,
    repaint_ctx: eframe::egui::Context,
) -> Option<(Debouncer<RecommendedWatcher>, Receiver<()>)> {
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
    debouncer.watcher().watch(dir, RecursiveMode::Recursive).ok()?;
    Some((debouncer, rx))
}

// -------------------------------------------------------------------- helpers

/// When a session event happened; decides which month's log it goes in.
fn session_event_time(event: &SessionEvent) -> DateTime<Utc> {
    match event {
        SessionEvent::Logged(rec) => rec.ended_at,
        SessionEvent::Updated { updated_at, .. } => *updated_at,
        SessionEvent::Deleted { updated_at, .. } => *updated_at,
    }
}

/// Reads a JSON file, or None if it's missing or not (yet) readable.
fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub(crate) fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with('.'))
}

/// All `<month>/<device>.jsonl` logs under `root`, sorted.
pub(crate) fn log_files(root: &Path) -> Vec<PathBuf> {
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

/// What a background read of the sync folder found. Built by `scan_folder` without
/// touching the app's state, applied later with `StorageManager::apply_scan`.
pub struct Scan {
    dir: PathBuf,
    ops: Vec<LogChunk>,
    sessions: Vec<LogChunk>,
    /// Logs left unread because the cloud drive hasn't downloaded them
    cloud_only: usize,
}

/// What to do about files whose contents are still in the cloud.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Downloads {
    /// Read them anyway: blocks until the drive delivers. Background thread only.
    Wait,
    /// Leave them for later. Never blocks on the drive.
    Skip,
}

/// True for a cloud-drive placeholder: the file is listed, but its contents aren't
/// on this Mac. Reading one blocks until the drive downloads it, which is forever
/// if the drive's app isn't running. Checking doesn't trigger a download.
#[cfg(target_os = "macos")]
pub(crate) fn is_cloud_only(path: &Path) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    fs::metadata(path).is_ok_and(|m| m.st_flags() & SF_DATALESS != 0)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn is_cloud_only(_path: &Path) -> bool {
    false
}

/// Complete lines read from one log, between two byte offsets.
struct LogChunk {
    path: PathBuf,
    from: u64,
    to: u64,
    lines: Vec<String>,
}

/// Reads everything new in the sync folder. With `Downloads::Wait` this may block
/// for a long time while the cloud drive fetches files, so call it off the UI thread.
pub fn scan_folder(dir: &Path, offsets: HashMap<PathBuf, u64>, downloads: Downloads) -> Scan {
    let mut cloud_only = 0;
    let mut chunks = |root: PathBuf| -> Vec<LogChunk> {
        let mut out = Vec::new();
        for path in log_files(&root) {
            if downloads == Downloads::Skip && is_cloud_only(&path) {
                cloud_only += 1;
                continue;
            }
            out.extend(read_new_lines(&path, offsets.get(&path).copied().unwrap_or(0)));
        }
        out
    };
    let ops = chunks(dir.join(OPS_DIR));
    let sessions = chunks(dir.join(SESSIONS_DIR));
    Scan {
        dir: dir.to_path_buf(),
        ops,
        sessions,
        cloud_only,
    }
}

/// Marks a chunk as read, if it still starts where this log was left off.
fn take_chunk(offsets: &mut HashMap<PathBuf, u64>, chunk: &LogChunk) -> bool {
    let at = offsets.get(&chunk.path).copied().unwrap_or(0);
    // A file that shrank (replaced by the cloud drive) is re-read from 0
    if at != chunk.from && !(chunk.from == 0 && chunk.to < at) {
        return false;
    }
    offsets.insert(chunk.path.clone(), chunk.to);
    true
}

fn read_remote_timers(dir: &Path, device_id: &str, downloads: Downloads) -> RemoteTimers {
    let mut remote = RemoteTimers::default();
    let Ok(entries) = fs::read_dir(dir.join("active")) else {
        return remote;
    };
    let now = Utc::now();
    let cutoff = now - Duration::hours(2);
    // A Mac with a running timer rewrites its file every minute. Once that stops
    // arriving (Mac asleep, off, or offline), its boxes unlock here.
    let lock_cutoff = now - Duration::minutes(REMOTE_LOCK_MINS);
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if downloads == Downloads::Skip && is_cloud_only(&path) {
            continue;
        }
        if let Some(file) = read_json::<DeviceActiveFile>(&path) {
            if file.device_id == device_id || file.updated_at < cutoff {
                continue;
            }
            for t in file.timers {
                remote.sessions.insert(t.session_id.clone(), file.device_name.clone());
                if t.running && file.updated_at >= lock_cutoff {
                    remote.cards.insert(t.card_id, file.device_name.clone());
                }
            }
        }
    }
    remote
}

/// Complete lines appended to `path` after byte `from`. A trailing partial line
/// (still arriving) is left for next time. If the file shrank (replaced by the
/// cloud drive), it's read again from the start; re-applying lines is harmless.
fn read_new_lines(path: &Path, from: u64) -> Option<LogChunk> {
    // Briefly missing: keep the offset, nothing is undone
    let len = fs::metadata(path).ok()?.len();
    let from = if len < from { 0 } else { from };
    if len == from {
        return None;
    }
    let mut buf = Vec::new();
    fs::File::open(path)
        .and_then(|mut f| {
            f.seek(SeekFrom::Start(from))?;
            f.read_to_end(&mut buf)
        })
        .ok()?;
    let end = buf.iter().rposition(|&b| b == b'\n')?;
    let lines = String::from_utf8_lossy(&buf[..end])
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    Some(LogChunk {
        path: path.to_path_buf(),
        from,
        to: from + end as u64 + 1,
        lines,
    })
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::engine::WorkEngine;
    use crate::model::SessionRecord;
    use tempfile::tempdir;

    pub(crate) fn mac(dir: &Path, id: &str) -> StorageManager {
        let st = StorageManager::new(dir.to_path_buf(), id.into(), id.into());
        st.load().unwrap();
        st
    }

    pub(crate) fn card(id: &str, title: &str) -> ProjectCard {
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
            icon: None,
            updated_at: Utc::now(),
        }
    }

    pub(crate) fn note(id: &str, text: &str) -> StickyNote {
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

    pub(crate) fn logged(id: &str, card_id: &str, device: &str) -> SessionEvent {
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
            continued: false,
        })
    }

    pub(crate) fn titles(st: &StorageManager) -> Vec<String> {
        let mut t: Vec<String> = st.cards().into_iter().map(|c| c.title).collect();
        t.sort();
        t
    }

    pub(crate) fn session_ids(st: &StorageManager) -> Vec<String> {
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
    fn background_scan_overtaken_by_own_write_loses_nothing() {
        let shared = tempdir().unwrap();
        let mbp = mac(shared.path(), "mbp");
        let imac = mac(shared.path(), "imac");
        mbp.commit_cards(&[card("a", "A")]).unwrap();
        imac.commit_cards(&[card("b", "B")]).unwrap();
        // Scan starts, then imac writes to its own log before the result is applied
        let scan = scan_folder(shared.path(), imac.read_offsets(), Downloads::Wait);
        imac.commit_cards(&[card("b", "B renamed")]).unwrap();
        imac.apply_scan(scan);
        imac.refresh();
        let mut t = titles(&imac);
        t.sort();
        assert_eq!(t, ["A", "B renamed"]);
        // A scan of a folder this Mac has since left is ignored
        let other = tempdir().unwrap();
        let stale = scan_folder(other.path(), HashMap::new(), Downloads::Wait);
        assert!(!imac.apply_scan(stale).any());
    }

    #[test]
    fn backup_restores_everything_and_restoring_twice_adds_nothing() {
        let shared = tempdir().unwrap();
        let mbp = mac(shared.path(), "mbp");
        let imac = mac(shared.path(), "imac");
        mbp.commit_cards(&[card("a", "A"), card("b", "B")]).unwrap();
        mbp.commit_notes(&[note("n1", "call back"), note("n2", "gone")]).unwrap();
        mbp.delete_notes(&["n2".to_string()]).unwrap();
        mbp.append_session_event(&logged("s1", "a", "mbp")).unwrap();
        imac.refresh();
        imac.append_session_event(&logged("s2", "b", "imac")).unwrap();
        mbp.refresh();

        let out = tempdir().unwrap();
        let file = out.path().join("backup.json");
        let counts = mbp.export_backup(&file).unwrap();
        assert_eq!(counts.sessions, 2, "sessions from both Macs are in the backup");

        // A brand-new Mac with an empty folder gets everything back
        let fresh_dir = tempdir().unwrap();
        let fresh = mac(fresh_dir.path(), "new-mac");
        let restored = fresh.restore_backup(&file).unwrap();
        assert_eq!(restored.sessions, 2);
        let mut t = titles(&fresh);
        t.sort();
        assert_eq!(t, ["A", "B"]);
        assert_eq!(fresh.notes().len(), 1, "the deleted note stays deleted");
        let mut ids = session_ids(&fresh);
        ids.sort();
        assert_eq!(ids, ["s1", "s2"]);

        // It is on disk, not just in memory
        let reopened = mac(fresh_dir.path(), "new-mac");
        assert_eq!(session_ids(&reopened).len(), 2);
        assert_eq!(titles(&reopened).len(), 2);

        // Restoring again, or into the Mac it came from, adds nothing
        assert_eq!(fresh.restore_backup(&file).unwrap(), BackupCounts::default());
        assert_eq!(mbp.restore_backup(&file).unwrap(), BackupCounts::default());
    }

    #[test]
    fn restore_never_replaces_newer_data_and_rejects_other_files() {
        let dir = tempdir().unwrap();
        let mbp = mac(dir.path(), "mbp");
        mbp.commit_cards(&[card("a", "Old name")]).unwrap();
        let out = tempdir().unwrap();
        let file = out.path().join("backup.json");
        mbp.export_backup(&file).unwrap();

        mbp.commit_cards(&[card("a", "New name"), card("c", "Made later")]).unwrap();
        mbp.append_session_event(&logged("s9", "c", "mbp")).unwrap();
        mbp.restore_backup(&file).unwrap();
        let mut t = titles(&mbp);
        t.sort();
        assert_eq!(t, ["Made later", "New name"]);
        assert_eq!(session_ids(&mbp), ["s9"]);

        let junk = out.path().join("junk.json");
        fs::write(&junk, b"{\"hello\": 1}").unwrap();
        assert!(mbp.restore_backup(&junk).is_err());
        fs::write(&junk, b"not json").unwrap();
        assert!(mbp.restore_backup(&junk).is_err());
        assert_eq!(titles(&mbp).len(), 2, "a bad file changes nothing");
    }

    #[test]
    fn moving_to_internal_storage_keeps_the_sync_folder_and_sets_old_data_aside() {
        let home = tempdir().unwrap();
        let cloud = tempdir().unwrap();
        let internal = home.path().join("data");
        let aside = home.path().join("data-before");
        fs::create_dir_all(&internal).unwrap();
        fs::write(internal.join("workspace.json"), b"old").unwrap();
        let mut cfg: LocalConfig = toml::from_str(&format!(
            "data_dir = '{}'\ndevice_id = 'mbp'\ndevice_name = 'mbp'",
            cloud.path().display()
        ))
        .unwrap();

        assert!(adopt_internal_storage(&mut cfg, &internal, &aside).unwrap());
        assert_eq!(cfg.sync_dir.as_deref(), Some(cloud.path()));
        assert_eq!(cfg.data_dir, internal);
        assert_eq!(fs::read(aside.join("workspace.json")).unwrap(), b"old");
        assert!(fs::read_dir(&internal).unwrap().next().is_none(), "starts empty");
        // The setting survives a save and a restart, and it only happens once
        let saved = toml::to_string_pretty(&cfg).unwrap();
        let mut again: LocalConfig = toml::from_str(&saved).unwrap();
        assert!(!adopt_internal_storage(&mut again, &internal, &aside).unwrap());
        assert_eq!(again.sync_dir.as_deref(), Some(cloud.path()));

        // A Mac that never used a sync folder is left alone
        let mut local: LocalConfig = toml::from_str(&format!(
            "data_dir = '{}'\ndevice_id = 'mbp'\ndevice_name = 'mbp'",
            internal.display()
        ))
        .unwrap();
        assert!(!adopt_internal_storage(&mut local, &internal, &aside).unwrap());
        assert!(local.sync_dir.is_none());
    }

    #[test]
    fn a_box_running_elsewhere_is_locked_until_that_mac_goes_quiet() {
        let dir = tempdir().unwrap();
        let mbp = mac(dir.path(), "mbp");
        let write = |age_mins: i64| {
            let now = Utc::now();
            let file = DeviceActiveFile {
                device_id: "imac".into(),
                device_name: "iMac".into(),
                updated_at: now - Duration::minutes(age_mins),
                timers: vec![ActiveTimerState {
                    card_id: "a".into(),
                    session_id: "s1".into(),
                    description: String::new(),
                    accumulated_secs: 0,
                    running: true,
                    started_at: now,
                    resumed_at: Some(now),
                    last_heartbeat: now,
                    logged_secs: 0,
                    logged_desc: String::new(),
                    continued: false,
                }],
            };
            let path = dir.path().join(ACTIVE_DIR).join("imac.json");
            fs::write(path, serde_json::to_vec(&file).unwrap()).unwrap();
        };
        write(1);
        let remote = mbp.load_remote_active_timers().unwrap();
        assert_eq!(remote.cards.get("a").map(String::as_str), Some("iMac"));
        // No update for over five minutes: unlocked, though the session still
        // shows as open on the iMac
        write(REMOTE_LOCK_MINS + 1);
        let remote = mbp.load_remote_active_timers().unwrap();
        assert!(remote.cards.is_empty());
        assert_eq!(remote.sessions.get("s1").map(String::as_str), Some("iMac"));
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
