//! Command blocks: one prompt, its command and the output, found in the grid.
//!
//! The shell hooks print the prompt inside an OSC 8 link whose address starts
//! with `supreme:`. alacritty keeps a link on the cells it covers, so the
//! marks scroll, reflow on resize and disappear with `clear` or the scrollback
//! limit together with their text. Nothing here stores line numbers: `scan`
//! reads the grid each time.
//!
//! Addresses: `supreme:p?n=<count>&s=<status>` on the prompt (the status is
//! the previous command's), `supreme:c` on continuation prompts (PS2),
//! `supreme:r` on zsh's right prompt, which is left out of the text.

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};

/// What a `supreme:` link marks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// The prompt: the prompt counter, and the exit status of the command before it.
    Prompt { n: u64, status: Option<i32> },
    /// A continuation prompt (PS2).
    Continuation,
    /// zsh's right prompt.
    Right,
}

/// Reads a link address; None for links that aren't Supreme's.
pub fn parse(uri: &str) -> Option<Kind> {
    let rest = uri.strip_prefix("supreme:")?;
    let (kind, query) = rest.split_once('?').unwrap_or((rest, ""));
    match kind {
        "p" => {
            let mut n = None;
            let mut status = None;
            for pair in query.split('&') {
                match pair.split_once('=') {
                    Some(("n", v)) => n = v.parse().ok(),
                    Some(("s", v)) => status = v.parse().ok(),
                    _ => {}
                }
            }
            Some(Kind::Prompt { n: n?, status })
        }
        "c" => Some(Kind::Continuation),
        "r" => Some(Kind::Right),
        _ => None,
    }
}

fn kind_of(cell: &Cell) -> Option<Kind> {
    cell.extra.as_ref()?;
    parse(cell.hyperlink()?.uri())
}

/// One prompt found in the grid.
#[derive(Debug, Clone, PartialEq)]
struct Prompt {
    n: u64,
    status: Option<i32>,
    /// First row and the column the prompt starts at (not 0 when the output
    /// before it didn't end with a newline).
    first: i32,
    start_col: usize,
    /// Last row of the prompt and the column after it, where the command starts.
    last: i32,
    end_col: usize,
}

/// A command block, in grid lines (negative ones are in the scrollback).
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// The prompt counter; for a block whose prompt has left the scrollback,
    /// the counter before the first prompt still there.
    pub n: u64,
    pub top: i32,
    pub bottom: i32,
    /// Columns of `bottom` that belong to the block (the next prompt may
    /// start on the same row).
    pub bottom_cols: usize,
    /// The command as typed, when its prompt is still in the grid.
    pub command: Option<String>,
    /// Exit status, once the next prompt has reported it.
    pub status: Option<i32>,
    /// False when the prompt has left the scrollback: the grid has only the end.
    pub complete: bool,
}

impl Block {
    pub fn contains(&self, line: i32) -> bool {
        (self.top..=self.bottom).contains(&line)
    }
}

/// Finds the prompts, in order.
fn prompts(grid: &Grid<Cell>) -> Vec<Prompt> {
    let cols = grid.columns();
    let mut out: Vec<Prompt> = Vec::new();
    for l in grid.topmost_line().0..=grid.bottommost_line().0 {
        let row = &grid[Line(l)];
        for c in 0..cols {
            let Some(Kind::Prompt { n, status }) = kind_of(&row[Column(c)]) else { continue };
            match out.last_mut() {
                // The same prompt carried on (a multi-line prompt, or the rest of this row).
                Some(p) if p.n == n && (p.last == l || p.last + 1 == l) => {
                    p.last = l;
                    p.end_col = c + 1;
                }
                _ => out.push(Prompt { n, status, first: l, start_col: c, last: l, end_col: c + 1 }),
            }
        }
    }
    out
}

/// True when row `l` wraps onto the next one.
fn wraps(grid: &Grid<Cell>, l: i32) -> bool {
    let cols = grid.columns();
    l < grid.bottommost_line().0 && grid[Line(l)][Column(cols - 1)].flags.contains(Flags::WRAPLINE)
}

