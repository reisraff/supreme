use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, text::LayoutJob, Color32, FontId, Key, KeyboardShortcut, Modifiers, RichText,
};

use crate::config;
use crate::cursors::{CharMap, Multi, Sel};
use crate::document::Document;
use crate::editing;
use crate::find;
use crate::findbar::{BarAction, FindBar};
use crate::highlight::{self, Syntaxes};
use crate::palette::{Command, Item, Palette};
use crate::term::{self, shell, Session, Status};
use crate::tree::Node;

const FONT_SIZE: f32 = 14.0;
const FONT_SIZES: std::ops::RangeInclusive<f32> = 8.0..=40.0;
const MESSAGE_TTL: Duration = Duration::from_secs(5);
/// Highlighting time per frame; the rest continues on the next frame.
const HIGHLIGHT_BUDGET: Duration = Duration::from_millis(8);
/// Pause after typing before the language is guessed again.
const DETECT_DELAY: Duration = Duration::from_millis(400);

// Chrome colours: dark enough for crisp text and subtle borders.
const MENU_BG: Color32 = Color32::from_rgb(0x30, 0x30, 0x34);
const SIDEBAR_BG: Color32 = Color32::from_rgb(0x28, 0x28, 0x2c);
const TABS_BG: Color32 = Color32::from_rgb(0x36, 0x37, 0x42);
const ERROR_FG: Color32 = Color32::from_rgb(0xff, 0x90, 0x90);
const ACCENT: Color32 = Color32::from_rgb(0xff, 0xd2, 0x7a);
const RUNNING: Color32 = Color32::from_rgb(0x82, 0xe0, 0xaa);
const TERM_BAR_BG: Color32 = Color32::from_rgb(0x2e, 0x2f, 0x3a);

const SC_NEW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const SC_OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const SC_SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const SC_SAVE_AS: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
const SC_CLOSE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::W);
const SC_NEXT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::PageDown);
const SC_PREV: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::PageUp);
const SC_QUIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Q);
const SC_PALETTE: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::P);
/// Ctrl+P opens the same palette until there is a "go to file".
const SC_PALETTE_ALT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::P);
const SC_FIND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
const SC_REPLACE: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::F);
const SC_FIND_NEXT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F3);
const SC_FIND_PREV: KeyboardShortcut = KeyboardShortcut::new(Modifiers::SHIFT, Key::F3);
const SC_SELECT_NEXT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::D);
const SC_CURSOR_UP: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::ALT), Key::ArrowUp);
const SC_CURSOR_DOWN: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::ALT), Key::ArrowDown);
const SC_ZOOM_IN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Equals);
const SC_ZOOM_IN_PLUS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Plus);
const SC_ZOOM_OUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Minus);
const SC_ZOOM_RESET: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num0);
const SC_SCOPE: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT).plus(Modifiers::ALT), Key::P);

enum Action {
    NewFile,
    OpenFolder,
    OpenFile(PathBuf),
    Activate(usize),
    Save,
    SaveAs,
    Close(usize),
    RefreshTree,
    RemoveFolder(usize),
    Quit,
    /// Opens the palette with this text already typed.
    Palette(String),
    ClosePalette,
    Run(Command),
    /// Opens the find bar; true for find and replace.
    OpenFind(bool),
    Find(BarAction),
    SelectNext,
    AddCursor { up: bool },
    /// +1 / -1 to change the font size, 0 to reset it.
    Zoom(i8),
    NewEntry { dir: PathBuf, folder: bool },
    Delete(PathBuf),
    RefreshDir(PathBuf),
    FindInFolder(PathBuf),
    /// A new terminal in this folder (None: the current file's folder).
    NewTerminal(Option<PathBuf>),
    ShowTerminal(u64),
    RenameTerminal(u64),
    RestartTerminal(u64),
    CloseTerminal(u64),
    /// A file:line clicked in a terminal.
    OpenAt { path: PathBuf, line: Option<usize>, column: Option<usize> },
}

enum Dialog {
    OpenFolder { input: String, error: Option<String> },
    SaveAs { doc_id: u64, input: String, error: Option<String>, close_after: bool },
    ConfirmClose { doc_id: u64 },
    ConfirmQuit { error: Option<String> },
    Problems,
    NewEntry { dir: PathBuf, folder: bool, input: String, error: Option<String> },
    Delete { path: PathBuf, error: Option<String> },
    RenameTerminal { id: u64, input: String },
    /// Closing a terminal that is still running a command.
    CloseTerminal { id: u64 },
    /// Quitting while terminals still run commands.
    QuitTerminals,
}

pub struct Supreme {
    roots: Vec<Node>,
    incoming: Receiver<Vec<PathBuf>>,
    folder_pick: Option<Receiver<Option<PathBuf>>>,
    syntaxes: Syntaxes,
    config_dir: PathBuf,
    /// Languages set by hand, per file.
    state: config::State,
    watch: config::Watch,
    theme_names: Vec<String>,
    palette: Option<Palette>,
    show_scope: bool,
    find: Option<FindBar>,
    font_size: f32,
    /// Where the editor was last frame, so a click in it can drop extra cursors.
    editor_rect: egui::Rect,
    docs: Vec<Document>,
    active: Option<usize>,
    /// Terminal sessions, in sidebar order.
    terms: Vec<Session>,
    /// The terminal filling the editor area; None shows the editor.
    shown_term: Option<u64>,
    focus_term: bool,
    term_settings: shell::Settings,
    next_id: u64,
    dialog: Option<Dialog>,
    message: Option<(String, bool, Instant)>,
    focus_editor: bool,
    allow_close: bool,
    title: String,
}

