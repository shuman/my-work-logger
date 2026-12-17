//! Sharing data between Macs through a synced folder (Google Drive, Dropbox,
//! iCloud Drive...). This is the only code that touches that folder.
//!
//! The folder is a mailbox, not the working copy. Every log file has exactly one
//! writer, so each file only ever travels in one direction:
//!
//! ```text
//! this Mac's logs:    internal storage  ->  sync folder     (publish)
//! other Macs' logs:   sync folder       ->  internal storage (fetch)
//! ```
//!
//! Files are compared line by line, not by position: a pass appends the lines the
//! other side is missing and never removes or rewrites anything. That makes every
//! pass safe to repeat or interrupt, and a file the cloud drive truncated, replaced
//! or delivered late only ever delays data, it can't lose any.
//!
//! Reading a file the cloud drive hasn't downloaded blocks until it has (forever if
//! its app is closed), so all of this runs on background threads, and publishing and
//! fetching are separate so a stuck download never holds back this Mac's changes.

use crate::storage::{
    atomic_write, is_cloud_only, is_hidden, log_files, Downloads, ACTIVE_DIR, OPS_DIR, SESSIONS_DIR,
};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Suffix of the local file that holds this Mac's own lines found only in the sync
/// folder (after a reinstall, or when moving to internal storage). Kept apart from
/// `<device>.jsonl` so the app stays that file's only writer.
const FROM_SYNC: &str = ".from-sync";
const LEGACY_FILES: [&str; 2] = ["workspace.json", "notes.json"];

/// What one pass did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Internal storage received data: the app should read it in.
    pub fetched: bool,
    /// The sync folder received data from this Mac.
    pub published: bool,
    /// Files skipped because the cloud drive hasn't downloaded them
    /// (`Downloads::Skip` only).
    pub waiting: usize,
    /// First problem met, e.g. the folder is missing. Other files were still done.
    pub error: Option<String>,
}

impl Outcome {
    fn fail(&mut self, what: &str, path: &Path, err: io::Error) {
        if self.error.is_none() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
            self.error = Some(format!("{what} {name}: {err}"));
        }
    }
}

/// Size and modification time; None if the file doesn't exist.
type Stamp = Option<(u64, SystemTime)>;