/// Text of row `l` from column `from` to `to`, without zsh's right prompt,
/// wide-character spacers or trailing blanks.
fn row_text(grid: &Grid<Cell>, l: i32, from: usize, to: usize) -> String {
    let row = &grid[Line(l)];
    let mut s = String::new();
    for c in from..to.min(grid.columns()) {
        let cell = &row[Column(c)];
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) || matches!(kind_of(cell), Some(Kind::Right)) {
            continue;
        }
        s.push(cell.c);
        if let Some(marks) = cell.zerowidth() {
            s.extend(marks.iter());
        }
    }
    s
}

/// The command typed after a prompt: the rest of its row and the rows it wraps onto.
fn command(grid: &Grid<Cell>, p: &Prompt) -> String {
    let mut s = row_text(grid, p.last, p.end_col, grid.columns());
    let mut l = p.last;
    while wraps(grid, l) {
        l += 1;
        s.push_str(&row_text(grid, l, 0, grid.columns()));
    }
    s.trim().to_owned()
}

/// Whether row `l` holds anything but blanks.
fn has_text(grid: &Grid<Cell>, l: i32) -> bool {
    let row = &grid[Line(l)];
    (0..grid.columns()).any(|c| !matches!(row[Column(c)].c, ' ' | '\t' | '\0'))
}

/// The blocks in the grid, oldest first. `running`: the counter of the command
/// running now, if any, so the last prompt has a block that ends at `cursor_line`.
pub fn scan(grid: &Grid<Cell>, running: Option<u64>, cursor_line: i32) -> Vec<Block> {
    let prompts = prompts(grid);
    let cols = grid.columns();
    let mut out = Vec::new();
    // Where the block before prompt `p` ends.
    let end_before = |p: &Prompt| if p.start_col > 0 { (p.first, p.start_col) } else { (p.first - 1, cols) };

    // Rows above the first prompt still in the grid belong to the block before it.
    if let Some(first) = prompts.first() {
        let top = grid.topmost_line().0;
        let (bottom, bottom_cols) = end_before(first);
        if first.n > 1 && bottom >= top && (top..=bottom).any(|l| has_text(grid, l)) {
            out.push(Block { n: first.n - 1, top, bottom, bottom_cols, command: None, status: first.status, complete: false });
        }
    }
    // A running command whose own prompt has scrolled out: all rows are its output.
    if let (true, Some(n)) = (prompts.is_empty(), running) {
        let top = grid.topmost_line().0;
        out.push(Block { n, top, bottom: cursor_line, bottom_cols: cols, command: None, status: None, complete: false });
    }
    for (i, p) in prompts.iter().enumerate() {
        let command = command(grid, p);
        let (bottom, bottom_cols, status) = match prompts.get(i + 1) {
            Some(next) => {
                let (b, c) = end_before(next);
                (b, c, next.status)
            }
            None if running.is_some() => (cursor_line.max(p.last), cols, None),
            None => continue,
        };
        // Enter on an empty line: a prompt with no command and nothing after it.
        if command.is_empty() && bottom <= p.last {
            continue;
        }
        out.push(Block { n: p.n, top: p.first, bottom: bottom.max(p.first), bottom_cols, command: Some(command), status, complete: true });
    }
    out
}

/// The counter of the oldest prompt still in the grid; transcripts of older
/// blocks (but the one just before it) can go.
pub fn oldest_prompt(grid: &Grid<Cell>) -> Option<u64> {
    for l in grid.topmost_line().0..=grid.bottommost_line().0 {
        let row = &grid[Line(l)];
        for c in 0..grid.columns() {
            if let Some(Kind::Prompt { n, .. }) = kind_of(&row[Column(c)]) {
                return Some(n);
            }
        }
    }
    None
}

