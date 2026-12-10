//! The command palette (Ctrl+Shift+P): type a few letters of a command,
//! pick it with the arrows and Enter.

use eframe::egui::{self, Color32, Key, RichText};

/// What a palette entry does; the app carries it out.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    SetSyntax(String),
    AutoDetect,
    ShowScope,
    SetTheme(String),
    OpenConfig(&'static str),
    OpenConfigFolder,
    ReloadConfig,
    ShowProblems,
    NewFile,
    AddFolder,
    AddFolderTyped,
    OpenFile,
    Save,
    SaveAs,
    SaveAsTyped,
    SaveAll,
    ConvertUtf8,
    CloseTab,
    Quit,
    Find,
    Replace,
    FindNext,
    FindPrev,
    SelectNext,
    CursorUp,
    CursorDown,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    NewTerminal,
    ShowTerminal(u64),
    RenameTerminal,
    RestartTerminal,
    CloseTerminal,
}

pub struct Item {
    pub label: String,
    /// Shown dimmed on the right: a shortcut, or "current".
    pub hint: String,
    pub command: Command,
}

impl Item {
    pub fn new(label: impl Into<String>, hint: impl Into<String>, command: Command) -> Self {
        Self { label: label.into(), hint: hint.into(), command }
    }
}

const SHOWN: usize = 14;

pub struct Palette {
    pub query: String,
    selected: usize,
    focus: bool,
}

impl Palette {
    pub fn new(query: &str) -> Self {
        Self { query: query.to_owned(), selected: 0, focus: true }
    }

    /// Draws the palette. Returns `Some(Some(command))` when one is picked,
    /// `Some(None)` when the palette is dismissed, `None` while it stays open.
    pub fn show(&mut self, ctx: &egui::Context, items: &[Item]) -> Option<Option<Command>> {
        let matches = filter(&self.query, items);
        let (up, down, enter, escape) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                i.consume_key(egui::Modifiers::NONE, Key::Enter),
                i.consume_key(egui::Modifiers::NONE, Key::Escape),
            )
        });
        if escape {
            return Some(None);
        }
        if down && self.selected + 1 < matches.len() {
            self.selected += 1;
        }
        if up {
            self.selected = self.selected.saturating_sub(1);
        }
        self.selected = self.selected.min(matches.len().saturating_sub(1));
        if enter {
            return Some(matches.get(self.selected).map(|&i| items[i].command.clone()));
        }

        let mut picked = None;
        let screen = ctx.screen_rect();
        let width = 560.0_f32.min(screen.width() - 40.0);
        let area = egui::Area::new(egui::Id::new("palette"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(screen.center().x - width / 2.0, screen.top() + 60.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(width);
                    let before = self.query.clone();
                    let input = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .desired_width(f32::INFINITY)
                            .hint_text("Type a command, e.g. set syntax php"),
                    );
                    if std::mem::take(&mut self.focus) {
                        input.request_focus();
                        // Put the cursor after any prefilled text.
                        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), input.id) {
                            let end = egui::text::CCursor::new(self.query.chars().count());
                            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                            state.store(ui.ctx(), input.id);
                        }
                    }
                    if self.query != before {
                        self.selected = 0;
                    }
                    ui.separator();
                    if matches.is_empty() {
                        ui.label(RichText::new("No matching command").weak());
                    }
                    let first = self.selected.saturating_sub(SHOWN - 1);
                    for (row, &i) in matches.iter().enumerate().skip(first).take(SHOWN) {
                        let item = &items[i];
                        let selected = row == self.selected;
                        let r = ui
                            .horizontal(|ui| {
                                let label = ui.selectable_label(selected, &item.label);
                                if !item.hint.is_empty() {
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(RichText::new(&item.hint).color(Color32::GRAY).small());
                                    });
                                }
                                label
                            })
                            .inner;
                        if selected && (up || down) {
                            r.scroll_to_me(None);
                        }
                        if r.clicked() {
                            picked = Some(item.command.clone());
                        }
                    }
                    if matches.len() > SHOWN {
                        ui.label(RichText::new(format!("{} of {} shown, type to narrow", SHOWN, matches.len())).weak().small());
                    }
                });
            });
        if picked.is_some() {
            return Some(picked);
        }
        // A click outside closes it, like Sublime.
        let clicked_outside = ctx.input(|i| i.pointer.any_pressed())
            && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| !area.response.rect.contains(p));
        clicked_outside.then_some(None)
    }
}

