//! The find panel at the bottom: find (Ctrl+F), find and replace
//! (Ctrl+Shift+F) in the active tab, or search a whole folder.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use eframe::egui::{self, text::LayoutJob, Color32, FontId, Key, RichText, TextFormat};
use regex::Regex;

use crate::cursors::CharMap;
use crate::find::{self, Hit, Progress, Query};

#[derive(Clone, Debug, PartialEq)]
pub enum BarAction {
    FindNext,
    FindPrev,
    /// Select every match (multiple cursors).
    FindAll,
    ReplaceNext,
    ReplaceAll,
    SearchFolder,
    /// Replace every match the folder search found (after a confirmation).
    ReplaceInFolder,
    /// Open a folder-search hit by its index.
    OpenHit(usize),
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Query,
    Replace,
}

pub struct FindBar {
    pub query: Query,
    pub replace: String,
    pub show_replace: bool,
    /// Searching a folder instead of the active tab.
    pub folder: Option<PathBuf>,
    focus: Option<Focus>,
    select_query: bool,
    /// Matches in the active tab, for (doc id, text hash, query).
    key: Option<(u64, u64, Query)>,
    pub regex: Option<Regex>,
    pub error: Option<String>,
    /// Byte ranges and the same ranges in chars.
    pub matches: Vec<Range<usize>>,
    pub char_matches: Vec<Range<usize>>,
    pub results: Results,
}

#[derive(Default)]
pub struct Results {
    pub hits: Vec<Hit>,
    /// Files searched and whether the hit limit was reached, once done.
    pub done: Option<(usize, bool)>,
    rx: Option<Receiver<Progress>>,
    cancel: Arc<AtomicBool>,
    /// What the shown results were searched for.
    pub searched: Option<(PathBuf, String)>,
    /// The search's regex, for previews and replacing.
    pub regex: Option<Regex>,
    /// The query the results are for.
    pub query: Query,
}

impl Results {
    /// Files with hits, in order.
    pub fn files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = Vec::new();
        for h in &self.hits {
            if files.last() != Some(&h.path) {
                files.push(h.path.clone());
            }
        }
        files
    }
}

impl FindBar {
    pub fn new(query: String, show_replace: bool, folder: Option<PathBuf>) -> Self {
        Self {
            query: Query { text: query, ..Query::default() },
            replace: String::new(),
            show_replace,
            folder,
            focus: Some(Focus::Query),
            select_query: true,
            key: None,
            regex: None,
            error: None,
            matches: Vec::new(),
            char_matches: Vec::new(),
            results: Results::default(),
        }
    }

    /// Re-opening the bar: new mode, focus and select the query.
    pub fn reopen(&mut self, query: Option<String>, show_replace: bool, folder: Option<PathBuf>) {
        if let Some(q) = query {
            self.query.text = q;
        }
        self.show_replace = show_replace;
        self.folder = folder;
        self.focus = Some(Focus::Query);
        self.select_query = true;
    }

