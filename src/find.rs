//! Find and replace in a buffer, and search across a folder.
//! Plain searches are escaped regexes, so both kinds share one code path.
//! Positions are byte offsets here; the app converts to chars for egui.

use std::collections::HashMap;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use regex::{Regex, RegexBuilder};

/// Stop collecting after this many matches (in a buffer or a folder).
pub const MAX_MATCHES: usize = 10_000;
/// Folder search skips files bigger than this, and binary files.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const SKIP_DIRS: &[&str] = &[".git"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case_sensitive: bool,
    pub regex: bool,
}

impl Query {
    /// The query as a regex; `^` and `$` match at line ends.
    pub fn compile(&self) -> Result<Regex, String> {
        let pattern = if self.regex { self.text.clone() } else { regex::escape(&self.text) };
        RegexBuilder::new(&pattern)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .size_limit(1 << 22)
            .build()
            .map_err(|e| e.to_string().lines().last().unwrap_or("bad regex").trim().to_owned())
    }

    /// The text a match is replaced with: `$1`, `${name}` expand in regex
    /// mode; plain mode inserts the replacement as typed.
    pub fn replacement(&self, re: &Regex, text: &str, at: &Range<usize>, with: &str) -> String {
        if !self.regex {
            return with.to_owned();
        }
        match re.captures_at(text, at.start).filter(|c| c.get(0).is_some_and(|m| m.range() == *at)) {
            Some(caps) => {
                let mut out = String::new();
                caps.expand(with, &mut out);
                out
            }
            None => with.to_owned(),
        }
    }
}

/// Non-empty matches, at most [`MAX_MATCHES`].
pub fn find_all(re: &Regex, text: &str) -> Vec<Range<usize>> {
    re.find_iter(text).map(|m| m.range()).filter(|r| !r.is_empty()).take(MAX_MATCHES).collect()
}

/// Replaces every match; returns the new text and how many were replaced.
pub fn replace_all(query: &Query, re: &Regex, text: &str, with: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut count = 0;
    for m in re.find_iter(text).filter(|m| !m.range().is_empty()) {
        out.push_str(&text[last..m.start()]);
        out.push_str(&query.replacement(re, text, &m.range(), with));
        last = m.end();
        count += 1;
    }
    out.push_str(&text[last..]);
    (out, count)
}

/// The first match starting at or after `from`, wrapping to the start.
pub fn next_after(matches: &[Range<usize>], from: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(matches.iter().position(|m| m.start >= from).unwrap_or(0))
}

/// The last match ending at or before `before`, wrapping to the end.
pub fn prev_before(matches: &[Range<usize>], before: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(matches.iter().rposition(|m| m.end <= before).unwrap_or(matches.len() - 1))
}

/// One line that matched, in a folder search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    /// 0-based line number.
    pub line: usize,
    /// The line, shortened around the match if long.
    pub preview: String,
    /// The match, in bytes within the preview.
    pub start: usize,
    pub end: usize,
    /// The match, in bytes within the real line.
    pub column: usize,
    pub len: usize,
}

pub enum Progress {
    Hits(Vec<Hit>),
    Done { files: usize, truncated: bool },
}

/// Searches every text file under `root` on a background thread, sending
/// hits as each file is done. Set `cancel` to stop early. A file in
/// `buffers` (open in a tab) is searched as it is there, unsaved edits
/// included, not as it is on disk.
pub fn search_folder(root: PathBuf, re: Regex, cancel: Arc<AtomicBool>, tx: Sender<Progress>, buffers: HashMap<PathBuf, String>) {
    std::thread::spawn(move || {
        let mut files = 0;
        let mut total = 0;
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let Ok(entries) = fs::read_dir(&dir) else { continue };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
            // Files in name order, then subfolders (pushed reversed, so popped in order).
            let mut subdirs = Vec::new();
            for entry in entries {
                let path = entry.path();
                let Ok(kind) = entry.file_type() else { continue };
                if kind.is_dir() {
                    if !SKIP_DIRS.contains(&entry.file_name().to_string_lossy().as_ref()) {
                        subdirs.push(path);
                    }
                } else if kind.is_file() {
                    let hits = match buffers.get(&path) {
                        Some(text) => search_text(&path, text, &re, MAX_MATCHES - total),
                        None => search_file(&path, &re, MAX_MATCHES - total),
                    };
                    files += 1;
                    if !hits.is_empty() {
                        total += hits.len();
                        if tx.send(Progress::Hits(hits)).is_err() {
                            return;
                        }
                    }
                    if total >= MAX_MATCHES {
                        let _ = tx.send(Progress::Done { files, truncated: true });
                        return;
                    }
                }
            }
            stack.extend(subdirs.into_iter().rev());
        }
        let _ = tx.send(Progress::Done { files, truncated: false });
    });
}

fn search_file(path: &Path, re: &Regex, limit: usize) -> Vec<Hit> {
    if fs::metadata(path).map_or(true, |m| m.len() > MAX_FILE_BYTES) {
        return Vec::new();
    }
    let Ok(bytes) = fs::read(path) else { return Vec::new() };
    // Decoded as a tab would be, so positions match the text a tab shows.
    match crate::fileio::decode(&bytes) {
        Ok(d) => search_text(path, &d.text, re, limit),
        Err(_) => Vec::new(),
    }
}