/// Indexes of the items that match, best first.
pub fn filter(query: &str, items: &[Item]) -> Vec<usize> {
    let mut scored: Vec<(i32, usize)> =
        items.iter().enumerate().filter_map(|(i, item)| score(query, &item.label).map(|s| (s, i))).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(items[a.1].label.len().cmp(&items[b.1].label.len())));
    scored.into_iter().map(|(_, i)| i).collect()
}

/// Fuzzy match: the query's letters must appear in order (spaces in the query
/// are ignored, case too). Runs of consecutive letters and letters at word
/// starts score higher. None if it doesn't match.
pub fn score(query: &str, label: &str) -> Option<i32> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
    if q.is_empty() {
        return Some(0);
    }
    let orig: Vec<char> = label.chars().collect();
    let l: Vec<char> = orig.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    // Best score for q[..] matched within l[..], by dynamic programming over
    // positions, so "php" prefers "PHP" over the p and h in "Graphviz (DOT)".
    let n = l.len();
    let neg = i32::MIN / 2;
    // best[j]: best score with the current query letter matched at label position j.
    let mut prev: Vec<i32> = vec![neg; n];
    for (qi, &qc) in q.iter().enumerate() {
        let mut cur = vec![neg; n];
        // Skipping letters costs 1 per letter, at most 3.
        let mut best_far = neg; // best prev[k] for k <= j-4
        for j in 0..n {
            if j >= 4 {
                best_far = best_far.max(prev[j - 4]);
            }
            let near = |back: usize| if j >= back && prev[j - back] > neg { prev[j - back] } else { neg };
            let best_before = (near(2) - 1).max(near(3) - 2).max(if best_far > neg { best_far - 3 } else { neg });
            if l[j] != qc {
                continue;
            }
            let word_start =
                j == 0 || !l[j - 1].is_alphanumeric() || (orig[j].is_uppercase() && orig[j - 1].is_lowercase());
            let here = 1 + if word_start { 8 } else { 0 };
            let s = if qi == 0 {
                here - (j as i32).min(10) / 4
            } else {
                let consecutive = if j >= 1 && prev[j - 1] > neg { prev[j - 1] + 6 } else { neg };
                let gap = if best_before > neg / 2 { best_before } else { neg };
                consecutive.max(gap) + here
            };
            cur[j] = s;
        }
        prev = cur;
    }
    prev.into_iter().max().filter(|&s| s > neg / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(labels: &[&str]) -> Vec<Item> {
        labels.iter().map(|l| Item::new(*l, "", Command::NewFile)).collect()
    }

    fn top(query: &str, labels: &[&str]) -> String {
        let items = items(labels);
        filter(query, &items).first().map(|&i| items[i].label.clone()).unwrap_or_default()
    }

    #[test]
    fn subsequence_rules() {
        assert!(score("ssphp", "Set Syntax: PHP").is_some());
        assert!(score("set syntax php", "Set Syntax: PHP").is_some());
        assert!(score("php", "Set Syntax: Python").is_none());
        assert!(score("", "anything").is_some());
        assert!(score("xyz", "").is_none());
    }

    #[test]
    fn ranks_what_you_mean_first() {
        let langs = ["Set Syntax: Graphviz (DOT)", "Set Syntax: PHP", "Set Syntax: PHP Source", "Set Syntax: Python", "Set Syntax: HTML (PHP)"];
        assert_eq!(top("php", &langs), "Set Syntax: PHP");
        assert_eq!(top("set syntax php", &langs), "Set Syntax: PHP");
        assert_eq!(top("py", &langs), "Set Syntax: Python");
        assert_eq!(top("sav", &["File: Save As…", "File: Save", "Set Syntax: AVR Assembly"]), "File: Save");
        assert_eq!(top("theme", &["Preferences: Theme (theme.toml)", "Theme: Dracula"]), "Theme: Dracula");
        assert_eq!(top("sn", &["View: Show Scope Name", "Set Syntax: Nim"]), "Set Syntax: Nim");
        assert_eq!(top("scope", &["View: Show Scope Name", "Set Syntax: Nim"]), "View: Show Scope Name");
    }
}
