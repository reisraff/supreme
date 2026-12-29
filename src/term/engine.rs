//! One running shell: Alacritty's terminal state plus the PTY thread.

use std::borrow::Cow;
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use alacritty_terminal::event::{Event as AEvent, EventListener, Notify, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Msg, Notifier};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{self, Term};
use alacritty_terminal::tty::{self, ChildEvent, EventedPty, EventedReadWrite};
use alacritty_terminal::vte::ansi::Rgb;
use eframe::egui;
use polling::{Event as PollEvent, PollMode, Poller};

use super::shell::Launch;
use super::transcript::Transcript;

/// How soon a terminal that isn't on screen wakes the UI: often enough for its
/// sidebar row, without redrawing the window for every line it prints.
const HIDDEN_WAKE: Duration = Duration::from_millis(500);

/// Forwards terminal events to the UI thread and wakes it up.
#[derive(Clone)]
pub struct Proxy {
    tx: mpsc::Sender<AEvent>,
    ctx: egui::Context,
    /// The session is on screen: wake the UI at once.
    shown: Arc<AtomicBool>,
    /// Counts output batches, so the UI knows when to look at the grid again.
    output: Arc<AtomicU64>,
}

impl EventListener for Proxy {
    fn send_event(&self, event: AEvent) {
        if matches!(event, AEvent::Wakeup) {
            self.output.fetch_add(1, Ordering::Relaxed);
        }
        let _ = self.tx.send(event);
        if self.shown.load(Ordering::Relaxed) {
            self.ctx.request_repaint();
        } else {
            self.ctx.request_repaint_after(HIDDEN_WAKE);
        }
    }
}

/// The PTY, with every read also fed to the transcript. alacritty's event
/// loop takes any `EventedPty`; this one is its own reader.
struct TeePty {
    inner: tty::Pty,
    transcript: Arc<Mutex<Transcript>>,
}

impl Read for TeePty {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.reader().read(buf)?;
        if n > 0 {
            if let Ok(mut t) = self.transcript.lock() {
                t.feed(&buf[..n]);
            }
        }
        Ok(n)
    }
}

impl EventedReadWrite for TeePty {
    type Reader = Self;
    type Writer = <tty::Pty as EventedReadWrite>::Writer;

    unsafe fn register(&mut self, poll: &Arc<Poller>, event: PollEvent, mode: PollMode) -> io::Result<()> {
        self.inner.register(poll, event, mode)
    }
    fn reregister(&mut self, poll: &Arc<Poller>, event: PollEvent, mode: PollMode) -> io::Result<()> {
        self.inner.reregister(poll, event, mode)
    }
    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        self.inner.deregister(poll)
    }
    fn reader(&mut self) -> &mut Self {
        self
    }
    fn writer(&mut self) -> &mut Self::Writer {
        self.inner.writer()
    }
}

impl EventedPty for TeePty {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.inner.next_child_event()
    }
}

impl OnResize for TeePty {
    fn on_resize(&mut self, size: WindowSize) {
        self.inner.on_resize(size)
    }
}

/// What happened since the last `poll`.
#[derive(Debug, PartialEq)]
pub enum Event {
    Output,
    Title(String),
    Copy(String),
    /// The shell ended, with its exit code when known.
    Exit(Option<i32>),
}

pub struct Engine {
    pub term: Arc<FairMutex<Term<Proxy>>>,
    notifier: Notifier,
    rx: mpsc::Receiver<AEvent>,
    size: WindowSize,
    exit_code: Option<i32>,
    shown: Arc<AtomicBool>,
    /// The shell has ended; the last screen stays readable.
    pub exited: bool,
    /// Plain text of the recent command blocks, beyond the scrollback too.
    pub transcript: Arc<Mutex<Transcript>>,
    output: Arc<AtomicU64>,
}

