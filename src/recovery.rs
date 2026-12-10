//! Keeping work across crashes: a panic writes `crash.log` in the config
//! folder, and unsaved buffers are copied every few seconds to
//! `recovery/<session>/`, offered back on the next start if Supreme didn't
//! close normally.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::document::Document;
use crate::fileio;

pub const CRASH_LOG: &str = "crash.log";
/// Present while a crash hasn't been reported to the user yet.
const CRASH_UNREAD: &str = "crash.unread";
const RECOVERY: &str = "recovery";
/// Touched by a running session; an old one means its Supreme is gone.
const ALIVE: &str = "alive";
const HEARTBEAT: Duration = Duration::from_secs(5);
/// A session whose heartbeat is older than this has ended.
const DEAD_AFTER: Duration = Duration::from_secs(20);
/// How often unsaved buffers are copied.
const SNAPSHOT_EVERY: Duration = Duration::from_secs(5);
/// crash.log keeps the latest crashes up to about this size.
const CRASH_LOG_MAX: u64 = 256 * 1024;

/// Writes the panic message, place and backtrace to `crash.log`, then lets
/// the default hook print them as before.
pub fn install_panic_hook(config_dir: PathBuf) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        let thread = std::thread::current().name().unwrap_or("unnamed").to_owned();
        let report = format!(
            "=== Supreme {} crashed at {} (unix time), thread {thread}\n{info}\n\n{backtrace}\n\n",
            env!("CARGO_PKG_VERSION"),
            unix_secs(SystemTime::now()),
        );
        let _ = write_crash(&config_dir, &report);
        default(info);
    }));
}

fn write_crash(dir: &Path, report: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join(CRASH_LOG);
    // Start over when the log has grown big; the latest crash matters most.
    let append = fs::metadata(&path).is_ok_and(|m| m.len() < CRASH_LOG_MAX);
    let mut f = fs::OpenOptions::new().create(true).write(true).append(append).truncate(!append).open(&path)?;
    f.write_all(report.as_bytes())?;
    fs::write(dir.join(CRASH_UNREAD), "")
}

/// The crash log's path if Supreme crashed since this was last asked.
pub fn take_crash_note(config_dir: &Path) -> Option<PathBuf> {
    fs::remove_file(config_dir.join(CRASH_UNREAD)).ok()?;
    Some(config_dir.join(CRASH_LOG))
}

/// One unsaved buffer as copied to disk.
#[derive(Clone, Serialize, Deserialize)]
pub struct Saved {
    /// The file the buffer belongs to; None for an untitled buffer.
    pub path: Option<PathBuf>,
    pub text: String,
}

/// Unsaved buffers left by sessions that didn't close normally.
pub struct Found {
    pub sessions: Vec<PathBuf>,
    pub files: Vec<Saved>,
}

/// This run's recovery folder and what's in it.
pub struct Recovery {
    root: PathBuf,
    dir: PathBuf,
    /// Doc id → hash of the text last written.
    written: HashMap<u64, u64>,
    next: Instant,
    /// Set by the `tick` that took a snapshot, until `ticked` reads it.
    just_ticked: bool,
}

