//! Fonts: egui's built-in ones cover Latin, Greek and Cyrillic only. For
//! Chinese, Japanese, Korean and emoji, a system font is added behind them as
//! a fallback, in the editor, the terminals and the rest of the window.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};

/// File names to look for, best first, per script. The first one found in
/// each group is used. Colour-bitmap emoji fonts (Noto Color Emoji, Apple
/// Color Emoji) can't be drawn by egui, so outline ones are listed instead.
#[cfg(windows)]
const GROUPS: &[&[&str]] = &[
    &["msyh.ttc", "simsun.ttc"],          // Chinese, with Japanese kana
    &["YuGothR.ttc", "meiryo.ttc"],       // Japanese kanji forms
    &["malgun.ttf"],                      // Korean
    &["seguiemj.ttf"],                    // emoji (outlines, drawn in one colour)
    &["seguisym.ttf"],                    // symbols
];
#[cfg(target_os = "macos")]
const GROUPS: &[&[&str]] = &[
    &["PingFang.ttc", "Hiragino Sans GB.ttc", "STHeiti Light.ttc"],
    &["ヒラギノ角ゴシック W3.ttc", "Osaka.ttf"],
    &["AppleSDGothicNeo.ttc"],
    &["Apple Symbols.ttf", "Arial Unicode.ttf"],
];
#[cfg(not(any(windows, target_os = "macos")))]
const GROUPS: &[&[&str]] = &[
    &[
        "NotoSansCJK-Regular.ttc",
        "NotoSansCJKsc-Regular.otf",
        "NotoSansMonoCJKsc-Regular.otf",
        "SourceHanSans-Regular.ttc",
        "wqy-microhei.ttc",
        "wqy-zenhei.ttc",
        "DroidSansFallbackFull.ttf",
        "DroidSansFallback.ttf",
    ],
    &["NotoEmoji-Regular.ttf", "NotoEmoji-VariableFont_wght.ttf", "Symbola.ttf", "Symbola_hint.ttf"],
    &["DejaVuSans.ttf"],
];

/// Folders holding the system's fonts.
fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if cfg!(windows) {
        let windir = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        dirs.push(windir.join("Fonts"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join(r"Microsoft\Windows\Fonts"));
        }
    } else if cfg!(target_os = "macos") {
        dirs.extend(["/System/Library/Fonts", "/System/Library/Fonts/Supplemental", "/Library/Fonts"].map(PathBuf::from));
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join("Library/Fonts"));
        }
    } else {
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            dirs.push(home.join(".local/share/fonts"));
            dirs.push(home.join(".fonts"));
        }
        dirs.extend(["/usr/share/fonts", "/usr/local/share/fonts"].map(PathBuf::from));
    }
    dirs
}

/// The fonts that will be added as fallbacks, as files.
pub fn fallback_files() -> Vec<PathBuf> {
    let dirs = font_dirs();
    let mut index = Vec::new();
    for d in &dirs {
        list_files(d, 4, &mut index);
    }
    GROUPS
        .iter()
        .filter_map(|group| {
            group.iter().find_map(|name| index.iter().find(|p| p.file_name().is_some_and(|n| n == *name)).cloned())
        })
        .collect()
}

fn list_files(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth > 0 {
                list_files(&p, depth - 1, out);
            }
        } else {
            out.push(p);
        }
    }
}

/// egui's fonts with the system fallbacks behind them, and the bold faces.
pub fn definitions() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    let mut fallbacks = Vec::new();
    for path in fallback_files() {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let name = format!("fallback:{}", path.display());
        defs.font_data.insert(name.clone(), Arc::new(FontData::from_owned(bytes)));
        fallbacks.push(name);
    }

    // Bold: Hack Bold for code, then the same fallbacks.
    defs.font_data.insert(BOLD_MONO.into(), Arc::new(FontData::from_static(HACK_BOLD)));
    let mut bold = vec![BOLD_MONO.to_owned()];
    bold.extend(defs.families.get(&FontFamily::Monospace).cloned().unwrap_or_default());
    defs.families.insert(FontFamily::Name(BOLD_MONO.into()), bold);

    for family in defs.families.values_mut() {
        family.extend(fallbacks.iter().cloned());
    }
    defs
}

/// The family name of bold code text.
pub const BOLD_MONO: &str = "mono-bold";
const HACK_BOLD: &[u8] = include_bytes!("../assets/fonts/Hack-Bold.ttf");

/// The bold version of a monospace font id.
pub fn bold(font: &egui::FontId) -> egui::FontId {
    egui::FontId::new(font.size, FontFamily::Name(BOLD_MONO.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bold_family_and_fallbacks_are_in_every_family() {
        let defs = definitions();
        let bold = &defs.families[&FontFamily::Name(BOLD_MONO.into())];
        assert_eq!(bold[0], BOLD_MONO);
        let mono = &defs.families[&FontFamily::Monospace];
        assert_eq!(bold[1..], mono[..], "bold falls back to the regular faces");
        for family in defs.families.values() {
            for name in family {
                assert!(defs.font_data.contains_key(name), "{name} has no data");
            }
        }
    }
}
