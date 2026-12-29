//! The text of each command block, kept beside the grid.
//!
//! The grid holds only the last rows (alacritty's scrollback), so the bytes
//! the terminal reads are also parsed here into plain text, split into blocks
//! at the same `supreme:p` prompt links. Copying a block whose start has left
//! the scrollback uses this text. It keeps characters, line feeds, carriage
//! returns, backspaces and line erases, and lets the cursor move within the
//! last rows, so progress bars and spinners end as their last state. Rows wrap
//! at the terminal's width, as programs expect (readline moves the cursor by
//! rows when a command is longer than one), and are joined again in the text.
//! No colours; nothing drawn on the alternate screen.

use std::collections::VecDeque;

use alacritty_terminal::vte::ansi::{self, ClearMode, Handler, LineClearMode, NamedPrivateMode, PrivateMode, Processor, StdSyncHandler};

use super::blocks::{self, Kind};

/// Rows the cursor can still move back into; older ones are final.
const LIVE_ROWS: usize = 64;
/// Text kept for one block; past it only the last rows are, with a note between.
pub const BLOCK_MAX: usize = 64 * 1024 * 1024;
/// Text kept for all blocks; the oldest go first.
const TOTAL_MAX: usize = 256 * 1024 * 1024;

#[derive(Debug, Default)]
struct Row {
    chars: Vec<char>,
    /// Goes on in the next row: it only broke because of the width.
    wraps: bool,
}

/// Adds a row to `text`, ending the line unless the row wraps.
fn push_row(text: &mut String, row: &Row) {
    text.extend(row.chars.iter());
    if !row.wraps {
        // Stops at the line's start: a newline isn't a space here.
        text.truncate(text.trim_end_matches([' ', '\t']).len());
        text.push('\n');
    }
}

#[derive(Debug, Default)]
struct Block {
    n: u64,
    /// Rows the cursor can no longer reach, as text.
    done: String,
    /// The last rows, still editable.
    live: VecDeque<Row>,
    row: usize,
    col: usize,
    truncated: bool,
}

impl Block {
    fn new(n: u64) -> Self {
        let mut b = Block { n, ..Block::default() };
        b.live.push_back(Row::default());
        b
    }

    fn line(&mut self) -> &mut Vec<char> {
        &mut self.live[self.row].chars
    }

    fn put(&mut self, c: char, cols: usize) {
        if self.col >= cols {
            self.live[self.row].wraps = true;
            self.down(1);
            self.col = 0;
        }
        let col = self.col;
        let line = self.line();
        if line.len() < col {
            line.resize(col, ' ');
        }
        if col < line.len() {
            line[col] = c;
        } else {
            line.push(c);
        }
        self.col += 1;
    }

    fn down(&mut self, n: usize) {
        // A move this long only comes from "go to the bottom" sequences.
        for _ in 0..n.min(LIVE_ROWS) {
            self.row += 1;
            if self.row == self.live.len() {
                self.live.push_back(Row::default());
            }
        }
        while self.live.len() > LIVE_ROWS {
            let first = self.live.pop_front().unwrap_or_default();
            if self.done.len() < BLOCK_MAX {
                push_row(&mut self.done, &first);
            } else {
                self.truncated = true;
            }
            self.row -= 1;
        }
    }

    fn text(&self) -> String {
        let mut s = self.done.clone();
        if self.truncated {
            if !s.ends_with('\n') {
                s.push('\n');
            }
            s.push_str(&format!("[Supreme kept the first {} MB and the end of this output]\n", BLOCK_MAX / (1024 * 1024)));
        }
        for row in &self.live {
            push_row(&mut s, row);
        }
        s.truncate(s.trim_end().len());
        s
    }
}

/// The vte handler: writes text into the current block.
#[derive(Debug)]
struct Writer {
    blocks: VecDeque<Block>,
    /// The terminal's width.
    cols: usize,
    /// Inside `supreme:r` (zsh's right prompt), which isn't text.
    skipping: bool,
    alt_screen: bool,
}

impl Writer {
    /// The block being written; output before the first prompt goes nowhere.
    fn cur(&mut self) -> Option<&mut Block> {
        if self.alt_screen {
            return None;
        }
        self.blocks.back_mut()
    }

    fn total(&self) -> usize {
        self.blocks.iter().map(|b| b.done.len()).sum()
    }
}

