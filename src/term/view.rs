//! Draws a terminal and turns egui input into bytes for the shell.

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, FontId, Key, Pos2, Rect, Sense, Stroke, Vec2};

use super::blocks::{self, Block};
use super::engine::Engine;
use super::keys;
use super::shell::{token_at, Target};

const PAD: f32 = 6.0;

/// Terminal colours: the editor's background and text, plus 16 ANSI colours.
#[derive(Clone)]
pub struct Theme {
    pub background: Color32,
    pub foreground: Color32,
    pub cursor: Color32,
    pub selection: Color32,
    pub ansi: [Color32; 16],
}

impl Theme {
    pub fn new(background: Color32, foreground: Color32, cursor: Color32, selection: Color32) -> Self {
        let c = |hex: u32| Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
        let ansi = [
            c(0x3b3d57), c(0xff6e6e), c(0x9ece6a), c(0xffc83d), c(0x7aa2f7), c(0xc792ea), c(0x7dcfff), c(0xc0c3d6),
            c(0x6c6f93), c(0xff8f8f), c(0xb9f27c), c(0xffd76a), c(0x9ab8ff), c(0xdcb2ff), c(0xa4e0ff), c(0xf2f3fa),
        ];
        Self { background, foreground, cursor, selection, ansi }
    }

    /// Colour `index` as alacritty numbers them (0-255, then named ones).
    pub fn rgb(&self, index: usize) -> Rgb {
        let c = match index {
            0..=15 => self.ansi[index],
            16..=255 => xterm256(index as u8),
            i if i == NamedColor::Background as usize => self.background,
            i if i == NamedColor::Cursor as usize => self.cursor,
            _ => self.foreground,
        };
        Rgb { r: c.r(), g: c.g(), b: c.b() }
    }

    fn color(&self, color: Color, overrides: &alacritty_terminal::term::color::Colors, bold: bool) -> Color32 {
        let index = match color {
            Color::Spec(rgb) => return Color32::from_rgb(rgb.r, rgb.g, rgb.b),
            // Bold text in one of the first 8 colours uses the bright one.
            Color::Indexed(i) if bold && i < 8 => i as usize + 8,
            Color::Indexed(i) => i as usize,
            Color::Named(n) if bold && (n as usize) < 8 => n as usize + 8,
            Color::Named(n) => n as usize,
        };
        if let Some(rgb) = overrides[index] {
            return Color32::from_rgb(rgb.r, rgb.g, rgb.b);
        }
        let rgb = self.rgb(index);
        Color32::from_rgb(rgb.r, rgb.g, rgb.b)
    }
}

fn xterm256(i: u8) -> Color32 {
    if i >= 232 {
        let v = 8 + (i - 232) * 10;
        return Color32::from_rgb(v, v, v);
    }
    let i = i - 16;
    let step = |n: u8| if n == 0 { 0 } else { 55 + n * 40 };
    Color32::from_rgb(step(i / 36), step((i / 6) % 6), step(i % 6))
}

/// How a terminal looks: colours and font.
pub struct Style {
    pub theme: Theme,
    pub font: FontId,
}

/// Per-session view state kept between frames.
#[derive(Default)]
pub struct ViewState {
    scroll_pixels: f32,
    /// Selecting with the mouse.
    dragging: bool,
    /// Last hovered link, so the file check runs once per hover.
    hover: Option<(String, usize, Option<Link>)>,
    /// An Alt+key was sent as ESC+key: skip its text event.
    skip_text: bool,
    /// The menu's Paste asked for the clipboard last frame: its Paste event
    /// arrives this frame, after the menu click moved the focus away.
    menu_paste: bool,
    /// Command blocks found in the grid, while the mouse is over the terminal.
    blocks: BlockCache,
    /// The block whose Copy was just clicked, to say "Copied" for a moment.
    copied: Option<(u64, Instant)>,
    /// The block with buttons and where they are: they sit over the row above
    /// it, and pointing at them must not move on to that row's block.
    buttons: Option<(u64, Rect)>,
}