fn stamp(path: &Path) -> Stamp {
    let meta = fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

pub struct Mirror {
    /// Internal storage folder
    local: PathBuf,
    device: String,
    /// Stamps of each file's copies when they were last found to be in step.
    /// While they haven't changed, the file isn't read again.
    settled: HashMap<PathBuf, Vec<Stamp>>,
    /// Running-timers file as last published
    published_active: Option<Vec<u8>>,
    /// Sync folder of the last pass; what's remembered above is about this folder
    folder: Option<PathBuf>,
}

impl Mirror {
    pub fn new(local: &Path, device: &str) -> Self {
        Self {
            local: local.to_path_buf(),
            device: device.to_string(),
            settled: HashMap::new(),
            published_active: None,
            folder: None,
        }
    }

    /// Checks the folder is there, and starts over if it's a different one.
    fn open(&mut self, cloud: &Path, out: &mut Outcome) -> bool {
        if !cloud.is_dir() {
            out.error = Some("Sync folder not found".to_string());
            return false;
        }
        if self.folder.as_deref() != Some(cloud) {
            self.folder = Some(cloud.to_path_buf());
            self.settled.clear();
            self.published_active = None;
        }
        true
    }

    fn own_log_name(&self) -> String {
        format!("{}.jsonl", self.device)
    }

    /// Sends this Mac's new log lines and running timers to the sync folder. Also
    /// takes back any of this Mac's own lines that exist only there.
    pub fn publish(&mut self, cloud: &Path, downloads: Downloads) -> Outcome {
        let mut out = Outcome::default();
        if !self.open(cloud, &mut out) {
            return out;
        }
        let own = self.own_log_name();
        for dir in [OPS_DIR, SESSIONS_DIR] {
            for rel in self.log_names(cloud, dir) {
                if rel.file_name().and_then(|n| n.to_str()) == Some(own.as_str()) {
                    self.sync_own_log(cloud, &rel, downloads, &mut out);
                }
            }
        }
        self.sync_own_active(cloud, downloads, &mut out);
        out
    }

    /// Brings other Macs' new log lines and running timers into internal storage.
    pub fn fetch(&mut self, cloud: &Path, downloads: Downloads) -> Outcome {
        let mut out = Outcome::default();
        if !self.open(cloud, &mut out) {
            return out;
        }
        let own = self.own_log_name();
        let mut logs: Vec<PathBuf> = [OPS_DIR, SESSIONS_DIR]
            .iter()
            .flat_map(|dir| self.log_names(cloud, dir))
            .filter(|rel| rel.file_name().and_then(|n| n.to_str()) != Some(own.as_str()))
            .collect();
        // Files already on this Mac first; ones still in the cloud may take a while
        logs.sort_by_key(|rel| is_cloud_only(&cloud.join(rel)));
        for rel in logs {
            self.fetch_log(cloud, &rel, downloads, &mut out);
        }
        self.fetch_active(cloud, downloads, &mut out);
        self.fetch_legacy(cloud, downloads, &mut out);
        out
    }

    /// `<dir>/<month>/<name>.jsonl` paths (relative) found on either side.
    fn log_names(&self, cloud: &Path, dir: &str) -> Vec<PathBuf> {
        let mut names: Vec<PathBuf> = Vec::new();
        for root in [self.local.as_path(), cloud] {
            for path in log_files(&root.join(dir)) {
                let Ok(rel) = path.strip_prefix(root) else {
                    continue;
                };
                let is_side_file = rel
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(FROM_SYNC));
                if !is_side_file && !names.iter().any(|n| n == rel) {
                    names.push(rel.to_path_buf());
                }
            }
        }
        names.sort();
        names
    }

    /// This Mac's log: lines only here go to the sync folder; lines only there
    /// come back into the `.from-sync` side file.
    fn sync_own_log(&mut self, cloud: &Path, rel: &Path, downloads: Downloads, out: &mut Outcome) {
        let local = self.local.join(rel);
        let side = local.with_file_name(format!("{}{FROM_SYNC}.jsonl", self.device));
        let remote = cloud.join(rel);
        let stamps = vec![stamp(&local), stamp(&side), stamp(&remote)];
        if self.settled.get(rel) == Some(&stamps) {
            return;
        }
        if downloads == Downloads::Skip && is_cloud_only(&remote) {
            out.waiting += 1;
            return;
        }
        let (here, kept, there) = match (read_lines(&local), read_lines(&side), read_lines(&remote)) {
            (Ok(a), Ok(b), Ok(c)) => (a, b, c),
            (Err(e), _, _) => return out.fail("Couldn't read", &local, e),
            (_, Err(e), _) => return out.fail("Couldn't read", &side, e),
            (_, _, Err(e)) => return out.fail("Couldn't read", &remote, e),
        };
        let have_here: HashSet<&str> = here.iter().chain(&kept).map(String::as_str).collect();
        let have_there: HashSet<&str> = there.iter().map(String::as_str).collect();
        let to_fetch = missing(&there, &have_here);
        let to_publish = missing(&here, &have_there);
        if to_fetch.is_empty() && to_publish.is_empty() {
            self.settled.insert(rel.to_path_buf(), stamps);
            return;
        }
        if !to_fetch.is_empty() {
            match append_lines(&side, &to_fetch) {
                Ok(()) => out.fetched = true,
                Err(e) => out.fail("Couldn't write", &side, e),
            }
        }
        if !to_publish.is_empty() {
            match append_lines(&remote, &to_publish) {
                Ok(()) => out.published = true,
                Err(e) => out.fail("Couldn't write", &remote, e),
            }
        }
    }

    /// Another Mac's log: lines missing here are added to the local copy. The
    /// sync folder's file is never written; it belongs to that Mac.
    fn fetch_log(&mut self, cloud: &Path, rel: &Path, downloads: Downloads, out: &mut Outcome) {
        let local = self.local.join(rel);
        let remote = cloud.join(rel);
        if !remote.exists() {
            return;
        }
        let stamps = vec![stamp(&local), stamp(&remote)];
        if self.settled.get(rel) == Some(&stamps) {
            return;
        }
        if downloads == Downloads::Skip && is_cloud_only(&remote) {
            out.waiting += 1;
            return;
        }
        let (here, there) = match (read_lines(&local), read_lines(&remote)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) => return out.fail("Couldn't read", &local, e),
            (_, Err(e)) => return out.fail("Couldn't read", &remote, e),
        };
        let have_here: HashSet<&str> = here.iter().map(String::as_str).collect();
        let to_fetch = missing(&there, &have_here);
        if to_fetch.is_empty() {
            self.settled.insert(rel.to_path_buf(), stamps);
            return;
        }
        match append_lines(&local, &to_fetch) {
            Ok(()) => out.fetched = true,
            Err(e) => out.fail("Couldn't write", &local, e),
        }
    }

    /// This Mac's running timers go out whenever they changed. If internal storage
    /// has none yet but the sync folder does (fresh internal storage), it comes in.
    fn sync_own_active(&mut self, cloud: &Path, downloads: Downloads, out: &mut Outcome) {
        let rel = Path::new(ACTIVE_DIR).join(format!("{}.json", self.device));
        let local = self.local.join(&rel);
        let remote = cloud.join(&rel);
        match fs::read(&local) {
            Ok(bytes) => {
                if self.published_active.as_deref() == Some(bytes.as_slice()) {
                    return;
                }
                // First look at this folder: it may already hold exactly this
                let known = downloads == Downloads::Wait || !is_cloud_only(&remote);
                if self.published_active.is_none() && known && fs::read(&remote).is_ok_and(|there| there == bytes) {
                    self.published_active = Some(bytes);
                    return;
                }
                match atomic_write(&remote, &bytes) {
                    Ok(()) => {
                        self.published_active = Some(bytes);
                        out.published = true;
                    }
                    Err(e) => out.fail("Couldn't write", &remote, e),
                }
            }
            Err(_) => {
                if !remote.exists() {
                    return;
                }
                if downloads == Downloads::Skip && is_cloud_only(&remote) {
                    out.waiting += 1;
                    return;
                }
                match fs::read(&remote).and_then(|bytes| atomic_write(&local, &bytes)) {
                    Ok(()) => out.fetched = true,
                    Err(e) => out.fail("Couldn't copy", &remote, e),
                }
            }
        }
    }

    /// Other Macs' running-timer files, copied whenever they change.
    fn fetch_active(&mut self, cloud: &Path, downloads: Downloads, out: &mut Outcome) {
        let Ok(entries) = fs::read_dir(cloud.join(ACTIVE_DIR)) else {
            return;
        };
        let own = format!("{}.json", self.device);
        for entry in entries.flatten() {
            let remote = entry.path();
            let Some(name) = remote.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
                continue;
            };
            if name == own || is_hidden(&remote) || !name.ends_with(".json") {
                continue;
            }
            let rel = Path::new(ACTIVE_DIR).join(&name);
            let stamps = vec![stamp(&remote)];
            if self.settled.get(&rel) == Some(&stamps) {
                continue;
            }
            if downloads == Downloads::Skip && is_cloud_only(&remote) {
                out.waiting += 1;
                continue;
            }
            match fs::read(&remote).and_then(|bytes| atomic_write(&self.local.join(&rel), &bytes)) {
                Ok(()) => {
                    self.settled.insert(rel, stamps);
                    out.fetched = true;
                }
                Err(e) => out.fail("Couldn't copy", &remote, e),
            }
        }
    }

    /// Old-format files, so a folder last used by a very old version still gets
    /// imported (see `StorageManager::load`). Copied once, only if missing here.
    fn fetch_legacy(&mut self, cloud: &Path, downloads: Downloads, out: &mut Outcome) {
        for name in LEGACY_FILES {
            let local = self.local.join(name);
            let remote = cloud.join(name);
            if local.exists() || !remote.exists() {
                continue;
            }
            if downloads == Downloads::Skip && is_cloud_only(&remote) {
                continue;
            }
            if let Err(e) = fs::read(&remote).and_then(|bytes| atomic_write(&local, &bytes)) {
                out.fail("Couldn't copy", &remote, e);
            }
        }
    }
}