/// The block's text as the grid has it: prompt, command, output. Rows that
/// only wrapped because of the terminal's width are joined; trailing blanks go.
pub fn text(grid: &Grid<Cell>, block: &Block) -> String {
    let cols = grid.columns();
    let mut lines: Vec<String> = Vec::new();
    let mut joining = false;
    for l in block.top..=block.bottom {
        let to = if l == block.bottom { block.bottom_cols } else { cols };
        let from = if l == block.top && block.complete { prompt_start(grid, l) } else { 0 };
        let row = row_text(grid, l, from, to);
        if joining {
            if let Some(last) = lines.last_mut() {
                last.push_str(&row);
            }
        } else {
            lines.push(row);
        }
        joining = l < block.bottom && wraps(grid, l);
    }
    finish(lines)
}

/// Column where the prompt on row `l` starts.
fn prompt_start(grid: &Grid<Cell>, l: i32) -> usize {
    let row = &grid[Line(l)];
    (0..grid.columns()).find(|&c| matches!(kind_of(&row[Column(c)]), Some(Kind::Prompt { .. }))).unwrap_or(0)
}

/// Trims each line's end and drops blank lines at the end.
pub fn finish(lines: Vec<String>) -> String {
    let mut lines: Vec<String> = lines.into_iter().map(|l| l.trim_end().to_owned()).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::{test::TermSize, Config, Term};
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    pub fn term(cols: usize, lines: usize, history: usize) -> Term<VoidListener> {
        let config = Config { scrolling_history: history, ..Config::default() };
        Term::new(config, &TermSize::new(cols, lines), VoidListener)
    }

    pub fn feed(term: &mut Term<VoidListener>, s: &str) {
        let mut p: Processor<StdSyncHandler> = Processor::new();
        for b in s.bytes() {
            p.advance(term, b);
        }
    }

    pub fn prompt(n: u64, status: &str) -> String {
        format!("\x1b]8;;supreme:p?n={n}&s={status}\x07dev@acme:~ $\x1b]8;;\x07 ")
    }

    fn texts(t: &Term<VoidListener>, running: bool) -> Vec<String> {
        let cursor = t.grid().cursor.point.line.0;
        scan(t.grid(), running.then_some(1), cursor).iter().map(|b| text(t.grid(), b)).collect()
    }

    #[test]
    fn addresses() {
        assert_eq!(parse("supreme:p?n=4&s=101"), Some(Kind::Prompt { n: 4, status: Some(101) }));
        assert_eq!(parse("supreme:p?n=1&s="), Some(Kind::Prompt { n: 1, status: None }));
        assert_eq!(parse("supreme:c"), Some(Kind::Continuation));
        assert_eq!(parse("supreme:r"), Some(Kind::Right));
        assert_eq!(parse("supreme:p?s=0"), None);
        assert_eq!(parse("https://example.com"), None);
    }

    #[test]
    fn blocks_hold_prompt_command_and_output() {
        let mut t = term(40, 12, 100);
        feed(&mut t, &prompt(1, ""));
        feed(&mut t, "git status --short\r\n M src/cart.rs\r\n");
        feed(&mut t, &prompt(2, "0"));
        feed(&mut t, "false\r\n");
        feed(&mut t, &prompt(3, "1"));
        let blocks = scan(t.grid(), None, t.grid().cursor.point.line.0);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].command.as_deref(), Some("git status --short"));
        assert_eq!(blocks[0].status, Some(0));
        assert_eq!(blocks[1].status, Some(1));
        assert_eq!(texts(&t, false), ["dev@acme:~ $ git status --short\n M src/cart.rs", "dev@acme:~ $ false"]);
    }

    #[test]
    fn a_running_command_has_a_block_until_the_cursor() {
        let mut t = term(40, 12, 100);
        feed(&mut t, &prompt(1, ""));
        feed(&mut t, "cargo build\r\n   Compiling acme\r\n");
        assert_eq!(texts(&t, false), Vec::<String>::new());
        assert_eq!(texts(&t, true), ["dev@acme:~ $ cargo build\n   Compiling acme"]);
    }

    #[test]
    fn empty_enter_makes_no_block() {
        let mut t = term(40, 12, 100);
        feed(&mut t, &prompt(1, ""));
        feed(&mut t, "\r\n");
        feed(&mut t, &prompt(2, ""));
        assert!(texts(&t, false).is_empty());
    }

    #[test]
    fn wrapped_rows_join_and_survive_resize() {
        let mut t = term(30, 12, 100);
        feed(&mut t, &prompt(1, ""));
        feed(&mut t, "echo a command long enough to wrap\r\n");
        feed(&mut t, "an output line that is also long enough to wrap\r\n");
        feed(&mut t, &prompt(2, "0"));
        let want = ["dev@acme:~ $ echo a command long enough to wrap\nan output line that is also long enough to wrap"];
        assert_eq!(texts(&t, false), want);
        t.resize(TermSize::new(18, 12));
        assert_eq!(texts(&t, false), want);
        t.resize(TermSize::new(60, 12));
        assert_eq!(texts(&t, false), want);
    }

    #[test]
    fn a_prompt_after_output_without_newline_shares_the_row() {
        let mut t = term(40, 12, 100);
        feed(&mut t, &prompt(1, ""));
        feed(&mut t, "printf x\r\nx");
        feed(&mut t, &prompt(2, "0"));
        feed(&mut t, "true\r\n");
        feed(&mut t, &prompt(3, "0"));
        assert_eq!(texts(&t, false), ["dev@acme:~ $ printf x\nx", "dev@acme:~ $ true"]);
    }

    #[test]
    fn a_block_whose_prompt_left_the_scrollback_starts_at_the_top() {
        let mut t = term(40, 5, 10);
        feed(&mut t, &prompt(1, ""));
        feed(&mut t, "seq 30\r\n");
        for i in 1..=30 {
            feed(&mut t, &format!("{i}\r\n"));
        }
        // Still running: no prompt left in the grid at all.
        let blocks = scan(t.grid(), Some(1), t.grid().cursor.point.line.0);
        assert_eq!(blocks.len(), 1);
        assert_eq!((blocks[0].n, blocks[0].complete), (1, false));
        assert!(text(t.grid(), &blocks[0]).ends_with("29\n30"));
        feed(&mut t, &prompt(2, "0"));
        let blocks = scan(t.grid(), None, t.grid().cursor.point.line.0);
        assert_eq!(blocks.len(), 1);
        assert!(!blocks[0].complete);
        assert_eq!(blocks[0].n, 1);
        assert_eq!(blocks[0].status, Some(0));
        assert!(text(t.grid(), &blocks[0]).ends_with("29\n30"));
        assert_eq!(oldest_prompt(t.grid()), Some(2));
    }

    #[test]
    fn right_prompt_and_continuations() {
        let mut t = term(40, 12, 100);
        feed(&mut t, &prompt(1, ""));
        feed(&mut t, "echo \\\x1b]8;;supreme:r\x07[12:00]\x1b]8;;\x07\r\n");
        feed(&mut t, "\x1b]8;;supreme:c\x07> \x1b]8;;\x07done\r\n");
        feed(&mut t, "done\r\n");
        feed(&mut t, &prompt(2, "0"));
        assert_eq!(texts(&t, false), ["dev@acme:~ $ echo \\\n> done\ndone"]);
    }

    #[test]
    fn clear_and_the_alternate_screen_leave_no_blocks() {
        let mut t = term(40, 12, 100);
        feed(&mut t, &prompt(1, ""));
        feed(&mut t, "ls\r\na b\r\n");
        feed(&mut t, &prompt(2, "0"));
        feed(&mut t, "\x1b[?1049h");
        assert!(texts(&t, false).is_empty());
        feed(&mut t, "\x1b[?1049l");
        assert_eq!(texts(&t, false).len(), 1);
        feed(&mut t, "\x1b[H\x1b[2J\x1b[3J");
        assert!(texts(&t, false).is_empty());
    }
}