impl Supreme {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        paths: Vec<PathBuf>,
        incoming: Receiver<Vec<PathBuf>>,
    ) -> Self {
        let config_dir = config::dir();
        let syntaxes = Syntaxes::load(Some(&config_dir));
        let mut theme_names = vec![highlight::DEFAULT_THEME.to_owned()];
        theme_names.extend(highlight::builtin_theme_names());
        let mut app = Self {
            roots: Vec::new(),
            incoming,
            folder_pick: None,
            watch: config::Watch::new(&config_dir, syntaxes.extra_files.clone()),
            state: config::State::load(&config_dir),
            syntaxes,
            config_dir,
            theme_names,
            palette: None,
            show_scope: false,
            find: None,
            font_size: FONT_SIZE,
            editor_rect: egui::Rect::NOTHING,
            docs: Vec::new(),
            active: None,
            terms: Vec::new(),
            shown_term: None,
            focus_term: false,
            term_settings: shell::Settings::default(),
            next_id: 1,
            dialog: None,
            message: None,
            focus_editor: false,
            allow_close: false,
            title: String::new(),
        };
        app.font_size = app.state.font_size.unwrap_or(FONT_SIZE).clamp(*FONT_SIZES.start(), *FONT_SIZES.end());
        // Ctrl+= / Ctrl+- change the editor font, not the whole UI.
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        app.apply_visuals(&cc.egui_ctx);
        app.load_term_settings();
        for saved in app.state.terminals.clone() {
            let id = app.take_id();
            app.terms.push(Session::new(id, saved.folder, saved.name));
        }
        term::assign_names(&mut app.terms);
        app.report_problems();
        app.open_paths(&paths);
        app
    }

    fn apply_visuals(&self, ctx: &egui::Context) {
        let colors = &self.syntaxes.editor;
        let mut visuals = egui::Visuals::dark();
        visuals.text_cursor.stroke.color = colors.caret;
        visuals.selection.bg_fill = colors.selection;
        visuals.selection.stroke = egui::Stroke::new(1.0_f32, Color32::from_gray(115));
        visuals.widgets.noninteractive.fg_stroke.color = Color32::from_gray(225);
        visuals.widgets.inactive.fg_stroke.color = Color32::from_gray(225);
        visuals.widgets.hovered.fg_stroke.color = Color32::WHITE;
        visuals.widgets.active.fg_stroke.color = Color32::WHITE;
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, Color32::from_gray(58));
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, Color32::from_gray(68));
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, Color32::from_gray(105));
        visuals.window_stroke = egui::Stroke::new(1.0_f32, Color32::from_gray(65));
        // Our chrome is always dark. Pin the preference so egui doesn't swap to
        // the (uncustomised) light style when macOS reports a light system theme.
        ctx.set_theme(egui::ThemePreference::Dark);
        ctx.set_visuals(visuals);
    }

    /// `terminal.toml`; a problem joins the config problems.
    fn load_term_settings(&mut self) {
        let parsed = config::read(&self.config_dir, config::TERMINAL)
            .and_then(|text| text.map(|t| config::parse::<shell::Settings>(config::TERMINAL, &t)).transpose());
        match parsed {
            Ok(settings) => self.term_settings = settings.unwrap_or_default(),
            Err(e) => {
                self.term_settings = shell::Settings::default();
                self.syntaxes.problems.push(e);
            }
        }
    }

    fn report_problems(&mut self) {
        let problems = &self.syntaxes.problems;
        if let Some(first) = problems.first() {
            let more = match problems.len() {
                1 => String::new(),
                n => format!(" (+{} more)", n - 1),
            };
            self.error(format!("{first}{more}"));
        }
    }

    /// Reads the config folder again: theme, languages, detect rules, grammars.
    fn reload(&mut self, ctx: &egui::Context, announce: bool) {
        self.syntaxes = Syntaxes::load(Some(&self.config_dir));
        self.load_term_settings();
        self.watch = config::Watch::new(&self.config_dir, self.syntaxes.extra_files.clone());
        for doc in &mut self.docs {
            doc.language = self.syntaxes.detect(doc.path.as_deref(), &doc.text, doc.forced.as_deref());
        }
        self.apply_visuals(ctx);
        if !self.syntaxes.problems.is_empty() {
            self.report_problems();
        } else if announce {
            self.info(format!("Config reloaded from {}", self.config_dir.display()));
        } else {
            self.info("Config changed, reloaded");
        }
    }

    /// Opens command-line or `-a` paths: folders join the sidebar, files open
    /// in tabs. A lone file with no folder open also shows its own folder.
    fn open_paths(&mut self, paths: &[PathBuf]) {
        let only_files = paths.iter().all(|p| !p.is_dir());
        for path in paths {
            if path.is_dir() {
                self.add_folder(path);
            } else if path.is_file() {
                if only_files && self.roots.is_empty() {
                    if let Some(parent) = path.parent() {
                        self.add_folder(parent);
                    }
                }
                self.open_file(path);
            } else if path.parent().is_some_and(Path::is_dir) {
                let id = self.take_id();
                self.push_doc(Document::new_at(id, path));
            } else {
                self.error(format!("{}: no such file or folder", path.display()));
            }
        }
    }

    // ---- state changes -------------------------------------------------

    fn info(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), false, Instant::now()));
    }

    fn error(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), true, Instant::now()));
    }

    fn take_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn index_of(&self, doc_id: u64) -> Option<usize> {
        self.docs.iter().position(|d| d.id == doc_id)
    }

    fn activate(&mut self, index: usize) {
        if index < self.docs.len() {
            self.active = Some(index);
            self.focus_editor = true;
            self.shown_term = None;
        }
    }

    fn new_file(&mut self) {
        let id = self.take_id();
        self.push_doc(Document::untitled(id));
    }

    /// Adds a tab, picks its language and makes it the active one.
    fn push_doc(&mut self, mut doc: Document) {
        if let Some(path) = &doc.path {
            doc.forced = self.state.forced_for(path).cloned();
        }
        doc.language = self.syntaxes.detect(doc.path.as_deref(), &doc.text, doc.forced.as_deref());
        self.docs.push(doc);
        self.activate(self.docs.len() - 1);
    }

    fn open_file(&mut self, path: &Path) {
        if let Some(i) = self.docs.iter().position(|d| d.path.as_deref() == Some(path)) {
            self.activate(i);
            return;
        }
        let id = self.take_id();
        match Document::open(id, path) {
            Ok(doc) => self.push_doc(doc),
            Err(e) => self.error(format!("Can't open {}: {e}", path.display())),
        }
    }

    fn save(&mut self, index: usize, close_after: bool) {
        let doc = &mut self.docs[index];
        if doc.path.is_none() {
            let doc_id = doc.id;
            let input = self.default_dir().join("untitled.txt").display().to_string();
            self.dialog = Some(Dialog::SaveAs { doc_id, input, error: None, close_after });
            return;
        }
        match doc.save() {
            Ok(()) => {
                let name = doc.name();
                self.info(format!("Saved {name}"));
                if close_after {
                    self.remove(index);
                }
            }
            Err(e) => {
                let msg = format!("Can't save {}: {e}", doc.name());
                self.error(msg);
            }
        }
    }

    fn save_as_dialog(&mut self, index: usize) {
        let doc = &self.docs[index];
        let input = match &doc.path {
            Some(p) => p.display().to_string(),
            None => self.default_dir().join("untitled.txt").display().to_string(),
        };
        self.dialog = Some(Dialog::SaveAs { doc_id: doc.id, input, error: None, close_after: false });
    }

    fn close(&mut self, index: usize) {
        if self.docs[index].is_dirty() {
            self.dialog = Some(Dialog::ConfirmClose { doc_id: self.docs[index].id });
        } else {
            self.remove(index);
        }
    }

    fn remove(&mut self, index: usize) {
        self.docs.remove(index);
        self.active = match self.active {
            _ if self.docs.is_empty() => None,
            Some(a) if a > index || a == self.docs.len() => Some(a - 1),
            other => other,
        };
        self.focus_editor = true;
    }

    /// Sets the active tab's language by hand (None: back to automatic),
    /// remembered for its file in state.toml.
    fn set_language(&mut self, forced: Option<String>) {
        let Some(i) = self.active else { return };
        let doc = &mut self.docs[i];
        doc.forced = forced;
        doc.language = self.syntaxes.detect(doc.path.as_deref(), &doc.text, doc.forced.as_deref());
        let msg = match &doc.forced {
            Some(_) => format!("Syntax: {}", doc.language.name),
            None => format!("Auto-detect: {}", doc.language.label()),
        };
        let path = doc.path.clone();
        let forced = doc.forced.clone();
        match path.map(|p| self.remember_language(&p, forced.as_deref())) {
            Some(Err(e)) => self.error(e),
            _ => self.info(msg),
        }
    }

    fn remember_language(&mut self, path: &Path, language: Option<&str>) -> Result<(), String> {
        self.state.set(path, language);
        self.state.save(&self.config_dir)
    }

    /// Points `base` in theme.toml at another theme, creating the file if needed.
    fn set_theme(&mut self, ctx: &egui::Context, name: &str) {
        let result = config::ensure(&self.config_dir, config::THEME).and_then(|path| {
            let text = std::fs::read_to_string(&path)?;
            let line = format!("base = \"{name}\"");
            let re = regex::Regex::new(r"(?m)^[ \t]*base[ \t]*=.*$").expect("valid regex");
            let text = if re.is_match(&text) {
                re.replace(&text, regex::NoExpand(&line)).into_owned()
            } else {
                format!("{line}\n{text}")
            };
            std::fs::write(&path, text)
        });
        match result {
            Ok(()) => {
                self.reload(ctx, false);
                if self.syntaxes.problems.is_empty() {
                    self.info(format!("Theme: {}", self.syntaxes.theme_name()));
                }
            }
            Err(e) => self.error(format!("Can't write {}: {e}", config::THEME)),
        }
    }

    fn open_config(&mut self, name: &str) {
        match config::ensure(&self.config_dir, name) {
            Ok(path) => {
                // A file made from its template changes nothing; don't announce a reload.
                self.watch = config::Watch::new(&self.config_dir, self.syntaxes.extra_files.clone());
                self.open_file(&path);
            }
            Err(e) => self.error(format!("Can't create {name}: {e}")),
        }
    }

    fn add_folder(&mut self, path: &Path) {
        if !self.roots.iter().any(|r| r.path == path) {
            self.roots.push(Node::new(path));
        }
    }

    fn refresh_roots(&mut self, inside: Option<&Path>) {
        for root in &mut self.roots {
            if inside.map_or(true, |p| p.starts_with(&root.path)) {
                *root = Node::new(&root.path.clone());
            }
        }
    }

    fn default_dir(&self) -> PathBuf {
        self.roots
            .first()
            .map(|r| r.path.clone())
            .or_else(|| {
                let cwd = std::env::current_dir().ok()?;
                // Finder launches .app bundles with cwd = "/"; prefer $HOME.
                if cfg!(target_os = "macos") && cwd == Path::new("/") {
                    std::env::var_os("HOME").map(PathBuf::from).or(Some(cwd))
                } else {
                    Some(cwd)
                }
            })
            .unwrap_or_default()
    }

    fn apply(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::NewFile => self.new_file(),
            Action::OpenFolder => {
                if cfg!(target_os = "macos") {
                    if self.folder_pick.is_none() {
                        let (tx, rx) = std::sync::mpsc::channel();
                        self.folder_pick = Some(rx);
                        let ctx = ctx.clone();
                        std::thread::spawn(move || {
                            let picked = pick_folder_macos();
                            let _ = tx.send(picked);
                            ctx.request_repaint();
                        });
                    }
                } else {
                    let input = self.default_dir().display().to_string();
                    self.dialog = Some(Dialog::OpenFolder { input, error: None });
                }
            }
            Action::OpenFile(p) => self.open_file(&p),
            Action::Activate(i) => self.activate(i),
            Action::Save => {
                if let Some(i) = self.active {
                    self.save(i, false);
                }
            }
            Action::SaveAs => {
                if let Some(i) = self.active {
                    self.save_as_dialog(i);
                }
            }
            Action::Close(i) => self.close(i),
            Action::RefreshTree => self.refresh_roots(None),
            Action::RemoveFolder(i) => {
                self.roots.remove(i);
            }
            Action::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Action::Palette(query) => self.palette = Some(Palette::new(&query)),
            Action::ClosePalette => {
                self.palette = None;
                self.focus_editor = true;
            }
            Action::Run(command) => self.run(ctx, command),
            Action::OpenFind(replace) => self.open_find(ctx, replace),
            Action::Find(a) => self.find_action(ctx, a),
            Action::SelectNext => self.select_next(ctx),
            Action::AddCursor { up } => self.add_cursor(ctx, up),
            Action::Zoom(step) => self.zoom(step),
            Action::NewEntry { dir, folder } => {
                self.dialog = Some(Dialog::NewEntry { dir, folder, input: String::new(), error: None });
            }
            Action::Delete(path) => self.dialog = Some(Dialog::Delete { path, error: None }),
            Action::RefreshDir(dir) => self.refresh_dir(&dir),
            Action::NewTerminal(dir) => {
                let dir = dir.unwrap_or_else(|| self.terminal_dir());
                let id = self.take_id();
                self.terms.push(Session::new(id, dir, None));
                term::assign_names(&mut self.terms);
                self.save_terms();
                self.show_terminal(ctx, id);
            }
            Action::ShowTerminal(id) => self.show_terminal(ctx, id),
            Action::RenameTerminal(id) => {
                if let Some(t) = self.terms.iter().find(|t| t.id == id) {
                    self.dialog = Some(Dialog::RenameTerminal { id, input: t.name().to_owned() });
                }
            }
            Action::RestartTerminal(id) => {
                let settings = self.term_settings.clone();
                if let Some(t) = self.terms.iter_mut().find(|t| t.id == id) {
                    t.start(&settings, ctx);
                }
                self.show_terminal(ctx, id);
            }
            Action::CloseTerminal(id) => match self.terms.iter().find(|t| t.id == id) {
                Some(t) if t.status() == Status::Running => self.dialog = Some(Dialog::CloseTerminal { id }),
                Some(_) => self.close_terminal(id),
                None => {}
            },
            Action::OpenAt { path, line, column } => {
                self.open_file(&path);
                if let (Some(i), Some(line)) = (self.active, line) {
                    let doc = &mut self.docs[i];
                    if doc.path.as_deref() == Some(path.as_path()) {
                        let at = char_at(&doc.text, line, column.unwrap_or(1));
                        doc.select = Some(Sel::caret(at));
                        doc.scroll = true;
                    }
                }
            }
            Action::FindInFolder(dir) => {
                let query = self.find.as_ref().map(|f| f.query.text.clone());
                match &mut self.find {
                    Some(f) => f.reopen(None, false, Some(dir)),
                    None => self.find = Some(FindBar::new(query.unwrap_or_default(), false, Some(dir))),
                }
            }
        }
    }

    // ---- terminals ---------------------------------------------------------

    /// Folder for a new terminal: the sidebar folder holding the current file.
    fn terminal_dir(&self) -> PathBuf {
        let file = self.active.and_then(|i| self.docs[i].path.as_deref());
        file.and_then(|f| self.roots.iter().find(|r| f.starts_with(&r.path)).map(|r| r.path.clone()))
            .or_else(|| file.and_then(Path::parent).map(Path::to_path_buf))
            .unwrap_or_else(|| self.default_dir())
    }

    fn show_terminal(&mut self, ctx: &egui::Context, id: u64) {
        let settings = self.term_settings.clone();
        let Some(t) = self.terms.iter_mut().find(|t| t.id == id) else { return };
        if t.status() == Status::NotStarted {
            t.start(&settings, ctx);
        }
        self.shown_term = Some(id);
        self.focus_term = true;
    }

    fn close_terminal(&mut self, id: u64) {
        let Some(i) = self.terms.iter().position(|t| t.id == id) else { return };
        self.terms.remove(i);
        term::assign_names(&mut self.terms);
        if self.shown_term == Some(id) {
            self.shown_term = None;
            self.focus_editor = true;
        }
        self.save_terms();
    }

    /// Remembers the sessions (folder and name) for next time.
    fn save_terms(&mut self) {
        self.state.terminals = self
            .terms
            .iter()
            .map(|t| config::SavedTerminal { folder: t.folder.clone(), name: t.custom_name.clone() })
            .collect();
        if let Err(e) = self.state.save(&self.config_dir) {
            self.error(e);
        }
    }

    fn term_theme(&self) -> term::view::Theme {
        let e = &self.syntaxes.editor;
        term::view::Theme::new(e.background, e.foreground, e.caret, e.selection)
    }

    /// Commands still running in terminals, as "cmd (name)".
    fn busy_terminals(&self) -> Vec<String> {
        self.terms
            .iter()
            .filter(|t| t.status() == Status::Running)
            .map(|t| format!("{} ({})", t.running.as_deref().unwrap_or("?"), t.name()))
            .collect()
    }

    // ---- editing: find, cursors, font --------------------------------------

    /// The active tab's selection: the primary cursor's, with several.
    fn selection(&self, ctx: &egui::Context, index: usize) -> Sel {
        let doc = &self.docs[index];
        if let Some(m) = &doc.multi {
            return m.primary();
        }
        editing::selection(ctx, editor_id(doc.id)).unwrap_or(Sel::caret(doc.cursor))
    }

    fn open_find(&mut self, ctx: &egui::Context, replace: bool) {
        // A one-line selection becomes the query, as in Sublime.
        let prefill = self.active.and_then(|i| {
            let sel = self.selection(ctx, i);
            let text = &self.docs[i].text;
            let map = CharMap::new(text);
            let picked = &text[map.byte(sel.start())..map.byte(sel.end())];
            (!picked.is_empty() && !picked.contains('\n') && picked.len() < 300).then(|| picked.to_owned())
        });
        match &mut self.find {
            Some(f) => f.reopen(prefill, replace, None),
            None => self.find = Some(FindBar::new(prefill.unwrap_or_default(), replace, None)),
        }
    }

    fn find_action(&mut self, ctx: &egui::Context, action: BarAction) {
        let sel = self.active.map(|i| self.selection(ctx, i));
        let Some(bar) = self.find.as_mut() else { return };
        match action {
            BarAction::Close => {
                self.find = None;
                self.focus_editor = true;
                return;
            }
            BarAction::SearchFolder => {
                bar.start_folder_search();
                return;
            }
            BarAction::OpenHit(k) => {
                let Some(hit) = bar.results.hits.get(k).cloned() else { return };
                self.open_file(&hit.path);
                if let Some(i) = self.active.filter(|&i| self.docs[i].path.as_deref() == Some(hit.path.as_path())) {
                    let doc = &mut self.docs[i];
                    let line_start: usize = doc.text.split_inclusive('\n').take(hit.line).map(str::len).sum();
                    let map = CharMap::new(&doc.text);
                    let start = line_start + hit.column;
                    doc.multi = None;
                    doc.select = Some(Sel::new(map.char(start), map.char(start + hit.len)));
                    self.focus_editor = true;
                }
                return;
            }
            _ => {}
        }
        let (Some(i), Some(sel)) = (self.active, sel) else { return };
        let doc = &mut self.docs[i];
        bar.refresh(doc.id, doc.text_hash(), &doc.text);
        let pick = |doc: &mut Document, range: &std::ops::Range<usize>| {
            doc.multi = None;
            doc.select = Some(Sel::new(range.start, range.end));
        };
        let none = bar.char_matches.is_empty();
        match action {
            BarAction::FindNext => {
                if let Some(k) = find::next_after(&bar.char_matches, sel.end()) {
                    pick(doc, &bar.char_matches[k]);
                }
            }
            BarAction::FindPrev => {
                if let Some(k) = find::prev_before(&bar.char_matches, sel.start()) {
                    pick(doc, &bar.char_matches[k]);
                }
            }
            BarAction::FindAll => {
                if let Some(m) = Multi::from_ranges(&bar.char_matches, sel.start()) {
                    doc.select = Some(m.primary());
                    doc.multi = m.is_multi().then_some(m);
                    self.focus_editor = true;
                }
            }
            BarAction::ReplaceNext => {
                let current = bar.char_matches.iter().position(|r| *r == sel.range());
                match (current, &bar.regex) {
                    (Some(k), Some(re)) => {
                        let bytes = bar.matches[k].clone();
                        let with = bar.query.replacement(re, &doc.text, &bytes, &bar.replace);
                        doc.text.replace_range(bytes, &with);
                        let caret = bar.char_matches[k].start + with.chars().count();
                        bar.refresh(doc.id, doc.text_hash(), &doc.text);
                        match find::next_after(&bar.char_matches, caret) {
                            Some(n) => pick(doc, &bar.char_matches[n]),
                            None => pick(doc, &(caret..caret)),
                        }
                        text_edited(doc);
                    }
                    _ => {
                        if let Some(k) = find::next_after(&bar.char_matches, sel.end()) {
                            pick(doc, &bar.char_matches[k]);
                        }
                    }
                }
            }
            BarAction::ReplaceAll => {
                if let Some(re) = bar.regex.clone() {
                    let (text, n) = find::replace_all(&bar.query, &re, &doc.text, &bar.replace);
                    if n > 0 {
                        doc.text = text;
                        let len = doc.text.chars().count();
                        pick(doc, &(sel.start().min(len)..sel.start().min(len)));
                        text_edited(doc);
                        bar.refresh(doc.id, doc.text_hash(), &doc.text);
                    }
                    self.info(format!("Replaced {n} {}", if n == 1 { "match" } else { "matches" }));
                    return;
                }
            }
            _ => {}
        }
        if none && !bar.query.text.is_empty() && bar.error.is_none() {
            self.info("No matches");
        }
    }

    fn select_next(&mut self, ctx: &egui::Context) {
        let Some(i) = self.active else { return };
        let sel = self.selection(ctx, i);
        let doc = &mut self.docs[i];
        let fresh = doc.multi.is_none();
        let multi = doc.multi.get_or_insert_with(|| Multi::new(sel));
        if fresh && doc.word_sel == Some(sel) {
            multi.whole_word = true;
        }
        let found = multi.select_next(&doc.text);
        let primary = multi.primary();
        let single = !multi.is_multi();
        if single {
            // Ctrl+D on a bare caret selected its word: remember it for the next Ctrl+D.
            doc.word_sel = multi.whole_word.then_some(primary);
            doc.multi = None;
        }
        doc.select = Some(primary);
        if !found {
            self.info("No more matches");
        }
    }

    fn add_cursor(&mut self, ctx: &egui::Context, up: bool) {
        let Some(i) = self.active else { return };
        let sel = self.selection(ctx, i);
        let doc = &mut self.docs[i];
        let multi = doc.multi.get_or_insert_with(|| Multi::new(sel));
        multi.add_line(&doc.text, up);
        doc.select = Some(multi.primary());
        if !multi.is_multi() {
            doc.multi = None;
        }
    }

    fn zoom(&mut self, step: i8) {
        let size = match step {
            0 => FONT_SIZE,
            s => self.font_size + f32::from(s),
        };
        self.font_size = size.clamp(*FONT_SIZES.start(), *FONT_SIZES.end());
        self.state.font_size = (self.font_size != FONT_SIZE).then_some(self.font_size);
        self.info(format!("Font size {}", self.font_size));
        if let Err(e) = self.state.save(&self.config_dir) {
            self.error(e);
        }
    }

    // ---- folder tree: new, delete, refresh ---------------------------------

    fn refresh_dir(&mut self, dir: &Path) {
        for root in &mut self.roots {
            if let Some(node) = root.find_mut(dir) {
                node.reload();
            }
        }
    }

    /// Creates a file or folder named `name` (may contain subfolders) in `dir`.
    fn create_entry(&mut self, dir: &Path, name: &str, folder: bool) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Type a name".into());
        }
        let path = dir.join(name);
        if path.exists() {
            return Err(format!("{} already exists", path.display()));
        }
        let made = if folder {
            std::fs::create_dir_all(&path)
        } else {
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::File::create_new(&path).map(|_| ()))
        };
        made.map_err(|e| format!("Can't create {}: {e}", path.display()))?;
        self.refresh_dir(dir);
        if folder {
            self.info(format!("Created {}", path.display()));
        } else {
            self.open_file(&path);
        }
        Ok(())
    }

    /// Deletes a file or folder from disk and closes its tabs.
    fn delete_entry(&mut self, path: &Path) -> Result<(), String> {
        let result = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
        result.map_err(|e| format!("Can't delete {}: {e}", path.display()))?;
        while let Some(i) = self.docs.iter().position(|d| d.path.as_deref().is_some_and(|p| p.starts_with(path))) {
            self.remove(i);
        }
        if let Some(parent) = path.parent() {
            self.refresh_dir(parent);
        }
        self.info(format!("Deleted {}", path.display()));
        Ok(())
    }

    fn run(&mut self, ctx: &egui::Context, command: Command) {
        match command {
            Command::SetSyntax(name) => self.set_language(Some(name)),
            Command::AutoDetect => self.set_language(None),
            Command::ShowScope => self.show_scope = !self.show_scope,
            Command::SetTheme(name) => self.set_theme(ctx, &name),
            Command::OpenConfig(name) => self.open_config(name),
            Command::OpenConfigFolder => match std::fs::create_dir_all(&self.config_dir) {
                Ok(()) => self.add_folder(&self.config_dir.clone()),
                Err(e) => self.error(format!("Can't create {}: {e}", self.config_dir.display())),
            },
            Command::ReloadConfig => self.reload(ctx, true),
            Command::ShowProblems => self.dialog = Some(Dialog::Problems),
            Command::NewFile => self.apply(ctx, Action::NewFile),
            Command::AddFolder => self.apply(ctx, Action::OpenFolder),
            Command::Save => self.apply(ctx, Action::Save),
            Command::SaveAs => self.apply(ctx, Action::SaveAs),
            Command::CloseTab => {
                if let Some(i) = self.active {
                    self.close(i);
                }
            }
            Command::Quit => self.apply(ctx, Action::Quit),
            Command::Find => self.apply(ctx, Action::OpenFind(false)),
            Command::Replace => self.apply(ctx, Action::OpenFind(true)),
            Command::FindNext => self.apply(ctx, Action::Find(BarAction::FindNext)),
            Command::FindPrev => self.apply(ctx, Action::Find(BarAction::FindPrev)),
            Command::SelectNext => self.apply(ctx, Action::SelectNext),
            Command::CursorUp => self.apply(ctx, Action::AddCursor { up: true }),
            Command::CursorDown => self.apply(ctx, Action::AddCursor { up: false }),
            Command::ZoomIn => self.apply(ctx, Action::Zoom(1)),
            Command::ZoomOut => self.apply(ctx, Action::Zoom(-1)),
            Command::ZoomReset => self.apply(ctx, Action::Zoom(0)),
            Command::NewTerminal => self.apply(ctx, Action::NewTerminal(None)),
            Command::ShowTerminal(id) => self.apply(ctx, Action::ShowTerminal(id)),
            Command::RenameTerminal | Command::RestartTerminal | Command::CloseTerminal => {
                if let Some(id) = self.shown_term {
                    let action = match command {
                        Command::RenameTerminal => Action::RenameTerminal(id),
                        Command::RestartTerminal => Action::RestartTerminal(id),
                        _ => Action::CloseTerminal(id),
                    };
                    self.apply(ctx, action);
                }
            }
        }
    }

    /// Everything the palette offers, for the active tab.
    fn palette_items(&self) -> Vec<Item> {
        let shortcut = |sc: &KeyboardShortcut| format_shortcut(sc);
        let mut items = Vec::new();
        let folder = term::folder_name(&self.terminal_dir());
        items.push(Item::new("Terminal: New Terminal", format!("in {folder}"), Command::NewTerminal));
        for t in &self.terms {
            let hint = match t.status() {
                Status::Running => format!("running {}", t.running.as_deref().unwrap_or("")),
                Status::Exited(_) => "exited".into(),
                _ if self.shown_term == Some(t.id) => "current".into(),
                _ => String::new(),
            };
            items.push(Item::new(format!("Terminal: {}", t.name()), hint, Command::ShowTerminal(t.id)));
        }
        if self.shown_term.is_some() {
            items.push(Item::new("Terminal: Rename…", "", Command::RenameTerminal));
            items.push(Item::new("Terminal: Restart", "", Command::RestartTerminal));
            items.push(Item::new("Terminal: Close", "", Command::CloseTerminal));
        }
        if let Some(doc) = self.active.map(|i| &self.docs[i]).filter(|_| self.shown_term.is_none()) {
            let auto_hint = if doc.forced.is_none() { format!("current: {}", doc.language.name) } else { String::new() };
            items.push(Item::new("Set Syntax: Auto-detect", auto_hint, Command::AutoDetect));
            for name in self.syntaxes.names() {
                let hint = if doc.forced.as_deref() == Some(name.as_str()) { "current" } else { "" };
                items.push(Item::new(format!("Set Syntax: {name}"), hint, Command::SetSyntax(name)));
            }
            let scope_label = if self.show_scope { "View: Hide Scope Name" } else { "View: Show Scope Name" };
            items.push(Item::new(scope_label, shortcut(&SC_SCOPE), Command::ShowScope));
            items.push(Item::new("File: Save", shortcut(&SC_SAVE), Command::Save));
            items.push(Item::new("File: Save As…", shortcut(&SC_SAVE_AS), Command::SaveAs));
            items.push(Item::new("File: Close Tab", shortcut(&SC_CLOSE), Command::CloseTab));
            items.push(Item::new("Find: Find…", shortcut(&SC_FIND), Command::Find));
            items.push(Item::new("Find: Find and Replace…", shortcut(&SC_REPLACE), Command::Replace));
            items.push(Item::new("Find: Find Next", shortcut(&SC_FIND_NEXT), Command::FindNext));
            items.push(Item::new("Find: Find Previous", shortcut(&SC_FIND_PREV), Command::FindPrev));
            items.push(Item::new("Selection: Select Next Occurrence", shortcut(&SC_SELECT_NEXT), Command::SelectNext));
            items.push(Item::new("Selection: Add Cursor Above", shortcut(&SC_CURSOR_UP), Command::CursorUp));
            items.push(Item::new("Selection: Add Cursor Below", shortcut(&SC_CURSOR_DOWN), Command::CursorDown));
        }
        items.push(Item::new("View: Font Size Bigger", shortcut(&SC_ZOOM_IN), Command::ZoomIn));
        items.push(Item::new("View: Font Size Smaller", shortcut(&SC_ZOOM_OUT), Command::ZoomOut));
        items.push(Item::new("View: Font Size Reset", shortcut(&SC_ZOOM_RESET), Command::ZoomReset));
        for name in &self.theme_names {
            let hint = if name == self.syntaxes.theme_name() { "current" } else { "" };
            items.push(Item::new(format!("Theme: {name}"), hint, Command::SetTheme(name.clone())));
        }
        items.push(Item::new("Preferences: Theme (theme.toml)", "", Command::OpenConfig(config::THEME)));
        items.push(Item::new("Preferences: Languages (languages.toml)", "", Command::OpenConfig(config::LANGUAGES)));
        items.push(Item::new("Preferences: Detect Rules (detect.toml)", "", Command::OpenConfig(config::DETECT)));
        items.push(Item::new("Preferences: Terminal (terminal.toml)", "", Command::OpenConfig(config::TERMINAL)));
        items.push(Item::new("Preferences: Open Config Folder", "", Command::OpenConfigFolder));
        items.push(Item::new("Preferences: Reload Config", "", Command::ReloadConfig));
        if !self.syntaxes.problems.is_empty() {
            let n = self.syntaxes.problems.len();
            items.push(Item::new("Preferences: Config Problems", format!("{n}"), Command::ShowProblems));
        }
        items.push(Item::new("File: New File", shortcut(&SC_NEW), Command::NewFile));
        items.push(Item::new("File: Add Folder…", shortcut(&SC_OPEN), Command::AddFolder));
        items.push(Item::new("File: Quit", shortcut(&SC_QUIT), Command::Quit));
        items
    }

    // ---- frame ---------------------------------------------------------

    fn shortcuts(&self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if self.dialog.is_some() {
            return;
        }
        let palette_open = self.palette.is_some();
        let in_terminal = self.shown_term.is_some();
        let mut close_palette = false;
        ctx.input_mut(|i| {
            // Most specific first: extra Shift or Alt doesn't stop a shortcut matching.
            if i.consume_shortcut(&SC_SCOPE) {
                actions.push(Action::Run(Command::ShowScope));
            }
            // In a terminal Ctrl+P belongs to the shell (previous command).
            if i.consume_shortcut(&SC_PALETTE) || (!in_terminal && i.consume_shortcut(&SC_PALETTE_ALT)) {
                if palette_open {
                    close_palette = true;
                } else {
                    actions.push(Action::Palette(String::new()));
                }
            }
        });
        if close_palette {
            actions.push(Action::ClosePalette);
        }
        if palette_open {
            return;
        }
        if in_terminal {
            // Every other key goes to the shell; only the font size stays.
            ctx.input_mut(|i| {
                if i.consume_shortcut(&SC_ZOOM_IN) || i.consume_shortcut(&SC_ZOOM_IN_PLUS) {
                    actions.push(Action::Zoom(1));
                }
                if i.consume_shortcut(&SC_ZOOM_OUT) {
                    actions.push(Action::Zoom(-1));
                }
                if i.consume_shortcut(&SC_ZOOM_RESET) {
                    actions.push(Action::Zoom(0));
                }
            });
            return;
        }
        ctx.input_mut(|i| {
            // Most specific first (see above).
            if i.consume_shortcut(&SC_REPLACE) {
                actions.push(Action::OpenFind(true));
            }
            if i.consume_shortcut(&SC_FIND) {
                actions.push(Action::OpenFind(false));
            }
            if i.consume_shortcut(&SC_FIND_PREV) {
                actions.push(Action::Find(BarAction::FindPrev));
            }
            if i.consume_shortcut(&SC_FIND_NEXT) {
                actions.push(Action::Find(BarAction::FindNext));
            }
            if i.consume_shortcut(&SC_ZOOM_IN) || i.consume_shortcut(&SC_ZOOM_IN_PLUS) {
                actions.push(Action::Zoom(1));
            }
            if i.consume_shortcut(&SC_ZOOM_OUT) {
                actions.push(Action::Zoom(-1));
            }
            if i.consume_shortcut(&SC_ZOOM_RESET) {
                actions.push(Action::Zoom(0));
            }
            if self.active.is_some() {
                if i.consume_shortcut(&SC_SELECT_NEXT) {
                    actions.push(Action::SelectNext);
                }
                if i.consume_shortcut(&SC_CURSOR_UP) {
                    actions.push(Action::AddCursor { up: true });
                }
                if i.consume_shortcut(&SC_CURSOR_DOWN) {
                    actions.push(Action::AddCursor { up: false });
                }
            }
            // Shift+Ctrl+S must be checked before Ctrl+S.
            if i.consume_shortcut(&SC_SAVE_AS) {
                actions.push(Action::SaveAs);
            }
            if i.consume_shortcut(&SC_SAVE) {
                actions.push(Action::Save);
            }
            if i.consume_shortcut(&SC_NEW) {
                actions.push(Action::NewFile);
            }
            if i.consume_shortcut(&SC_OPEN) {
                actions.push(Action::OpenFolder);
            }
            if i.consume_shortcut(&SC_QUIT) {
                actions.push(Action::Quit);
            }
            if let Some(a) = self.active {
                let n = self.docs.len();
                if i.consume_shortcut(&SC_CLOSE) {
                    actions.push(Action::Close(a));
                }
                if i.consume_shortcut(&SC_NEXT) {
                    actions.push(Action::Activate((a + 1) % n));
                }
                if i.consume_shortcut(&SC_PREV) {
                    actions.push(Action::Activate((a + n - 1) % n));
                }
            }
        });
    }

    fn menu_bar(&self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::TopBottomPanel::top("menu")
            .frame(egui::Frame::default().fill(MENU_BG).inner_margin(4.0))
            .show(ctx, |ui| {
                egui::menu::bar(ui, |ui| {
                    ui.menu_button("File", |ui| {
                        let mut item = |ui: &mut egui::Ui, label: &str, sc: &KeyboardShortcut, action: Option<Action>| {
                            let button = egui::Button::new(label).shortcut_text(ui.ctx().format_shortcut(sc));
                            if ui.add_enabled(action.is_some(), button).clicked() {
                                actions.extend(action);
                                ui.close_menu();
                            }
                        };
                        let active = self.active;
                        item(ui, "New File", &SC_NEW, Some(Action::NewFile));
                        item(ui, "Add Folder…", &SC_OPEN, Some(Action::OpenFolder));
                        item(ui, "Save", &SC_SAVE, active.map(|_| Action::Save));
                        item(ui, "Save As…", &SC_SAVE_AS, active.map(|_| Action::SaveAs));
                        item(ui, "Close Tab", &SC_CLOSE, active.map(Action::Close));
                        ui.separator();
                        item(ui, "Quit", &SC_QUIT, Some(Action::Quit));
                    });
                    ui.menu_button("Find", |ui| {
                        let has_doc = self.active.is_some();
                        let entries = [
                            ("Find…", &SC_FIND, Action::OpenFind(false)),
                            ("Find and Replace…", &SC_REPLACE, Action::OpenFind(true)),
                            ("Find Next", &SC_FIND_NEXT, Action::Find(BarAction::FindNext)),
                            ("Find Previous", &SC_FIND_PREV, Action::Find(BarAction::FindPrev)),
                            ("Select Next Occurrence", &SC_SELECT_NEXT, Action::SelectNext),
                            ("Add Cursor Above", &SC_CURSOR_UP, Action::AddCursor { up: true }),
                            ("Add Cursor Below", &SC_CURSOR_DOWN, Action::AddCursor { up: false }),
                        ];
                        for (k, (label, sc, action)) in entries.into_iter().enumerate() {
                            if k == 4 {
                                ui.separator();
                            }
                            let button = egui::Button::new(label).shortcut_text(ui.ctx().format_shortcut(sc));
                            if ui.add_enabled(has_doc, button).clicked() {
                                actions.push(action);
                                ui.close_menu();
                            }
                        }
                    });
                    ui.menu_button("View", |ui| {
                        let palette = egui::Button::new("Command Palette…")
                            .shortcut_text(ui.ctx().format_shortcut(&SC_PALETTE));
                        if ui.add(palette).clicked() {
                            actions.push(Action::Palette(String::new()));
                            ui.close_menu();
                        }
                        let syntax = egui::Button::new("Set Syntax…");
                        if ui.add_enabled(self.active.is_some(), syntax).clicked() {
                            actions.push(Action::Palette("Set Syntax: ".into()));
                            ui.close_menu();
                        }
                        for (label, sc, step) in [("Font Size Bigger", &SC_ZOOM_IN, 1), ("Font Size Smaller", &SC_ZOOM_OUT, -1), ("Font Size Reset", &SC_ZOOM_RESET, 0)] {
                            let b = egui::Button::new(label).shortcut_text(ui.ctx().format_shortcut(sc));
                            if ui.add(b).clicked() {
                                actions.push(Action::Zoom(step));
                                ui.close_menu();
                            }
                        }
                        ui.separator();
                        let label = if self.show_scope { "Hide Scope Name" } else { "Show Scope Name" };
                        let scope = egui::Button::new(label).shortcut_text(ui.ctx().format_shortcut(&SC_SCOPE));
                        if ui.add(scope).clicked() {
                            actions.push(Action::Run(Command::ShowScope));
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Terminal", |ui| {
                        if ui.button("New Terminal").on_hover_text(format!("In {}", self.terminal_dir().display())).clicked() {
                            actions.push(Action::NewTerminal(None));
                            ui.close_menu();
                        }
                        if !self.terms.is_empty() {
                            ui.separator();
                        }
                        for t in &self.terms {
                            if ui.selectable_label(self.shown_term == Some(t.id), t.name()).clicked() {
                                actions.push(Action::ShowTerminal(t.id));
                                ui.close_menu();
                            }
                        }
                        ui.separator();
                        let shown = self.shown_term;
                        for (label, make) in [
                            ("Rename…", Action::RenameTerminal as fn(u64) -> Action),
                            ("Restart", Action::RestartTerminal),
                            ("Close", Action::CloseTerminal),
                        ] {
                            if ui.add_enabled(shown.is_some(), egui::Button::new(label)).clicked() {
                                actions.extend(shown.map(make));
                                ui.close_menu();
                            }
                        }
                    });
                    ui.menu_button("Preferences", |ui| {
                        let entries = [
                            ("Select Theme…", Action::Palette("Theme: ".into())),
                            ("Theme (theme.toml)", Action::Run(Command::OpenConfig(config::THEME))),
                            ("Languages (languages.toml)", Action::Run(Command::OpenConfig(config::LANGUAGES))),
                            ("Detect Rules (detect.toml)", Action::Run(Command::OpenConfig(config::DETECT))),
                            ("Terminal (terminal.toml)", Action::Run(Command::OpenConfig(config::TERMINAL))),
                            ("Open Config Folder", Action::Run(Command::OpenConfigFolder)),
                            ("Reload Config", Action::Run(Command::ReloadConfig)),
                        ];
                        for (label, action) in entries {
                            if ui.button(label).clicked() {
                                actions.push(action);
                                ui.close_menu();
                            }
                        }
                        if !self.syntaxes.problems.is_empty() && ui.button("Config Problems…").clicked() {
                            actions.push(Action::Run(Command::ShowProblems));
                            ui.close_menu();
                        }
                    });
                });
            });
    }

    fn status_bar(&self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::TopBottomPanel::bottom("status")
            .frame(egui::Frame::default().fill(MENU_BG).inner_margin(egui::Margin::symmetric(8, 3)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let shown = self.shown_term.and_then(|id| self.terms.iter().find(|t| t.id == id));
                    if let Some(t) = shown {
                        ui.label(t.where_now());
                    }
                    if let Some(doc) = self.active.map(|i| &self.docs[i]).filter(|_| shown.is_none()) {
                        let path = match &doc.path {
                            Some(p) => p.display().to_string(),
                            None => "untitled".into(),
                        };
                        let state = if doc.is_dirty() { " — modified" } else { "" };
                        ui.label(format!("{path}{state}"));
                    }
                    if let Some((msg, is_error, _)) = &self.message {
                        ui.separator();
                        let color = if *is_error { ERROR_FG } else { Color32::LIGHT_GREEN };
                        ui.label(RichText::new(msg).color(color));
                    }
                    let problems = self.syntaxes.problems.len();
                    if problems > 0 {
                        ui.separator();
                        let text = if problems == 1 { "1 config problem".into() } else { format!("{problems} config problems") };
                        let r = ui.add(egui::Label::new(RichText::new(text).color(ERROR_FG)).sense(egui::Sense::click()));
                        if r.on_hover_text("Click to see them").clicked() {
                            actions.push(Action::Run(Command::ShowProblems));
                        }
                    }
                    if let Some(t) = shown {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(engine) = &t.engine {
                                let (cols, lines) = engine.size();
                                ui.label(format!("{cols}×{lines}"));
                                ui.separator();
                            }
                            if let Some(l) = &t.launch {
                                ui.label(&l.program).on_hover_text("Change it in Preferences → Terminal (terminal.toml)");
                                ui.separator();
                            }
                            ui.label(RichText::new(format!("Terminal: {}", t.name())).color(ACCENT));
                        });
                    }
                    if let Some(doc) = self.active.map(|i| &self.docs[i]).filter(|_| shown.is_none()) {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let language = ui
                                .add(egui::Label::new(doc.language.label()).sense(egui::Sense::click()))
                                .on_hover_text(doc.language.explain());
                            if language.clicked() {
                                actions.push(Action::Palette("Set Syntax: ".into()));
                            }
                            ui.separator();
                            ui.label(format!("Line {}, Column {}", doc.line, doc.column));
                            if let Some(m) = &doc.multi {
                                ui.separator();
                                ui.label(RichText::new(format!("{} selections", m.sels.len())).color(Color32::from_rgb(0xff, 0xd2, 0x7a)))
                                    .on_hover_text("Esc or a click goes back to one cursor");
                            }
                            if self.show_scope {
                                ui.separator();
                                let offset = doc.text.char_indices().nth(doc.cursor).map_or(doc.text.len(), |(b, _)| b);
                                let scopes = if doc.language.is_plain() {
                                    Some("text.plain".to_owned())
                                } else {
                                    doc.highlight.scopes_at(&self.syntaxes, &doc.text, offset)
                                };
                                let text = scopes.clone().unwrap_or_else(|| "…".into());
                                let r = ui
                                    .add(egui::Label::new(RichText::new(text).monospace().color(Color32::from_rgb(0xff, 0xd2, 0x7a))).sense(egui::Sense::click()).truncate())
                                    .on_hover_text("Scopes at the cursor, innermost last. Click to copy.");
                                if r.clicked() {
                                    if let Some(scopes) = scopes {
                                        ui.ctx().copy_text(scopes);
                                    }
                                }
                            }
                        });
                    }
                });
            });
    }

    fn find_panel(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(bar) = self.find.as_mut() else { return };
        if bar.poll() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let mut current = None;
        if let Some(doc) = self.active.map(|i| &self.docs[i]) {
            bar.refresh(doc.id, doc.text_hash(), &doc.text);
            let sel = doc.multi.as_ref().map(|m| m.primary()).or_else(|| editing::selection(ctx, editor_id(doc.id)));
            current = sel.and_then(|s| bar.char_matches.iter().position(|r| *r == s.range()));
        }
        egui::TopBottomPanel::bottom("find")
            .frame(egui::Frame::default().fill(SIDEBAR_BG).inner_margin(egui::Margin::symmetric(8, 6)))
            .show(ctx, |ui| {
                actions.extend(bar.show(ui, current).into_iter().map(Action::Find));
            });
    }

    fn sidebar(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let active_path = self.active.and_then(|i| self.docs[i].path.clone());
        egui::SidePanel::left("folders")
            .resizable(true)
            .default_width(250.0)
            .frame(egui::Frame::default().fill(SIDEBAR_BG).inner_margin(6.0))
            .show(ctx, |ui| {
                self.terminals_section(ui, actions);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("FOLDERS").strong());
                    if !self.roots.is_empty() {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("⟳").on_hover_text("Refresh").clicked() {
                                actions.push(Action::RefreshTree);
                            }
                        });
                    }
                });
                ui.separator();
                if self.roots.is_empty() {
                    if ui.button("Add Folder…").clicked() {
                        actions.push(Action::OpenFolder);
                    }
                    empty_space_menu(ui, actions);
                } else {
                    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                        for (i, root) in self.roots.iter_mut().enumerate() {
                            let header = egui::CollapsingHeader::new(RichText::new(&root.name).strong())
                                .id_salt(&root.path)
                                .default_open(true)
                                .show(ui, |ui| {
                                    for child in root.children() {
                                        tree_node(ui, child, active_path.as_deref(), actions);
                                    }
                                });
                            header
                                .header_response
                                .on_hover_text(root.path.display().to_string())
                                .context_menu(|ui| {
                                    entry_menu(ui, &root.path, true, true, actions);
                                    ui.separator();
                                    if ui.button("Remove Folder from Sidebar").clicked() {
                                        actions.push(Action::RemoveFolder(i));
                                        ui.close_menu();
                                    }
                                });
                        }
                        empty_space_menu(ui, actions);
                    });
                }
            });
    }

    /// The TERMINALS list at the bottom of the sidebar.
    fn terminals_section(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        egui::TopBottomPanel::bottom("terminals")
            .frame(egui::Frame::default().fill(SIDEBAR_BG).inner_margin(egui::Margin { top: 6, ..Default::default() }))
            .show_separator_line(true)
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("TERMINALS").strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let dir = self.terminal_dir();
                        if ui.small_button("+").on_hover_text(format!("New terminal in {}", dir.display())).clicked() {
                            actions.push(Action::NewTerminal(None));
                        }
                    });
                });
                if self.terms.is_empty() {
                    ui.label(RichText::new("+ opens a shell here; right-click a folder for Open Terminal Here.").weak().small());
                    return;
                }
                let max = (ui.ctx().screen_rect().height() * 0.4).max(80.0);
                // The panel lays out in last frame's height. Without a minimum the
                // scroll area shrinks to it, and the panel never grows to fit new rows.
                let gap = ui.spacing().item_spacing.y;
                let rows: f32 = self.terms.iter().map(|t| row_height(t) + gap).sum::<f32>() - gap;
                let list = egui::ScrollArea::vertical().max_height(max).min_scrolled_height(rows.min(max));
                list.auto_shrink([false, true]).show(ui, |ui| {
                    for t in &self.terms {
                        let r = terminal_row(ui, t, self.shown_term == Some(t.id));
                        if r.double_clicked() {
                            actions.push(Action::RenameTerminal(t.id));
                        } else if r.clicked() {
                            actions.push(Action::ShowTerminal(t.id));
                        }
                        r.on_hover_text(t.folder.display().to_string()).context_menu(|ui| {
                            for (label, action) in [
                                ("Rename…", Action::RenameTerminal(t.id)),
                                ("Restart", Action::RestartTerminal(t.id)),
                                ("Close", Action::CloseTerminal(t.id)),
                            ] {
                                if ui.button(label).clicked() {
                                    actions.push(action);
                                    ui.close_menu();
                                }
                            }
                        });
                    }
                });
            });
    }

    /// Open files as tabs; `selected` is highlighted (none while a terminal shows).
    fn tab_strip(&self, ui: &mut egui::Ui, selected: Option<usize>, actions: &mut Vec<Action>) {
        egui::Frame::default().fill(TABS_BG).inner_margin(4.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::horizontal().show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, doc) in self.docs.iter().enumerate() {
                        let dirty = if doc.is_dirty() { " •" } else { "" };
                        let tab = ui
                            .selectable_label(Some(i) == selected, format!("{}{dirty}", doc.name()))
                            .on_hover_text(doc.path.as_ref().map_or("untitled".into(), |p| p.display().to_string()));
                        if tab.clicked() {
                            actions.push(Action::Activate(i));
                        }
                        if tab.middle_clicked() || ui.small_button("×").clicked() {
                            actions.push(Action::Close(i));
                        }
                        ui.add_space(6.0);
                    }
                });
            });
        });
    }

    /// A terminal filling the editor area: file tabs (none selected), the
    /// session's bar, then the terminal.
    fn terminal_area(&mut self, ui: &mut egui::Ui, id: u64, actions: &mut Vec<Action>) {
        if !self.docs.is_empty() {
            self.tab_strip(ui, None, actions);
        }
        let style = term::view::Style { theme: self.term_theme(), font: FontId::monospace(self.font_size) };
        let take_focus = std::mem::take(&mut self.focus_term) && self.dialog.is_none();
        let Some(t) = self.terms.iter_mut().find(|t| t.id == id) else { return };
        egui::Frame::default().fill(TERM_BAR_BG).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(t.name()).strong().color(Color32::WHITE));
                ui.label(RichText::new(t.where_now()).weak());
                match t.status() {
                    Status::Running => {
                        ui.label(RichText::new(format!("running {}", shorten(t.running.as_deref().unwrap_or(""), 40))).color(RUNNING));
                    }
                    Status::Exited(code) => {
                        let (text, color) = match code {
                            Some(0) => ("exited".to_owned(), RUNNING),
                            Some(c) => (format!("exited with code {c}"), ERROR_FG),
                            None => ("exited".to_owned(), ERROR_FG),
                        };
                        ui.label(RichText::new(text).color(color));
                    }
                    _ => {}
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Close").clicked() {
                        actions.push(Action::CloseTerminal(id));
                    }
                    if ui.small_button("Restart").on_hover_text("End this shell and start a new one here").clicked() {
                        actions.push(Action::RestartTerminal(id));
                    }
                    if ui.small_button("Rename").clicked() {
                        actions.push(Action::RenameTerminal(id));
                    }
                });
            });
        });
        if let Some(error) = &t.error {
            ui.vertical_centered(|ui| {
                ui.add_space(40.0);
                ui.colored_label(ERROR_FG, error);
                ui.label("Check the shell in Preferences → Terminal (terminal.toml), then Restart.");
            });
            return;
        }
        let Some(engine) = t.engine.as_mut() else { return };
        let (cwd, distro, folder) = (t.cwd.clone(), t.distro.clone(), t.folder.clone());
        let resolve = move |p: &str| term::resolve(p, cwd.as_deref(), distro.as_deref(), &folder);
        let exists = |p: &str| resolve(p).is_file();
        let out = term::view::show(ui, egui::Id::new(("terminal", id)), engine, &mut t.view, &style, take_focus, &exists);
        if let Some(text) = out.copy {
            ui.ctx().copy_text(text);
        }
        match out.open {
            Some(term::shell::Target::Url(url)) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
            Some(term::shell::Target::Path { path, line, column }) => {
                actions.push(Action::OpenAt { path: resolve(&path), line, column });
            }
            None => {}
        }
    }

    fn editor_area(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(self.syntaxes.editor.background))
            .show(ctx, |ui| {
                if let Some(id) = self.shown_term {
                    self.terminal_area(ui, id, actions);
                    return;
                }
                let Some(active) = self.active else {
                    let open_sc = ui.ctx().format_shortcut(&SC_OPEN);
                    let new_sc = ui.ctx().format_shortcut(&SC_NEW);
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new(format!("Add a folder ({open_sc}) or create a new file ({new_sc})"))
                                .color(self.syntaxes.editor.gutter),
                        );
                    });
                    return;
                };

                self.tab_strip(ui, Some(active), actions);

                // Editor
                let find = self.find.as_ref().filter(|f| f.folder.is_none());
                let syntaxes = &self.syntaxes;
                let doc = &mut self.docs[active];
                let editor_id = editor_id(doc.id);
                if std::mem::take(&mut doc.fresh) {
                    editing::set_selection(ui.ctx(), editor_id, Sel::caret(0));
                }
                if let Some(sel) = doc.select.take() {
                    editing::set_selection(ui.ctx(), editor_id, sel);
                    doc.scroll = true;
                }
                if std::mem::take(&mut self.focus_editor) {
                    ui.memory_mut(|m| m.request_focus(editor_id));
                }
                let has_focus = ui.memory(|m| m.has_focus(editor_id));
                let mut changed = false;

                // Several cursors: the editing keys go to all of them, not the TextEdit.
                if doc.multi.is_some() {
                    let clicked = ui.input(|i| {
                        i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|p| self.editor_rect.contains(p))
                    });
                    if clicked {
                        doc.multi = None;
                    } else if has_focus && editing::cancels_multi(ui.ctx()) {
                        let primary = doc.multi.take().map(|m| m.primary());
                        if let Some(p) = primary {
                            editing::set_selection(ui.ctx(), editor_id, p);
                        }
                    } else if has_focus {
                        let multi = doc.multi.as_mut().expect("checked above");
                        let (edited, any) = editing::apply_events(ui.ctx(), multi, &mut doc.text);
                        changed |= edited;
                        doc.scroll |= any;
                        editing::set_selection(ui.ctx(), editor_id, multi.primary());
                        if !multi.is_multi() {
                            doc.multi = None;
                        }
                    }
                } else if has_focus && find.is_some() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                    actions.push(Action::Find(BarAction::Close));
                }

                let font = FontId::monospace(self.font_size);
                let colors = syntaxes.editor;
                let fg = colors.foreground;
                let first_line_before = first_line(&doc.text).to_owned();
                let scroll_id = ("scroll", doc.id);
                let current_sel = doc.multi.as_ref().map(|m| m.primary()).or_else(|| editing::selection(ui.ctx(), editor_id));
                let Document { text, highlight: cache, language, multi, scroll, .. } = &mut *doc;
                let colour = !language.is_plain() && text.len() <= highlight::MAX_BYTES;
                let language_name = language.name.clone();
                let mut layouter = |ui: &egui::Ui, text: &str, _wrap: f32| {
                    let job = if colour {
                        if !cache.update(syntaxes, &language_name, text, HIGHLIGHT_BUDGET) {
                            ui.ctx().request_repaint();
                        }
                        cache.layout(text, &font, fg)
                    } else {
                        LayoutJob::simple(text.to_owned(), font.clone(), fg, f32::INFINITY)
                    };
                    ui.fonts(|f| f.layout_job(job))
                };

                let mut cursor = None;
                let mut editor_rect = None;
                egui::ScrollArea::both()
                    .id_salt(scroll_id)
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.add_space(6.0);
                            let lines = text.split('\n').count();
                            let width = lines.to_string().len();
                            let gutter: Vec<String> = (1..=lines).map(|n| format!("{n:>width$}")).collect();
                            ui.add(
                                egui::Label::new(
                                    RichText::new(gutter.join("\n")).font(font.clone()).color(colors.gutter),
                                )
                                .selectable(false),
                            );
                            // Reserved now, filled after: find matches and extra selections go under the text.
                            let under = ui.painter().add(egui::Shape::Noop);
                            let out = egui::TextEdit::multiline(text)
                                .id(editor_id)
                                .code_editor()
                                .frame(false)
                                .lock_focus(true)
                                .margin(egui::Margin::ZERO)
                                .desired_width(f32::INFINITY)
                                .min_size(ui.available_size())
                                .layouter(&mut layouter)
                                .show(ui);
                            cursor = out.cursor_range.map(|r| r.primary.ccursor.index);
                            changed |= out.response.changed();
                            // Keep focus on Escape (egui would drop it), so Escape can
                            // drop the extra cursors or close the find bar.
                            ui.memory_mut(|m| {
                                m.set_focus_lock_filter(
                                    editor_id,
                                    egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true },
                                )
                            });
                            editor_rect = Some(out.response.rect);

                            let rows = editing::Rows::new(&out.galley);
                            let origin = out.galley_pos;
                            let clip = ui.clip_rect();
                            let mut shapes = Vec::new();
                            if let Some(bar) = find {
                                let gold = |a: u8| Color32::from_rgba_unmultiplied(0xff, 0xd2, 0x7a, a);
                                for r in &bar.char_matches {
                                    let current = current_sel.is_some_and(|s| s.range() == *r);
                                    for rect in rows.range_rects(&out.galley, origin, r.clone(), clip) {
                                        if current {
                                            shapes.push(egui::Shape::rect_filled(rect, 2.0, gold(0x60)));
                                            shapes.push(egui::Shape::rect_stroke(rect, 2.0, egui::Stroke::new(1.0_f32, gold(0xff)), egui::StrokeKind::Outside));
                                        } else {
                                            shapes.push(egui::Shape::rect_stroke(rect, 2.0, egui::Stroke::new(1.0_f32, gold(0x90)), egui::StrokeKind::Outside));
                                        }
                                    }
                                }
                            }
                            if let Some(m) = multi.as_ref() {
                                shapes.extend(editing::multi_backgrounds(&rows, &out.galley, origin, m, clip, colors.selection));
                                editing::paint_carets(ui.painter(), &rows, &out.galley, origin, m, colors.caret);
                            }
                            ui.painter().set(under, egui::Shape::Vec(shapes));

                            if std::mem::take(scroll) {
                                let head = multi.as_ref().map(|m| m.primary().head).or(current_sel.map(|s| s.head)).unwrap_or(0);
                                let at = rows.caret(&out.galley, origin, head);
                                ui.scroll_to_rect(at.expand2(egui::vec2(40.0, 0.0)), Some(egui::Align::Center));
                            }
                        });
                    });
                if let Some(r) = editor_rect {
                    self.editor_rect = r;
                }

                // In a buffer whose file name didn't decide its language, typing
                // `<?php` or a shebang switches at once; other edits get a
                // fresh guess once typing pauses.
                if changed && !doc.language.is_settled() {
                    if first_line(&doc.text) != first_line_before {
                        doc.language = syntaxes.detect(doc.path.as_deref(), &doc.text, None);
                        doc.detect_due = None;
                    } else {
                        doc.detect_due = Some(Instant::now() + DETECT_DELAY);
                    }
                }
                if changed {
                    doc.word_sel = None;
                }
                if let Some(index) = cursor {
                    doc.set_cursor(index);
                }
            });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.take() else { return };
        let mut keep = true;
        let mut next: Option<Dialog> = None;

        match dialog {
            Dialog::OpenFolder { mut input, mut error } => {
                let mut submit = false;
                let modal = egui::Modal::new("open_folder".into()).show(ctx, |ui| {
                    ui.heading("Add Folder");
                    let r = ui.add(egui::TextEdit::singleline(&mut input).desired_width(420.0));
                    // Check Enter before taking focus back: Enter is what made the field lose it.
                    submit |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if !submit {
                        r.request_focus();
                    }
                    if let Some(e) = &error {
                        ui.colored_label(ERROR_FG, e);
                    }
                    ui.horizontal(|ui| {
                        submit |= ui.button("Add").clicked();
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                });
                if modal.should_close() {
                    keep = false;
                }
                if submit {
                    let path = expand(&input, &std::env::current_dir().unwrap_or_default());
                    if path.is_dir() {
                        self.add_folder(&path);
                        keep = false;
                    } else {
                        error = Some(format!("{} is not a folder", path.display()));
                    }
                }
                if keep {
                    next = Some(Dialog::OpenFolder { input, error });
                }
            }

            Dialog::SaveAs { doc_id, mut input, mut error, close_after } => {
                let Some(index) = self.index_of(doc_id) else { return };
                let mut submit = false;
                let modal = egui::Modal::new("save_as".into()).show(ctx, |ui| {
                    ui.heading(format!("Save {} as", self.docs[index].name()));
                    let r = ui.add(egui::TextEdit::singleline(&mut input).desired_width(420.0));
                    // Check Enter before taking focus back: Enter is what made the field lose it.
                    submit |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if !submit {
                        r.request_focus();
                    }
                    if let Some(e) = &error {
                        ui.colored_label(ERROR_FG, e);
                    }
                    ui.horizontal(|ui| {
                        submit |= ui.button("Save").clicked();
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                });
                if modal.should_close() {
                    keep = false;
                }
                if submit {
                    let path = expand(&input, &self.default_dir());
                    let is_own_file = self.docs[index].path.as_deref() == Some(path.as_path());
                    if path.is_dir() {
                        error = Some("That is a folder; add a file name".into());
                    } else if path.exists() && !is_own_file {
                        error = Some(format!("{} already exists", path.display()));
                    } else if self.docs.iter().any(|d| d.id != doc_id && d.path.as_deref() == Some(path.as_path())) {
                        error = Some("That file is open in another tab".into());
                    } else {
                        match self.docs[index].save_as(&path) {
                            Ok(()) => {
                                // A new name can mean a new language (untitled → notes.md).
                                let doc = &mut self.docs[index];
                                doc.language = self.syntaxes.detect(doc.path.as_deref(), &doc.text, doc.forced.as_deref());
                                let forced = doc.forced.clone();
                                self.info(format!("Saved {}", path.display()));
                                if forced.is_some() {
                                    if let Err(e) = self.remember_language(&path, forced.as_deref()) {
                                        self.error(e);
                                    }
                                }
                                self.refresh_roots(Some(&path));
                                if close_after {
                                    self.remove(index);
                                }
                                keep = false;
                            }
                            Err(e) => error = Some(format!("Can't save: {e}")),
                        }
                    }
                }
                if keep {
                    next = Some(Dialog::SaveAs { doc_id, input, error, close_after });
                }
            }

            Dialog::ConfirmClose { doc_id } => {
                let Some(index) = self.index_of(doc_id) else { return };
                let name = self.docs[index].name();
                let mut choice = None;
                let modal = egui::Modal::new("confirm_close".into()).show(ctx, |ui| {
                    ui.heading(format!("Save changes to {name}?"));
                    ui.label("Your changes will be lost if you don't save them.");
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() {
                            choice = Some(0);
                        }
                        if ui.button("Don't Save").clicked() {
                            choice = Some(1);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(2);
                        }
                    });
                });
                match choice {
                    Some(0) => self.save(index, true),
                    Some(1) => self.remove(index),
                    Some(_) => {}
                    None if modal.should_close() => {}
                    None => next = Some(Dialog::ConfirmClose { doc_id }),
                }
            }

            Dialog::NewEntry { dir, folder, mut input, mut error } => {
                let mut submit = false;
                let what = if folder { "folder" } else { "file" };
                let modal = egui::Modal::new("new_entry".into()).show(ctx, |ui| {
                    ui.heading(format!("New {what} in {}", dir.file_name().map_or(dir.display().to_string(), |n| n.to_string_lossy().into_owned())));
                    ui.label(RichText::new(dir.display().to_string()).weak().small());
                    let r = ui.add(egui::TextEdit::singleline(&mut input).desired_width(420.0).hint_text("name (a/b/c.txt makes folders)"));
                    // Check Enter before taking focus back: Enter is what made the field lose it.
                    submit |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if !submit {
                        r.request_focus();
                    }
                    if let Some(e) = &error {
                        ui.colored_label(ERROR_FG, e);
                    }
                    ui.horizontal(|ui| {
                        submit |= ui.button("Create").clicked();
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                });
                if modal.should_close() {
                    keep = false;
                }
                if submit {
                    match self.create_entry(&dir, &input, folder) {
                        Ok(()) => keep = false,
                        Err(e) => error = Some(e),
                    }
                }
                if keep {
                    next = Some(Dialog::NewEntry { dir, folder, input, error });
                }
            }

            Dialog::Delete { path, mut error } => {
                let is_dir = path.is_dir();
                let open: Vec<&Document> = self.docs.iter().filter(|d| d.path.as_deref().is_some_and(|p| p.starts_with(&path))).collect();
                let unsaved = open.iter().any(|d| d.is_dirty());
                let open_count = open.len();
                let mut choice = None;
                let modal = egui::Modal::new("delete".into()).show(ctx, |ui| {
                    let name = path.file_name().map_or(path.display().to_string(), |n| n.to_string_lossy().into_owned());
                    ui.heading(format!("Delete {name}?"));
                    ui.label(RichText::new(path.display().to_string()).weak().small());
                    let what = if is_dir { "This folder and everything in it are" } else { "The file is" };
                    ui.label(format!("{what} deleted from disk for good, not moved to the Recycle Bin."));
                    if open_count > 0 {
                        let tabs = if open_count == 1 { "Its open tab closes".to_owned() } else { format!("Its {open_count} open tabs close") };
                        let lost = if unsaved { ", and unsaved changes are lost" } else { "" };
                        ui.colored_label(ERROR_FG, format!("{tabs}{lost}."));
                    }
                    if let Some(e) = &error {
                        ui.colored_label(ERROR_FG, e);
                    }
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Delete").color(ERROR_FG)).clicked() {
                            choice = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(false);
                        }
                    });
                });
                match choice {
                    Some(true) => {
                        if let Err(e) = self.delete_entry(&path) {
                            error = Some(e);
                            next = Some(Dialog::Delete { path, error });
                        }
                    }
                    Some(false) => {}
                    None if modal.should_close() => {}
                    None => next = Some(Dialog::Delete { path, error }),
                }
            }

            Dialog::RenameTerminal { id, mut input } => {
                let mut submit = false;
                let modal = egui::Modal::new("rename_terminal".into()).show(ctx, |ui| {
                    ui.heading("Rename Terminal");
                    let r = ui.add(egui::TextEdit::singleline(&mut input).desired_width(320.0).hint_text("empty: the folder name"));
                    submit |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if !submit {
                        r.request_focus();
                    }
                    ui.horizontal(|ui| {
                        submit |= ui.button("Rename").clicked();
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                });
                if modal.should_close() {
                    keep = false;
                }
                if submit {
                    let name = input.trim();
                    if let Some(t) = self.terms.iter_mut().find(|t| t.id == id) {
                        t.custom_name = (!name.is_empty() && name != t.folder_name()).then(|| name.to_owned());
                    }
                    term::assign_names(&mut self.terms);
                    self.save_terms();
                    self.focus_term = true;
                    keep = false;
                }
                if keep {
                    next = Some(Dialog::RenameTerminal { id, input });
                }
            }

            Dialog::CloseTerminal { id } => {
                let Some(t) = self.terms.iter().find(|t| t.id == id) else { return };
                let cmd = t.running.clone().unwrap_or_default();
                let name = t.name().to_owned();
                let mut choice = None;
                let modal = egui::Modal::new("close_terminal".into()).show(ctx, |ui| {
                    ui.heading(format!("Close {name}?"));
                    ui.label(format!("“{cmd}” is still running there and will be stopped."));
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Close Terminal").color(ERROR_FG)).clicked() {
                            choice = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(false);
                        }
                    });
                });
                match choice {
                    Some(true) => self.close_terminal(id),
                    Some(false) => {}
                    None if modal.should_close() => {}
                    None => next = Some(Dialog::CloseTerminal { id }),
                }
            }

            Dialog::QuitTerminals => {
                let busy = self.busy_terminals();
                let mut choice = None;
                let modal = egui::Modal::new("quit_terminals".into()).show(ctx, |ui| {
                    ui.heading("Quit while commands run?");
                    ui.label(format!("Still running, and stopped on quit: {}", busy.join(", ")));
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Quit").color(ERROR_FG)).clicked() {
                            choice = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(false);
                        }
                    });
                });
                match choice {
                    Some(true) => {
                        self.allow_close = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Some(false) => {}
                    None if modal.should_close() => {}
                    None => next = Some(Dialog::QuitTerminals),
                }
            }

            Dialog::Problems => {
                let mut done = false;
                let modal = egui::Modal::new("problems".into()).show(ctx, |ui| {
                    ui.set_max_width(640.0);
                    ui.heading("Config problems");
                    ui.label(format!("In {}. The rest of the config still applies.", self.config_dir.display()));
                    ui.add_space(4.0);
                    if self.syntaxes.problems.is_empty() {
                        ui.label("None left.");
                    }
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for p in &self.syntaxes.problems {
                            ui.label(RichText::new(p).color(ERROR_FG).monospace());
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        done |= ui.button("OK").clicked();
                        if ui.button("Reload Config").clicked() {
                            next = Some(Dialog::Problems);
                            done = true;
                        }
                    });
                });
                if next.is_some() {
                    self.reload(ctx, true);
                } else if !done && !modal.should_close() {
                    next = Some(Dialog::Problems);
                }
            }

            Dialog::ConfirmQuit { error } => {
                let dirty: Vec<String> = self.docs.iter().filter(|d| d.is_dirty()).map(|d| d.name()).collect();
                let busy = self.busy_terminals();
                let mut choice = None;
                let modal = egui::Modal::new("confirm_quit".into()).show(ctx, |ui| {
                    ui.heading("Quit with unsaved changes?");
                    ui.label(format!("Unsaved: {}", dirty.join(", ")));
                    if !busy.is_empty() {
                        ui.label(format!("Still running in terminals, and stopped on quit: {}", busy.join(", ")));
                    }
                    if let Some(e) = &error {
                        ui.colored_label(ERROR_FG, e);
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Save All").clicked() {
                            choice = Some(0);
                        }
                        if ui.button("Quit Without Saving").clicked() {
                            choice = Some(1);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(2);
                        }
                    });
                });
                match choice {
                    Some(0) => {
                        let mut failed = Vec::new();
                        for doc in self.docs.iter_mut().filter(|d| d.is_dirty()) {
                            if doc.save().is_err() {
                                failed.push(doc.name());
                            }
                        }
                        if failed.is_empty() {
                            self.allow_close = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        } else {
                            let error = Some(format!(
                                "Not saved (untitled or write error): {}",
                                failed.join(", ")
                            ));
                            next = Some(Dialog::ConfirmQuit { error });
                        }
                    }
                    Some(1) => {
                        self.allow_close = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Some(_) => {}
                    None if modal.should_close() => {}
                    None => next = Some(Dialog::ConfirmQuit { error }),
                }
            }
        }

        // An action above may have opened a new dialog (e.g. Save → Save As).
        if self.dialog.is_none() {
            self.dialog = next;
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let shown = self.shown_term.and_then(|id| self.terms.iter().find(|t| t.id == id));
        let title = match self.active.map(|i| &self.docs[i]) {
            _ if shown.is_some() => format!("{} — Sup?!", shown.map_or("", |t| t.name())),
            Some(doc) => format!("{}{} — Sup?!", doc.name(), if doc.is_dirty() { " ●" } else { "" }),
            None => "Sup?!".into(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}

impl eframe::App for Supreme {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_close
            && self.docs.iter().any(Document::is_dirty)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::ConfirmQuit { error: None });
        } else if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && !self.busy_terminals().is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::QuitTerminals);
        }

        let theme = self.term_theme();
        for t in &mut self.terms {
            if let Some(text) = t.poll(&theme, self.shown_term == Some(t.id)) {
                ctx.copy_text(text);
            }
        }

        if let Some((_, _, at)) = self.message {
            let left = MESSAGE_TTL.saturating_sub(at.elapsed());
            if left.is_zero() {
                self.message = None;
            } else {
                ctx.request_repaint_after(left);
            }
        }

        while let Ok(paths) = self.incoming.try_recv() {
            self.open_paths(&paths);
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        if let Some(rx) = &self.folder_pick {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    self.folder_pick = None;
                    if path.is_dir() {
                        self.add_folder(&path);
                    }
                }
                Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.folder_pick = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if self.watch.changed() {
            self.reload(ctx, false);
        }
        ctx.request_repaint_after(Duration::from_secs(1));

        let now = Instant::now();
        for doc in &mut self.docs {
            match doc.detect_due {
                Some(due) if due <= now => {
                    doc.detect_due = None;
                    if !doc.language.is_settled() {
                        doc.language = self.syntaxes.detect(doc.path.as_deref(), &doc.text, None);
                    }
                }
                Some(due) => ctx.request_repaint_after(due - now),
                None => {}
            }
        }

        let mut actions = Vec::new();
        self.shortcuts(ctx, &mut actions);
        self.menu_bar(ctx, &mut actions);
        self.status_bar(ctx, &mut actions);
        self.find_panel(ctx, &mut actions);
        self.sidebar(ctx, &mut actions);
        self.editor_area(ctx, &mut actions);
        if self.palette.is_some() {
            let items = self.palette_items();
            if let Some(result) = self.palette.as_mut().and_then(|p| p.show(ctx, &items)) {
                actions.push(Action::ClosePalette);
                actions.extend(result.map(Action::Run));
            }
        }
        for action in actions {
            self.apply(ctx, action);
        }
        self.dialogs(ctx);
        self.update_title(ctx);
    }
}