    /// Recomputes the matches in a tab when its text or the query changed.
    pub fn refresh(&mut self, doc_id: u64, text_hash: u64, text: &str) {
        if self.folder.is_some() {
            return;
        }
        let key = (doc_id, text_hash, self.query.clone());
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.key = Some(key);
        self.matches.clear();
        self.char_matches.clear();
        self.regex = None;
        self.error = None;
        if self.query.text.is_empty() {
            return;
        }
        match self.query.compile() {
            Ok(re) => {
                self.matches = find::find_all(&re, text);
                let map = CharMap::new(text);
                self.char_matches = self.matches.iter().map(|r| map.char(r.start)..map.char(r.end)).collect();
                self.regex = Some(re);
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// `buffers`: open tabs' text by path, searched instead of their files.
    pub fn start_folder_search(&mut self, buffers: HashMap<PathBuf, String>) {
        let Some(folder) = self.folder.clone() else { return };
        self.results.cancel.store(true, Ordering::Relaxed);
        self.results = Results::default();
        if self.query.text.is_empty() {
            return;
        }
        match self.query.compile() {
            Ok(re) => {
                self.error = None;
                let (tx, rx) = mpsc::channel();
                find::search_folder(folder.clone(), re.clone(), self.results.cancel.clone(), tx, buffers);
                self.results.rx = Some(rx);
                self.results.regex = Some(re);
                self.results.query = self.query.clone();
                self.results.searched = Some((folder, self.query.text.clone()));
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Collects hits from the search thread; true while it still runs.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.results.rx else { return false };
        while let Ok(p) = rx.try_recv() {
            match p {
                Progress::Hits(h) => self.results.hits.extend(h),
                Progress::Done { files, truncated } => {
                    self.results.done = Some((files, truncated));
                    self.results.rx = None;
                    return false;
                }
            }
        }
        true
    }

    /// Draws the panel; `current` is the index of the match that is the
    /// tab's selection, if any.
    pub fn show(&mut self, ui: &mut egui::Ui, current: Option<usize>) -> Vec<BarAction> {
        let mut actions = Vec::new();
        // A field that loses focus to Escape closes the bar.
        let mut escaped = false;
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        // Enter, with the modifiers held when it was pressed (not at frame end).
        let enter_mods = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key { key: Key::Enter, pressed: true, modifiers, .. } => Some(*modifiers),
                _ => None,
            })
        });
        let enter = enter_mods.is_some();
        let field_width = (ui.available_width() - 420.0).max(160.0);

        ui.horizontal(|ui| {
            toggle(ui, &mut self.query.case_sensitive, "Aa", "Case sensitive");
            toggle(ui, &mut self.query.regex, ".*", "Regular expression");
            let hint = match &self.folder {
                Some(_) => "Find in folder",
                None => "Find",
            };
            let input = ui.add(egui::TextEdit::singleline(&mut self.query.text).desired_width(field_width).hint_text(hint));
            self.handle_focus(ui, &input, Focus::Query);
            escaped |= escape && input.lost_focus();
            // A one-line field gives up focus on Enter; act on it and take focus back.
            if input.lost_focus() && enter {
                let mods = enter_mods.unwrap_or_default();
                actions.push(match () {
                    _ if self.folder.is_some() => BarAction::SearchFolder,
                    _ if mods.alt => BarAction::FindAll,
                    _ if mods.shift => BarAction::FindPrev,
                    _ => BarAction::FindNext,
                });
                if !mods.alt {
                    self.focus = Some(Focus::Query);
                }
            }
            if self.show_replace {
                // Tab goes to the replace field, not to the next button.
                ui.memory_mut(|m| m.set_focus_lock_filter(input.id, egui::EventFilter { tab: true, ..Default::default() }));
                if input.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Tab)) {
                    self.focus = Some(Focus::Replace);
                }
            }
            if let Some(folder) = &self.folder {
                let name = folder.file_name().map_or(folder.display().to_string(), |n| n.to_string_lossy().into_owned());
                ui.label(RichText::new(format!("in {name}/")).strong()).on_hover_text(folder.display().to_string());
                if ui.button("Find").clicked() {
                    actions.push(BarAction::SearchFolder);
                }
                if ui.selectable_label(self.show_replace, "Replace…").on_hover_text("Replace in every file found").clicked() {
                    self.show_replace = !self.show_replace;
                    if self.show_replace {
                        self.focus = Some(Focus::Replace);
                    }
                }
            } else {
                if ui.button("Find Prev").on_hover_text("Shift+Enter").clicked() {
                    actions.push(BarAction::FindPrev);
                }
                if ui.button("Find Next").on_hover_text("Enter").clicked() {
                    actions.push(BarAction::FindNext);
                }
                if ui.button("Find All").on_hover_text("Alt+Enter: a cursor at every match").clicked() {
                    actions.push(BarAction::FindAll);
                }
            }
            self.status(ui, current);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("×").on_hover_text("Close (Esc)").clicked() {
                    actions.push(BarAction::Close);
                }
            });
        });

        if self.show_replace && self.folder.is_some() {
            ui.horizontal(|ui| {
                ui.scope_builder(egui::UiBuilder::new().invisible(), |ui| {
                    let (mut case, mut regex) = (self.query.case_sensitive, self.query.regex);
                    toggle(ui, &mut case, "Aa", "");
                    toggle(ui, &mut regex, ".*", "");
                });
                let input = ui.add(egui::TextEdit::singleline(&mut self.replace).desired_width(field_width).hint_text("Replace with"));
                self.handle_focus(ui, &input, Focus::Replace);
                escaped |= escape && input.lost_focus();
                let ready = self.results.done.is_some() && !self.results.hits.is_empty() && self.results.query == self.query;
                let hover = if ready { "Shows what changes first" } else { "Search first (Enter in the find box)" };
                if ui.add_enabled(ready, egui::Button::new("Replace All in Folder…")).on_hover_text(hover).on_disabled_hover_text(hover).clicked() {
                    actions.push(BarAction::ReplaceInFolder);
                }
                if self.query.regex {
                    ui.label(RichText::new("$1, ${name}: groups").weak().small());
                }
            });
        }

        if self.show_replace && self.folder.is_none() {
            ui.horizontal(|ui| {
                // Invisible copies of the toggles keep this field under the find field.
                ui.scope_builder(egui::UiBuilder::new().invisible(), |ui| {
                    let (mut case, mut regex) = (self.query.case_sensitive, self.query.regex);
                    toggle(ui, &mut case, "Aa", "");
                    toggle(ui, &mut regex, ".*", "");
                });
                let input = ui.add(egui::TextEdit::singleline(&mut self.replace).desired_width(field_width).hint_text("Replace with"));
                self.handle_focus(ui, &input, Focus::Replace);
                escaped |= escape && input.lost_focus();
                if input.lost_focus() && enter {
                    actions.push(BarAction::ReplaceNext);
                    self.focus = Some(Focus::Replace);
                }
                if ui.button("Replace Next").on_hover_text("Enter in this box").clicked() {
                    actions.push(BarAction::ReplaceNext);
                }
                if ui.button("Replace All").clicked() {
                    actions.push(BarAction::ReplaceAll);
                }
                if self.query.regex {
                    ui.label(RichText::new("$1, ${name}: groups").weak().small());
                }
            });
        }

        if self.folder.is_some() {
            self.folder_results(ui, &mut actions);
        }

        if escaped {
            actions.push(BarAction::Close);
        }
        actions
    }

    fn handle_focus(&mut self, ui: &egui::Ui, input: &egui::Response, which: Focus) {
        if self.focus == Some(which) {
            input.request_focus();
            if self.select_query && which == Focus::Query {
                if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), input.id) {
                    let all = egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(self.query.text.chars().count()),
                    );
                    state.cursor.set_char_range(Some(all));
                    state.store(ui.ctx(), input.id);
                }
                self.select_query = false;
            }
            self.focus = None;
        }
    }

    fn status(&self, ui: &mut egui::Ui, current: Option<usize>) {
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).color(Color32::from_rgb(0xff, 0x90, 0x90)).small());
            return;
        }
        if self.folder.is_some() || self.query.text.is_empty() {
            return;
        }
        let n = self.matches.len();
        let text = match (n, current) {
            (0, _) => "No matches".to_owned(),
            (n, Some(i)) => format!("{} of {n}", i + 1),
            (n, None) if n >= find::MAX_MATCHES => format!("{n}+ matches"),
            (1, None) => "1 match".to_owned(),
            (n, None) => format!("{n} matches"),
        };
        ui.label(RichText::new(text).weak());
    }

    fn folder_results(&mut self, ui: &mut egui::Ui, actions: &mut Vec<BarAction>) {
        let folder = self.folder.clone().unwrap_or_default();
        let r = &self.results;
        let summary = match (&r.searched, r.done) {
            (None, _) => format!("Press Enter to search {}", folder.display()),
            (Some(_), None) => format!("Searching {}… {} matches so far", folder.display(), r.hits.len()),
            (Some((_, q)), Some((files, truncated))) => {
                let files_hit = count_files(&r.hits);
                let more = if truncated { " (stopped at the limit)" } else { "" };
                format!("{} matches for \"{q}\" in {files_hit} of {files} files{more}", r.hits.len())
            }
        };
        ui.label(RichText::new(summary).color(Color32::GRAY));
        if r.hits.is_empty() {
            return;
        }
        let font = FontId::monospace(13.0);
        let row_h = ui.fonts(|f| f.row_height(&font)) + 2.0;
        // Rows: a header per file, then its hits.
        let mut rows: Vec<Option<usize>> = Vec::new();
        for (i, hit) in r.hits.iter().enumerate() {
            if i == 0 || r.hits[i - 1].path != hit.path {
                rows.push(None);
            }
            rows.push(Some(i));
        }
        let hits = &r.hits;
        // With a replacement typed, each hit shows what it would become.
        let preview = r.regex.as_ref().filter(|_| self.show_replace && r.query == self.query);
        let (query, with) = (&r.query, &self.replace);
        egui::ScrollArea::vertical().max_height(240.0).auto_shrink([false, true]).show_rows(ui, row_h, rows.len(), |ui, range| {
            for row in range {
                match rows[row] {
                    None => {
                        let next = rows[row + 1].expect("a header is followed by a hit");
                        let path = &hits[next].path;
                        let shown = path.strip_prefix(&folder).unwrap_or(path);
                        ui.label(RichText::new(shown.display().to_string()).strong());
                    }
                    Some(i) => {
                        let hit = &hits[i];
                        let mut job = LayoutJob::default();
                        let plain = TextFormat::simple(font.clone(), Color32::LIGHT_GRAY);
                        let mut strong = TextFormat::simple(font.clone(), Color32::from_rgb(0xff, 0xd2, 0x7a));
                        strong.background = Color32::from_rgba_unmultiplied(0xff, 0xd2, 0x7a, 0x30);
                        job.append(&format!("{:>6}: ", hit.line + 1), 0.0, TextFormat::simple(font.clone(), Color32::GRAY));
                        job.append(&hit.preview[..hit.start], 0.0, plain.clone());
                        if let Some(re) = preview {
                            let mut old = TextFormat::simple(font.clone(), Color32::from_rgb(0xff, 0x90, 0x90));
                            old.strikethrough = egui::Stroke::new(1.0_f32, Color32::from_rgb(0xff, 0x90, 0x90));
                            let mut new = TextFormat::simple(font.clone(), Color32::from_rgb(0x82, 0xe0, 0xaa));
                            new.background = Color32::from_rgba_unmultiplied(0x82, 0xe0, 0xaa, 0x30);
                            job.append(&hit.preview[hit.start..hit.end], 0.0, old);
                            let replaced = query.replacement(re, &hit.preview, &(hit.start..hit.end), with);
                            job.append(&replaced, 0.0, new);
                        } else {
                            job.append(&hit.preview[hit.start..hit.end], 0.0, strong);
                        }
                        job.append(&hit.preview[hit.end..], 0.0, plain);
                        let label = egui::Label::new(job).sense(egui::Sense::click()).truncate();
                        if ui.add(label).on_hover_text("Click to open").clicked() {
                            actions.push(BarAction::OpenHit(i));
                        }
                    }
                }
            }
        });
    }
}

fn count_files(hits: &[Hit]) -> usize {
    hits.iter().enumerate().filter(|(i, h)| *i == 0 || hits[i - 1].path != h.path).count()
}

fn toggle(ui: &mut egui::Ui, on: &mut bool, label: &str, hover: &str) {
    if ui.selectable_label(*on, RichText::new(label).monospace()).on_hover_text(hover).clicked() {
        *on = !*on;
    }
}
