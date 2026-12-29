//! What a terminal session runs, and what it tells us back.
//!
//! - `terminal.toml` picks the program (`wsl.exe` on Windows, `$SHELL` on Linux/macOS).
//! - With bash (directly or through `wsl.exe`) or zsh, Supreme adds hooks that
//!   report, through the window title, which command runs, its exit code and
//!   the current folder. Nothing is kept on disk: bash gets them inline
//!   (base64), zsh from a temporary `ZDOTDIR` removed as it starts.
//! - `token_at` finds a URL or `path:line:col` under the mouse.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Titles starting with this come from Supreme's bash hooks.
const MARK: &str = "__supreme__:";

/// Sourced instead of `~/.bashrc` (which it sources first). `DEBUG` runs
/// before each command; `PROMPT_COMMAND` after it, with its exit status.
const BASH_HOOKS: &str = r#"[ -f ~/.bashrc ] && . ~/.bashrc
__sup_ready=
__sup_ran=
__sup_title() { printf '\033]2;__supreme__:%s\007' "$1"; }
__sup_preexec() {
  [ -n "$__sup_ready" ] || return
  [ -n "$COMP_LINE" ] && return
  case "$BASH_COMMAND" in __sup_*) return ;; esac
  __sup_ready=
  __sup_ran=1
  __sup_unwrap
  # The whole line (`a; b`, `a | b`) is in history once it has a new number;
  # otherwise (ignorespace, history off) only the first command is known.
  local HISTTIMEFORMAT= cmd=$BASH_COMMAND h
  h=$(history 1)
  if [[ $h =~ ^\ *([0-9]+)\*?\ +(.*)$ ]] && [ "${BASH_REMATCH[1]}" != "$__sup_hist" ]; then
    cmd=${BASH_REMATCH[2]}
  fi
  __sup_title "run:${cmd//[[:cntrl:]]/ }"
}
__sup_prompt() {
  local s=$? HISTTIMEFORMAT= h
  [ -n "$__sup_ran" ] || s=
  __sup_ran=
  __sup_s=$s
  h=$(history 1)
  [[ $h =~ ^\ *([0-9]+) ]] && __sup_hist=${BASH_REMATCH[1]}
  __sup_title "prompt:$s:${WSL_DISTRO_NAME-}:$PWD"
}
# The prompt goes inside an OSC 8 link (supreme:p, PS2 in supreme:c), which
# the terminal keeps on the prompt's cells: that is where command blocks
# start. Wrapped last, after any theme has built PS1, and put back before the
# command runs, so a command that sets PS1 keeps its value.
__sup_n=0
__sup_unwrap() {
  [ "$PS1" = "$__sup_w1" ] && PS1=$__sup_ps1
  [ "$PS2" = "$__sup_w2" ] && PS2=$__sup_ps2
  __sup_w1= __sup_w2=
}
__sup_wrap() {
  __sup_unwrap
  __sup_n=$((__sup_n+1))
  __sup_ps1=$PS1 __sup_ps2=$PS2
  PS1="\[\e]8;;supreme:p?n=$__sup_n&s=$__sup_s\a\]$PS1\[\e]8;;\a\]"
  PS2="\[\e]8;;supreme:c\a\]$PS2\[\e]8;;\a\]"
  __sup_w1=$PS1 __sup_w2=$PS2
}
__sup_arm() { __sup_wrap; __sup_ready=1; }
trap '__sup_preexec' DEBUG
PROMPT_COMMAND="__sup_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND};__sup_arm"
"#;

/// Starts bash with the hooks: `$0` is the base64 of `BASH_HOOKS`.
/// Bash 3.2 (macOS's `/bin/bash`) reads only as much of an rc file as `stat`
/// says it holds, which for a pipe is nothing or a part, so it gets a
/// here-string instead: there, a regular file already deleted when read.
const BASH_LAUNCH: &str = concat!(
    "export TERM=xterm-256color COLORTERM=truecolor; ",
    "if [ \"${BASH_VERSINFO[0]}\" -lt 4 ]; then exec bash --rcfile /dev/fd/9 -i 9<<<\"$(printf %s \"$0\" | base64 -d)\"; fi; ",
    "exec bash --rcfile <(printf %s \"$0\" | base64 -d) -i"
);