fn tree_node(ui: &mut egui::Ui, node: &mut Node, active: Option<&Path>, actions: &mut Vec<Action>) {
    if node.is_dir {
        let header = egui::CollapsingHeader::new(&node.name).id_salt(&node.path).show(ui, |ui| {
            for child in node.children() {
                tree_node(ui, child, active, actions);
            }
        });
        header.header_response.context_menu(|ui| entry_menu(ui, &node.path, true, false, actions));
    } else {
        let r = ui
            .selectable_label(active == Some(node.path.as_path()), &node.name)
            .on_hover_text(node.path.display().to_string());
        if r.clicked() {
            actions.push(Action::OpenFile(node.path.clone()));
        }
        r.context_menu(|ui| entry_menu(ui, &node.path, false, false, actions));
    }
}

/// Right-click menu of a sidebar entry. New entries and searches go in the
/// folder itself, or in a file's folder.
/// Right-click on the sidebar's empty space below the folders.
fn empty_space_menu(ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let mut rest = ui.available_rect_before_wrap();
    rest.min.y = ui.cursor().top();
    if rest.height() < 1.0 || rest.width() < 1.0 {
        return;
    }
    ui.interact(rest, ui.id().with("sidebar-empty"), egui::Sense::click()).context_menu(|ui| {
        if ui.button("Add Folder to Workspace…").clicked() {
            actions.push(Action::OpenFolder);
            ui.close_menu();
        }
    });
}