impl Engine {
    pub fn spawn(launch: &Launch, ctx: &egui::Context, id: u64) -> std::io::Result<Self> {
        let options = tty::Options {
            shell: Some(tty::Shell::new(launch.program.clone(), launch.args.clone())),
            working_directory: launch.cwd.clone(),
            drain_on_exit: true,
            env: launch.env.clone(),
        };
        let size = WindowSize { num_lines: 24, num_cols: 80, cell_width: 8, cell_height: 16 };
        let transcript = Arc::new(Mutex::new(Transcript::default()));
        let pty = TeePty { inner: tty::new(&options, size, id)?, transcript: transcript.clone() };
        let (tx, rx) = mpsc::channel();
        let shown = Arc::new(AtomicBool::new(true));
        let output = Arc::new(AtomicU64::new(0));
        let proxy = Proxy { tx, ctx: ctx.clone(), shown: shown.clone(), output: output.clone() };
        let term = Term::new(term::Config::default(), &TermSize::new(80, 24), proxy.clone());
        let term = Arc::new(FairMutex::new(term));
        let event_loop = EventLoop::new(term.clone(), proxy, pty, true, false)?;
        let notifier = Notifier(event_loop.channel());
        event_loop.spawn();
        #[cfg(windows)]
        super::job::adopt_children();
        Ok(Self { term, notifier, rx, size, exit_code: None, shown, exited: false, transcript, output })
    }

    /// Whether the session is on screen, which decides how fast output wakes the UI.
    pub fn set_shown(&self, shown: bool) {
        self.shown.store(shown, Ordering::Relaxed);
    }

    /// Changes whenever new output has been drawn into the grid.
    pub fn output_count(&self) -> u64 {
        self.output.load(Ordering::Relaxed)
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        self.notifier.notify(bytes);
    }

    pub fn size(&self) -> (usize, usize) {
        (self.size.num_cols as usize, self.size.num_lines as usize)
    }

    /// Fits the grid to `cols`×`lines` cells of the given pixel size.
    pub fn resize(&mut self, cols: usize, lines: usize, cell: egui::Vec2) {
        let size = WindowSize {
            num_cols: cols.clamp(2, u16::MAX as usize) as u16,
            num_lines: lines.clamp(1, u16::MAX as usize) as u16,
            cell_width: cell.x.round().max(1.0) as u16,
            cell_height: cell.y.round().max(1.0) as u16,
        };
        let same = |a: &WindowSize, b: &WindowSize| {
            (a.num_cols, a.num_lines, a.cell_width, a.cell_height) == (b.num_cols, b.num_lines, b.cell_width, b.cell_height)
        };
        if !same(&size, &self.size) {
            self.size = size;
            if let Ok(mut t) = self.transcript.lock() {
                t.set_cols(size.num_cols as usize);
            }
            self.notifier.on_resize(size);
            self.term.lock().resize(TermSize::new(size.num_cols as usize, size.num_lines as usize));
        }
    }

    /// Drains terminal events; answers the ones that only need a reply.
    pub fn poll(&mut self, colors: &dyn Fn(usize) -> Rgb) -> Vec<Event> {
        let mut out = Vec::new();
        while let Ok(event) = self.rx.try_recv() {
            match event {
                AEvent::Wakeup => {
                    if out.last() != Some(&Event::Output) {
                        out.push(Event::Output);
                    }
                }
                AEvent::Title(t) => out.push(Event::Title(t)),
                AEvent::ResetTitle => out.push(Event::Title(String::new())),
                AEvent::ClipboardStore(_, text) => out.push(Event::Copy(text)),
                AEvent::PtyWrite(text) => self.write(text.into_bytes()),
                AEvent::ColorRequest(index, reply) => self.write(reply(colors(index)).into_bytes()),
                AEvent::TextAreaSizeRequest(reply) => self.write(reply(self.size).into_bytes()),
                AEvent::ChildExit(code) => self.exit_code = Some(code),
                AEvent::Exit => {
                    self.exited = true;
                    out.push(Event::Exit(self.exit_code.take()));
                }
                // Programs may not read the clipboard; bells and cursor hints are ignored.
                AEvent::ClipboardLoad(..) | AEvent::Bell | AEvent::MouseCursorDirty | AEvent::CursorBlinkingChange => {}
            }
        }
        out
    }
}

impl Drop for Engine {
    /// Ends the PTY thread; closing the PTY ends the shell.
    fn drop(&mut self) {
        let _ = self.notifier.0.send(Msg::Shutdown);
    }
}
