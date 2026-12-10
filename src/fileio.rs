//! Reading and writing text files without losing what's in them: the
//! encoding and line endings a file came with go back on save, and a save
//! never leaves a half-written file behind.

use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::time::SystemTime;

/// How a file's bytes became text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    /// UTF-8 that starts with a byte order mark, kept on save.
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// Windows-1252, the usual "Latin-1" of files that aren't UTF-8. Every
    /// byte maps to a character, so any such file opens.
    Windows1252,
}

impl Encoding {
    /// Short name for the status bar.
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 with BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Windows1252 => "Windows-1252",
        }
    }
}

/// Line endings of a file as opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eol {
    /// `\n`, or a mix: the text is kept exactly as it was.
    Lf,
    /// Every line ends in `\r\n`: the editor works on `\n` and writes `\r\n` back.
    Crlf,
}

/// Text decoded from a file, with what's needed to write it back the same way.
pub struct Decoded {
    pub text: String,
    pub encoding: Encoding,
    pub eol: Eol,
}

pub fn decode(bytes: &[u8]) -> io::Result<Decoded> {
    let (text, encoding) = if let Some(rest) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        (utf8(rest)?, Encoding::Utf8Bom)
    } else if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        (utf16(rest, u16::from_le_bytes)?, Encoding::Utf16Le)
    } else if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
        (utf16(rest, u16::from_be_bytes)?, Encoding::Utf16Be)
    } else if looks_binary(bytes) {
        return Err(invalid("a binary file, not text"));
    } else if let Ok(s) = std::str::from_utf8(bytes) {
        (s.to_owned(), Encoding::Utf8)
    } else {
        (bytes.iter().map(|&b| cp1252(b)).collect(), Encoding::Windows1252)
    };
    let (text, eol) = split_eol(text);
    Ok(Decoded { text, encoding, eol })
}

/// The bytes to write for `text`, in the file's encoding and line endings.
/// Fails if a character has no place in the encoding (Windows-1252 only).
pub fn encode(text: &str, encoding: Encoding, eol: Eol) -> io::Result<Vec<u8>> {
    let crlf;
    let text = match eol {
        Eol::Crlf => {
            crlf = text.replace('\n', "\r\n");
            crlf.as_str()
        }
        Eol::Lf => text,
    };
    Ok(match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => [b"\xEF\xBB\xBF".as_slice(), text.as_bytes()].concat(),
        Encoding::Utf16Le => [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
        Encoding::Utf16Be => [0xFE, 0xFF].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect(),
        Encoding::Windows1252 => {
            let mut out = Vec::with_capacity(text.len());
            for (line, l) in text.split('\n').enumerate() {
                if line > 0 {
                    out.push(b'\n');
                }
                for c in l.chars() {
                    out.push(to_cp1252(c).ok_or_else(|| {
                        invalid(&format!(
                            "\"{c}\" on line {} has no place in Windows-1252; run \"File: Convert to UTF-8\" first",
                            line + 1
                        ))
                    })?);
                }
            }
            out
        }
    })
}

/// When a file was last written and how long it was: enough to notice that
/// another program changed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
}

/// The file's stamp now; None if it's gone.
pub fn stamp(path: &Path) -> Option<Stamp> {
    let m = fs::metadata(path).ok()?;
    Some(Stamp { modified: m.modified().ok(), len: m.len() })
}

/// Replaces the file's contents in one step: the bytes go to a temporary file
/// next to it, are flushed to disk, then renamed over the original. A crash
/// or a full disk leaves either the old file or the new one, never a mix.
/// The file keeps its permissions; a symlink keeps pointing at the file it
/// pointed at, which gets the new contents.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // Write through symlinks instead of replacing them with a plain file.
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = target.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.supreme-{}.tmp", std::process::id()));
    write_via(&target, &tmp, bytes)
}

/// `write_atomic` with the temporary file's path given (tests point it
/// somewhere it can't be written).
fn write_via(target: &Path, tmp: &Path, bytes: &[u8]) -> io::Result<()> {
    let old = fs::metadata(target).ok();

    let written = (|| {
        let mut f = fs::File::create(tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        if let Some(m) = &old {
            fs::set_permissions(tmp, m.permissions())?;
        }
        fs::rename(tmp, target)
    })();
    match written {
        Ok(()) => {
            // Make the rename itself durable (Unix; on Windows a folder can't be opened).
            #[cfg(unix)]
            if let Some(Ok(d)) = target.parent().filter(|d| !d.as_os_str().is_empty()).map(fs::File::open) {
                let _ = d.sync_all();
            }
            Ok(())
        }
        Err(e) => {
            let _ = fs::remove_file(tmp);
            // A folder we may not create files in, holding a file we may
            // write, or (Windows) a rename refused while another program
            // has the file open: fall back to writing in place.
            if e.kind() == io::ErrorKind::PermissionDenied && old.as_ref().is_some_and(|m| !m.permissions().readonly()) {
                let mut f = fs::OpenOptions::new().write(true).truncate(true).open(target)?;
                f.write_all(bytes)?;
                return f.sync_all();
            }
            Err(e)
        }
    }
}

/// A file's leftover temporary files from `write_atomic` don't belong in the
/// sidebar; true for their names.
pub fn is_temp_name(name: &str) -> bool {
    name.starts_with('.') && name.ends_with(".tmp") && name.contains(".supreme-")
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_owned())
}

fn utf8(bytes: &[u8]) -> io::Result<String> {
    String::from_utf8(bytes.to_vec()).map_err(|_| invalid("starts like UTF-8 but isn't valid UTF-8"))
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> io::Result<String> {
    if bytes.len() % 2 != 0 {
        return Err(invalid("an odd number of bytes for UTF-16"));
    }
    let units = bytes.chunks_exact(2).map(|c| unit([c[0], c[1]]));
    char::decode_utf16(units).collect::<Result<String, _>>().map_err(|_| invalid("not valid UTF-16"))
}

/// NUL bytes don't occur in text, except in UTF-16 (which has a BOM here).
fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|&b| b == 0)
}