/// zsh reads its startup files from `$ZDOTDIR`, so Supreme points it at a
/// temporary folder holding these three: `.zshenv` and `.zprofile` source the
/// user's own, then `.zshrc` (`ZSH_HOOKS`) puts the user's `ZDOTDIR` back,
/// removes the folder, sources the user's `.zshrc` and adds the hooks.
/// `_SUP_ZDOTDIR` carries the user's `ZDOTDIR` between them, including one
/// set in `~/.zshenv`.
fn zsh_shim(file: &str) -> String {
    format!(
        r#"if [ -n "${{_SUP_ZDOTDIR+x}}" ]; then ZDOTDIR=$_SUP_ZDOTDIR; else unset ZDOTDIR; fi
[ -f "${{ZDOTDIR:-$HOME}}/{file}" ] && . "${{ZDOTDIR:-$HOME}}/{file}"
if [ -n "${{ZDOTDIR+x}}" ]; then export _SUP_ZDOTDIR=$ZDOTDIR; else unset _SUP_ZDOTDIR; fi
ZDOTDIR=$_SUP_TMP
"#
    )
}

/// The temporary `.zshrc`. `preexec` runs before each command; `precmd`
/// after it, with its exit status.
const ZSH_HOOKS: &str = r#"if [ -n "${_SUP_ZDOTDIR+x}" ]; then ZDOTDIR=$_SUP_ZDOTDIR; else unset ZDOTDIR; fi
unset _SUP_ZDOTDIR
# A history file the system set inside the temporary folder (macOS's
# /etc/zshrc does) moves to the user's folder; one the user chose stays.
case ${HISTFILE-} in "$_SUP_TMP"/*) HISTFILE=${ZDOTDIR:-$HOME}/${HISTFILE##*/} ;; esac
# The folder came from mktemp in ZSH_LAUNCH and holds only these files.
[ -n "$_SUP_TMP" ] && rm -rf -- "$_SUP_TMP"
unset _SUP_TMP
[ -f "${ZDOTDIR:-$HOME}/.zshrc" ] && . "${ZDOTDIR:-$HOME}/.zshrc"
__sup_ran=
__sup_title() { printf '\033]2;__supreme__:%s\007' "$1"; }
__sup_n=0
__sup_unwrap() {
  [[ "$PROMPT" == "$__sup_w1" ]] && PROMPT=$__sup_p1
  [[ "$PS2" == "$__sup_w2" ]] && PS2=$__sup_p2
  [[ "$RPROMPT" == "$__sup_w3" ]] && RPROMPT=$__sup_p3
  __sup_w1= __sup_w2= __sup_w3=
}
# Like bash: the prompt inside a supreme:p link, PS2 in supreme:c, and the
# right prompt in supreme:r so it stays out of copied text.
__sup_wrap() {
  __sup_unwrap
  __sup_n=$((__sup_n+1))
  __sup_p1=$PROMPT __sup_p2=$PS2 __sup_p3=$RPROMPT
  local o=$'%{\e]8;;' c=$'\a%}' e=$'%{\e]8;;\a%}'
  PROMPT="${o}supreme:p?n=$__sup_n&s=$1${c}${PROMPT}${e}"
  PS2="${o}supreme:c${c}${PS2}${e}"
  [[ -n "$RPROMPT" ]] && RPROMPT="${o}supreme:r${c}${RPROMPT}${e}"
  __sup_w1=$PROMPT __sup_w2=$PS2 __sup_w3=$RPROMPT
}
__sup_preexec() {
  __sup_ran=1
  __sup_unwrap
  __sup_title "run:${1//[[:cntrl:]]/ }"
}
__sup_precmd() {
  local s=$?
  [ -n "$__sup_ran" ] || s=
  __sup_ran=
  __sup_title "prompt:$s::$PWD"
  __sup_wrap "$s"
}
autoload -Uz add-zsh-hook
add-zsh-hook preexec __sup_preexec
add-zsh-hook precmd __sup_precmd
"#;