/// The last `blocks::scan`, redone when the grid has changed, at most every
/// 100 ms (output can arrive every frame).
#[derive(Default)]
struct BlockCache {
    key: (u64, usize, usize, bool),
    at: Option<Instant>,
    list: Vec<Block>,
}

impl BlockCache {
    fn get(&mut self, ctx: &egui::Context, engine: &Engine, running: bool) -> &[Block] {
        const EVERY: Duration = Duration::from_millis(100);
        let running_n = running_block(engine, running);
        let term = engine.term.lock();
        let grid = term.grid();
        let key = (engine.output_count(), grid.columns(), grid.screen_lines(), running);
        let due = self.at.map_or(true, |t| t.elapsed() >= EVERY);
        if key != self.key && !due {
            ctx.request_repaint_after(EVERY);
        } else if key != self.key {
            self.list = blocks::scan(grid, running_n, grid.cursor.point.line.0);
            self.key = key;
            self.at = Some(Instant::now());
        }
        &self.list
    }
}

/// The counter of the command running now.
fn running_block(engine: &Engine, running: bool) -> Option<u64> {
    engine.transcript.lock().ok().filter(|_| running)?.current()
}

/// A link under the mouse with Ctrl held: its cells and target.
/// A long link wrapped over several rows has one range per row.
#[derive(Clone, Debug)]
pub struct Link {
    pub rows: Vec<(i32, std::ops::Range<usize>)>,
    pub target: Target,
}

impl Link {
    fn covers(&self, line: i32, col: usize) -> bool {
        self.rows.iter().any(|(l, cols)| *l == line && cols.contains(&col))
    }
}

#[derive(Default)]
pub struct Output {
    /// A link was Ctrl+clicked.
    pub open: Option<Target>,
    /// Text the program or the user copied.
    pub copy: Option<String>,
    /// A command block to open as a new file.
    pub open_text: Option<String>,
    pub focused: bool,
}