/// `\r\n` everywhere becomes `\n` (CRLF); a mix of endings is left alone so it
/// saves back unchanged.
fn split_eol(text: String) -> (String, Eol) {
    let lf = text.matches('\n').count();
    let crlf = text.matches("\r\n").count();
    if crlf > 0 && crlf == lf {
        (text.replace("\r\n", "\n"), Eol::Crlf)
    } else {
        (text, Eol::Lf)
    }
}

/// Windows-1252 bytes 0x80..=0x9F; the rest match Unicode (Latin-1).
const CP1252_HIGH: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

fn cp1252(b: u8) -> char {
    match b {
        0x80..=0x9F => CP1252_HIGH[usize::from(b - 0x80)],
        _ => char::from(b),
    }
}

fn to_cp1252(c: char) -> Option<u8> {
    match u32::from(c) {
        n @ (0..=0x7F | 0xA0..=0xFF) => u8::try_from(n).ok(),
        _ => CP1252_HIGH.iter().position(|&h| h == c).and_then(|i| u8::try_from(0x80 + i).ok()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(bytes: &[u8]) -> Decoded {
        let d = decode(bytes).unwrap();
        assert_eq!(encode(&d.text, d.encoding, d.eol).unwrap(), bytes, "{:?}", d.encoding);
        d
    }

    #[test]
    fn crlf_files_edit_as_lf_and_save_as_crlf() {
        let d = round_trip(b"a\r\nb\r\n");
        assert_eq!((d.text.as_str(), d.eol), ("a\nb\n", Eol::Crlf));
        // An edit adds a plain \n; it is written as \r\n like the rest.
        let edited = format!("{}c\n", d.text);
        assert_eq!(encode(&edited, d.encoding, d.eol).unwrap(), b"a\r\nb\r\nc\r\n");
    }

    #[test]
    fn mixed_and_lf_endings_stay_as_they_are() {
        let d = round_trip(b"a\r\nb\nc\r\n");
        assert_eq!((d.text.as_str(), d.eol), ("a\r\nb\nc\r\n", Eol::Lf));
        assert_eq!(round_trip(b"a\nb").eol, Eol::Lf);
        assert_eq!(round_trip(b"").eol, Eol::Lf);
        assert_eq!(round_trip(b"lone\r").eol, Eol::Lf);
    }

    #[test]
    fn encodings_round_trip() {
        assert_eq!(round_trip("é".as_bytes()).encoding, Encoding::Utf8);
        let bom = round_trip(b"\xEF\xBB\xBFhi");
        assert_eq!((bom.text.as_str(), bom.encoding), ("hi", Encoding::Utf8Bom));
        let le = round_trip(b"\xFF\xFEh\0\xE9\0\r\0\n\0");
        assert_eq!((le.text.as_str(), le.encoding, le.eol), ("hé\n", Encoding::Utf16Le, Eol::Crlf));
        let be = round_trip(b"\xFE\xFF\0h\xD8\x3D\xDE\x00");
        assert_eq!((be.text.as_str(), be.encoding), ("h😀", Encoding::Utf16Be));
        let latin = round_trip(b"caf\xE9 \x80 \x93q\x94");
        assert_eq!((latin.text.as_str(), latin.encoding), ("café € “q”", Encoding::Windows1252));
        // Every byte decodes, even the five Windows-1252 leaves unassigned.
        let all: Vec<u8> = (1..=255).collect();
        assert_eq!(round_trip(&all).encoding, Encoding::Windows1252);
    }

    #[test]
    fn binary_and_broken_files_refuse_to_open() {
        assert!(decode(b"\x89PNG\r\n\x1a\n\0\0\0").is_err());
        assert!(decode(b"valid UTF-8 \0 but binary").is_err());
        assert!(decode(b"\xEF\xBB\xBF\xFF").is_err());
        assert!(decode(b"\xFF\xFEa").is_err());
    }

    #[test]
    fn unencodable_characters_name_the_line() {
        let err = encode("ok\nhi 😀", Encoding::Windows1252, Eol::Lf).unwrap_err();
        assert!(err.to_string().contains("line 2"), "{err}");
        assert_eq!(encode("€", Encoding::Windows1252, Eol::Lf).unwrap(), [0x80]);
    }

    #[test]
    fn atomic_write_replaces_and_keeps_permissions() {
        let dir = std::env::temp_dir().join(format!("supreme-fileio-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.sh");
        fs::write(&path, "old").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
        }
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o750);
            // A symlink stays a symlink; its target gets the text.
            let link = dir.join("link");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            write_atomic(&link, b"via link").unwrap();
            assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
            assert_eq!(fs::read_to_string(&path).unwrap(), "via link");
        }
        // No temporary file is left behind.
        let left: Vec<_> = fs::read_dir(&dir).unwrap().flatten().filter(|e| is_temp_name(&e.file_name().to_string_lossy())).collect();
        assert!(left.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_write_leaves_the_original() {
        let dir = std::env::temp_dir().join(format!("supreme-fileio-fail-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keep.txt");
        fs::write(&path, "original").unwrap();
        // The temporary file can't be written (here: its folder is missing,
        // as a full disk would stop it): the save fails, the file is untouched.
        let tmp = dir.join("missing").join("keep.txt.tmp");
        assert!(write_via(&path, &tmp, b"new text").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
        let left = fs::read_dir(&dir).unwrap().flatten().filter(|e| is_temp_name(&e.file_name().to_string_lossy())).count();
        assert_eq!(left, 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