/// Run with `zsh -f -c` (`-f`: none of the user's files, so `.zshenv` is
/// read once, by the shim). `$0`, `$1`, `$2`: the `.zshrc`, `.zshenv` and
/// `.zprofile` to write, as plain text (zsh is never started through
/// `wsl.exe`, so they need no base64). `exec zsh -i` gets ` -l` added on
/// macOS, where terminals start login shells.
const ZSH_LAUNCH: &str = concat!(
    "export TERM=xterm-256color COLORTERM=truecolor; ",
    // Started from Terminal.app these are inherited, and macOS's /etc/zshrc
    // would then keep session files in the temporary ZDOTDIR.
    "unset TERM_PROGRAM TERM_SESSION_ID; ",
    "if [ -n \"${ZDOTDIR+x}\" ]; then export _SUP_ZDOTDIR=$ZDOTDIR; fi; ",
    "d=$(mktemp -d \"${TMPDIR:-/tmp}/supreme-zsh.XXXXXX\") || exit 1; ",
    "export _SUP_TMP=$d; ",
    "printf %s \"$0\" > \"$d/.zshrc\"; ",
    "printf %s \"$1\" > \"$d/.zshenv\"; ",
    "printf %s \"$2\" > \"$d/.zprofile\"; ",
    "ZDOTDIR=$d exec zsh -i",
);

/// Where Supreme runs: decides the default shell and how it's started.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Os {
    Windows,
    Mac,
    /// Linux and other Unix-likes.
    Unix,
}

impl Os {
    fn current() -> Self {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Unix
        }
    }
}

/// `terminal.toml`.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Settings {
    /// Program to run; empty means the default.
    pub shell: String,
    /// Arguments. When empty, Supreme adds the folder and its hooks.
    pub args: Vec<String>,
    /// Supreme's bash hooks: running command, exit codes, current folder.
    pub integration: bool,
    /// Command blocks: the hooks mark the prompt, and the block under the
    /// mouse gets a border and buttons.
    pub blocks: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { shell: String::new(), args: Vec::new(), integration: true, blocks: true }
    }
}

impl Settings {
    /// The program, with the platform default filled in.
    fn program_for(&self, os: Os) -> String {
        if !self.shell.trim().is_empty() {
            return self.shell.trim().to_owned();
        }
        if os == Os::Windows {
            "wsl.exe".into()
        } else {
            std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/bash".into())
        }
    }
}

/// The hooks without the line that wraps the prompt, when blocks are off.
fn hooks_text(hooks: &str, blocks: bool) -> String {
    if blocks {
        return hooks.to_owned();
    }
    hooks.replace("__sup_arm() { __sup_wrap; ", "__sup_arm() { ").replace("  __sup_wrap \"$s\"\n", "")
}

/// How to start one session.
#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: HashMap<String, String>,
    /// The hooks are in, so the sidebar can show commands and results.
    pub hooks: bool,
    /// WSL distro the folder lives in, when known from its path.
    pub distro: Option<String>,
}

pub fn launch(settings: &Settings, dir: &Path) -> Launch {
    launch_for(settings, dir, Os::current())
}

