use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::cursors::{Multi, Sel};
use crate::fileio::{self, Encoding, Eol, Stamp};
use crate::highlight;

/// Files bigger than this open read-only: egui lays out the whole text again
/// on every edit, which takes about 150 ms a key at 1 MB and grows from
/// there (`app::tests::large_file_timing`).
pub const READ_ONLY_ABOVE: usize = 1024 * 1024;

/// One open buffer: a file on disk or an untitled scratch buffer.
pub struct Document {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub text: String,
    saved_hash: u64,
    /// How the file was encoded; it is saved the same way.
    pub encoding: Encoding,
    /// The file's line endings; CRLF files are edited with `\n` and saved with `\r\n`.
    pub eol: Eol,
    /// The file on disk as last read or written, to notice outside changes.
    pub disk: Option<Stamp>,
    /// Shown but not editable (a large file), until "Edit Anyway".
    pub read_only: bool,
    /// Cursor position, 1-based, as shown in the status bar.
    pub line: usize,
    pub column: usize,
    /// True until the editor has placed the cursor at the start.
    pub fresh: bool,
    /// Cursor as a char index into the text.
    pub cursor: usize,
    pub language: highlight::Language,
    /// A language set by hand with "Set Syntax", if any.
    pub forced: Option<String>,
    /// When to guess the language again after an edit (debounced).
    pub detect_due: Option<Instant>,
    pub highlight: highlight::Cache,
    /// Extra cursors (Ctrl+D, Ctrl+Alt+Up/Down); None with a single cursor.
    pub multi: Option<Multi>,
    /// A selection to apply to the editor next frame, then scroll to.
    pub select: Option<Sel>,
    pub scroll: bool,
    /// The word Ctrl+D selected from a bare caret: the next Ctrl+D then
    /// matches whole words only.
    pub word_sel: Option<Sel>,
}

impl Document {
    pub fn untitled(id: u64) -> Self {
        Self {
            id,
            path: None,
            text: String::new(),
            saved_hash: hash(""),
            encoding: Encoding::Utf8,
            eol: Eol::Lf,
            disk: None,
            read_only: false,
            line: 1,
            column: 1,
            fresh: true,
            cursor: 0,
            language: highlight::Language::plain(),
            forced: None,
            detect_due: None,
            highlight: highlight::Cache::default(),
            multi: None,
            select: None,
            scroll: false,
            word_sel: None,
        }
    }

    /// A new, empty buffer for a file that does not exist yet.
    pub fn new_at(id: u64, path: &Path) -> Self {
        Self { path: Some(path.to_path_buf()), ..Self::untitled(id) }
    }

    pub fn open(id: u64, path: &Path) -> io::Result<Self> {
        let disk = fileio::stamp(path);
        let d = fileio::decode(&fs::read(path)?)?;
        Ok(Self {
            path: Some(path.to_path_buf()),
            read_only: d.text.len() > READ_ONLY_ABOVE,
            saved_hash: hash(&d.text),
            text: d.text,
            encoding: d.encoding,
            eol: d.eol,
            disk,
            ..Self::untitled(id)
        })
    }

    /// Reads the file again, replacing the text; the cursor stays where it
    /// was as far as the new text allows.
    pub fn reload(&mut self) -> io::Result<()> {
        let path = self.path.clone().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no path"))?;
        let disk = fileio::stamp(&path);
        let d = fileio::decode(&fs::read(&path)?)?;
        self.saved_hash = hash(&d.text);
        self.text = d.text;
        self.encoding = d.encoding;
        self.eol = d.eol;
        self.disk = disk;
        self.multi = None;
        self.word_sel = None;
        let at = self.cursor.min(self.text.chars().count());
        self.select = Some(Sel::caret(at));
        Ok(())
    }

    /// True when another program wrote or deleted the file since it was
    /// opened or saved.
    pub fn changed_on_disk(&self) -> bool {
        match &self.path {
            Some(p) => self.disk.is_some() && fileio::stamp(p) != self.disk,
            None => false,
        }
    }

    /// True when the file was opened from disk and is gone now.
    pub fn deleted_on_disk(&self) -> bool {
        self.disk.is_some() && self.path.as_deref().is_some_and(|p| fileio::stamp(p).is_none())
    }