fn search_text(path: &Path, text: &str, re: &Regex, limit: usize) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut line_starts = vec![0];
    line_starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    for m in re.find_iter(text).filter(|m| !m.range().is_empty()).take(limit) {
        let line = line_starts.partition_point(|&s| s <= m.start()) - 1;
        let start = line_starts[line];
        let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
        let line_text = text[start..end].trim_end_matches('\r');
        let (preview, offset) = shorten(line_text, m.start() - start);
        let match_len = (m.end().min(start + line_text.len())).saturating_sub(m.start());
        hits.push(Hit {
            path: path.to_path_buf(),
            line,
            column: m.start() - start,
            len: match_len,
            start: m.start() - start - offset,
            end: (m.start() - start - offset + match_len).min(preview.len()),
            preview,
        });
    }
    hits
}

/// Long lines are cut to about 200 bytes around the match; returns the
/// preview and how many bytes were cut from the front.
fn shorten(line: &str, match_at: usize) -> (String, usize) {
    const KEEP: usize = 200;
    if line.len() <= KEEP {
        return (line.to_owned(), 0);
    }
    let mut from = match_at.saturating_sub(60);
    while !line.is_char_boundary(from) {
        from -= 1;
    }
    let mut to = (from + KEEP).min(line.len());
    while !line.is_char_boundary(to) {
        to -= 1;
    }
    (line[from..to].to_owned(), from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(text: &str, case_sensitive: bool, regex: bool) -> Query {
        Query { text: text.into(), case_sensitive, regex }
    }

    #[test]
    fn plain_case_and_regex() {
        let text = "Foo foo f.o\nfoo";
        let re = q("foo", false, false).compile().unwrap();
        assert_eq!(find_all(&re, text).len(), 3);
        let re = q("foo", true, false).compile().unwrap();
        assert_eq!(find_all(&re, text).len(), 2);
        let re = q("f.o", true, false).compile().unwrap();
        assert_eq!(find_all(&re, text), vec![8..11], "plain mode escapes the dot");
        let re = q("^foo$", true, true).compile().unwrap();
        assert_eq!(find_all(&re, text), vec![12..15], "^ and $ per line");
        assert!(q("(", true, true).compile().is_err());
        let re = q("x*", true, true).compile().unwrap();
        assert!(find_all(&re, text).is_empty(), "empty matches are skipped");
    }

    #[test]
    fn replacing_with_groups_or_literally() {
        let query = q(r"(\w+)@(\w+)", true, true);
        let re = query.compile().unwrap();
        let (out, n) = replace_all(&query, &re, "a@b, c@d", "$2 at $1");
        assert_eq!((out.as_str(), n), ("b at a, d at c", 2));
        let plain = q("a", true, false);
        let re = plain.compile().unwrap();
        let (out, n) = replace_all(&plain, &re, "banana", "$1");
        assert_eq!((out.as_str(), n), ("b$1n$1n$1", 3), "plain mode doesn't expand $");
        let m = find_all(&query.compile().unwrap(), "x a@b")[0].clone();
        assert_eq!(query.replacement(&query.compile().unwrap(), "x a@b", &m, "[$1]"), "[a]");
    }

    #[test]
    fn next_and_previous_wrap() {
        let m = vec![2..4, 10..12, 20..22];
        assert_eq!(next_after(&m, 0), Some(0));
        assert_eq!(next_after(&m, 4), Some(1));
        assert_eq!(next_after(&m, 21), Some(0), "wraps");
        assert_eq!(prev_before(&m, 12), Some(1));
        assert_eq!(prev_before(&m, 3), Some(2), "wraps");
        assert_eq!(next_after(&[], 0), None);
    }

    #[test]
    fn folder_search_finds_text_files_and_skips_the_rest() {
        let dir = std::env::temp_dir().join(format!("supreme-find-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join("src/a.rs"), "fn needle() {}\nlet x = needle();\n").unwrap();
        fs::write(dir.join("b.txt"), "no match here\n").unwrap();
        fs::write(dir.join(".git/c"), "needle\n").unwrap();
        fs::write(dir.join("bin.dat"), b"needle\0\x01").unwrap();
        let long = format!("{}needle{}", "x".repeat(500), "y".repeat(500));
        fs::write(dir.join("long.txt"), &long).unwrap();

        // An open tab's unsaved text is searched instead of the file.
        let buffers = HashMap::from([(dir.join("b.txt"), "a needle, not saved yet\n".to_owned())]);
        fs::write(dir.join("latin1.txt"), b"caf\xE9\r\nneedle\r\n").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        search_folder(dir.clone(), q("needle", true, false).compile().unwrap(), Arc::default(), tx, buffers);
        let mut hits = Vec::new();
        let files = loop {
            match rx.recv().unwrap() {
                Progress::Hits(h) => hits.extend(h),
                Progress::Done { files, truncated } => {
                    assert!(!truncated);
                    break files;
                }
            }
        };
        assert_eq!(files, 5, "a.rs, b.txt, bin.dat, latin1.txt, long.txt; .git skipped");
        let names: Vec<String> = hits.iter().map(|h| format!("{}:{}", h.path.file_name().unwrap().to_string_lossy(), h.line + 1)).collect();
        assert_eq!(names, ["b.txt:1", "latin1.txt:2", "long.txt:1", "a.rs:1", "a.rs:2"], "files first, then subfolders");
        let long_hit = &hits[2];
        assert!(long_hit.preview.len() <= 200);
        assert_eq!(&long_hit.preview[long_hit.start..long_hit.end], "needle");
        fs::remove_dir_all(&dir).unwrap();
    }
}