/// Shows the terminal filling `ui`'s remaining space.
/// `exists` says whether a path printed in the output is a real file;
/// `blocks`: None when command blocks are off, else whether the hooks say a
/// command is running now.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut egui::Ui,
    id: egui::Id,
    engine: &mut Engine,
    state: &mut ViewState,
    style: &Style,
    take_focus: bool,
    blocks: Option<bool>,
    exists: &dyn Fn(&str) -> bool,
) -> Output {
    let (theme, font) = (&style.theme, &style.font);
    let mut out = Output::default();
    let rect = ui.available_rect_before_wrap();
    ui.advance_cursor_after_rect(rect);
    let response = ui.interact(rect, id, Sense::click_and_drag());
    if take_focus
        || response.is_pointer_button_down_on()
        || response.clicked()
        || response.drag_started()
        || response.secondary_clicked()
    {
        response.request_focus();
    }
    let focused = response.has_focus();
    out.focused = focused;
    if focused {
        // Tab, arrows and Esc belong to the shell, not to egui's focus moves.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true })
        });
        // macOS: let IME and dead keys (e.g. ~, ^ with Option) commit into the
        // terminal. Elsewhere the keyboard keeps working as before.
        if cfg!(target_os = "macos") {
            ui.ctx().output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput { rect, cursor_rect: rect });
            });
        }
    }

    let ctx = ui.ctx().clone();
    // egui rounds the pen to a whole pixel after every glyph, so a run of
    // ASCII advances by the rounded width per character; the grid must too,
    // or long runs drift left of their cells (and the cursor looks ahead).
    let ppp = ctx.pixels_per_point();
    let cell = ctx.fonts(|f| {
        let width = ((f.glyph_width(font, 'm') * ppp).round() / ppp).max(1.0 / ppp);
        Vec2::new(width, f.row_height(font))
    });
    let inner = rect.shrink(PAD);
    let cols = (inner.width() / cell.x).floor().max(2.0) as usize;
    let lines = (inner.height() / cell.y).floor().max(1.0) as usize;
    engine.resize(cols, lines, cell);
    let origin = inner.min;

    let mode = *engine.term.lock().mode();
    let to_point = |pos: Pos2, offset: usize| -> (Point, Side) {
        let x = ((pos.x - origin.x) / cell.x).max(0.0);
        let col = (x as usize).min(cols - 1);
        let line = (((pos.y - origin.y) / cell.y).max(0.0) as usize).min(lines - 1);
        let side = if x.fract() > 0.5 { Side::Right } else { Side::Left };
        (Point::new(Line(line as i32 - offset as i32), Column(col)), side)
    };

    // ---- keyboard ----
    if std::mem::take(&mut state.menu_paste) {
        let texts: Vec<String> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Paste(text) => Some(text.clone()),
                    _ => None,
                })
                .collect()
        });
        for text in texts {
            paste(engine, mode, &text);
        }
        // Already applied: don't paste it again below.
        ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Paste(_))));
    }
    if focused {
        let events = ui.input(|i| i.events.clone());
        let mac = cfg!(target_os = "macos");
        let mut mods_now = ui.input(|i| i.modifiers);
        // Copy/Cut/Paste events carry no modifiers, and a quick Ctrl+Shift+C
        // may be over by the end of the frame: the key's own event knows.
        let clip_key = events.iter().find_map(|e| match e {
            egui::Event::Key { key: Key::C | Key::V | Key::X | Key::Insert, modifiers, .. } => Some(*modifiers),
            _ => None,
        });
        if let Some(m) = clip_key {
            mods_now.shift |= m.shift;
            mods_now.ctrl |= m.ctrl;
        }
        for event in events {
            match event {
                egui::Event::Text(text) => {
                    if std::mem::take(&mut state.skip_text) {
                        continue;
                    }
                    engine.write(text.into_bytes());
                    scroll_bottom(engine);
                }
                egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
                    engine.write(text.into_bytes());
                    scroll_bottom(engine);
                }
                egui::Event::Key { key, pressed: true, modifiers, .. } if !modifiers.mac_cmd => {
                    let app_cursor = mode.contains(TermMode::APP_CURSOR);
                    // On macOS, Option with a key that types (letters, digits,
                    // punctuation) gives symbols like ~ @ [ { and dead keys: let the
                    // text through. With arrows, Backspace, Enter… it stays Alt.
                    let types_text = keys::types_text(key, modifiers, app_cursor);
                    let key_mods = if mac && modifiers.alt && !modifiers.ctrl && types_text {
                        egui::Modifiers { alt: false, ..modifiers }
                    } else {
                        modifiers
                    };
                    if let Some(bytes) = keys::encode(key, key_mods, app_cursor) {
                        // Alt+letter went out as ESC + letter: drop the letter's text
                        // event. Only for keys that type, or the flag would linger and
                        // eat the next character (after Alt+Backspace, say).
                        state.skip_text = key_mods.alt && !key_mods.ctrl && types_text;
                        if key == Key::PageUp && modifiers.shift && !mode.contains(TermMode::ALT_SCREEN) {
                            engine.term.lock().scroll_display(Scroll::PageUp);
                        } else if key == Key::PageDown && modifiers.shift && !mode.contains(TermMode::ALT_SCREEN) {
                            engine.term.lock().scroll_display(Scroll::PageDown);
                        } else {
                            engine.write(bytes);
                            scroll_bottom(engine);
                        }
                    }
                }
                // Ctrl+Shift+C copies; Ctrl+C is the interrupt (egui turns it into
                // Copy). On macOS only Cmd+C makes a Copy (Ctrl+C arrives as a key),
                // so it always copies, even if Cmd is already up by this frame.
                egui::Event::Copy => {
                    if mac || mods_now.shift {
                        out.copy = engine.term.lock().selection_to_string().filter(|s| !s.is_empty());
                    } else {
                        engine.write(vec![0x03]);
                        scroll_bottom(engine);
                    }
                }
                egui::Event::Cut => {
                    if !mac && !mods_now.shift {
                        engine.write(vec![0x18]);
                    }
                }
                egui::Event::Paste(text) => {
                    if mac || mods_now.shift || !mods_now.ctrl {
                        paste(engine, mode, &text);
                    } else {
                        engine.write(vec![0x16]);
                    }
                }
                _ => {}
            }
        }
    }

    // ---- mouse ----
    let offset = engine.term.lock().grid().display_offset();
    let pointer = response.hover_pos();
    let mods = ui.input(|i| i.modifiers);
    let mouse_mode = mode.intersects(TermMode::MOUSE_MODE) && !mods.shift;
    if let Some(pos) = pointer {
        let scroll = ui.input(|i| i.raw_scroll_delta.y);
        if scroll != 0.0 {
            state.scroll_pixels += scroll;
            let steps = (state.scroll_pixels / cell.y).trunc() as i32;
            state.scroll_pixels -= steps as f32 * cell.y;
            if steps != 0 {
                if mouse_mode {
                    let (p, _) = to_point(pos, 0);
                    let button = if steps > 0 { 64 } else { 65 };
                    for _ in 0..steps.unsigned_abs().min(10) {
                        mouse_report(engine, mode, button, p, true);
                    }
                } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
                    let seq: &[u8] = if steps > 0 { b"\x1bOA" } else { b"\x1bOB" };
                    engine.write(seq.repeat(steps.unsigned_abs().min(10) as usize));
                } else {
                    engine.term.lock().scroll_display(Scroll::Delta(steps * 3));
                }
            }
        }
    }

    // Links: Ctrl+hover underlines, Ctrl+click opens.
    let mut link = None;
    if let (Some(pos), true) = (pointer, mods.command) {
        let (p, _) = to_point(pos, offset);
        let hit = link_at(engine, p, &mut state.hover, exists);
        link = hit;
        if link.is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    if mouse_mode && link.is_none() {
        if let Some(pos) = pointer {
            let (p, _) = to_point(pos, 0);
            for (button, pressed) in ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::PointerButton { button, pressed, .. } => Some((*button, *pressed)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            }) {
                let code = match button {
                    egui::PointerButton::Primary => 0,
                    egui::PointerButton::Middle => 1,
                    egui::PointerButton::Secondary => 2,
                    _ => continue,
                };
                mouse_report(engine, mode, code, p, pressed);
            }
            if response.dragged() && mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                mouse_report(engine, mode, 32, p, true);
            }
        }
    } else if let Some(pos) = pointer.or(response.interact_pointer_pos()) {
        let (p, side) = to_point(pos, offset);
        if response.clicked() && link.is_some() {
            out.open = link.as_ref().map(|l| l.target.clone());
        } else if response.triple_clicked() {
            engine.term.lock().selection = Some(Selection::new(SelectionType::Lines, p, side));
        } else if response.double_clicked() {
            engine.term.lock().selection = Some(Selection::new(SelectionType::Semantic, p, side));
        } else if response.drag_started_by(egui::PointerButton::Primary) {
            state.dragging = true;
            engine.term.lock().selection = Some(Selection::new(SelectionType::Simple, p, side));
        } else if response.clicked() {
            engine.term.lock().selection = None;
        }
        if state.dragging && response.dragged() {
            let mut term = engine.term.lock();
            // Dragging past the edges scrolls the history.
            if pos.y < inner.top() {
                term.scroll_display(Scroll::Delta(1));
            } else if pos.y > inner.bottom() {
                term.scroll_display(Scroll::Delta(-1));
            }
            let offset = term.grid().display_offset();
            let (p, side) = to_point(pos, offset);
            if let Some(sel) = term.selection.as_mut() {
                sel.update(p, side);
            }
        }
    }
    if response.drag_stopped() {
        state.dragging = false;
    }

    // Right-click menu.
    response.context_menu(|ui| {
        let selected = engine.term.lock().selection_to_string().filter(|s| !s.is_empty());
        if ui.add_enabled(selected.is_some(), egui::Button::new("Copy").shortcut_text("Ctrl+Shift+C")).clicked() {
            out.copy = selected;
            ui.close_menu();
        }
        if ui.add(egui::Button::new("Paste").shortcut_text("Ctrl+Shift+V")).clicked() {
            // The clipboard arrives as a Paste event next frame; ask egui-winit for it.
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            state.menu_paste = true;
            ui.memory_mut(|m| m.request_focus(id));
            ui.close_menu();
        }
        if ui.button("Clear").clicked() {
            let mut term = engine.term.lock();
            term.grid_mut().clear_history();
            term.selection = None;
            drop(term);
            engine.write(vec![0x0c]);
            ui.close_menu();
        }
    });

    paint(ui, engine, theme, font, origin, cell, focused, link.as_ref(), rect);

    // Command blocks: the one under the mouse gets a border and two buttons.
    let pointer_in = ui.input(|i| i.pointer.hover_pos()).filter(|p| inner.contains(*p));
    if let (Some(pos), Some(running), false, false, false, true) =
        (pointer_in, blocks, mode.contains(TermMode::ALT_SCREEN), mouse_mode, state.dragging, link.is_none())
    {
        let (p, _) = to_point(pos, offset);
        let on_buttons = state.buttons.filter(|(_, r)| r.contains(pos)).map(|(n, _)| n);
        let list = state.blocks.get(&ctx, engine, running);
        let block = on_buttons
            .and_then(|n| list.iter().find(|b| b.n == n))
            .or_else(|| list.iter().find(|b| b.contains(p.line.0)))
            .cloned();
        state.buttons = None;
        if let Some(block) = block {
            block_overlay(ui, id, engine, state, &block, running, theme, font, origin, cell, (cols, lines, offset), &mut out);
        }
    } else {
        state.buttons = None;
    }
    out
}