impl Handler for Writer {
    fn input(&mut self, c: char) {
        let cols = self.cols;
        if !self.skipping {
            if let Some(b) = self.cur() {
                b.put(c, cols);
            }
        }
    }
    fn put_tab(&mut self, count: u16) {
        let last = self.cols - 1;
        if let Some(b) = self.cur() {
            for _ in 0..count {
                b.col = ((b.col / 8 + 1) * 8).min(last);
            }
        }
    }
    fn backspace(&mut self) {
        let last = self.cols - 1;
        if let Some(b) = self.cur() {
            // After a full row the cursor is still on its last column.
            b.col = b.col.min(last).saturating_sub(1);
        }
    }
    fn carriage_return(&mut self) {
        if let Some(b) = self.cur() {
            b.col = 0;
        }
    }
    fn linefeed(&mut self) {
        if let Some(b) = self.cur() {
            b.down(1);
        }
    }
    fn newline(&mut self) {
        if let Some(b) = self.cur() {
            b.down(1);
            b.col = 0;
        }
    }
    fn move_up(&mut self, n: usize) {
        if let Some(b) = self.cur() {
            b.row = b.row.saturating_sub(n);
        }
    }
    fn move_down(&mut self, n: usize) {
        if let Some(b) = self.cur() {
            b.down(n);
        }
    }
    fn move_up_and_cr(&mut self, n: usize) {
        if let Some(b) = self.cur() {
            b.row = b.row.saturating_sub(n);
            b.col = 0;
        }
    }
    fn move_down_and_cr(&mut self, n: usize) {
        if let Some(b) = self.cur() {
            b.down(n);
            b.col = 0;
        }
    }
    fn move_forward(&mut self, n: usize) {
        let last = self.cols - 1;
        if let Some(b) = self.cur() {
            b.col = (b.col + n).min(last);
        }
    }
    fn move_backward(&mut self, n: usize) {
        let last = self.cols - 1;
        if let Some(b) = self.cur() {
            b.col = b.col.min(last).saturating_sub(n);
        }
    }
    fn goto_col(&mut self, col: usize) {
        let last = self.cols - 1;
        if let Some(b) = self.cur() {
            b.col = col.min(last);
        }
    }
    fn clear_line(&mut self, mode: LineClearMode) {
        if let Some(b) = self.cur() {
            let col = b.col;
            if !matches!(mode, LineClearMode::Left) {
                b.live[b.row].wraps = false;
            }
            let line = b.line();
            match mode {
                LineClearMode::Right => line.truncate(col),
                LineClearMode::Left => line.iter_mut().take(col + 1).for_each(|c| *c = ' '),
                LineClearMode::All => line.clear(),
            }
        }
    }
    /// Erasing below the cursor (completion menus, progress lists). A full
    /// clear keeps what the block printed before it.
    fn clear_screen(&mut self, mode: ClearMode) {
        if matches!(mode, ClearMode::Below) {
            self.clear_line(LineClearMode::Right);
            if let Some(b) = self.cur() {
                b.live.truncate(b.row + 1);
            }
        }
    }
    fn insert_blank(&mut self, n: usize) {
        let cols = self.cols;
        if let Some(b) = self.cur() {
            let col = b.col;
            let line = b.line();
            if col < line.len() {
                line.splice(col..col, std::iter::repeat(' ').take(n.min(cols)));
                line.truncate(cols);
            }
        }
    }
    fn erase_chars(&mut self, n: usize) {
        if let Some(b) = self.cur() {
            let col = b.col;
            let line = b.line();
            let end = (col + n).min(line.len());
            line.iter_mut().take(end).skip(col).for_each(|c| *c = ' ');
        }
    }
    fn delete_chars(&mut self, n: usize) {
        if let Some(b) = self.cur() {
            let col = b.col;
            let line = b.line();
            if col < line.len() {
                let end = (col + n).min(line.len());
                line.drain(col..end);
            }
        }
    }
    fn set_private_mode(&mut self, mode: PrivateMode) {
        if mode == PrivateMode::Named(NamedPrivateMode::SwapScreenAndSetRestoreCursor) {
            self.alt_screen = true;
        }
    }
    fn unset_private_mode(&mut self, mode: PrivateMode) {
        if mode == PrivateMode::Named(NamedPrivateMode::SwapScreenAndSetRestoreCursor) {
            self.alt_screen = false;
        }
    }
    fn set_hyperlink(&mut self, link: Option<ansi::Hyperlink>) {
        let kind = link.as_ref().and_then(|l| blocks::parse(&l.uri));
        self.skipping = kind == Some(Kind::Right);
        let Some(Kind::Prompt { n, .. }) = kind else { return };
        if self.alt_screen {
            return;
        }
        if let Some(b) = self.blocks.back_mut().filter(|b| b.n == n) {
            // The same prompt drawn again (Ctrl+L, a resize): its command
            // hasn't run yet, so the block starts over.
            *b = Block::new(n);
            return;
        }
        // A prompt after output without a newline starts mid-row; its text
        // starts at the prompt all the same, as when the grid is copied.
        self.blocks.push_back(Block::new(n));
        while self.blocks.len() > 1 && self.total() > TOTAL_MAX {
            self.blocks.pop_front();
        }
    }
}

/// Text of the recent blocks, fed with every byte the terminal reads.
pub struct Transcript {
    parser: Processor<StdSyncHandler>,
    writer: Writer,
}

impl Default for Transcript {
    fn default() -> Self {
        Self { parser: Processor::new(), writer: Writer { blocks: VecDeque::new(), cols: 80, skipping: false, alt_screen: false } }
    }
}