fn launch_for(settings: &Settings, dir: &Path, os: Os) -> Launch {
    let windows = os == Os::Windows;
    let program = settings.program_for(os);
    let base = program_name(&program);
    let mut env = HashMap::new();
    let mut args = settings.args.clone();
    let mut cwd = Some(dir.to_path_buf());
    let mut hooks = false;
    let mut distro = None;
    let custom_args = !args.is_empty();

    if base == "wsl" {
        let (d, linux) = match wsl_split(dir) {
            Some((d, p)) => (Some(d), p),
            None => (None, dir.display().to_string()),
        };
        distro = d;
        // A UNC folder can't be the Windows working folder; wsl.exe --cd does it.
        cwd = None;
        if !custom_args {
            if let Some(d) = &distro {
                args.extend(["-d".into(), d.clone()]);
            }
            args.extend(["--cd".into(), linux]);
            if settings.integration {
                args.extend(["--exec".into(), "bash".into(), "-c".into(), BASH_LAUNCH.into(), base64(&hooks_text(BASH_HOOKS, settings.blocks))]);
                hooks = true;
            }
        }
    } else if base == "bash" && !custom_args && settings.integration {
        args.extend(["-c".into(), BASH_LAUNCH.replace("exec bash", &format!("exec {}", sh_quote(&program))), base64(&hooks_text(BASH_HOOKS, settings.blocks))]);
        hooks = true;
    } else if base == "zsh" && !custom_args && settings.integration {
        let flags = if os == Os::Mac { "-li" } else { "-i" };
        let launch = ZSH_LAUNCH.replace("exec zsh -i", &format!("exec {} {flags}", sh_quote(&program)));
        args.extend(["-f".into(), "-c".into(), launch, hooks_text(ZSH_HOOKS, settings.blocks), zsh_shim(".zshenv"), zsh_shim(".zprofile")]);
        hooks = true;
    } else if base == "zsh" && !custom_args && os == Os::Mac {
        // Without the hooks, still a login shell on macOS: an app started from
        // Finder only has a minimal PATH until /etc/zprofile and ~/.zprofile run.
        args.push("-l".into());
    }
    if !windows {
        env.insert("TERM".into(), "xterm-256color".into());
        env.insert("COLORTERM".into(), "truecolor".into());
    }
    if windows {
        // alacritty joins program and arguments with spaces, unquoted.
        args = args.iter().map(|a| win_quote(a)).collect();
        if wsl_split(dir).is_some() {
            cwd = None;
        }
    }
    Launch { program, args, cwd, env, hooks, distro }
}

/// `C:\Windows\System32\wsl.exe` → `wsl`.
fn program_name(program: &str) -> String {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program).to_lowercase();
    name.strip_suffix(".exe").map(str::to_owned).unwrap_or(name)
}

/// `\\wsl.localhost\Ubuntu\home\me` → (`Ubuntu`, `/home/me`).
pub fn wsl_split(path: &Path) -> Option<(String, String)> {
    let s = path.to_string_lossy().replace('/', "\\");
    let rest = ["\\\\wsl.localhost\\", "\\\\wsl$\\", "\\\\?\\UNC\\wsl.localhost\\", "\\\\?\\UNC\\wsl$\\"]
        .iter()
        .find_map(|p| s.get(..p.len()).filter(|h| h.eq_ignore_ascii_case(p)).map(|_| &s[p.len()..]))?;
    let (distro, tail) = rest.split_once('\\').unwrap_or((rest, ""));
    if distro.is_empty() {
        return None;
    }
    Some((distro.to_owned(), format!("/{}", tail.replace('\\', "/").trim_end_matches('/'))))
}

/// A path printed inside the session, as this program can open it.
pub fn host_path(path: &str, distro: Option<&str>) -> PathBuf {
    host_path_for(path, distro, cfg!(windows))
}

fn host_path_for(path: &str, distro: Option<&str>, windows: bool) -> PathBuf {
    if !windows || !path.starts_with('/') {
        return PathBuf::from(path);
    }
    // /mnt/c/Users → C:\Users
    let b = path.as_bytes();
    if path.starts_with("/mnt/") && b.len() >= 6 && b[5].is_ascii_alphabetic() && (b.len() == 6 || b[6] == b'/') {
        let drive = (b[5] as char).to_ascii_uppercase();
        return PathBuf::from(format!("{drive}:\\{}", path[6..].trim_start_matches('/').replace('/', "\\")));
    }
    match distro {
        Some(d) if !d.is_empty() => PathBuf::from(format!("\\\\wsl.localhost\\{d}{}", path.replace('/', "\\"))),
        _ => PathBuf::from(path),
    }
}

/// What the bash hooks report.
#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    /// A command started.
    Run(String),
    /// Back at the prompt: the exit status if a command ran, and where.
    Prompt { status: Option<i32>, distro: String, cwd: String },
}