impl Recovery {
    pub fn new(config_dir: &Path) -> Self {
        let root = config_dir.join(RECOVERY);
        let name = format!("{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis()));
        let dir = root.join(name);
        // A thread, not the UI loop, keeps the heartbeat: a minimized window may
        // not draw frames, and must not look dead to another Supreme.
        let alive = dir.join(ALIVE);
        std::thread::Builder::new()
            .name("recovery-heartbeat".into())
            .spawn(move || loop {
                if alive.parent().is_some_and(Path::is_dir) {
                    let _ = fs::write(&alive, std::process::id().to_string());
                }
                std::thread::sleep(HEARTBEAT);
            })
            .ok();
        Self { root, dir, written: HashMap::new(), next: Instant::now() + SNAPSHOT_EVERY, just_ticked: false }
    }

    /// Every few seconds, copies buffers with unsaved edits and drops the
    /// copies of buffers that were saved or closed. Returns the first error.
    pub fn tick(&mut self, docs: &[Document]) -> Option<String> {
        if Instant::now() < self.next {
            return None;
        }
        self.next = Instant::now() + SNAPSHOT_EVERY;
        self.just_ticked = true;
        self.snapshot(docs).err()
    }

    /// True once after each `tick` that took a snapshot: a moment to save
    /// other state on the same rhythm.
    pub fn ticked(&mut self) -> bool {
        std::mem::take(&mut self.just_ticked)
    }

    pub fn snapshot(&mut self, docs: &[Document]) -> Result<(), String> {
        let mut error = None;
        let dirty: Vec<&Document> = docs.iter().filter(|d| d.is_dirty()).collect();
        if !dirty.is_empty() && !self.dir.is_dir() {
            fs::create_dir_all(&self.dir).map_err(|e| format!("Can't keep unsaved work in {}: {e}", self.dir.display()))?;
            let _ = fs::write(self.dir.join(ALIVE), std::process::id().to_string());
        }
        for doc in &dirty {
            let file = self.file(doc.id);
            let hash = doc.text_hash();
            if self.written.get(&doc.id) == Some(&hash) && file.exists() {
                continue;
            }
            let saved = Saved { path: doc.path.clone(), text: doc.text.clone() };
            let written = serde_json::to_vec(&saved)
                .map_err(|e| e.to_string())
                .and_then(|bytes| fileio::write_atomic(&file, &bytes).map_err(|e| e.to_string()));
            match written {
                Ok(()) => {
                    self.written.insert(doc.id, hash);
                }
                Err(e) => error = error.or(Some(format!("Can't keep unsaved work of {}: {e}", doc.name()))),
            }
        }
        let gone: Vec<u64> = self.written.keys().copied().filter(|id| !dirty.iter().any(|d| d.id == *id)).collect();
        for id in gone {
            let _ = fs::remove_file(self.file(id));
            self.written.remove(&id);
        }
        error.map_or(Ok(()), Err)
    }

    /// Called on a normal exit, after the user chose what to save.
    pub fn clear(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
        self.written.clear();
    }

    /// Unsaved work from sessions that ended without closing normally.
    pub fn find_left(&self) -> Option<Found> {
        let mut found = Found { sessions: Vec::new(), files: Vec::new() };
        for entry in fs::read_dir(&self.root).ok()?.flatten() {
            let session = entry.path();
            if session == self.dir || !session.is_dir() || !ended(&session) {
                continue;
            }
            let mut files: Vec<PathBuf> = fs::read_dir(&session)
                .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect())
                .unwrap_or_default();
            files.sort();
            found.files.extend(files.iter().filter_map(|f| serde_json::from_slice(&fs::read(f).ok()?).ok()));
            found.sessions.push(session);
        }
        (!found.sessions.is_empty()).then_some(found)
    }

    fn file(&self, doc_id: u64) -> PathBuf {
        self.dir.join(format!("{doc_id:06}.json"))
    }
}

/// Removes the given ended sessions' copies.
pub fn discard(sessions: &[PathBuf]) {
    for s in sessions {
        let _ = fs::remove_dir_all(s);
    }
}

fn ended(session: &Path) -> bool {
    let beat = fs::metadata(session.join(ALIVE)).and_then(|m| m.modified());
    match beat {
        Ok(t) => SystemTime::now().duration_since(t).is_ok_and(|age| age > DEAD_AFTER),
        Err(_) => true,
    }
}

fn unix_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_follow_unsaved_buffers_and_an_ended_session_is_found() {
        let config = std::env::temp_dir().join(format!("supreme-recovery-{}", std::process::id()));
        let _ = fs::remove_dir_all(&config);
        let mut rec = Recovery::new(&config);
        let mut docs = vec![Document::untitled(7), Document::new_at(8, Path::new("/x/notes.md"))];
        rec.snapshot(&docs).unwrap();
        assert!(!rec.dir.exists(), "nothing unsaved, nothing written");

        docs[0].text.push_str("draft");
        docs[1].text.push_str("# Notes");
        rec.snapshot(&docs).unwrap();
        assert!(rec.file(7).exists() && rec.file(8).exists());

        // Undoing back to the saved text drops the copy.
        docs[0].text.clear();
        rec.snapshot(&docs).unwrap();
        assert!(!rec.file(7).exists() && rec.file(8).exists());

        // A live session is never offered.
        let other = Recovery { root: rec.root.clone(), dir: rec.root.join("other"), written: HashMap::new(), next: Instant::now(), just_ticked: false };
        assert!(other.find_left().is_none());
        // Once its heartbeat is old, its work is.
        let old = SystemTime::now() - Duration::from_secs(60);
        fs::File::options().write(true).open(rec.dir.join(ALIVE)).unwrap().set_modified(old).unwrap();
        let found = other.find_left().unwrap();
        assert_eq!(found.sessions, vec![rec.dir.clone()]);
        assert_eq!(found.files.len(), 1);
        assert_eq!(found.files[0].path.as_deref(), Some(Path::new("/x/notes.md")));
        assert_eq!(found.files[0].text, "# Notes");

        discard(&found.sessions);
        assert!(other.find_left().is_none());
        fs::remove_dir_all(&config).unwrap();
    }

    #[test]
    fn crash_reports_are_noted_once() {
        let config = std::env::temp_dir().join(format!("supreme-crash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&config);
        assert!(take_crash_note(&config).is_none());
        write_crash(&config, "first\n").unwrap();
        write_crash(&config, "second\n").unwrap();
        let log = take_crash_note(&config).unwrap();
        assert_eq!(fs::read_to_string(log).unwrap(), "first\nsecond\n");
        assert!(take_crash_note(&config).is_none());
        fs::remove_dir_all(&config).unwrap();
    }
}