/// Border and buttons over a command block's visible rows.
#[allow(clippy::too_many_arguments)]
fn block_overlay(
    ui: &egui::Ui,
    id: egui::Id,
    engine: &Engine,
    state: &mut ViewState,
    block: &Block,
    running: bool,
    theme: &Theme,
    font: &FontId,
    origin: Pos2,
    cell: Vec2,
    (cols, lines, offset): (usize, usize, usize),
    out: &mut Output,
) {
    let top = (block.top + offset as i32).max(0);
    let bottom = (block.bottom + offset as i32).min(lines as i32 - 1);
    if top > bottom {
        return;
    }
    let area = Rect::from_min_max(
        Pos2::new(origin.x - 3.0, origin.y + top as f32 * cell.y - 1.0),
        Pos2::new(origin.x + cols as f32 * cell.x + 3.0, origin.y + (bottom + 1) as f32 * cell.y + 1.0),
    );
    let painter = ui.painter();
    painter.rect_filled(area, 3.0, theme.cursor.gamma_multiply(0.06));
    painter.rect_stroke(area, 3.0, Stroke::new(1.0, theme.cursor), egui::StrokeKind::Inside);

    let label_font = FontId::proportional((font.size * 0.9).max(11.0));
    let copied = state.copied.is_some_and(|(n, at)| n == block.n && at.elapsed() < Duration::from_millis(1500));
    if copied {
        ui.ctx().request_repaint_after(Duration::from_millis(300));
    }
    let mut right = area.right() - 4.0;
    let height = cell.y.max(18.0);
    // On the top border, over the end of the row above, so they don't hide
    // the command; inside the block when its first row is the top of the view.
    let y = if top > 0 { area.top() - height + 1.0 } else { area.top() + 2.0 };
    let mut button = |text: &str, accent: bool, key: &str| -> bool {
        let fg = if accent { theme.background } else { Color32::from_gray(0xe4) };
        let galley = painter.layout_no_wrap(text.to_owned(), label_font.clone(), fg);
        let r = Rect::from_min_size(Pos2::new(right - galley.size().x - 12.0, y), Vec2::new(galley.size().x + 12.0, height));
        right = r.left() - 6.0;
        let resp = ui.interact(r, id.with(("block", key)), Sense::click());
        let fill = match (accent, resp.hovered()) {
            (true, false) => theme.cursor,
            (true, true) => theme.cursor.gamma_multiply(0.85),
            (false, false) => Color32::from_gray(0x44),
            (false, true) => Color32::from_gray(0x55),
        };
        painter.rect_filled(r, 3.0, fill);
        painter.galley(Pos2::new(r.left() + 6.0, r.center().y - galley.size().y / 2.0), galley, fg);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        // Only a real mouse click: egui also "clicks" a focused widget on
        // Enter or Space, and those keys belong to the shell.
        resp.clicked_by(egui::PointerButton::Primary)
    };
    let open = button("Open in new file", true, "open");
    let copy = button(if copied { "Copied" } else { "Copy" }, false, "copy");
    state.buttons = Some((
        block.n,
        Rect::from_min_max(Pos2::new(right + 6.0, y), Pos2::new(area.right() - 4.0, y + height)),
    ));
    if !block.complete {
        let galley = painter.layout_no_wrap("↑ started above the scrollback".into(), label_font.clone(), theme.cursor);
        let at = Pos2::new(right - galley.size().x - 4.0, y + (height - galley.size().y) / 2.0);
        painter.rect_filled(Rect::from_min_size(at, galley.size()).expand(2.0), 2.0, theme.background);
        painter.galley(at, galley, theme.cursor);
    }
    if copy || open {
        let text = block_text(engine, block.n, running);
        if text.is_empty() {
            return;
        }
        if copy {
            out.copy = Some(text);
            // The click took the focus; typing goes on in the shell.
            ui.memory_mut(|m| m.request_focus(id));
            state.copied = Some((block.n, Instant::now()));
        } else {
            out.open_text = Some(text);
        }
    }
}

