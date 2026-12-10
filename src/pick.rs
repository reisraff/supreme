//! The system's own file dialogs: pick a folder, a file to open, or where
//! to save. They block, so each runs on its own thread and sends its answer
//! back. Windows and Linux use `rfd` (on Linux through the XDG desktop
//! portal); macOS asks Finder through `osascript`.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub enum Kind {
    Folder,
    Open,
    /// Where to save; starts in `dir` with `name` filled in.
    Save { dir: PathBuf, name: String },
}

/// A dialog on screen; `poll` it every frame.
pub struct Pending {
    rx: Receiver<Option<PathBuf>>,
    started: Instant,
}

pub enum Answer {
    Picked(PathBuf),
    Cancelled,
    /// No dialog could be shown (no desktop portal, say): ask for a typed path.
    Unavailable,
}

/// A dialog that answers "cancelled" faster than a person can is taken as
/// one that never showed.
const TOO_FAST: Duration = Duration::from_millis(250);

pub fn start(kind: Kind, start_in: &Path, ctx: &eframe::egui::Context) -> Pending {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    let start_in = start_in.to_path_buf();
    if !available() {
        // Answered at once: `poll` reads a quick "nothing" as no dialog here.
        let _ = tx.send(None);
        return Pending { rx, started: Instant::now() };
    }
    std::thread::spawn(move || {
        let _ = tx.send(show(&kind, &start_in));
        ctx.request_repaint();
    });
    Pending { rx, started: Instant::now() }
}

impl Pending {
    /// None while the dialog is still open.
    pub fn poll(&self) -> Option<Answer> {
        use std::sync::mpsc::TryRecvError;
        match self.rx.try_recv() {
            Ok(Some(p)) => Some(Answer::Picked(p)),
            Ok(None) if self.started.elapsed() < TOO_FAST => Some(Answer::Unavailable),
            Ok(None) => Some(Answer::Cancelled),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Answer::Unavailable),
        }
    }
}

/// Linux shows dialogs through the XDG desktop portal. Without the portal
/// service and a backend with a file chooser (WSLg, bare window managers) the
/// call would hang until D-Bus gives up, so it isn't made.
#[cfg(target_os = "linux")]
fn available() -> bool {
    let data_dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let dirs: Vec<PathBuf> = data_dirs.split(':').map(PathBuf::from).collect();
    let service = dirs.iter().any(|d| d.join("dbus-1/services/org.freedesktop.portal.Desktop.service").is_file());
    let chooser = dirs.iter().any(|d| {
        std::fs::read_dir(d.join("xdg-desktop-portal/portals")).is_ok_and(|entries| {
            entries.flatten().any(|e| {
                std::fs::read_to_string(e.path()).is_ok_and(|text| text.contains("org.freedesktop.impl.portal.FileChooser"))
            })
        })
    });
    service && chooser
}

#[cfg(not(target_os = "linux"))]
fn available() -> bool {
    true
}

#[cfg(any(windows, target_os = "linux"))]
fn show(kind: &Kind, start_in: &Path) -> Option<PathBuf> {
    let dialog = rfd::FileDialog::new().set_directory(start_in);
    match kind {
        Kind::Folder => dialog.set_title("Add Folder").pick_folder(),
        Kind::Open => dialog.set_title("Open File").pick_file(),
        Kind::Save { dir, name } => dialog.set_title("Save As").set_directory(dir).set_file_name(name).save_file(),
    }
}

#[cfg(target_os = "macos")]
fn show(kind: &Kind, start_in: &Path) -> Option<PathBuf> {
    let quote = |p: &Path| format!("\"{}\"", p.display().to_string().replace('\\', "\\\\").replace('"', "\\\""));
    let script = match kind {
        Kind::Folder => format!("choose folder with prompt \"Add Folder\" default location POSIX file {}", quote(start_in)),
        Kind::Open => format!("choose file with prompt \"Open File\" default location POSIX file {}", quote(start_in)),
        Kind::Save { dir, name } => format!(
            "choose file name with prompt \"Save As\" default name {} default location POSIX file {}",
            quote(Path::new(name)),
            quote(dir)
        ),
    };
    let out = std::process::Command::new("osascript")
        // `activate` brings osascript's panel in front of the Supreme window.
        .args(["-e", "activate", "-e", &format!("POSIX path of ({script})")])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    // Only the line break goes: a name may end in a space. A folder ends in
    // `/`, which `/` itself keeps.
    let out = String::from_utf8_lossy(&out.stdout);
    let path = out.trim_end_matches(['\n', '\r']);
    let path = if path.len() > 1 { path.trim_end_matches('/') } else { path };
    (!path.is_empty()).then(|| PathBuf::from(path))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn show(_kind: &Kind, _start_in: &Path) -> Option<PathBuf> {
    None
}