impl Transcript {
    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.parser.advance(&mut self.writer, b);
        }
    }

    pub fn set_cols(&mut self, cols: usize) {
        self.writer.cols = cols.max(2);
    }

    /// The newest block's number: the running command's, while one runs.
    pub fn current(&self) -> Option<u64> {
        self.writer.blocks.back().map(|b| b.n)
    }

    /// Block `n`'s text: prompt, command and output.
    pub fn text(&self, n: u64) -> Option<String> {
        self.writer.blocks.iter().find(|b| b.n == n).map(Block::text)
    }

    /// Drops blocks older than `n`.
    pub fn keep_from(&mut self, n: u64) {
        while self.writer.blocks.front().is_some_and(|b| b.n < n) {
            self.writer.blocks.pop_front();
        }
    }

    #[cfg(test)]
    fn numbers(&self) -> Vec<u64> {
        self.writer.blocks.iter().map(|b| b.n).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::blocks::tests::prompt;

    fn tr(s: &str) -> Transcript {
        let mut t = Transcript::default();
        t.feed(s.as_bytes());
        t
    }

    #[test]
    fn splits_at_prompts_and_keeps_prompt_and_command() {
        let t = tr(&format!("motd\r\n{}ls\r\na b\r\n{}false\r\n{}", prompt(1, ""), prompt(2, "0"), prompt(3, "1")));
        assert_eq!(t.numbers(), [1, 2, 3]);
        assert_eq!(t.text(1).unwrap(), "dev@acme:~ $ ls\na b");
        assert_eq!(t.text(2).unwrap(), "dev@acme:~ $ false");
    }

    #[test]
    fn progress_bars_end_as_their_last_state() {
        let t = tr(&format!("{}dl\r\n 10%\r 55%\r100%\r\ndone\x1b[1A\x1b[2K\rfinished\r\n", prompt(1, "")));
        assert_eq!(t.text(1).unwrap(), "dev@acme:~ $ dl\nfinished\ndone");
    }

    #[test]
    fn readline_redraws_and_edits() {
        // Typing "lss", Backspace, then readline redrawing the line from its start.
        let t = tr(&format!("{p}lss\x08 \x08\r{p}ls\r\nx\r\n", p = prompt(4, "")));
        assert_eq!(t.numbers(), [4]);
        assert_eq!(t.text(4).unwrap(), "dev@acme:~ $ ls\nx");
    }

    #[test]
    fn commands_longer_than_a_row() {
        // What readline sends at the margin: a space to wrap, then CR.
        let mut t = Transcript::default();
        t.set_cols(20);
        t.feed(format!("{}echo ab \rcd efgh\x08\x08\r\nout\r\n", prompt(1, "")).as_bytes());
        assert_eq!(t.text(1).unwrap(), "dev@acme:~ $ echo abcd efgh\nout");
    }

    #[test]
    fn inserting_in_the_middle_and_clearing_the_screen() {
        let t = tr(&format!("{p}ls\x1b[H\x1b[2J{p}ls ac\x08\x1b[1@b\r\nx\r\n", p = prompt(1, "")));
        assert_eq!(t.text(1).unwrap(), "dev@acme:~ $ ls abc\nx");
        let t = tr(&format!("{}x\r\nmenu 1\r\nmenu 2\x1b[1A\r\x1b[Jdone\r\n", prompt(1, "")));
        assert_eq!(t.text(1).unwrap(), "dev@acme:~ $ x\ndone");
    }

    #[test]
    fn a_block_at_its_limit_stops_growing_but_keeps_its_end() {
        let mut b = Block::new(1);
        b.done = "x\n".repeat(BLOCK_MAX / 2);
        for c in ['a', 'b'] {
            b.put(c, 80);
            b.down(LIVE_ROWS);
            b.col = 0;
        }
        b.put('z', 80);
        assert_eq!(b.done.len(), BLOCK_MAX);
        assert!(b.live.len() <= LIVE_ROWS);
        assert!(b.text().ends_with('z'));
        assert!(b.text().contains("[Supreme kept the first 64 MB"));
    }

    #[test]
    fn alternate_screen_and_right_prompt_are_left_out() {
        let t = tr(&format!(
            "{}vim\x1b]8;;supreme:r\x07[12:00]\x1b]8;;\x07\r\n\x1b[?1049hFULL SCREEN\x1b[?1049lafter\r\n",
            prompt(1, "")
        ));
        assert_eq!(t.text(1).unwrap(), "dev@acme:~ $ vim\nafter");
    }

    #[test]
    fn long_output_is_kept_whole_past_the_live_rows() {
        let mut s = format!("{}seq 5000\r\n", prompt(1, ""));
        for i in 1..=5000 {
            s.push_str(&format!("{i}\r\n"));
        }
        let t = tr(&s);
        let text = t.text(1).unwrap();
        assert_eq!(text.lines().count(), 5001);
        assert!(text.ends_with("4999\n5000"));
    }

    #[test]
    fn old_blocks_can_be_dropped() {
        let mut t = tr(&format!("{}a\r\n{}b\r\n{}", prompt(1, ""), prompt(2, "0"), prompt(3, "0")));
        t.keep_from(2);
        assert_eq!(t.numbers(), [2, 3]);
        assert!(t.text(1).is_none());
    }
}