/// Block `n`'s whole text: from the grid when it is all there, otherwise from
/// the transcript, which also has what left the scrollback. Looks the block up
/// again: output may have moved its rows since it was drawn.
fn block_text(engine: &Engine, n: u64, running: bool) -> String {
    let running = running_block(engine, running);
    let (complete, from_grid) = {
        let term = engine.term.lock();
        let grid = term.grid();
        match blocks::scan(grid, running, grid.cursor.point.line.0).iter().find(|b| b.n == n) {
            Some(b) => (b.complete, blocks::text(grid, b)),
            None => (false, String::new()),
        }
    };
    if complete {
        return from_grid;
    }
    let kept = engine.transcript.lock().ok().and_then(|t| t.text(n));
    kept.unwrap_or(from_grid)
}

fn scroll_bottom(engine: &Engine) {
    engine.term.lock().scroll_display(Scroll::Bottom);
}

fn paste(engine: &Engine, mode: TermMode, text: &str) {
    let text = text.replace("\r\n", "\n").replace('\n', "\r");
    if mode.contains(TermMode::BRACKETED_PASTE) {
        let clean = text.replace('\x1b', "");
        engine.write(format!("\x1b[200~{clean}\x1b[201~").into_bytes());
    } else {
        engine.write(text.into_bytes());
    }
    scroll_bottom(engine);
}

