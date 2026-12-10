//! The user's config folder: `theme.toml`, `languages.toml`, `detect.toml`,
//! `terminal.toml`, `syntaxes/` and `state.toml` (font size, languages set
//! by hand, terminal sessions).
//!
//! Folder: `$SUPREME_CONFIG`, else `%APPDATA%\supreme` on Windows, else
//! `$XDG_CONFIG_HOME/supreme` or `~/.config/supreme`. Files are read with
//! errors collected, never fatal: a bad entry is reported and skipped.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

pub const THEME: &str = "theme.toml";
pub const LANGUAGES: &str = "languages.toml";
pub const DETECT: &str = "detect.toml";
pub const TERMINAL: &str = "terminal.toml";
pub const SYNTAXES: &str = "syntaxes";
const STATE: &str = "state.toml";

pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("SUPREME_CONFIG").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    if cfg!(windows) {
        if let Some(d) = std::env::var_os("APPDATA") {
            return PathBuf::from(d).join("supreme");
        }
    }
    if let Some(d) = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()) {
        return PathBuf::from(d).join("supreme");
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).unwrap_or_default();
    PathBuf::from(home).join(".config").join("supreme")
}

/// Reads a config file; a missing file is `Ok(None)`.
pub fn read(dir: &Path, name: &str) -> Result<Option<String>, String> {
    match fs::read_to_string(dir.join(name)) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

/// Parses TOML, turning the error into one line that names the file.
pub fn parse<T: serde::de::DeserializeOwned>(name: &str, text: &str) -> Result<T, String> {
    toml::from_str(text).map_err(|e| {
        let msg = e.message().trim().lines().map(str::trim).collect::<Vec<_>>().join("; ");
        match e.span() {
            Some(span) => format!("{name}, line {}: {msg}", text[..span.start].lines().count().max(1)),
            None => format!("{name}: {msg}"),
        }
    })
}

/// Creates the file from its template if it doesn't exist yet; returns its path.
pub fn ensure(dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    let path = dir.join(name);
    if !path.exists() {
        fs::create_dir_all(dir)?;
        fs::write(&path, template(name))?;
    }
    Ok(path)
}

fn template(name: &str) -> &'static str {
    match name {
        THEME => THEME_TEMPLATE,
        LANGUAGES => LANGUAGES_TEMPLATE,
        DETECT => DETECT_TEMPLATE,
        TERMINAL => crate::term::shell::TEMPLATE,
        _ => "",
    }
}

const THEME_TEMPLATE: &str = r##"# Supreme theme. Save this file and the editor picks up the change.
#
# base: "Supreme Night" (the default), a built-in theme such as "Dracula",
# "Monokai Extended", "Nord", "OneHalfDark", "gruvbox-dark",
# "Solarized (dark)", "Catppuccin Mocha", or a .tmTheme file in this folder,
# for example "Blackboard.tmTheme" copied from Sublime Text.
base = "Supreme Night"

[editor]
# background = "#292A3D"
# foreground = "#DADDF0"
# caret      = "#FFD27A"
# selection  = "#45476A"
# gutter     = "#707290"   # line numbers

[scopes]
# Sublime scope selectors, as in a .sublime-color-scheme. A rule here beats
# the base theme for that scope and everything inside it ("string" also
# recolours "string.quoted.double"). Among your own rules the more specific
# selector wins, then the later rule.
# Run "View: Show Scope Name" (Ctrl+Alt+Shift+P) to see the scopes under
# the cursor; click them in the status bar to copy.
#
# "comment"            = { fg = "#7D80A0", italic = true }
# "string"             = "#8EF0C8"
# "source.php keyword" = { fg = "#FF8A8A" }
# "invalid"            = { fg = "#FF8A8A", underline = true }
"##;

const LANGUAGES_TEMPLATE: &str = r##"# Which language a file opens as. These rules beat the built-in choice by
# file name; a language you set with "Set Syntax" beats them all.
# Names are as in "Set Syntax: …", or a common short name ("bash", "php").

[extensions]
# h   = "C++"
# jsx = "JavaScript"
# inc = "PHP"

[files]
# File-name patterns: * matches anything, ? one character. First match wins.
# "Jenkinsfile"  = "Groovy"
# ".env*"        = "bash"
# "*.blade.php"  = "HTML"
"##;

const DETECT_TEMPLATE: &str = r##"# How Supreme guesses the language of text with no telling file name or
# first line (an untitled buffer, a paste, a file without an extension).
#
# Each pattern that matches adds its weight w. The top language wins with at
# least min_score points and margin times the runner-up; otherwise the
# buffer stays Plain Text. Fewer than 3 non-empty lines are never guessed.
# Patterns are Rust regexes: add (?m) for ^ and $ per line, (?i) to ignore case.
#
# A [[rule]] for a language replaces Supreme's built-in rules for it; add
# extend = true to add to them instead, or give patterns = [] to never guess
# that language. Built-in rules:
# https://github.com/reisraff/supreme/blob/master/src/detect_default.toml

# min_score = 6
# margin = 1.5

# [[rule]]
# language = "PHP"
# extend = true
# patterns = [
#   { re = 'Illuminate\\', w = 4 },
# ]
"##;