/// Lines of `from` that `have` lacks, each once, in their original order.
fn missing(from: &[String], have: &HashSet<&str>) -> Vec<String> {
    let mut seen: HashSet<&str> = HashSet::new();
    from.iter()
        .filter(|l| !have.contains(l.as_str()) && seen.insert(l.as_str()))
        .cloned()
        .collect()
}

/// Complete, non-empty lines of a log. A trailing line without its newline is
/// still being written and is left for next time. A missing file has no lines.
fn read_lines(path: &Path) -> io::Result<Vec<String>> {
    let buf = match fs::read(path) {
        Ok(buf) => buf,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let Some(end) = buf.iter().rposition(|&b| b == b'\n') else {
        return Ok(Vec::new());
    };
    Ok(String::from_utf8_lossy(&buf[..end])
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

/// Appends whole lines in one write, never gluing onto a half-written line.
fn append_lines(path: &Path, lines: &[String]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut text = String::new();
    let len = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if len > 0 {
        let mut last = [0u8; 1];
        let mut r = fs::File::open(path)?;
        r.seek(SeekFrom::Start(len - 1))?;
        r.read_exact(&mut last)?;
        if last[0] != b'\n' {
            text.push('\n');
        }
    }
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::tests::{card, logged, mac, note, session_ids, titles};
    use crate::storage::StorageManager;
    use tempfile::{tempdir, TempDir};

    /// One Mac: its own internal storage, plus its mirror.
    struct Mac {
        _dir: TempDir,
        st: StorageManager,
        mirror: Mirror,
    }

    impl Mac {
        fn new(id: &str) -> Self {
            let dir = tempdir().unwrap();
            let st = mac(dir.path(), id);
            let mirror = Mirror::new(dir.path(), id);
            Self { _dir: dir, st, mirror }
        }

        /// A full sync pass, then the app reads in what arrived.
        fn sync(&mut self, cloud: &Path) -> (Outcome, Outcome) {
            let p = self.mirror.publish(cloud, Downloads::Wait);
            let f = self.mirror.fetch(cloud, Downloads::Wait);
            self.st.refresh();
            (p, f)
        }
    }

    fn sorted(mut v: Vec<String>) -> Vec<String> {
        v.sort();
        v
    }

    #[test]
    fn two_macs_share_everything_through_the_folder() {
        let cloud = tempdir().unwrap();
        let (mut mbp, mut imac) = (Mac::new("mbp"), Mac::new("imac"));
        mbp.st.commit_cards(&[card("a", "From MBP")]).unwrap();
        mbp.st.append_session_event(&logged("s1", "a", "mbp")).unwrap();
        imac.st.commit_cards(&[card("b", "From iMac")]).unwrap();
        imac.st.commit_notes(&[note("n", "hello")]).unwrap();
        imac.st.append_session_event(&logged("s2", "b", "imac")).unwrap();

        mbp.sync(cloud.path());
        imac.sync(cloud.path());
        mbp.sync(cloud.path());

        for m in [&mbp, &imac] {
            assert_eq!(sorted(titles(&m.st)), ["From MBP", "From iMac"]);
            assert_eq!(sorted(session_ids(&m.st)), ["s1", "s2"]);
            assert_eq!(m.st.notes().len(), 1);
        }
        // Each Mac wrote only its own files in the folder
        let month = chrono::Utc::now().format("%Y-%m").to_string();
        let names = sorted(
            fs::read_dir(cloud.path().join(OPS_DIR).join(&month))
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect(),
        );
        assert_eq!(names, ["imac.jsonl", "mbp.jsonl"]);
    }

    #[test]
    fn a_pass_with_nothing_new_writes_nothing_and_stops_reading() {
        let cloud = tempdir().unwrap();
        let mut mbp = Mac::new("mbp");
        mbp.st.commit_cards(&[card("a", "A")]).unwrap();
        let (p, _) = mbp.sync(cloud.path());
        assert!(p.published);
        let month = chrono::Utc::now().format("%Y-%m").to_string();
        let file = cloud.path().join(OPS_DIR).join(&month).join("mbp.jsonl");
        let before = fs::read(&file).unwrap();
        for _ in 0..3 {
            let (p, f) = mbp.sync(cloud.path());
            assert_eq!((p, f), (Outcome::default(), Outcome::default()));
        }
        assert_eq!(fs::read(&file).unwrap(), before);
        assert!(!mbp.mirror.settled.is_empty(), "unchanged files are skipped");
    }

    #[test]
    fn working_offline_on_both_macs_merges_when_the_folder_returns() {
        let cloud = tempdir().unwrap();
        let (mut mbp, mut imac) = (Mac::new("mbp"), Mac::new("imac"));
        mbp.st.commit_cards(&[card("a", "A")]).unwrap();
        mbp.sync(cloud.path());
        imac.sync(cloud.path());

        // Folder unreachable: both keep working, nothing is lost, and it's reported
        let gone = cloud.path().join("not-mounted");
        mbp.st.commit_cards(&[card("a", "A renamed on MBP")]).unwrap();
        mbp.st.append_session_event(&logged("s1", "a", "mbp")).unwrap();
        imac.st.append_session_event(&logged("s2", "a", "imac")).unwrap();
        let (p, f) = mbp.sync(&gone);
        assert!(p.error.is_some() && f.error.is_some());
        assert!(!gone.exists(), "a missing sync folder is never created");
        assert_eq!(session_ids(&mbp.st), ["s1"]);

        mbp.sync(cloud.path());
        imac.sync(cloud.path());
        mbp.sync(cloud.path());
        for m in [&mbp, &imac] {
            assert_eq!(titles(&m.st), ["A renamed on MBP"]);
            assert_eq!(sorted(session_ids(&m.st)), ["s1", "s2"]);
        }
    }

    #[test]
    fn a_truncated_or_replaced_folder_file_is_refilled_and_loses_nothing() {
        let cloud = tempdir().unwrap();
        let (mut mbp, mut imac) = (Mac::new("mbp"), Mac::new("imac"));
        mbp.st.append_session_event(&logged("s1", "a", "mbp")).unwrap();
        mbp.st.append_session_event(&logged("s2", "a", "mbp")).unwrap();
        mbp.sync(cloud.path());
        imac.sync(cloud.path());

        // The cloud drive hands back an old, shorter version of MBP's file
        let month = chrono::Utc::now().format("%Y-%m").to_string();
        let file = cloud.path().join(SESSIONS_DIR).join(&month).join("mbp.jsonl");
        let full = fs::read_to_string(&file).unwrap();
        let first_line = full.lines().next().unwrap();
        fs::write(&file, format!("{first_line}\n")).unwrap();

        imac.sync(cloud.path());
        assert_eq!(sorted(session_ids(&imac.st)), ["s1", "s2"], "the copy here keeps it");
        mbp.sync(cloud.path());
        assert_eq!(fs::read_to_string(&file).unwrap().lines().count(), 2, "republished");
        // ...and a file removed outright comes back too
        fs::remove_file(&file).unwrap();
        mbp.sync(cloud.path());
        assert_eq!(fs::read_to_string(&file).unwrap().lines().count(), 2);
    }

    #[test]
    fn a_half_delivered_line_is_taken_only_once_complete() {
        let cloud = tempdir().unwrap();
        let (mut mbp, mut imac) = (Mac::new("mbp"), Mac::new("imac"));
        mbp.st.append_session_event(&logged("s1", "a", "mbp")).unwrap();
        mbp.sync(cloud.path());
        let month = chrono::Utc::now().format("%Y-%m").to_string();
        let file = cloud.path().join(SESSIONS_DIR).join(&month).join("mbp.jsonl");
        let full = fs::read_to_string(&file).unwrap();
        fs::write(&file, &full[..full.len() - 10]).unwrap();
        imac.sync(cloud.path());
        assert!(session_ids(&imac.st).is_empty());
        fs::write(&file, &full).unwrap();
        imac.sync(cloud.path());
        assert_eq!(session_ids(&imac.st), ["s1"]);
    }

    #[test]
    fn fresh_internal_storage_is_rebuilt_from_the_folder() {
        let cloud = tempdir().unwrap();
        let (mut mbp, mut imac) = (Mac::new("mbp"), Mac::new("imac"));
        mbp.st.commit_cards(&[card("a", "Mine")]).unwrap();
        mbp.st.append_session_event(&logged("s1", "a", "mbp")).unwrap();
        mbp.st.save_active_timers(&[]).unwrap();
        imac.st.commit_cards(&[card("b", "Theirs")]).unwrap();
        mbp.sync(cloud.path());
        imac.sync(cloud.path());

        // Same Mac, internal storage starting empty (moving over from the old
        // layout, or a reinstall): everything comes back, own history included
        let mut again = Mac::new("mbp");
        again.mirror.publish(cloud.path(), Downloads::Skip);
        again.mirror.fetch(cloud.path(), Downloads::Skip);
        let st = mac(again._dir.path(), "mbp");
        assert_eq!(sorted(titles(&st)), ["Mine", "Theirs"]);
        assert_eq!(session_ids(&st), ["s1"]);
        assert!(st.local_active_path().exists(), "running timers come back too");

        // New work goes out; what came back isn't published a second time
        st.append_session_event(&logged("s3", "a", "mbp")).unwrap();
        again.sync(cloud.path());
        again.sync(cloud.path());
        let month = chrono::Utc::now().format("%Y-%m").to_string();
        let file = cloud.path().join(SESSIONS_DIR).join(&month).join("mbp.jsonl");
        assert_eq!(fs::read_to_string(&file).unwrap().lines().count(), 2);
        imac.sync(cloud.path());
        assert_eq!(sorted(session_ids(&imac.st)), ["s1", "s3"]);
    }

    #[test]
    fn choosing_another_folder_fills_it_with_this_macs_data() {
        let (first, second) = (tempdir().unwrap(), tempdir().unwrap());
        let (mut mbp, mut imac) = (Mac::new("mbp"), Mac::new("imac"));
        mbp.st.commit_cards(&[card("a", "A")]).unwrap();
        mbp.st.save_active_timers(&[]).unwrap();
        mbp.sync(first.path());
        mbp.sync(first.path());
        mbp.sync(second.path());
        imac.sync(second.path());
        assert_eq!(titles(&imac.st), ["A"]);
        assert!(second.path().join(ACTIVE_DIR).join("mbp.json").exists());
    }

    /// Checks on real data that moving to internal storage loses nothing. Run on a
    /// *copy* of a sync folder:
    /// `MWL_VERIFY_FOLDER=/path/to/copy MWL_VERIFY_DEVICE=<device id> cargo test real_folder -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_folder_moves_to_internal_storage_without_loss() {
        let folder = PathBuf::from(std::env::var("MWL_VERIFY_FOLDER").expect("MWL_VERIFY_FOLDER"));
        let device = std::env::var("MWL_VERIFY_DEVICE").expect("MWL_VERIFY_DEVICE");
        let events = |st: &StorageManager| -> HashSet<String> {
            st.session_events()
                .iter()
                .map(|e| serde_json::to_string(e).unwrap())
                .collect()
        };

        // The old way: the app reads the folder directly (on a second copy)
        let old_dir = tempdir().unwrap();
        copy_tree(&folder, old_dir.path());
        let old = mac(old_dir.path(), &device);

        // The new way: empty internal storage, filled by the mirror
        let internal = tempdir().unwrap();
        let mut mirror = Mirror::new(internal.path(), &device);
        let before = snapshot(&folder);
        let p = mirror.publish(&folder, Downloads::Wait);
        let f = mirror.fetch(&folder, Downloads::Wait);
        assert_eq!((p.error, f.error), (None, None));
        let new = mac(internal.path(), &device);

        println!(
            "boxes {} / {}, notes {} / {}, session events {} / {}",
            old.cards().len(), new.cards().len(),
            old.notes().len(), new.notes().len(),
            events(&old).len(), events(&new).len(),
        );
        assert!(!old.cards().is_empty(), "the folder has data");
        assert!(crate::sync::same_items(&old.cards(), &new.cards()));
        assert!(crate::sync::same_items(&old.notes(), &new.notes()));
        assert_eq!(events(&old), events(&new));
        assert_eq!(
            old.load_local_active_timers().unwrap(),
            new.load_local_active_timers().unwrap()
        );
        assert_eq!(snapshot(&folder), before, "the sync folder was not changed");

        // More passes change nothing anywhere
        let again = (mirror.publish(&folder, Downloads::Wait), mirror.fetch(&folder, Downloads::Wait));
        assert_eq!(again, (Outcome::default(), Outcome::default()));
        assert_eq!(snapshot(&folder), before);

        // And a backup of it restores to the same state on an empty Mac
        let out = tempdir().unwrap();
        let file = out.path().join("backup.json");
        new.export_backup(&file).unwrap();
        let fresh_dir = tempdir().unwrap();
        let fresh = mac(fresh_dir.path(), "another-mac");
        fresh.restore_backup(&file).unwrap();
        assert!(crate::sync::same_items(&old.cards(), &fresh.cards()));
        assert!(crate::sync::same_items(&old.notes(), &fresh.notes()));
        assert_eq!(events(&old), events(&fresh));
    }

    fn copy_tree(from: &Path, to: &Path) {
        for entry in fs::read_dir(from).unwrap().flatten() {
            let dest = to.join(entry.file_name());
            if entry.path().is_dir() {
                fs::create_dir_all(&dest).unwrap();
                copy_tree(&entry.path(), &dest);
            } else {
                fs::copy(entry.path(), dest).unwrap();
            }
        }
    }

    /// Every file under `dir` with its contents.
    fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        for entry in fs::read_dir(dir).unwrap().flatten() {
            if entry.path().is_dir() {
                out.extend(snapshot(&entry.path()));
            } else {
                out.push((entry.path(), fs::read(entry.path()).unwrap()));
            }
        }
        out.sort();
        out
    }

    #[test]
    fn running_timers_reach_the_other_mac_and_follow_changes() {
        let cloud = tempdir().unwrap();
        let (mut mbp, mut imac) = (Mac::new("mbp"), Mac::new("imac"));
        let timer = crate::model::ActiveTimerState {
            card_id: "a".into(),
            session_id: "s1".into(),
            description: String::new(),
            accumulated_secs: 0,
            running: true,
            started_at: chrono::Utc::now(),
            resumed_at: Some(chrono::Utc::now()),
            last_heartbeat: chrono::Utc::now(),
            logged_secs: 0,
            logged_desc: String::new(),
            continued: false,
        };
        mbp.st.save_active_timers(std::slice::from_ref(&timer)).unwrap();
        mbp.sync(cloud.path());
        imac.sync(cloud.path());
        let remote = imac.st.load_remote_active_timers().unwrap();
        assert_eq!(remote.cards.get("a").map(String::as_str), Some("mbp"));

        mbp.st.save_active_timers(&[]).unwrap();
        mbp.sync(cloud.path());
        imac.sync(cloud.path());
        assert!(imac.st.load_remote_active_timers().unwrap().cards.is_empty());
    }
}