fn entry_menu(ui: &mut egui::Ui, path: &Path, is_dir: bool, is_root: bool, actions: &mut Vec<Action>) {
    let dir = if is_dir { path.to_path_buf() } else { path.parent().map(Path::to_path_buf).unwrap_or_default() };
    let mut item = |ui: &mut egui::Ui, label: &str, action: Action| {
        if ui.button(label).clicked() {
            actions.push(action);
            ui.close_menu();
        }
    };
    item(ui, "New File…", Action::NewEntry { dir: dir.clone(), folder: false });
    item(ui, "New Folder…", Action::NewEntry { dir: dir.clone(), folder: true });
    if !is_root {
        let label = if is_dir { "Delete Folder…" } else { "Delete File…" };
        item(ui, label, Action::Delete(path.to_path_buf()));
    }
    ui.separator();
    item(ui, "Refresh Folder", Action::RefreshDir(dir.clone()));
    item(ui, "Find in Folder…", Action::FindInFolder(dir.clone()));
    item(ui, "Open Terminal Here", Action::NewTerminal(Some(dir)));
}

/// Height of a session's sidebar row: taller when a second line shows what
/// runs in it or how it ended.
fn row_height(t: &Session) -> f32 {
    match t.status() {
        Status::Running if t.running.is_some() => 36.0,
        Status::Exited(_) | Status::Failed => 36.0,
        _ => 22.0,
    }
}