fn mouse_report(engine: &Engine, mode: TermMode, button: u8, p: Point, pressed: bool) {
    let (col, line) = (p.column.0 + 1, p.line.0.max(0) as usize + 1);
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if pressed { 'M' } else { 'm' };
        engine.write(format!("\x1b[<{button};{col};{line}{end}").into_bytes());
    } else if col < 224 && line < 224 {
        let b = if pressed { button } else { 3 };
        engine.write(vec![0x1b, b'[', b'M', 32 + b, 32 + col as u8, 32 + line as u8]);
    }
}

/// The link under grid point `p`, if any. Rows that wrap are joined first,
/// so a URL longer than the terminal's width is found whole. Programs that
/// draw their own screen (tmux, vim) break lines without alacritty's wrap
/// flag, so a URL also continues onto the next row when it fills the row to
/// the last column and the next row starts with no blank.
fn link_at(engine: &Engine, p: Point, hover: &mut Option<(String, usize, Option<Link>)>, exists: &dyn Fn(&str) -> bool) -> Option<Link> {
    let guessed = joined_rows(engine, p, true);
    let wrapped = joined_rows(engine, p, false);
    let key = format!("{}\n{}\n{}", guessed.1, wrapped.1, wrapped.2);
    if let Some((k, at, found)) = hover.as_ref() {
        if *k == key && *at == guessed.2 {
            return found.clone();
        }
    }
    let find = |(rows, text, at): &(Vec<(i32, usize)>, String, usize), guess: bool| {
        token_at(text, *at).and_then(|(chars, target)| {
            let ok = match &target {
                Target::Url(_) => true,
                // Only URLs are joined by guessing.
                Target::Path { path, .. } => !guess && exists(path),
            };
            ok.then(|| Link { rows: split_rows(rows, chars), target })
        })
    };
    let found = find(&guessed, true).or_else(|| find(&wrapped, false));
    *hover = Some((key, guessed.2, found.clone()));
    found
}