    /// Treats the file on disk as seen: no more "changed" until it changes again.
    pub fn accept_disk(&mut self) {
        self.disk = self.path.as_deref().and_then(fileio::stamp);
    }

    /// Marks the buffer unsaved even if its text matches the file (recovered work).
    pub fn mark_unsaved(&mut self) {
        self.saved_hash = hash(&self.text).wrapping_add(1);
    }

    pub fn name(&self) -> String {
        match &self.path {
            Some(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string()),
            None => "untitled".into(),
        }
    }

    pub fn text_hash(&self) -> u64 {
        hash(&self.text)
    }

    pub fn is_dirty(&self) -> bool {
        hash(&self.text) != self.saved_hash
    }

    /// Writes to the document's path. Fails if the document has no path yet.
    pub fn save(&mut self) -> io::Result<()> {
        let path = self
            .path
            .clone()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no path"))?;
        self.save_as(&path)
    }

    /// Writes the text in the file's encoding and line endings, replacing the
    /// file in one step (see `fileio::write_atomic`).
    pub fn save_as(&mut self, path: &Path) -> io::Result<()> {
        let bytes = fileio::encode(&self.text, self.encoding, self.eol)?;
        fileio::write_atomic(path, &bytes)?;
        self.path = Some(path.to_path_buf());
        self.saved_hash = hash(&self.text);
        self.disk = fileio::stamp(path);
        Ok(())
    }

    /// Updates line/column from a char index into the text.
    pub fn set_cursor(&mut self, char_index: usize) {
        self.cursor = char_index;
        let (line, column) = line_column(&self.text, char_index);
        self.line = line;
        self.column = column;
    }
}

fn hash(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// 1-based line and column for a char index (not byte index).
pub fn line_column(text: &str, char_index: usize) -> (usize, usize) {
    let mut line = 1;
    let mut column = 1;
    for c in text.chars().take(char_index) {
        if c == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_column_counts_chars() {
        let t = "ab\ncdé\nf";
        assert_eq!(line_column(t, 0), (1, 1));
        assert_eq!(line_column(t, 2), (1, 3));
        assert_eq!(line_column(t, 3), (2, 1));
        assert_eq!(line_column(t, 6), (2, 4));
        assert_eq!(line_column(t, 7), (3, 1));
        assert_eq!(line_column(t, 100), (3, 2));
    }

    #[test]
    fn dirty_tracks_content_not_edits() {
        let mut d = Document::untitled(1);
        assert!(!d.is_dirty());
        d.text.push('x');
        assert!(d.is_dirty());
        d.text.pop();
        assert!(!d.is_dirty());
    }

    #[test]
    fn open_save_roundtrip() {
        let dir = std::env::temp_dir().join(format!("supreme-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.txt");
        fs::write(&path, "hello").unwrap();

        let mut d = Document::open(1, &path).unwrap();
        assert_eq!(d.name(), "a.txt");
        d.text.push_str(" world");
        assert!(d.is_dirty());
        d.save().unwrap();
        assert!(!d.is_dirty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "hello world");

        fs::write(dir.join("bin"), [0x89, b'P', 0x00, 0xff]).unwrap();
        assert!(Document::open(2, &dir.join("bin")).is_err());

        // CRLF and Windows-1252 come back the way they were.
        let win = dir.join("win.txt");
        fs::write(&win, b"caf\xE9\r\nb\r\n").unwrap();
        let mut w = Document::open(4, &win).unwrap();
        assert_eq!(w.text, "café\nb\n");
        w.text.push_str("c\n");
        w.save().unwrap();
        assert_eq!(fs::read(&win).unwrap(), b"caf\xE9\r\nb\r\nc\r\n");

        // Another program writes the file: noticed, and a reload picks it up.
        assert!(!w.changed_on_disk());
        fs::write(&win, b"other\r\n").unwrap();
        assert!(w.changed_on_disk());
        w.reload().unwrap();
        assert_eq!((w.text.as_str(), w.is_dirty(), w.changed_on_disk()), ("other\n", false, false));
        fs::remove_file(&win).unwrap();
        assert!(w.changed_on_disk() && w.deleted_on_disk());

        let mut u = Document::untitled(3);
        assert!(u.save().is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