pub fn parse_mark(title: &str) -> Option<Mark> {
    let rest = title.strip_prefix(MARK)?;
    if let Some(cmd) = rest.strip_prefix("run:") {
        return Some(Mark::Run(cmd.trim().to_owned()));
    }
    let rest = rest.strip_prefix("prompt:")?;
    let mut parts = rest.splitn(3, ':');
    let status = parts.next()?.parse().ok();
    let distro = parts.next()?.to_owned();
    let cwd = parts.next()?.to_owned();
    Some(Mark::Prompt { status, distro, cwd })
}

/// Something clickable in the output.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Url(String),
    /// A path as printed, maybe with a line and column.
    Path { path: String, line: Option<usize>, column: Option<usize> },
}

/// The link around character `col` of `line`: its char range and target.
/// Paths are only candidates; the caller checks that the file exists.
pub fn token_at(line: &str, col: usize) -> Option<(std::ops::Range<usize>, Target)> {
    let chars: Vec<char> = line.chars().collect();
    if col >= chars.len() || chars[col].is_whitespace() {
        return None;
    }
    let stop = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | '|');
    let mut start = col;
    while start > 0 && !stop(chars[start - 1]) {
        start -= 1;
    }
    let mut end = col + 1;
    while end < chars.len() && !stop(chars[end]) {
        end += 1;
    }
    // Trim wrapping punctuation: (src/a.rs:3), [x], "foo.rs", trailing , ; . :
    let opening = |c: char| matches!(c, '(' | '[' | '{');
    while start < end && (opening(chars[start]) || matches!(chars[start], ',' | ';')) {
        start += 1;
    }
    loop {
        let count = |c: char| chars[start..end].iter().filter(|&&x| x == c).count();
        let trim = match chars.get(end.wrapping_sub(1)) {
            _ if end <= start => false,
            Some(',' | ';' | '.' | ':') => true,
            // A closing bracket goes only when it has no partner: (a.rs) but not a.c(12).
            Some(')') => count('(') < count(')'),
            Some(']') => count('[') < count(']'),
            Some('}') => count('{') < count('}'),
            _ => false,
        };
        if !trim {
            break;
        }
        end -= 1;
    }
    if start >= end || col < start || col >= end {
        return None;
    }
    let text: String = chars[start..end].iter().collect();
    for scheme in ["https://", "http://", "file://"] {
        if text.starts_with(scheme) && text.len() > scheme.len() {
            return Some((start..end, Target::Url(text)));
        }
    }
    let (path, line_no, column) = split_position(&text);
    let looks_like_path = path.contains('/') || path.contains('\\') || path.contains('.');
    if path.is_empty() || !looks_like_path || path.contains("://") {
        return None;
    }
    Some((start..end, Target::Path { path: path.to_owned(), line: line_no, column }))
}

