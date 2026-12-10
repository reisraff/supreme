//! Syntax highlighting with syntect (Sublime Text's grammar format) and the
//! extra grammars from two-face (bat's set): 194 languages, plus any
//! `.sublime-syntax` files in the config folder's `syntaxes/`.
//!
//! - [`Syntaxes`] holds the grammars, the theme (built-in or from
//!   `theme.toml`), the user's language rules, and picks a language for a
//!   buffer: set by hand, `languages.toml`, file name, first line, content.
//! - [`Cache`] keeps each line's parser state and coloured spans, so an edit
//!   re-highlights from the changed line down and stops as soon as a line
//!   starts in the same state as before (how Sublime stays fast). Work beyond a
//!   time budget continues on the next frame.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::{text::LayoutJob, Color32, FontId, Stroke, TextFormat};
use serde::Deserialize;
use syntect::highlighting::{
    Color, FontStyle, HighlightIterator, HighlightState, Highlighter, ScopeSelectors, Style,
    StyleModifier, Theme, ThemeItem, ThemeSet, ThemeSettings,
};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

use crate::config;
use crate::detect::Detector;

pub const PLAIN_TEXT: &str = "Plain Text";
pub const DEFAULT_THEME: &str = "Supreme Night";
/// Above this size a buffer is shown without colours.
pub const MAX_BYTES: usize = 2 * 1024 * 1024;

/// Bumped on every load, so caches built with an older theme start over.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// How a buffer's language was chosen; shown in the status bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Set by hand with "Set Syntax".
    Forced,
    /// A rule in languages.toml.
    Config,
    FileName,
    FirstLine,
    /// Guessed from the text by the detect rules.
    Content,
    /// Nothing matched: Plain Text.
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Language {
    pub name: String,
    pub source: Source,
}

impl Language {
    pub fn plain() -> Self {
        Self { name: PLAIN_TEXT.into(), source: Source::Nothing }
    }

    pub fn is_plain(&self) -> bool {
        self.name == PLAIN_TEXT
    }

    /// True if edits can't change the choice (it doesn't depend on the text).
    pub fn is_settled(&self) -> bool {
        matches!(self.source, Source::Forced | Source::Config | Source::FileName)
    }

    /// Status bar text, e.g. "PHP · file name".
    pub fn label(&self) -> String {
        match self.source {
            Source::Nothing => self.name.clone(),
            _ => format!("{} · {}", self.name, self.source_label()),
        }
    }

    fn source_label(&self) -> &'static str {
        match self.source {
            Source::Forced => "set by you",
            Source::Config => "languages.toml",
            Source::FileName => "file name",
            Source::FirstLine => "first line",
            Source::Content => "guessed",
            Source::Nothing => "",
        }
    }

    /// Longer explanation, for the status bar's hover text.
    pub fn explain(&self) -> &'static str {
        match self.source {
            Source::Forced => "Set with Set Syntax. Click to change; pick Auto-detect to undo.",
            Source::Config => "Chosen by a rule in languages.toml. Click to change.",
            Source::FileName => "Chosen by the file name. Click to change.",
            Source::FirstLine => "Chosen by the first line. Click to change.",
            Source::Content => "Guessed from the text (detect rules). Click to change.",
            Source::Nothing => "No language matched. Click to set one.",
        }
    }
}

/// Colours of the editor itself (not the text), from the theme and `[editor]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorColors {
    pub background: Color32,
    pub foreground: Color32,
    pub caret: Color32,
    pub selection: Color32,
    pub gutter: Color32,
}