/// The rows around `p` that form one logical line: (line, columns) for each,
/// their text, and `p`'s char index in it.
fn joined_rows(engine: &Engine, p: Point, guess: bool) -> (Vec<(i32, usize)>, String, usize) {
    const MAX: i32 = 40;
    let term = engine.term.lock();
    let grid = term.grid();
    let (top, bottom, cols) = (grid.topmost_line(), grid.bottommost_line(), grid.columns());
    if p.line < top || p.line > bottom {
        return (Vec::new(), String::new(), 0);
    }
    let continues = |line: Line| -> bool {
        if line >= bottom {
            return false;
        }
        let last = &grid[line][Column(cols - 1)];
        if last.flags.contains(Flags::WRAPLINE) {
            return true;
        }
        let first = grid[Line(line.0 + 1)][Column(0)].c;
        guess && !last.c.is_whitespace() && last.c != '\0' && !first.is_whitespace() && first != '\0'
    };
    let mut start = p.line;
    while start > top && p.line.0 - start.0 < MAX && continues(start - 1) {
        start -= 1;
    }
    let mut end = p.line;
    while end.0 - p.line.0 < MAX && continues(end) {
        end += 1;
    }
    let mut text = String::new();
    let mut rows = Vec::new();
    let mut at = 0;
    let mut line = start;
    while line <= end {
        if line == p.line {
            at = text.chars().count() + p.column.0;
        }
        let row = &grid[line];
        text.extend((0..cols).map(|c| row[Column(c)].c));
        rows.push((line.0, cols));
        line += 1;
    }
    (rows, text, at)
}