/// Languages set by hand, remembered per file across restarts.
#[derive(Default, Serialize, Deserialize)]
pub struct State {
    /// Editor font size, set with Ctrl+= / Ctrl+-.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default)]
    pub forced: BTreeMap<String, String>,
    /// Terminal sessions, reopened as fresh shells next time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terminals: Vec<SavedTerminal>,
    /// Open file tabs, in order, reopened next time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<SavedFile>,
    /// The tab that was active, an index into `files`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_file: Option<usize>,
    /// Sidebar folders, shown again when Supreme starts without paths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<PathBuf>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedFile {
    pub path: PathBuf,
    /// Cursor, 1-based.
    pub line: usize,
    pub column: usize,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct SavedTerminal {
    pub folder: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl State {
    pub fn load(dir: &Path) -> Self {
        read(dir, STATE)
            .ok()
            .flatten()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let text = toml::to_string(self).map_err(|e| e.to_string())?;
        let header = "# Written by Supreme: font size, languages set by hand with \"Set Syntax\", terminal sessions, open files and folders.\n";
        fs::create_dir_all(dir)
            .and_then(|()| fs::write(dir.join(STATE), format!("{header}{text}")))
            .map_err(|e| format!("{STATE}: {e}"))
    }

    pub fn forced_for(&self, path: &Path) -> Option<&String> {
        self.forced.get(&key(path))
    }

    pub fn set(&mut self, path: &Path, language: Option<&str>) {
        match language {
            Some(l) => self.forced.insert(key(path), l.to_owned()),
            None => self.forced.remove(&key(path)),
        };
    }
}

fn key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Notices changes to the config files by polling their modification times.
pub struct Watch {
    dir: PathBuf,
    extra: Vec<PathBuf>,
    seen: Vec<(PathBuf, Option<SystemTime>)>,
    next_check: Instant,
}

impl Watch {
    /// `extra`: more files to watch, such as a .tmTheme the theme uses.
    pub fn new(dir: &Path, extra: Vec<PathBuf>) -> Self {
        let mut w = Self { dir: dir.to_path_buf(), extra, seen: Vec::new(), next_check: Instant::now() };
        w.seen = w.snapshot();
        w
    }

    fn snapshot(&self) -> Vec<(PathBuf, Option<SystemTime>)> {
        let mut paths: Vec<PathBuf> = [THEME, LANGUAGES, DETECT, TERMINAL].iter().map(|n| self.dir.join(n)).collect();
        paths.push(self.dir.join(SYNTAXES));
        if let Ok(entries) = fs::read_dir(self.dir.join(SYNTAXES)) {
            let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            files.sort();
            paths.extend(files);
        }
        paths.extend(self.extra.iter().cloned());
        paths
            .into_iter()
            .map(|p| {
                let modified = fs::metadata(&p).and_then(|m| m.modified()).ok();
                (p, modified)
            })
            .collect()
    }

    /// True once per change, checking at most every second.
    pub fn changed(&mut self) -> bool {
        if Instant::now() < self.next_check {
            return false;
        }
        self.next_check = Instant::now() + Duration::from_secs(1);
        let now = self.snapshot();
        if now != self.seen {
            self.seen = now;
            return true;
        }
        false
    }
}

/// Matches a file name against a pattern with `*` and `?`, ignoring case.
pub fn glob(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut ni) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob("*.blade.php", "home.blade.php"));
        assert!(!glob("*.blade.php", "home.php"));
        assert!(glob(".env*", ".env.local"));
        assert!(glob("Jenkinsfile", "jenkinsfile"));
        assert!(glob("a?c", "abc"));
        assert!(!glob("a?c", "ac"));
        assert!(glob("*", ""));
        assert!(glob("**x", "abx"));
    }

    #[test]
    fn templates_parse_and_state_round_trips() {
        let dir = std::env::temp_dir().join(format!("supreme-config-{}", std::process::id()));
        for name in [THEME, LANGUAGES, DETECT] {
            let path = ensure(&dir, name).unwrap();
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.parse::<toml::Table>().is_ok(), "{name} template must be valid TOML");
        }
        let mut state = State::default();
        state.set(Path::new("/x/notes.txt"), Some("Markdown"));
        state.save(&dir).unwrap();
        let back = State::load(&dir);
        assert_eq!(back.forced_for(Path::new("/x/notes.txt")).map(String::as_str), Some("Markdown"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parse_errors_name_the_file_and_line() {
        let err = parse::<toml::Table>("theme.toml", "a = 1\nb = = 2\n").unwrap_err();
        assert!(err.starts_with("theme.toml, line 2:"), "{err}");
    }

    #[test]
    fn watch_sees_a_new_file() {
        let dir = std::env::temp_dir().join(format!("supreme-watch-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut w = Watch::new(&dir, Vec::new());
        assert!(!w.changed());
        fs::write(dir.join(THEME), "base = \"Nord\"\n").unwrap();
        w.next_check = Instant::now();
        assert!(w.changed());
        w.next_check = Instant::now();
        assert!(!w.changed());
        fs::remove_dir_all(&dir).unwrap();
    }
}