/// `src/a.rs:12:5` → (`src/a.rs`, 12, 5); also `a.py(12)` and `a.rs:12`.
fn split_position(text: &str) -> (&str, Option<usize>, Option<usize>) {
    if let Some(open) = text.rfind('(') {
        if let Some(inner) = text[open + 1..].strip_suffix(')') {
            let mut nums = inner.split(',').map(|n| n.trim().parse::<usize>().ok());
            if let Some(Some(l)) = nums.next() {
                return (&text[..open], Some(l), nums.next().flatten());
            }
        }
    }
    let mut path = text;
    let mut nums = Vec::new();
    while nums.len() < 2 {
        match path.rsplit_once(':') {
            Some((head, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
                nums.push(n.parse().ok());
                path = head;
            }
            _ => break,
        }
    }
    // A Windows drive letter isn't a line number: C:\x
    match nums.as_slice() {
        [] => (path, None, None),
        [l] => (path, *l, None),
        [c, l] => (path, *l, *c),
        _ => unreachable!(),
    }
}

fn base64(s: &str) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in s.as_bytes().chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Quotes for a POSIX shell.
fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-+".contains(&b)) {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Quotes one argument for a Windows command line (CommandLineToArgvW rules).
fn win_quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '"']) {
        return arg.to_owned();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

pub const TEMPLATE: &str = r#"# Terminals. Save this file and new terminals use it; open ones keep
# running with what they started with (use Restart).
#
# shell: the program a new terminal runs. Leave it empty for the default:
# wsl.exe on Windows (your default WSL distro, or the one the folder is in),
# your $SHELL on Linux and macOS. Examples: "powershell.exe", "cmd.exe",
# "/bin/zsh", "C:\\Program Files\\Git\\bin\\bash.exe".
shell = ""

# args: arguments for it. When empty, Supreme starts the shell in the folder
# you picked and, for bash and zsh, adds small hooks that show the running
# command, ✓ or ✗ when it ends, and the current folder (for clickable paths).
args = []

# integration: false starts bash/zsh without those hooks.
integration = true

# blocks: point at a command to copy it with its output, or open it as a new
# file. false turns this off: at once here, and new terminals (or Restart)
# get a prompt without Supreme's marks.
blocks = true
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn s(shell: &str) -> Settings {
        Settings { shell: shell.into(), ..Settings::default() }
    }

    #[test]
    fn wsl_paths() {
        let p = Path::new(r"\\wsl.localhost\Ubuntu\home\me\proj");
        assert_eq!(wsl_split(p), Some(("Ubuntu".into(), "/home/me/proj".into())));
        assert_eq!(wsl_split(Path::new(r"\\wsl$\Debian\")), Some(("Debian".into(), "/".into())));
        assert_eq!(wsl_split(Path::new(r"C:\Users")), None);
        assert_eq!(wsl_split(Path::new("/home/me")), None);
        assert_eq!(host_path_for("/home/me/a.rs", Some("Ubuntu"), true), PathBuf::from(r"\\wsl.localhost\Ubuntu\home\me\a.rs"));
        assert_eq!(host_path_for("/mnt/c/Users/x", Some("Ubuntu"), true), PathBuf::from(r"C:\Users\x"));
        assert_eq!(host_path_for("/home/me/a.rs", Some("Ubuntu"), false), PathBuf::from("/home/me/a.rs"));
    }

    #[test]
    fn wsl_launch_has_folder_and_hooks() {
        let l = launch_for(&s(""), Path::new(r"\\wsl.localhost\Ubuntu\home\me\p q"), Os::Windows);
        assert_eq!(l.program, "wsl.exe");
        assert_eq!(l.cwd, None);
        assert_eq!(&l.args[..4], ["-d", "Ubuntu", "--cd", "\"/home/me/p q\""]);
        assert_eq!(&l.args[4..7], ["--exec", "bash", "-c"]);
        assert!(l.args[7].starts_with('"') && l.args[7].contains("base64 -d"));
        assert!(!l.args[8].contains([' ', '"']));
        assert!(l.hooks);
        assert_eq!(l.distro.as_deref(), Some("Ubuntu"));
        // Own arguments: used as they are, no hooks.
        let own = Settings { shell: "wsl.exe".into(), args: vec!["-d".into(), "Arch".into()], integration: true, blocks: true };
        let l = launch_for(&own, Path::new(r"C:\x"), Os::Windows);
        assert_eq!(l.args, ["-d", "Arch"]);
        assert!(!l.hooks);
    }

    #[test]
    fn blocks_are_on_unless_turned_off() {
        assert!(toml::from_str::<Settings>("").unwrap().blocks);
        assert!(!toml::from_str::<Settings>("blocks = false").unwrap().blocks);
        for hooks in [BASH_HOOKS, ZSH_HOOKS] {
            // Only the definition is left, never a call; the marks stay.
            let off = hooks_text(hooks, false);
            assert_eq!(hooks.matches("__sup_wrap").count(), 2);
            assert_eq!(off.matches("__sup_wrap").count(), 1);
            assert!(off.contains("prompt:$s"));
        }
    }

    #[test]
    fn unix_bash_and_zsh_get_hooks_other_shells_dont() {
        let l = launch_for(&s("/bin/bash"), Path::new("/tmp"), Os::Unix);
        assert!(l.hooks);
        assert_eq!(l.cwd.as_deref(), Some(Path::new("/tmp")));
        assert!(l.args[1].contains("exec /bin/bash --rcfile"));
        assert_eq!(l.env.get("TERM").map(String::as_str), Some("xterm-256color"));
        let l = launch_for(&s("/bin/zsh"), Path::new("/tmp"), Os::Unix);
        assert!(l.hooks);
        assert_eq!(l.cwd.as_deref(), Some(Path::new("/tmp")));
        // -f: the outer shell skips the user's files; the shims read them once.
        assert_eq!(l.args[..2], ["-f", "-c"]);
        assert!(l.args[2].ends_with("exec /bin/zsh -i"), "{}", l.args[2]);
        assert_eq!(l.args.len(), 6);
        // A login shell only on macOS, as its terminals do.
        let l = launch_for(&s("/bin/zsh"), Path::new("/tmp"), Os::Mac);
        assert!(l.args[2].ends_with("exec /bin/zsh -li"), "{}", l.args[2]);
        let l = launch_for(&s("/usr/bin/fish"), Path::new("/tmp"), Os::Unix);
        assert!(!l.hooks && l.args.is_empty());
        let off = Settings { shell: "bash".into(), integration: false, ..Settings::default() };
        assert!(!launch_for(&off, Path::new("/tmp"), Os::Unix).hooks);
        let off_zsh = Settings { shell: "zsh".into(), integration: false, ..Settings::default() };
        let l = launch_for(&off_zsh, Path::new("/tmp"), Os::Unix);
        assert!(!l.hooks && l.args.is_empty());
        assert_eq!(launch_for(&off_zsh, Path::new("/tmp"), Os::Mac).args, ["-l"]);
    }

    #[test]
    fn marks() {
        assert_eq!(parse_mark("__supreme__:run:cargo test"), Some(Mark::Run("cargo test".into())));
        assert_eq!(
            parse_mark("__supreme__:prompt:101:Ubuntu:/home/me/a:b"),
            Some(Mark::Prompt { status: Some(101), distro: "Ubuntu".into(), cwd: "/home/me/a:b".into() })
        );
        assert_eq!(
            parse_mark("__supreme__:prompt:::/tmp"),
            Some(Mark::Prompt { status: None, distro: String::new(), cwd: "/tmp".into() })
        );
        assert_eq!(parse_mark("me@host: ~"), None);
    }

    #[test]
    fn links() {
        let line = "  --> src/find.rs:42:18";
        let (r, t) = token_at(line, 10).unwrap();
        assert_eq!(r, 6..23);
        assert_eq!(t, Target::Path { path: "src/find.rs".into(), line: Some(42), column: Some(18) });
        assert_eq!(token_at(line, 2), None);
        let (_, t) = token_at("see (README.md) now", 6).unwrap();
        assert_eq!(t, Target::Path { path: "README.md".into(), line: None, column: None });
        let (_, t) = token_at("File \"app.py\", line 3", 7).unwrap();
        assert_eq!(t, Target::Path { path: "app.py".into(), line: None, column: None });
        let (_, t) = token_at("go to https://example.com/a?b=1.", 10).unwrap();
        assert_eq!(t, Target::Url("https://example.com/a?b=1".into()));
        let (_, t) = token_at("x C:\\code\\a.rs:7 y", 5).unwrap();
        assert_eq!(t, Target::Path { path: "C:\\code\\a.rs".into(), line: Some(7), column: None });
        let (_, t) = token_at("at foo.c(12,4)", 5).unwrap();
        assert_eq!(t, Target::Path { path: "foo.c".into(), line: Some(12), column: Some(4) });
        assert_eq!(token_at("plain words only", 3), None);
    }

    #[test]
    fn encoding_and_quoting() {
        assert_eq!(base64("Man"), "TWFu");
        assert_eq!(base64("Ma"), "TWE=");
        assert_eq!(base64("M"), "TQ==");
        assert_eq!(win_quote("plain"), "plain");
        assert_eq!(win_quote("a b"), "\"a b\"");
        assert_eq!(win_quote("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(win_quote("C:\\dir with space\\"), "\"C:\\dir with space\\\\\"");
        assert_eq!(sh_quote("/bin/bash"), "/bin/bash");
        assert_eq!(sh_quote("/opt/my bash"), "'/opt/my bash'");
    }
}