/// Splits a char range of joined rows back into per-row column ranges.
fn split_rows(rows: &[(i32, usize)], chars: std::ops::Range<usize>) -> Vec<(i32, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut base = 0;
    for &(line, cols) in rows {
        let (from, to) = (chars.start.max(base), chars.end.min(base + cols));
        if from < to {
            out.push((line, from - base..to - base));
        }
        base += cols;
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn paint(ui: &egui::Ui, engine: &Engine, theme: &Theme, font: &FontId, origin: Pos2, cell: Vec2, focused: bool, link: Option<&Link>, rect: Rect) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, theme.background);
    let term = engine.term.lock();
    let content = term.renderable_content();
    let offset = content.display_offset as i32;
    let colors = content.colors;
    let selection = content.selection;
    let cursor = content.cursor;

    // Text is drawn in runs of plain ASCII with one colour and weight;
    // anything else (box drawing, CJK, emoji) one cell at a time, centred.
    let bold_font = crate::fonts::bold(font);
    let mut run = String::new();
    let mut run_start = Pos2::ZERO;
    let mut run_color = Color32::TRANSPARENT;
    let mut run_bold = false;
    let flush = |run: &mut String, at: Pos2, color: Color32, bold: bool| {
        if !run.trim().is_empty() {
            let f = if bold { &bold_font } else { font };
            painter.text(at, egui::Align2::LEFT_TOP, run.as_str(), f.clone(), color);
        }
        run.clear();
    };
    let mut last_line = i32::MIN;
    for item in content.display_iter {
        let flags = item.cell.flags;
        if flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        let row = item.point.line.0 + offset;
        let x = origin.x + item.point.column.0 as f32 * cell.x;
        let y = origin.y + row as f32 * cell.y;
        if item.point.line.0 != last_line {
            flush(&mut run, run_start, run_color, run_bold);
            last_line = item.point.line.0;
        }
        let bold = flags.contains(Flags::BOLD);
        let mut fg = theme.color(item.cell.fg, colors, bold);
        let mut bg = theme.color(item.cell.bg, colors, false);
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if flags.intersects(Flags::DIM | Flags::DIM_BOLD) {
            fg = fg.gamma_multiply(0.66);
        }
        let selected = selection.is_some_and(|s| s.contains(item.point));
        if selected {
            bg = theme.selection;
        }
        let width = if flags.contains(Flags::WIDE_CHAR) { 2.0 } else { 1.0 };
        let cell_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(cell.x * width, cell.y));
        if bg != theme.background {
            painter.rect_filled(cell_rect.expand2(Vec2::new(0.5, 0.0)), 0.0, bg);
        }
        let is_cursor = cursor.point == item.point && cursor.shape != CursorShape::Hidden && !engine.exited;
        if is_cursor && focused && cursor.shape == CursorShape::Block {
            painter.rect_filled(cell_rect, 0.0, theme.cursor);
            fg = theme.background;
        }
        if flags.intersects(Flags::UNDERLINE | Flags::DOUBLE_UNDERLINE | Flags::UNDERCURL | Flags::DOTTED_UNDERLINE | Flags::DASHED_UNDERLINE) {
            painter.hline(cell_rect.x_range(), cell_rect.bottom() - 1.5, Stroke::new(1.0_f32, fg));
        }
        if flags.contains(Flags::STRIKEOUT) {
            painter.hline(cell_rect.x_range(), cell_rect.center().y, Stroke::new(1.0_f32, fg));
        }
        if link.is_some_and(|l| l.covers(item.point.line.0, item.point.column.0)) {
            painter.hline(cell_rect.x_range(), cell_rect.bottom() - 1.0, Stroke::new(1.5_f32, theme.cursor));
        }
        let c = item.cell.c;
        let plain = c.is_ascii_graphic() || c == ' ';
        if plain && !is_cursor {
            if run.is_empty() || run_color != fg || run_bold != bold {
                flush(&mut run, run_start, run_color, run_bold);
                run_start = Pos2::new(x, y);
                run_color = fg;
                run_bold = bold;
            }
            run.push(c);
            continue;
        }
        flush(&mut run, run_start, run_color, run_bold);
        if c != ' ' && c != '\t' {
            let f = if bold { &bold_font } else { font };
            painter.text(cell_rect.center_top() + Vec2::new(0.0, 0.0), egui::Align2::CENTER_TOP, c, f.clone(), fg);
        }
        if is_cursor && !(focused && cursor.shape == CursorShape::Block) {
            let stroke = Stroke::new(1.5_f32, theme.cursor);
            match cursor.shape {
                CursorShape::Beam if focused => {
                    painter.vline(cell_rect.left() + 1.0, cell_rect.y_range(), stroke);
                }
                CursorShape::Underline if focused => {
                    painter.hline(cell_rect.x_range(), cell_rect.bottom() - 1.0, stroke);
                }
                _ => {
                    painter.rect_stroke(cell_rect.shrink(0.5), 0.0, stroke, egui::StrokeKind::Inside);
                }
            }
        }
    }
    flush(&mut run, run_start, run_color, run_bold);

    // Scrolled back: say how far, and how to get back.
    if offset > 0 {
        let text = format!("↑ {offset} lines — type or scroll down to return");
        let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), theme.foreground);
        let at = Pos2::new(rect.right() - galley.size().x - 12.0, rect.top() + 6.0);
        painter.rect_filled(Rect::from_min_size(at, galley.size()).expand(4.0), 4.0, theme.selection);
        painter.galley(at, galley, theme.foreground);
    }
}

#[cfg(test)]
mod tests {
    use super::split_rows;

    #[test]
    fn a_link_over_wrapped_rows_splits_per_row() {
        let rows = [(3, 10), (4, 10), (5, 10)];
        assert_eq!(split_rows(&rows, 7..23), vec![(3, 7..10), (4, 0..10), (5, 0..3)]);
        assert_eq!(split_rows(&rows, 12..15), vec![(4, 2..5)]);
    }
}