/// One session in the sidebar: a status mark, its name, and what runs in it.
fn terminal_row(ui: &mut egui::Ui, t: &Session, shown: bool) -> egui::Response {
    let status = t.status();
    let sub = match status {
        Status::Running => t.running.clone(),
        Status::Exited(Some(c)) => Some(format!("exited, code {c}")),
        Status::Exited(None) => Some("exited".into()),
        Status::Failed => Some("couldn't start".into()),
        _ => None,
    };
    let height = row_height(t);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    let painter = ui.painter_at(rect);
    if shown {
        painter.rect_filled(rect, 4.0, ui.visuals().selection.bg_fill);
    } else if response.hovered() {
        painter.rect_filled(rect, 4.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let mark = egui::pos2(rect.left() + 10.0, rect.top() + 11.0);
    let grey = Color32::from_gray(0x90);
    match status {
        Status::Running => {
            painter.circle_filled(mark, 6.5, RUNNING.gamma_multiply(0.25));
            painter.circle_filled(mark, 4.0, RUNNING);
        }
        Status::NewOutput => {
            painter.circle_filled(mark, 4.0, ACCENT);
        }
        Status::Finished(0) | Status::Exited(Some(0)) => {
            let stroke = egui::Stroke::new(2.0_f32, RUNNING);
            painter.line_segment([mark + egui::vec2(-4.0, 0.0), mark + egui::vec2(-1.0, 3.5)], stroke);
            painter.line_segment([mark + egui::vec2(-1.0, 3.5), mark + egui::vec2(4.5, -4.0)], stroke);
        }
        Status::Finished(_) | Status::Exited(_) | Status::Failed => {
            let stroke = egui::Stroke::new(2.0_f32, ERROR_FG);
            painter.line_segment([mark + egui::vec2(-3.5, -3.5), mark + egui::vec2(3.5, 3.5)], stroke);
            painter.line_segment([mark + egui::vec2(-3.5, 3.5), mark + egui::vec2(3.5, -3.5)], stroke);
        }
        Status::NotStarted => {
            painter.circle_stroke(mark, 3.5, egui::Stroke::new(1.2_f32, grey));
        }
        Status::Idle => {
            painter.circle_filled(mark, 3.5, grey);
        }
    }
    let dim = matches!(status, Status::Exited(_) | Status::NotStarted | Status::Failed);
    let name_color = if shown { Color32::WHITE } else if dim { grey } else { ui.visuals().text_color() };
    painter.text(egui::pos2(rect.left() + 22.0, rect.top() + 3.0), egui::Align2::LEFT_TOP, t.name(), FontId::proportional(14.0), name_color);
    if let Some(sub) = sub {
        let color = if status == Status::Running { RUNNING } else { grey };
        painter.text(egui::pos2(rect.left() + 22.0, rect.top() + 19.0), egui::Align2::LEFT_TOP, sub, FontId::monospace(11.5), color);
    }
    response
}

/// `text` cut to `max` characters, with "…" when cut.
fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

/// Char index of 1-based `line` and `column` in `text`, clamped to the text.
fn char_at(text: &str, line: usize, column: usize) -> usize {
    let mut index = 0;
    for (n, l) in text.split('\n').enumerate() {
        let len = l.chars().count();
        if n + 1 == line.max(1) {
            return index + (column.max(1) - 1).min(len);
        }
        index += len + 1;
    }
    text.chars().count()
}

fn editor_id(doc_id: u64) -> egui::Id {
    egui::Id::new(("editor", doc_id))
}

/// After a change made outside the TextEdit: guess the language again soon.
fn text_edited(doc: &mut Document) {
    if !doc.language.is_settled() {
        doc.detect_due = Some(Instant::now() + DETECT_DELAY);
    }
}

fn format_shortcut(sc: &KeyboardShortcut) -> String {
    sc.format(&egui::ModifierNames::NAMES, cfg!(target_os = "macos"))
}

fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or("")
}

/// Asks Finder for a folder (blocks: call it off the UI thread). `None` when
/// cancelled.
fn pick_folder_macos() -> Option<PathBuf> {
    let out = std::process::Command::new("osascript")
        // `activate` brings osascript's panel in front of the Supreme window.
        .args(["-e", "activate", "-e", "POSIX path of (choose folder with prompt \"Add Folder\")"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    // Only the line break goes: a folder name may end in a space. The path
    // ends in `/`, which `/` itself keeps.
    let out = String::from_utf8_lossy(&out.stdout);
    let path = out.trim_end_matches(['\n', '\r']);
    let path = if path.len() > 1 { path.trim_end_matches('/') } else { path };
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// The user's home folder: `HOME`, or on Windows (which doesn't set it) `USERPROFILE`.
fn home_dir() -> Option<PathBuf> {
    let profile = if cfg!(windows) { std::env::var_os("USERPROFILE") } else { None };
    home_from(std::env::var_os("HOME"), profile)
}

/// `home_dir` without the environment: the first of the two that is set and not empty.
fn home_from(home: Option<std::ffi::OsString>, profile: Option<std::ffi::OsString>) -> Option<PathBuf> {
    [home, profile].into_iter().flatten().find(|v| !v.is_empty()).map(PathBuf::from)
}

/// Resolves `~` and relative paths typed into a dialog.
fn expand(input: &str, base: &Path) -> PathBuf {
    let input = input.trim();
    // After `~`: `/`, and on Windows `\` too (`~\Documents`). Elsewhere a
    // backslash is an ordinary character in a file name.
    let sep = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    let path = match input.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(sep) => {
            home_dir().unwrap_or_default().join(rest.trim_start_matches(sep))
        }
        _ => PathBuf::from(input),
    };
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_paths() {
        let base = Path::new("/work");
        let home = home_dir().expect("HOME, or USERPROFILE on Windows");
        assert_eq!(expand("~", base), home);
        assert_eq!(expand("~/a.txt", base), home.join("a.txt"));
        assert_eq!(expand("b/c.rs", base), PathBuf::from("/work/b/c.rs"));
        assert_eq!(expand("  /abs  ", base), PathBuf::from("/abs"));
        assert_eq!(expand("~x", base), PathBuf::from("/work/~x"));
        if cfg!(windows) {
            assert_eq!(expand(r"~\a.txt", base), home.join("a.txt"));
            assert_eq!(expand(r"~\d\e.rs", base), home.join(r"d\e.rs"));
        } else {
            assert_eq!(expand(r"~\x", base), PathBuf::from(r"/work/~\x"));
        }
    }

    #[test]
    fn home_from_env_values() {
        let os = |s: &str| Some(std::ffi::OsString::from(s));
        assert_eq!(home_from(os("/home/u"), os(r"C:\Users\u")), Some(PathBuf::from("/home/u")));
        assert_eq!(home_from(None, os(r"C:\Users\u")), Some(PathBuf::from(r"C:\Users\u")));
        assert_eq!(home_from(os(""), os(r"C:\Users\u")), Some(PathBuf::from(r"C:\Users\u")));
        assert_eq!(home_from(os(""), None), None);
        assert_eq!(home_from(None, None), None);
    }
}