pub struct Syntaxes {
    pub set: SyntaxSet,
    pub theme: Theme,
    pub editor: EditorColors,
    generation: u64,
    /// `languages.toml`: (lowercase extension, language) and (file pattern, language).
    extensions: Vec<(String, String)>,
    files: Vec<(String, String)>,
    detector: Detector,
    /// Problems found in the config files; the bad parts were skipped.
    pub problems: Vec<String>,
    /// Files outside the usual names that the config uses (a .tmTheme base).
    pub extra_files: Vec<PathBuf>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ThemeFile {
    base: Option<String>,
    #[serde(default)]
    editor: EditorSpec,
    #[serde(default)]
    scopes: toml::Table,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct EditorSpec {
    background: Option<String>,
    foreground: Option<String>,
    caret: Option<String>,
    selection: Option<String>,
    gutter: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct LanguagesFile {
    #[serde(default)]
    extensions: toml::Table,
    #[serde(default)]
    files: toml::Table,
}

impl Syntaxes {
    /// Built-in grammars, theme and rules only.
    #[cfg(test)]
    pub fn load_default() -> Self {
        Self::load(None)
    }

    /// Everything, with the user's config folder on top when given.
    pub fn load(dir: Option<&Path>) -> Self {
        let mut problems = Vec::new();
        let mut extra_files = Vec::new();
        let read = |name: &str, problems: &mut Vec<String>| match dir.map(|d| config::read(d, name)) {
            Some(Ok(text)) => text,
            Some(Err(e)) => {
                problems.push(e);
                None
            }
            None => None,
        };

        let set = match dir {
            Some(d) => load_syntaxes(&d.join(config::SYNTAXES), &mut problems),
            None => two_face::syntax::extra_newlines(),
        };

        let theme_file: ThemeFile = read(config::THEME, &mut problems)
            .and_then(|t| config::parse(config::THEME, &t).map_err(|e| problems.push(e)).ok())
            .unwrap_or_default();
        let theme = build_theme(&theme_file, dir, &mut problems, &mut extra_files);
        let editor = editor_colors(&theme, &theme_file.editor, &mut problems);

        let mut me = Self {
            set,
            theme,
            editor,
            generation: GENERATION.fetch_add(1, Ordering::Relaxed) + 1,
            extensions: Vec::new(),
            files: Vec::new(),
            detector: Detector::new(None, &|_| None).0,
            problems: Vec::new(),
            extra_files,
        };

        let languages: LanguagesFile = read(config::LANGUAGES, &mut problems)
            .and_then(|t| config::parse(config::LANGUAGES, &t).map_err(|e| problems.push(e)).ok())
            .unwrap_or_default();
        for (table, into_files) in [(&languages.extensions, false), (&languages.files, true)] {
            for (key, value) in table {
                let Some(name) = value.as_str() else {
                    problems.push(format!("{}: \"{key}\" needs a language name in quotes", config::LANGUAGES));
                    continue;
                };
                let Some(language) = me.resolve_name(name) else {
                    problems.push(format!("{}: unknown language \"{name}\"", config::LANGUAGES));
                    continue;
                };
                if into_files {
                    me.files.push((key.clone(), language));
                } else {
                    me.extensions.push((key.trim_start_matches('.').to_lowercase(), language));
                }
            }
        }

        let detect_text = read(config::DETECT, &mut problems);
        let (detector, errors) = Detector::new(detect_text.as_deref(), &|n| me.resolve_name(n));
        me.detector = detector;
        problems.extend(errors);
        me.problems = problems;
        me
    }

    /// Picks a language, in order: set by hand, languages.toml, file name,
    /// first line, a guess from the text.
    pub fn detect(&self, path: Option<&Path>, text: &str, forced: Option<&str>) -> Language {
        if let Some(name) = forced.and_then(|f| self.resolve_name(f)) {
            return Language { name, source: Source::Forced };
        }
        if let Some(name) = path.and_then(|p| self.by_config(p)) {
            return Language { name, source: Source::Config };
        }
        if let Some(s) = path.and_then(|p| self.by_path(p)) {
            return Language { name: s.name.clone(), source: Source::FileName };
        }
        if let Some(s) = self.by_first_line(text) {
            return Language { name: s.name.clone(), source: Source::FirstLine };
        }
        if let Some(g) = self.detector.guess(text) {
            return Language { name: g.language, source: Source::Content };
        }
        Language::plain()
    }

    fn by_config(&self, path: &Path) -> Option<String> {
        let name = path.file_name()?.to_str()?;
        if let Some((_, l)) = self.files.iter().find(|(pattern, _)| config::glob(pattern, name)) {
            return Some(l.clone());
        }
        let lower = name.to_lowercase();
        let mut rest = lower.as_str();
        while let Some(i) = rest.find('.') {
            rest = &rest[i + 1..];
            if let Some((_, l)) = self.extensions.iter().find(|(ext, _)| ext == rest) {
                return Some(l.clone());
            }
        }
        None
    }

    /// Whole file name first (`Makefile`, `Dockerfile`), then each dotted
    /// suffix from the longest (`x.blade.php`: `blade.php`, then `php`).
    pub fn by_path(&self, path: &Path) -> Option<&SyntaxReference> {
        let name = path.file_name()?.to_str()?;
        let mut rest = name;
        loop {
            if !rest.is_empty() {
                if let Some(s) = self.set.find_syntax_by_extension(rest) {
                    return Some(s);
                }
            }
            match rest.find('.') {
                Some(i) => rest = &rest[i + 1..],
                None => return None,
            }
        }
    }

    pub fn by_first_line(&self, text: &str) -> Option<&SyntaxReference> {
        let first = text.lines().next()?;
        if first.trim().is_empty() {
            return None;
        }
        self.set.find_syntax_by_first_line(first)
    }

    /// A language name as a person writes it ("php", "bash", "C++", "js")
    /// turned into the grammar's own name.
    pub fn resolve_name(&self, name: &str) -> Option<String> {
        let name = name.trim();
        if name.eq_ignore_ascii_case(PLAIN_TEXT) {
            return Some(PLAIN_TEXT.into());
        }
        if let Some(s) = self.set.find_syntax_by_name(name) {
            return Some(s.name.clone());
        }
        if let Some(s) = self.set.syntaxes().iter().find(|s| s.name.eq_ignore_ascii_case(name)) {
            return Some(s.name.clone());
        }
        self.set.find_syntax_by_token(&name.to_lowercase()).map(|s| s.name.clone())
    }

    /// Languages to offer in "Set Syntax", sorted, without hidden helpers.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> =
            self.set.syntaxes().iter().filter(|s| !s.hidden).map(|s| s.name.clone()).collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        names
    }

    pub fn theme_name(&self) -> &str {
        self.theme.name.as_deref().unwrap_or("theme")
    }
}

/// Built-in grammars plus the folder's `.sublime-syntax` files, if any.
fn load_syntaxes(folder: &Path, problems: &mut Vec<String>) -> SyntaxSet {
    let set = two_face::syntax::extra_newlines();
    let has_files = std::fs::read_dir(folder).is_ok_and(|entries| {
        entries.flatten().any(|e| e.path().extension().is_some_and(|x| x == "sublime-syntax"))
    });
    if !has_files {
        return set;
    }
    let mut builder = set.into_builder();
    if let Err(e) = builder.add_from_folder(folder, true) {
        problems.push(format!("{}/: {e}", config::SYNTAXES));
        return two_face::syntax::extra_newlines();
    }
    builder.build()
}

/// Names of the themes `base` can name, besides Supreme Night and .tmTheme files.
pub fn builtin_theme_names() -> Vec<String> {
    let set: two_face::theme::LazyThemeSet = two_face::theme::extra().into();
    let mut names: Vec<String> = set.theme_names().map(str::to_owned).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

fn build_theme(file: &ThemeFile, dir: Option<&Path>, problems: &mut Vec<String>, extra: &mut Vec<PathBuf>) -> Theme {
    let mut theme = match file.base.as_deref().map(str::trim) {
        None | Some("") => supreme_night(),
        Some(b) if b.eq_ignore_ascii_case(DEFAULT_THEME) => supreme_night(),
        Some(b) if b.to_lowercase().ends_with(".tmtheme") => {
            let path = dir.map_or_else(|| PathBuf::from(b), |d| d.join(b));
            extra.push(path.clone());
            match ThemeSet::get_theme(&path) {
                Ok(mut t) => {
                    t.name.get_or_insert_with(|| b.trim_end_matches(".tmTheme").to_owned());
                    t
                }
                Err(e) => {
                    problems.push(format!("{}: base \"{b}\": {e}", config::THEME));
                    supreme_night()
                }
            }
        }
        Some(b) => {
            let set: two_face::theme::LazyThemeSet = two_face::theme::extra().into();
            let found = set.theme_names().find(|n| n.eq_ignore_ascii_case(b)).map(str::to_owned);
            match found.and_then(|n| set.get(&n).cloned().map(|t| (n, t))) {
                Some((n, mut t)) => {
                    t.name = Some(n);
                    t
                }
                None => {
                    problems.push(format!(
                        "{}: unknown base \"{b}\" (try \"{DEFAULT_THEME}\", \"Dracula\", \"Nord\" or a .tmTheme file)",
                        config::THEME
                    ));
                    supreme_night()
                }
            }
        }
    };

    let mut user = Vec::new();
    for (selector, value) in &file.scopes {
        let scope = match ScopeSelectors::from_str(selector) {
            Ok(s) => s,
            Err(e) => {
                problems.push(format!("{}: [scopes] \"{selector}\": {e}", config::THEME));
                continue;
            }
        };
        match style_of(value) {
            Ok(style) => user.push(ThemeItem { scope, style }),
            Err(e) => problems.push(format!("{}: [scopes] \"{selector}\": {e}", config::THEME)),
        }
    }
    // User rules go first, latest first: syntect keeps the first rule on a tie.
    user.reverse();
    let base = std::mem::take(&mut theme.scopes);
    user.extend(shadow(base, &user));
    theme.scopes = user;
    theme
}

/// Makes a user rule for a scope (`string`) win over the base theme's rules
/// for narrower scopes inside it (`string.quoted.double`), which syntect
/// would otherwise rank higher: those base rules lose the properties the
/// user's rule sets. Rules for other scopes, or that the user's rule doesn't
/// cover, are kept as they are.
fn shadow(base: Vec<ThemeItem>, user: &[ThemeItem]) -> Vec<ThemeItem> {
    let user_scopes: Vec<(syntect::parsing::Scope, StyleModifier)> = user
        .iter()
        .flat_map(|u| u.scope.selectors.iter().filter_map(|sel| sel.extract_single_scope()).map(|sc| (sc, u.style)))
        .collect();
    if user_scopes.is_empty() {
        return base;
    }
    let mut out = Vec::new();
    for item in base {
        for sel in &item.scope.selectors {
            let mut style = item.style;
            if let Some(target) = sel.path.as_slice().last() {
                for (scope, u) in &user_scopes {
                    if scope.is_prefix_of(*target) {
                        if u.foreground.is_some() {
                            style.foreground = None;
                        }
                        if u.background.is_some() {
                            style.background = None;
                        }
                        if u.font_style.is_some() {
                            style.font_style = None;
                        }
                    }
                }
            }
            if style.foreground.is_some() || style.background.is_some() || style.font_style.is_some() {
                out.push(ThemeItem { scope: ScopeSelectors { selectors: vec![sel.clone()] }, style });
            }
        }
    }
    out
}

/// `"#RRGGBB"` or `{ fg = "#…", bg = "#…", italic = true, bold = true, underline = true }`.
fn style_of(value: &toml::Value) -> Result<StyleModifier, String> {
    match value {
        toml::Value::String(s) => Ok(StyleModifier { foreground: Some(parse_color(s)?), background: None, font_style: None }),
        toml::Value::Table(t) => {
            let mut m = StyleModifier { foreground: None, background: None, font_style: None };
            let mut font = FontStyle::empty();
            let mut font_set = false;
            for (k, v) in t {
                match (k.as_str(), v) {
                    ("fg" | "foreground", toml::Value::String(s)) => m.foreground = Some(parse_color(s)?),
                    ("bg" | "background", toml::Value::String(s)) => m.background = Some(parse_color(s)?),
                    ("italic" | "bold" | "underline", toml::Value::Boolean(on)) => {
                        font_set = true;
                        let flag = match k.as_str() {
                            "italic" => FontStyle::ITALIC,
                            "bold" => FontStyle::BOLD,
                            _ => FontStyle::UNDERLINE,
                        };
                        font.set(flag, *on);
                    }
                    _ => return Err(format!("unknown or mistyped key \"{k}\" (use fg, bg, italic, bold, underline)")),
                }
            }
            if font_set {
                m.font_style = Some(font);
            }
            Ok(m)
        }
        _ => Err("expected a colour like \"#FFD27A\" or a table like { fg = \"#FFD27A\", italic = true }".into()),
    }
}

/// `#RGB`, `#RRGGBB` or `#RRGGBBAA` (the `#` is optional).
pub fn parse_color(s: &str) -> Result<Color, String> {
    let hex = s.trim().trim_start_matches('#');
    let bad = || format!("bad colour \"{s}\" (use #RRGGBB)");
    let digits: Vec<u8> = hex.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>().ok_or_else(bad)?;
    let pair = |i: usize| digits[i] * 16 + digits[i + 1];
    match digits.len() {
        3 => Ok(Color { r: digits[0] * 17, g: digits[1] * 17, b: digits[2] * 17, a: 0xff }),
        6 => Ok(Color { r: pair(0), g: pair(2), b: pair(4), a: 0xff }),
        8 => Ok(Color { r: pair(0), g: pair(2), b: pair(4), a: pair(6) }),
        _ => Err(bad()),
    }
}

fn editor_colors(theme: &Theme, spec: &EditorSpec, problems: &mut Vec<String>) -> EditorColors {
    let s = &theme.settings;
    let background = s.background.map_or(Color32::from_rgb(0x29, 0x2a, 0x3d), to_color32);
    let foreground = s.foreground.map_or(Color32::LIGHT_GRAY, to_color32);
    let mut c = EditorColors {
        background,
        foreground,
        caret: s.caret.map_or(foreground, to_color32),
        selection: s.selection.map_or(Color32::from_rgb(0x45, 0x47, 0x6a), to_color32),
        gutter: s.gutter_foreground.map_or_else(|| mix(foreground, background), to_color32),
    };
    for (value, slot, key) in [
        (&spec.background, &mut c.background, "background"),
        (&spec.foreground, &mut c.foreground, "foreground"),
        (&spec.caret, &mut c.caret, "caret"),
        (&spec.selection, &mut c.selection, "selection"),
        (&spec.gutter, &mut c.gutter, "gutter"),
    ] {
        if let Some(v) = value {
            match parse_color(v) {
                Ok(col) => *slot = to_color32(col),
                Err(e) => problems.push(format!("{}: [editor] {key}: {e}", config::THEME)),
            }
        }
    }
    // Selections drawn opaque would hide the text; keep them see-through.
    if c.selection.a() == 0xff {
        c.selection = Color32::from_rgba_unmultiplied(c.selection.r(), c.selection.g(), c.selection.b(), 0xb0);
    }
    c
}

fn mix(a: Color32, b: Color32) -> Color32 {
    let m = |x: u8, y: u8| ((u16::from(x) + u16::from(y)) / 2) as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

#[derive(Clone, PartialEq, Eq)]
struct State {
    parse: ParseState,
    highlight: HighlightState,
}

struct Line {
    hash: u64,
    /// Parser state at the start of the line.
    start: State,
    /// Coloured runs covering the line, as (style, byte length).
    spans: Vec<(Style, usize)>,
}

/// Highlighting of one buffer, kept between frames.
#[derive(Default)]
pub struct Cache {
    syntax: String,
    generation: u64,
    lines: Vec<Line>,
    /// `lines[..valid]` match the text last seen and are correct.
    valid: usize,
}

impl Cache {
    /// Brings the cache up to date with `text`, spending at most `budget`.
    /// Returns false if lines are left for the next call.
    pub fn update(&mut self, syntaxes: &Syntaxes, syntax: &str, text: &str, budget: Duration) -> bool {
        let Some(syntax_ref) = syntaxes.set.find_syntax_by_name(syntax) else {
            *self = Self::default();
            return true;
        };
        if self.syntax != syntax || self.generation != syntaxes.generation {
            *self = Self { syntax: syntax.to_owned(), generation: syntaxes.generation, ..Self::default() };
        }
        let new: Vec<&str> = text.split_inclusive('\n').collect();
        let hashes: Vec<u64> = new.iter().map(|l| hash(l)).collect();

        // Unchanged lines at the top (only trusted up to `valid`) and at the bottom.
        let old_len = self.lines.len();
        let mut top = 0;
        while top < self.valid.min(new.len()) && self.lines[top].hash == hashes[top] {
            top += 1;
        }
        let mut bottom = 0;
        while bottom < old_len - top
            && bottom < new.len() - top
            && self.lines[old_len - 1 - bottom].hash == hashes[new.len() - 1 - bottom]
        {
            bottom += 1;
        }
        // Lines from the old bottom whose old start state was correct, so they
        // can be reused once a recomputed line reaches the same state.
        let shift = new.len() as isize - old_len as isize;
        let old_valid = self.valid as isize;
        let trusted_bottom = |i: usize| (i as isize - shift) < old_valid;

        let tail = self.lines.split_off(old_len - bottom);
        self.lines.truncate(top);
        let middle = new.len() - top - bottom;
        self.lines.extend((0..middle).map(|k| Line {
            hash: hashes[top + k],
            start: State { parse: ParseState::new(syntax_ref), highlight: blank(syntaxes) },
            spans: Vec::new(),
        }));
        let reuse_from = self.lines.len();
        self.lines.extend(tail);
        let trusted: Vec<bool> = (0..new.len()).map(|i| i >= reuse_from && trusted_bottom(i)).collect();
        self.valid = top;

        let highlighter = Highlighter::new(&syntaxes.theme);
        let mut state = if top == 0 {
            State { parse: ParseState::new(syntax_ref), highlight: HighlightState::new(&highlighter, ScopeStack::new()) }
        } else {
            let prev = &self.lines[top - 1];
            let mut s = prev.start.clone();
            highlight_line(&mut s, new[top - 1], &syntaxes.set, &highlighter);
            s
        };

        let started = Instant::now();
        for i in top..new.len() {
            if trusted[i] && self.lines[i].start == state {
                self.valid = new.len();
                return true;
            }
            let start = state.clone();
            let spans = highlight_line(&mut state, new[i], &syntaxes.set, &highlighter);
            self.lines[i] = Line { hash: hashes[i], start, spans };
            self.valid = i + 1;
            if i % 32 == 31 && started.elapsed() > budget {
                return self.valid == new.len();
            }
        }
        true
    }

    /// The scopes at a byte offset, innermost last ("source.php string.quoted…"),
    /// or None if that line isn't highlighted yet.
    pub fn scopes_at(&self, syntaxes: &Syntaxes, text: &str, offset: usize) -> Option<String> {
        let line_start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
        let index = text[..line_start].matches('\n').count();
        let line_end = text[offset..].find('\n').map_or(text.len(), |i| offset + i + 1);
        let line = &text[line_start..line_end];
        let cached = self.lines.get(index).filter(|l| index < self.valid && l.hash == hash(line))?;
        let mut parse = cached.start.parse.clone();
        let mut stack = cached.start.highlight.path.clone();
        for (pos, op) in parse.parse_line(line, &syntaxes.set).ok()? {
            if pos > offset - line_start {
                break;
            }
            stack.apply(&op).ok()?;
        }
        let names: Vec<String> = stack.as_slice().iter().map(|s| s.build_string()).collect();
        Some(names.join(" "))
    }

    /// The text as an egui layout: highlighted where the cache is valid for
    /// that line, plain `fg` elsewhere (until a later update catches up).
    pub fn layout(&self, text: &str, font: &FontId, fg: Color32) -> LayoutJob {
        let mut job = LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        let plain = TextFormat::simple(font.clone(), fg);
        for (i, line) in text.split_inclusive('\n').enumerate() {
            match self.lines.get(i) {
                Some(cached) if cached.hash == hash(line) && !cached.spans.is_empty() => {
                    let mut at = 0;
                    for (style, len) in &cached.spans {
                        job.append(&line[at..at + len], 0.0, format(font, style));
                        at += len;
                    }
                }
                _ => job.append(line, 0.0, plain.clone()),
            }
        }
        job
    }
}

fn blank(syntaxes: &Syntaxes) -> HighlightState {
    HighlightState::new(&Highlighter::new(&syntaxes.theme), ScopeStack::new())
}

/// Parses one line from `state`, leaving `state` at the line's end.
fn highlight_line(state: &mut State, line: &str, set: &SyntaxSet, highlighter: &Highlighter) -> Vec<(Style, usize)> {
    let ops = state.parse.parse_line(line, set).unwrap_or_default();
    HighlightIterator::new(&mut state.highlight, &ops, line, highlighter)
        .map(|(style, piece)| (style, piece.len()))
        .filter(|(_, len)| *len > 0)
        .collect()
}

fn hash(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn to_color32(c: Color) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

fn format(font: &FontId, style: &Style) -> TextFormat {
    let color = to_color32(style.foreground);
    let font = if style.font_style.contains(FontStyle::BOLD) { crate::fonts::bold(font) } else { font.clone() };
    let mut f = TextFormat::simple(font, color);
    f.italics = style.font_style.contains(FontStyle::ITALIC);
    if style.font_style.contains(FontStyle::UNDERLINE) {
        f.underline = Stroke::new(1.0_f32, color);
    }
    f
}

/// The default theme, from the logo's colours: navy ground, bubble yellow
/// keywords, mint strings.
pub fn supreme_night() -> Theme {
    const FG: u32 = 0xdaddf0;
    const NAVY: u32 = 0x292a3d;
    const YELLOW: u32 = 0xffd27a;
    const MINT: u32 = 0x8ef0c8;
    const CORAL: u32 = 0xff8a8a;
    const PEACH: u32 = 0xffb38a;
    const BLUE: u32 = 0x9ecbff;
    const LILAC: u32 = 0xc3a6ff;
    const MUTED: u32 = 0x7d80a0;
    const OPERATOR: u32 = 0xb4b7d4;
    let plain = FontStyle::empty();
    let rules: &[(&str, u32, FontStyle)] = &[
        ("comment, punctuation.definition.comment", MUTED, FontStyle::ITALIC),
        ("string, string punctuation.definition.string, markup.raw, markup.inserted", MINT, plain),
        ("constant.character.escape, string.regexp", PEACH, plain),
        ("constant.numeric, constant.language, constant.character, support.constant", PEACH, plain),
        ("variable.language", PEACH, FontStyle::ITALIC),
        ("keyword, storage.modifier, storage.type.function, storage.type.class, storage.type.struct, storage.type.enum, storage.type.impl, storage.type.trait, storage.type.mod", YELLOW, plain),
        ("keyword.operator, punctuation.separator, punctuation.accessor", OPERATOR, plain),
        ("entity.name.function, support.function, variable.function, meta.function-call.identifier", BLUE, plain),
        ("entity.name.type, entity.name.class, entity.name.struct, entity.name.enum, entity.name.trait, support.type, support.class, storage.type, entity.other.inherited-class", LILAC, plain),
        ("entity.name.tag, markup.deleted", CORAL, plain),
        ("entity.other.attribute-name, support.type.property-name, meta.mapping.key string", PEACH, plain),
        ("markup.heading, markup.heading punctuation.definition.heading", YELLOW, plain),
        ("markup.italic", FG, FontStyle::ITALIC),
        ("markup.underline.link, string.other.link", BLUE, FontStyle::UNDERLINE),
        ("invalid", CORAL, FontStyle::UNDERLINE),
    ];
    let color = |hex: u32| Color { r: (hex >> 16) as u8, g: (hex >> 8) as u8, b: hex as u8, a: 0xff };
    Theme {
        name: Some(DEFAULT_THEME.into()),
        author: None,
        settings: ThemeSettings {
            foreground: Some(color(FG)),
            background: Some(color(NAVY)),
            caret: Some(color(YELLOW)),
            selection: Some(color(0x45476a)),
            gutter_foreground: Some(color(0x707290)),
            ..Default::default()
        },
        scopes: rules
            .iter()
            .map(|(selector, fg, font_style)| ThemeItem {
                scope: ScopeSelectors::from_str(selector).expect("valid built-in selector"),
                style: StyleModifier {
                    foreground: Some(color(*fg)),
                    background: None,
                    font_style: Some(*font_style),
                },
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::OnceLock;

    fn syntaxes() -> &'static Syntaxes {
        static S: OnceLock<Syntaxes> = OnceLock::new();
        S.get_or_init(Syntaxes::load_default)
    }

    const UNLIMITED: Duration = Duration::from_secs(3600);

    fn fresh(syntax: &str, text: &str) -> Vec<Vec<(Style, usize)>> {
        let mut c = Cache::default();
        assert!(c.update(syntaxes(), syntax, text, UNLIMITED));
        c.lines.into_iter().map(|l| l.spans).collect()
    }

    fn spans(c: &Cache) -> Vec<Vec<(Style, usize)>> {
        c.lines.iter().map(|l| l.spans.clone()).collect()
    }

    #[test]
    fn detects_by_file_name_and_first_line() {
        let s = syntaxes();
        let by = |p: &str, t: &str| s.detect(Some(&PathBuf::from(p)), t, None);
        assert_eq!(by("index.php", ""), Language { name: "PHP".into(), source: Source::FileName });
        assert_eq!(by("/x/app.TS", "").name, "TypeScript");
        assert_eq!(by("Dockerfile", "").name, "Dockerfile");
        assert_eq!(by("Cargo.toml", "").name, "TOML");
        assert_eq!(by("notes", "<?php echo 1;"), Language { name: "PHP".into(), source: Source::FirstLine });
        assert_eq!(s.detect(None, "#!/usr/bin/env node\nx()", None).name, "JavaScript");
        assert_eq!(s.detect(None, "#!/bin/bash\n", None).source, Source::FirstLine);
        assert_eq!(s.detect(None, "hello world", None), Language::plain());
        assert_eq!(s.detect(None, "", None), Language::plain());
        assert_eq!(by("weird.unknownext", "plain"), Language::plain());
    }

    #[test]
    fn colours_keywords_strings_and_comments_differently() {
        let lines = fresh("Rust", "// note\nfn main() { let s = \"hi\"; }\n");
        let colors: Vec<Color> = lines.iter().flatten().map(|(s, _)| s.foreground).collect();
        let distinct: std::collections::HashSet<(u8, u8, u8)> = colors.iter().map(|c| (c.r, c.g, c.b)).collect();
        assert!(distinct.len() >= 4, "{distinct:?}");
        // Spans cover each line exactly.
        assert_eq!(lines[0].iter().map(|s| s.1).sum::<usize>(), "// note\n".len());
    }

    /// After any edit, the incremental result must equal a fresh highlight.
    #[test]
    fn incremental_matches_fresh_after_edits() {
        let base = "fn a() {\n    let x = 1;\n}\n\nfn b() {\n    let y = \"two\";\n}\n// end\n";
        let edits: Vec<String> = vec![
            base.replace("let x = 1;", "let x = 10;"),             // edit in place
            base.replace("\n\n", "\n// added\n\n"),                // insert a line
            base.replace("fn b() {\n", ""),                        // delete a line
            format!("/*\n{base}"),                                 // open a comment: everything below changes
            base.to_owned(),                                       // and close it again (undo)
            format!("{base}fn c() {{}}\n"),                        // append at the end
            String::new(),                                         // clear
            base.to_owned(),                                       // paste back
        ];
        let mut c = Cache::default();
        assert!(c.update(syntaxes(), "Rust", base, UNLIMITED));
        for text in &edits {
            assert!(c.update(syntaxes(), "Rust", text, UNLIMITED));
            assert_eq!(spans(&c), fresh("Rust", text), "after edit to:\n{text}");
            assert_eq!(c.valid, text.split_inclusive('\n').count());
        }
    }

    #[test]
    fn a_small_budget_converges_over_several_calls() {
        let mut text = String::new();
        for i in 0..3000 {
            text.push_str(&format!("let v{i} = \"{i}\"; // n\n"));
        }
        let mut c = Cache::default();
        let mut calls = 0;
        while !c.update(syntaxes(), "Rust", &text, Duration::ZERO) {
            calls += 1;
            assert!(calls < 1000, "never finished");
        }
        assert!(calls > 1, "a zero budget should need several calls");
        assert_eq!(spans(&c), fresh("Rust", &text));
    }

    #[test]
    fn switching_syntax_starts_over() {
        let mut c = Cache::default();
        c.update(syntaxes(), "Rust", "let x = 1;\n", UNLIMITED);
        c.update(syntaxes(), "Python", "let x = 1;\n", UNLIMITED);
        assert_eq!(spans(&c), fresh("Python", "let x = 1;\n"));
        // Unknown names fall back to no highlighting.
        assert!(c.update(syntaxes(), "No Such Language", "x", UNLIMITED));
        assert!(c.lines.is_empty());
    }

    fn config_dir(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("supreme-hl-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (file, text) in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    fn color_of(s: &Syntaxes, syntax: &str, text: &str, piece: &str) -> Color {
        let mut c = Cache::default();
        assert!(c.update(s, syntax, text, UNLIMITED));
        let line = &c.lines[0];
        let at = text.find(piece).unwrap();
        let mut pos = 0;
        for (style, len) in &line.spans {
            if at < pos + len {
                return style.foreground;
            }
            pos += len;
        }
        panic!("{piece} not found");
    }

    #[test]
    fn theme_toml_overrides_base_and_editor_colours() {
        let dir = config_dir(
            "theme",
            &[(config::THEME, "base = \"Nord\"\n[editor]\ncaret = \"#FF0000\"\n[scopes]\n\"string\" = \"#123456\"\n\"string\" = { fg = \"#ABCDEF\", italic = true }\n")],
        );
        let s = Syntaxes::load(Some(&dir));
        // A duplicate key is a TOML error: reported, and the whole file skipped.
        assert_eq!(s.problems.len(), 1, "{:?}", s.problems);
        assert_eq!(s.theme_name(), DEFAULT_THEME);

        std::fs::write(
            dir.join(config::THEME),
            "base = \"nord\"\n[editor]\ncaret = \"#FF0000\"\n[scopes]\n\"string\" = \"#123456\"\n\"string.quoted\" = { fg = \"#ABCDEF\" }\n\"comment\" = { italic = false }\n",
        )
        .unwrap();
        let s = Syntaxes::load(Some(&dir));
        assert!(s.problems.is_empty(), "{:?}", s.problems);
        assert_eq!(s.theme_name(), "Nord");
        assert_eq!(s.editor.caret, Color32::from_rgb(0xff, 0, 0));
        let c = color_of(&s, "Rust", "let s = \"hi\";\n", "hi");
        assert_eq!((c.r, c.g, c.b), (0xab, 0xcd, 0xef), "the user's rule beats Nord's");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn later_user_rule_wins_a_tie() {
        let dir = config_dir("tie", &[(config::THEME, "[scopes]\n\"string\" = \"#111111\"\n\"string, comment\" = \"#222222\"\n")]);
        let s = Syntaxes::load(Some(&dir));
        assert!(s.problems.is_empty(), "{:?}", s.problems);
        let c = color_of(&s, "Rust", "let s = \"hi\";\n", "hi");
        assert_eq!(c.r, 0x22);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bad_theme_entries_are_reported_and_skipped() {
        let dir = config_dir(
            "badtheme",
            &[(config::THEME, "base = \"No Such Theme\"\n[editor]\ncaret = \"red\"\n[scopes]\n\"string\" = 5\n\"comment\" = { colour = \"#fff\" }\n\"storage\" = \"#FF8800\"\n")],
        );
        let s = Syntaxes::load(Some(&dir));
        assert_eq!(s.problems.len(), 4, "{:?}", s.problems);
        assert!(s.problems.iter().all(|p| p.starts_with("theme.toml")));
        assert_eq!(s.theme_name(), DEFAULT_THEME, "falls back");
        let c = color_of(&s, "Rust", "fn main() {}\n", "fn");
        assert_eq!((c.r, c.g, c.b), (0xff, 0x88, 0x00), "the good rule still applies");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn languages_toml_and_forced_choice() {
        let dir = config_dir(
            "langs",
            &[(config::LANGUAGES, "[extensions]\nh = \"c++\"\ninc = \"php\"\nzz = \"Klingon\"\n[files]\n\"Jenkinsfile\" = \"Groovy\"\n\"*.blade.php\" = \"HTML\"\n")],
        );
        let s = Syntaxes::load(Some(&dir));
        assert_eq!(s.problems, vec!["languages.toml: unknown language \"Klingon\"".to_string()]);
        let by = |p: &str| s.detect(Some(Path::new(p)), "", None);
        assert_eq!(by("/a/x.h"), Language { name: "C++".into(), source: Source::Config });
        assert_eq!(by("/a/X.INC").name, "PHP");
        assert_eq!(by("/a/Jenkinsfile").name, "Groovy");
        assert_eq!(by("/a/home.blade.php").name, "HTML");
        assert_eq!(by("/a/home.php").source, Source::FileName);
        let forced = s.detect(Some(Path::new("/a/x.h")), "", Some("python"));
        assert_eq!(forced, Language { name: "Python".into(), source: Source::Forced });
        assert_eq!(s.detect(None, "", Some("plain text")).name, PLAIN_TEXT);
        assert_eq!(s.detect(None, "", Some("nonsense")), Language::plain(), "unknown forced names are ignored");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn resolves_names_people_write() {
        let s = syntaxes();
        for (written, name) in [("php", "PHP"), ("PHP", "PHP"), ("js", "JavaScript"), ("bash", "Bourne Again Shell (bash)"),
            ("c++", "C++"), ("py", "Python"), ("rust", "Rust"), ("yaml", "YAML"), ("markdown", "Markdown")] {
            assert_eq!(s.resolve_name(written).as_deref(), Some(name), "{written}");
        }
        assert_eq!(s.resolve_name("klingon"), None);
        let names = s.names();
        assert!(names.len() > 150 && names.contains(&"PHP".to_string()));
    }

    #[test]
    fn user_grammars_load_from_the_syntaxes_folder() {
        let grammar = "%YAML 1.2\n---\nname: Sup Notes\nfile_extensions: [supnote]\nscope: text.supnote\ncontexts:\n  main:\n    - match: '!\\w+'\n      scope: keyword.supnote\n";
        let dir = config_dir("grammar", &[("syntaxes/supnote.sublime-syntax", grammar)]);
        let s = Syntaxes::load(Some(&dir));
        assert!(s.problems.is_empty(), "{:?}", s.problems);
        assert_eq!(s.detect(Some(Path::new("a.supnote")), "", None).name, "Sup Notes");
        assert!(s.resolve_name("PHP").is_some(), "built-ins are kept");

        std::fs::write(dir.join("syntaxes/supnote.sublime-syntax"), "name: [broken").unwrap();
        let s = Syntaxes::load(Some(&dir));
        assert_eq!(s.problems.len(), 1, "{:?}", s.problems);
        assert!(s.resolve_name("PHP").is_some(), "a broken grammar doesn't lose the others");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn scope_names_at_the_cursor() {
        let s = syntaxes();
        let text = "<?php\n$x = 'hi'; // note\n";
        let mut c = Cache::default();
        assert!(c.update(s, "PHP", text, UNLIMITED));
        let at = |piece: &str| c.scopes_at(s, text, text.find(piece).unwrap()).unwrap();
        assert!(at("hi").contains("string.quoted.single"), "{}", at("hi"));
        assert!(at("note").contains("comment.line"), "{}", at("note"));
        assert!(at("$x").starts_with("embedding.php") || at("$x").starts_with("text.html.php"), "{}", at("$x"));
    }

    #[test]
    fn colours_parse() {
        assert_eq!(parse_color("#FFD27A").unwrap(), Color { r: 0xff, g: 0xd2, b: 0x7a, a: 0xff });
        assert_eq!(parse_color("fff").unwrap(), Color { r: 0xff, g: 0xff, b: 0xff, a: 0xff });
        assert_eq!(parse_color("#11223380").unwrap().a, 0x80);
        assert!(parse_color("red").is_err());
        assert!(parse_color("#12345").is_err());
    }

    /// Timing on a 10,000-line file. Run with:
    /// cargo test --release -- --ignored --nocapture timing
    #[test]
    #[ignore]
    fn timing() {
        let unit = "/// Doc comment\npub fn item(x: u32) -> String {\n    let s = format!(\"{x}\");\n    s\n}\n\n";
        let text = unit.repeat(10_000 / 6);
        let mut c = Cache::default();
        let t = Instant::now();
        c.update(syntaxes(), "Rust", &text, UNLIMITED);
        println!("full highlight of {} lines: {:?}", text.lines().count(), t.elapsed());
        let edited = text.replacen("let s", "let st", 1);
        let t = Instant::now();
        c.update(syntaxes(), "Rust", &edited, UNLIMITED);
        println!("one keystroke near the top: {:?}", t.elapsed());
        let t = Instant::now();
        let _ = c.layout(&edited, &FontId::monospace(14.0), Color32::WHITE);
        println!("building the layout job: {:?}", t.elapsed());
        let t = Instant::now();
        let s = Syntaxes::load(Some(Path::new("/nonexistent-supreme-config")));
        println!("loading grammars, theme and rules: {:?}", t.elapsed());
        let t = Instant::now();
        let guess = s.detect(None, &text, None);
        println!("guessing the language of 10,000 lines: {:?} ({})", t.elapsed(), guess.label());
    }
}
