// Release builds on Windows are GUI apps: no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod config;
mod cursors;
mod detect;
mod document;
mod editing;
mod fileio;
mod find;
mod findbar;
mod fonts;
mod format;
mod highlight;
mod ipc;
mod palette;
mod pick;
mod recovery;
mod term;
mod tree;

use std::path::PathBuf;
use std::sync::mpsc;

const WINDOW_TITLE: &str = "Sup?!";
const APP_ID: &str = "dev.reisraff.supreme";
/// The release's name, shown in Help → About and by `--version`.
pub const CODENAME: &str = "The life is a chicken";
const ICON_PNG: &[u8] = include_bytes!("../assets/icon-256.png");

const USAGE: &str = "\
Supreme — my own text editor

Usage: supreme [-a] [PATH...]

  PATH        folder to show in the sidebar, or file to open in a tab
              (a file that does not exist yet opens as a new, empty file)
  -a, --add   add PATHs to the running window instead of opening a new one
  -h, --help  show this help
  -v, --version
";

fn main() -> eframe::Result {
    let mut add = false;
    let mut paths = Vec::new();
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("-a" | "--add") => add = true,
            Some("-h" | "--help") => {
                print!("{USAGE}");
                return Ok(());
            }
            Some("-v" | "--version") => {
                println!("supreme {} \"{CODENAME}\"", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some(s) if s.starts_with('-') && s.len() > 1 => {
                eprint!("unknown option {s}\n\n{USAGE}");
                std::process::exit(2);
            }
            _ => {
                let p = PathBuf::from(arg);
                paths.push(std::path::absolute(&p).unwrap_or(p));
            }
        }
    }

    if add && ipc::send(&paths) {
        return Ok(());
    }
    recovery::install_panic_hook(config::dir());

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(WINDOW_TITLE)
        .with_app_id(APP_ID)
        .with_inner_size([1000.0, 700.0])
        .with_min_inner_size([400.0, 300.0]);
    // Window and taskbar icon; the Windows exe also gets one from build.rs.
    match eframe::icon_data::from_png_bytes(ICON_PNG) {
        Ok(icon) => viewport = viewport.with_icon(icon),
        Err(e) => eprintln!("supreme: bad embedded icon: {e}"),
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        WINDOW_TITLE,
        options,
        Box::new(move |cc| {
            let (tx, rx) = mpsc::channel();
            let ctx = cc.egui_ctx.clone();
            if let Err(e) = ipc::listen(tx, move || ctx.request_repaint()) {
                eprintln!("supreme: -a will not reach this window: {e}");
            }
            Ok(Box::new(app::Supreme::new(cc, paths, rx)))
        }),
    )
}
