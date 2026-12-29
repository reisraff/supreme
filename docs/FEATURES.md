# Supreme: features and guide

Everything Supreme does, how to use it, and how to change it. For installing,
see the [README](../README.md).

- [Opening files and folders](#opening-files-and-folders)
- [Sidebar](#sidebar)
- [Tabs and editing](#tabs-and-editing)
- [Find and replace](#find-and-replace)
- [Multiple cursors](#multiple-cursors)
- [Saving](#saving)
- [Formatting](#formatting)
- [Syntax highlighting and languages](#syntax-highlighting-and-languages)
- [Command palette](#command-palette)
- [Terminals](#terminals)
- [Status bar](#status-bar)
- [Shortcuts](#shortcuts)
- [Customising](#customising)
- [Known limits](#known-limits)
- [Development notes](#development-notes)

## Opening files and folders

```bash
sup                     # new window
sup .                   # new window showing this folder
sup src/main.rs         # open a file (its folder shows in the sidebar)
sup notes/todo.md       # a file that doesn't exist yet opens empty; saving creates it
sup -a ../other-repo    # add to the running window (opens one if none is running)
sup -a README.md
```

- Folders join the sidebar and files open in tabs. A file that's already open
  switches to its tab.
- **One window:** `sup -a PATH` sends files and folders to the window that's
  already open.
- The WSL launcher turns paths into Windows paths (`\\wsl.localhost\…`) and
  starts the editor in the background, so the shell stays free. Set
  `SUPREME_EXE` to run a different binary; a Linux binary gets Linux paths.
- **File → Open File** (Ctrl+Shift+O), **Add Folder** (Ctrl+O) and **Save As**
  use the system's own dialogs. On Linux they go through the desktop portal
  (`xdg-desktop-portal`); where there is none, such as WSLg, Add Folder and Save
  As ask for a typed path instead (`~` works). **File: Add Folder (Type Path)…**
  and **File: Save As (Type Path)…** in the palette always do.
- **Supreme remembers what was open:** the file tabs, the active one and each
  cursor come back on the next start (files that are gone are skipped). Started
  without paths, it also shows the sidebar folders from last time.
- Files in UTF-8 (with or without a BOM), UTF-16 (with a BOM) and Windows-1252
  ("Latin-1") open, and save in the encoding they came in; the status bar shows
  any encoding other than UTF-8. **File: Convert to UTF-8** in the palette (or a
  click on the encoding) changes it. Binary files (with NUL bytes) refuse to
  open.
- Files over 1 MB open read-only with a note above them, because each key
  would lay out the whole file again (about 200 ms at 1 MB). **Edit Anyway**
  in the note makes them editable.

## Sidebar

- Shows one or more folders. Folders are listed first, and `.git` is hidden.
- Right-click a file or folder for **New File**, **New Folder**, **Delete**,
  **Refresh Folder**, **Find in Folder** and **Open Terminal Here**.
- **Delete** moves the file or folder to the Recycle Bin (Windows) or Trash
  (macOS, Linux), where it can be restored. Where that isn't possible (some
  network or WSL paths), the dialog says why and offers **Delete for Good**.
- Right-click a top folder to remove it from the sidebar.
- Right-click the empty space below the folders for **Add Folder to
  Workspace…**, the same as **File → Add Folder** (Ctrl+O).
- The **TERMINALS** section at the bottom lists terminal sessions (see
  [Terminals](#terminals)).

## Tabs and editing

- Monospace editor with line numbers and no line wrapping.
- Ctrl+PageDown / Ctrl+PageUp move between tabs. Ctrl+W or a middle-click
  closes one.
- Ctrl+= and Ctrl+- change the font size, and Ctrl+0 resets it. The size is
  remembered and applies to the terminals too.

## Find and replace

- **Ctrl+F** finds and **Ctrl+Shift+F** finds and replaces, in the current tab.
- Toggles for case-sensitive and regex search. Every match is outlined, and the
  bar shows the count ("3 of 12").
- Find Next/Previous (F3 / Shift+F3), **Find All** (a cursor at every match),
  **Replace Next** and **Replace All**.
- In regex mode the replacement can use `$1` or `${name}`.
- In the find bar: Enter finds the next match, Shift+Enter the previous,
  Alt+Enter puts a cursor on every match. Tab moves to the replace field, where
  Enter replaces the current match and moves on.

**Find in Folder:** right-click a folder to search every text file under it.
Click a result to open the file at the match. Files open in tabs are searched
as they are there, unsaved changes included.

**Replace in Folder:** after a search, click **Replace…** and type the
replacement; each result shows what it becomes. **Replace All in Folder…**
asks first, then opens every file found in a tab with the change made but not
saved. Check them, then **File → Save All** (Ctrl+Alt+S), or close a tab
without saving to drop its change.

## Multiple cursors

- **Ctrl+D** selects the word under the cursor, then each next occurrence.
- **Ctrl+Alt+Up / Ctrl+Alt+Down** add a cursor on the line above or below.
- Typing, deleting, pasting, copying and arrow keys act on all cursors.
  Ctrl+Left/Right (Option on macOS) move by word; on macOS Cmd+Left/Right go to
  the line's start or end and Cmd+Backspace deletes to the start.
- Esc or a click goes back to one cursor.

## Saving

- Save (Ctrl+S), Save As (Ctrl+Shift+S) and Save All (Ctrl+Alt+S).
- **A save never leaves a broken file:** the text is written to a temporary
  file next to the original, flushed to disk, then renamed over it. A crash, a
  full disk or a power cut leaves the old file or the new one, never a mix. The
  file keeps its permissions, and a symlink keeps pointing where it did.
- **Line endings stay as they were:** a file with Windows line endings (CRLF)
  is edited with plain line breaks and written back with CRLF (the status bar
  shows `CRLF`). A file with mixed endings is saved exactly as it is.
- **Changes by other programs:** when the window gets focus again (and every
  two seconds for the current tab), Supreme checks whether open files changed
  on disk, after a `git checkout` or a formatter run, say. A tab without edits
  reloads at once; a tab with edits asks whether to reload or keep your
  version. Saving over a file that changed since asks before writing.
- Unsaved tabs show a `•`, and the window title a `●`. The mark clears if you
  undo back to the saved text.
- **No lost work:** Supreme asks before closing a tab or quitting with unsaved
  changes, and before quitting while a terminal is running a command.
- **Recovery after a crash:** every 5 seconds, tabs with unsaved changes are
  copied to `recovery/` in the config folder. If Supreme crashes, is killed or
  the computer shuts down, the next start offers to restore them as unsaved
  tabs. A normal quit removes the copies.
- **Crash log:** if Supreme crashes, the error and where it happened go to
  `crash.log` in the config folder, and the next start says so with a button to
  open it. Please attach it to an issue.

## Formatting

Type "format" in the palette (Ctrl+P):

- **Format: Format File** (Alt+Shift+F) formats the whole tab.
- **Format: Format Selection** formats the lines the selection touches; with
  no selection, the current line. Its indentation stays relative to the first
  line, and the rest of the file is untouched.

Both show what will run (`base rules`, `rustfmt`, `base rules + ruff`). The
result goes in as one edit: one Ctrl+Z undoes it. If you type while a format
runs, its result is dropped.

**The base rules** are Supreme's own formatter. They work without any tool and
only move whitespace and line breaks, never anything else: Supreme checks this
before using the result. Strings, comments and regexes are never touched.
They run in this order:

| # | Pass | What it does |
|---|------|--------------|
| 1 | Line endings | With `eol` set, every line ends the same (the tab then saves with it) |
| 2 | Brace lines | What follows `{` goes on a new line, `}` on its own line; `{` on its statement's line or the next (`brace_style`). `{ x }` on one line stays |
| 2b | Value lines | JSON only: one value per line. A non-empty `{` or `[` ends its line, each `,` too, and `}` `]` go on their own line, so a one-line JSON comes out fully laid out. `{}` and `[]` stay (off with `split_blocks = false`) |
| 3 | Statement lines | `a(); b();` becomes two lines; `for (;;)` and Go's `for i := 0; i < n; i++ {` stay |
| 4 | Punctuation spacing | No space before `,` `;` `:`, one after; none inside `( )` `[ ]`, one inside `{ }` (`space_in_parens`, `space_in_braces`) |
| 5 | Brace spacing | `if (x) {`; `print (x)` becomes `print(x)` |
| 6 | Operator spacing | One space around `=` `==` `+` `&&` `=>`…; none after a unary `-` `!` `&`, none around `.` and `::`. Operators that mean two things (`*` for pointers in C, `<` for generics) are left as written |
| 7 | Re-indent | Each line's depth from the brackets, `case` lines, and lines that carry on the one before (`.then(…)`, a line after `=`); Python keeps its levels and only changes the indent style |
| 8 | Trailing whitespace | Removed, except inside strings and Markdown's two-space line break |
| 9 | Blank lines | At most `max_blank_lines` in a row; none right after `{` or before `}` |
| 10 | Final newline | Exactly one at the end (not in Format Selection) |

Passes 2 to 7 need to know the language's strings, comments and operators.
They run for Rust, C, C++, C#, Java, Groovy, JavaScript, TypeScript, Go, PHP,
Kotlin, Swift, Dart, Scala, CSS/SCSS/Less, JSON and Python (no braces there).
Other languages get passes 8 to 10.

Indentation keeps what the file already uses (tabs, or 2 or 4 spaces) unless
`indent` and `indent_size` say otherwise. Go and Makefiles use tabs. A file
with no indentation yet uses 4 spaces, JSON 2.

**Settings** come from `format.toml` (**Preferences → Format**), later
winning: `[default]`, the language's own defaults, `[language.Go]`, the first
matching `[[file]]` pattern, then the project's `.editorconfig` files
(`indent_style`, `indent_size`, `tab_width`, `end_of_line`,
`trim_trailing_whitespace`, `insert_final_newline`; turn them off with
`editorconfig = false`). `format = false` turns formatting off, for example for
`**/*.min.js`.

**Plugins** are external formatters: a command that reads the file on stdin and
prints the result, run in the file's folder so the project's own config
applies. `mode = "replace"` runs it instead of the base rules, `mode = "on top"`
after them:

```toml
[language.Rust]
plugin = { command = "rustfmt --emit stdout --edition 2021", mode = "replace" }

[language.Python]
plugins = [{ command = "ruff check --select I --fix --stdin-filename {file} -", mode = "on top" }]
```

`{file}` is the file's path; `{line_start}` and `{line_end}` give Format
Selection's lines to a tool that can format part of a file. A tool without
them formats whole files only, so Format Selection uses the base rules there.
A plugin that isn't installed is skipped with a message (the base rules run
instead of a missing replacing one); one that fails or takes over 10 s leaves
the text as it was. Files under `\\wsl.localhost\` run the command inside
that WSL distro.

**Format on save:** `format_on_save = true` formats before Ctrl+S writes. If
the format fails, the file is saved as typed and the status bar says why.

## Syntax highlighting and languages

- 194 languages (Sublime Text's grammar format, via syntect), plus your own
  grammars.
- The default theme is "Supreme Night", from the logo's colours; about 30
  others are built in. **Theme: …** in the palette switches.
- **Knows the language without a file name:** a pasted or untitled buffer gets
  its language from the first line (`<?php`, `#!/usr/bin/env node`). Once you
  pause typing, it guesses from what the text looks like: PHP, JavaScript,
  TypeScript, Python, Rust, Go, Java, C#, C, C++, Ruby, Lua, HTML, XML, CSS,
  JSON, YAML, TOML, SQL, shell, Markdown or Dockerfile. When it isn't sure it
  stays Plain Text.
- The language is chosen in this order: set by you → `languages.toml` → file
  name → first line → guessed from the text → Plain Text.
- A language you set by hand is remembered for that file.

## Command palette

**Ctrl+Shift+P** opens a fuzzy search over every command (Ctrl+P too, until
there is a "go to file").

- Type to filter, ↑/↓ to choose, Enter to run, Esc to close.
- Type `set syntax php`, or just `php`, to force a language, like Sublime.
- Type `term` for the terminal commands: new terminal, show, rename, restart
  and close.
- **Help → About Supreme** (palette: `about`) shows the version and the
  release's name, currently "The life is a chicken". `supreme --version`
  prints both too.

## Terminals

![A terminal session in Supreme](images/terminal.png)

### Sessions

- The **+** on the TERMINALS header starts a shell in the sidebar folder that
  holds the current file. **Open Terminal Here** on any folder starts one
  there. The **Terminal** menu and the palette can do both.
- On Windows the shell is bash in WSL, in the folder's own distro: a folder
  under `\\wsl.localhost\Ubuntu\…` opens in Ubuntu at that Linux path. On
  Linux and macOS it is `$SHELL`.
- Each session gets a row named after its folder ("src", then "src 2"). Rename
  it with a double-click on the row, the row's right-click menu or the
  **Rename** button.
- Picking a row fills the editor area with that terminal, always at full size.
  The file tabs stay visible with none selected. Picking a file or a tab brings
  the editor back.
- Sessions keep running while hidden. Output in a hidden session updates its
  row at most twice a second, so busy hidden terminals cost almost no CPU.

### Row marks

| Mark | Meaning |
|------|---------|
| Green dot, command underneath | A command is running |
| Yellow dot | New output you haven't seen |
| ✓ | The last command, or the shell, ended with code 0 |
| ✗ | It ended with an error code |

While a command runs, the bar above the terminal shows it next to the session's
current folder.

### When a shell ends

The row stays, marked ✓ or ✗, and clicking it still shows the last screen.
**Restart** starts a new shell in the same folder; **Close** removes the row.
Closing a terminal that is running a command asks first.

### After restarting Supreme

Sessions come back with the same names and folders, as fresh shells. Each one
starts the first time you open it.

### Keys

- Every key goes to the shell: Ctrl+C stops a command, Ctrl+P is the previous
  command, and Esc and Tab belong to the shell.
- The only exceptions are **Ctrl+Shift+P** for the palette and **Ctrl+= / Ctrl+- /
  Ctrl+0** for the font size. Ctrl+- is therefore not the shell's undo; Ctrl+_
  still is.
- There is no shortcut to open or switch sessions: use the sidebar, the
  **Terminal** menu or the palette.

### Copy, paste and scrolling

- **Ctrl+Shift+C** copies the selection and **Ctrl+Shift+V** pastes (on macOS
  also **Cmd+C** and **Cmd+V**, while Ctrl+C still stops a command). The
  right-click menu has Copy, Paste and Clear; both paste into the shell or the
  program running in it, tmux included.
- Drag to select. Double-click selects a word and triple-click a line.
- The mouse wheel or **Shift+PageUp / Shift+PageDown** scroll back through the
  history. A "↑ N lines" banner shows how far back you are.
- Programs that use the mouse (vim, htop, tmux with `mouse on`) get the clicks
  and the wheel.

### Command blocks

With the hooks (bash or zsh, see [Choosing the shell](#choosing-the-shell)),
each command is a block: its prompt, the command and its output. Point at one
and it gets a yellow border with two buttons:

- **Copy** puts the whole block on the clipboard as plain text: the prompt, the
  command, then the output. Colours go, rows that only wrapped because of the
  terminal's width become one line again, and trailing spaces are removed.
- **Open in new file** opens the same text in a new tab, as Ctrl+N would. The
  language is guessed as usual (JSON output opens as JSON); it is unsaved until
  you save it. Over 1 MB it opens read-only, like any large file.

A command still running has a block too, up to the cursor. Blocks hide while a
full-screen program (vim, less, htop) or a program that uses the mouse is
running.

**Long output.** The terminal keeps the last 10,000 rows. A block shows as long
as any of its rows is still there; once its prompt has scrolled out, the block
starts at the top of the history and says "↑ started above the scrollback".
Copy and Open still give the whole output, prompt included: Supreme keeps a
plain-text copy of each block beside the terminal (up to 64 MB per block,
then only its last rows; dropped once the block has left the history entirely).

**Turning them off.** Blocks are on by default. Set `blocks = false` in
**Preferences → Terminal (terminal.toml)**: they disappear as soon as you save,
and new terminals get a plain prompt. After turning them back on, restart the
terminals that were started without them.

How it works: the hooks print the prompt inside a terminal link whose address
starts with `supreme:`. The terminal keeps that link on the prompt's own
characters, so the blocks follow the text when it scrolls, when the window is
resized and when it is cleared.

Not yet: blocks inside tmux, in shells without the hooks (fish, PowerShell,
cmd) and on Windows hosts whose console drops terminal links.

### Links

Hold Ctrl and click:

- a URL to open it in the browser;
- a file path to open it in a tab. `path:line` and `path:line:col` (also
  `path(line,col)`) jump to that place. Relative paths are read from the
  shell's current folder.

A link longer than the terminal's width that wraps onto the next rows is
found whole, also inside tmux and other full-screen programs (there a URL is
joined with the next row when it fills its row to the last column).

### Full-screen programs

vim, htop, less, man and tmux work, including tmux splits, your own
`~/.tmux.conf` key bindings and its mouse mode.

### Choosing the shell

**Preferences → Terminal (terminal.toml)** sets the program, its arguments and
whether bash gets Supreme's hooks:

```toml
shell = "powershell.exe"   # empty: wsl.exe on Windows, $SHELL on Linux/macOS
args = []                  # empty: Supreme passes the folder (and, for bash/zsh, its hooks)
integration = true         # false: plain bash/zsh, no running/✓/✗ marks and no command blocks
blocks = true              # false: no command blocks
```

With bash (directly or through `wsl.exe`) and zsh, Supreme adds a few lines after
your `~/.bashrc` or `~/.zshrc`. Your own files are never changed: for bash the
lines are passed in the launch command; for zsh they go in a temporary
`ZDOTDIR` that reads your startup files (`ZDOTDIR` included) and is deleted as
the shell starts. zsh starts as a login shell on macOS, as Terminal does, and
as a plain interactive shell elsewhere. The lines report the running command,
its exit status and the current folder through the terminal title, so the
sidebar can show them and relative paths can be clicked, and put the prompt
inside a `supreme:` link for [command blocks](#command-blocks). A theme that
builds the prompt (starship, oh-my-posh, powerlevel10k) still works: the link
is added after it, on every prompt. Other shells work too, without those marks.

## Status bar

- The file path, save and error messages, and the cursor's line and column.
- `CRLF` for files with Windows line endings, and the encoding when it isn't
  UTF-8 (click it to convert).
- The language and how it was chosen: `PHP · file name`, `Python · guessed`,
  `Markdown · set by you`. Click it to change the language.
- With a terminal showing: the session name, the program and the size in
  columns × rows.
- A mistake in a config file shows here; click it for the list.

## Shortcuts

| Keys | Action |
|------|--------|
| Ctrl+N | New file |
| Ctrl+O | Add folder |
| Ctrl+Shift+O | Open file |
| Ctrl+S | Save |
| Ctrl+Shift+S | Save as |
| Ctrl+Alt+S | Save all |
| Ctrl+W | Close tab (or middle-click the tab) |
| Ctrl+PageDown / Ctrl+PageUp | Next / previous tab |
| Ctrl+Q | Quit |
| Ctrl+F | Find |
| Ctrl+Shift+F | Find and replace |
| F3 / Shift+F3 | Find next / previous |
| Alt+Shift+F | Format the file (palette: Format Selection for the selected lines) |
| Ctrl+D | Select the word, then add the next occurrence |
| Ctrl+Alt+Up / Ctrl+Alt+Down | Add a cursor above / below |
| Esc | Back to one cursor; closes the find bar |
| Ctrl+= / Ctrl+- / Ctrl+0 | Font size bigger / smaller / default |
| Ctrl+Shift+P | Command palette (Ctrl+P opens it too, outside terminals) |
| Ctrl+Alt+Shift+P | Show the scope names under the cursor (for writing theme rules) |

On macOS, read Cmd for Ctrl and Option for Alt in this table.

In a terminal: Ctrl+Shift+C copy, Ctrl+Shift+V paste, Ctrl+click opens a link,
Shift+PageUp / Shift+PageDown scroll. Everything else goes to the shell (see
[Keys](#keys)).

## Customising

Everything lives in one folder:

- Windows: `%APPDATA%\supreme`
- Linux / macOS: `~/.config/supreme` (or `$XDG_CONFIG_HOME/supreme`)
- Anywhere: set `SUPREME_CONFIG` to a folder

Open it with **Preferences → Open Config Folder**. Each file is created from a
commented template the first time you open it from the Preferences menu or the
palette. Save a file and Supreme reloads it. A mistake is reported in the
status bar (click it for the list), and the rest still applies.

| File | What it sets |
|------|--------------|
| `theme.toml` | `base` theme, `[editor]` colours (background, caret, selection, line numbers), `[scopes]` colours for any syntax scope |
| `languages.toml` | `[extensions]` (`h = "C++"`) and `[files]` patterns (`"Jenkinsfile" = "Groovy"`) that beat the built-in choice |
| `detect.toml` | Your own rules for guessing a language from text; can add to, replace or turn off the built-in ones |
| `terminal.toml` | The program new terminals run (`shell`), its `args`, and whether bash/zsh gets Supreme's hooks (`integration`) and command blocks (`blocks`) |
| `format.toml` | How Format File and Format Selection lay out code, per language or file pattern, and external formatters (see [Formatting](#formatting)) |
| `syntaxes/` | Extra `.sublime-syntax` grammars, e.g. copied from a Sublime package |
| `state.toml` | Written by Supreme: font size, the languages you set by hand per file, the terminal sessions, and the open files and folders |
| `recovery/`, `crash.log` | Written by Supreme: copies of unsaved tabs (see [Saving](#saving)) and the crash log |

A `theme.toml` example:

```toml
base = "Supreme Night"     # or "Dracula", "Nord", "Monokai Extended", "Blackboard.tmTheme" (a file in this folder)

[editor]
caret = "#FFD27A"

[scopes]
"comment"            = { fg = "#7D80A0", italic = true }
"string"             = "#8EF0C8"
"source.php keyword" = "#FF8A8A"
```

A rule for `string` recolours every kind of string, beating the base theme's
more specific rules. To find a scope name, put the cursor on the text and press
Ctrl+Alt+Shift+P. **Theme: …** in the palette switches `base` for you.

Terminals use the theme's background, text, caret and selection colours.

## Known limits

- Encodings: UTF-8, UTF-16 with a BOM and Windows-1252. Other 8-bit encodings
  (Latin-2, Shift-JIS…) open as Windows-1252, so some characters look wrong;
  UTF-16 without a BOM refuses to open.
- Find in Folder skips `.git`, binary files and files over 4 MB, and stops at
  10,000 matches; Replace in Folder changes only the files it found.
- Untitled tabs don't come back after a restart unless Supreme crashed (then
  recovery offers them).
- With several cursors, undo (Ctrl+Z) goes back to one cursor first, and text
  from an input method or a dead key (Option+E, then E) appears only once it is
  complete, with no preview while you compose it.
- Large files are slow to edit, because egui lays out the whole text on every
  key: about 60 ms at 0.5 MB and 200 ms at 1 MB. Files over 1 MB open
  read-only (Edit Anyway lifts it); files over 2 MB are shown without colours.
- Background colours of individual scopes aren't shown.
- Formatting: the base rules don't wrap long lines, align assignments or reorder
  imports; use a plugin for that. With several cursors, Format Selection uses
  the main selection.
- Chinese, Japanese, Korean and emoji come from a system font: Microsoft YaHei,
  Yu Gothic, Malgun Gothic and Segoe UI Emoji on Windows; PingFang, Hiragino
  and Apple SD Gothic Neo on macOS; Noto Sans CJK, WenQuanYi or Droid Sans
  Fallback, and Noto Emoji or Symbola, on Linux (install one if CJK shows as
  boxes). Emoji draw in one colour: egui can't draw colour emoji fonts.
- Themes in Sublime's newer `.sublime-color-scheme` format can't be used as a
  base; `.tmTheme` files can.
- Guessing needs at least 3 non-empty lines and only reads the first 20 KB.
- Opening WSL files from the Windows build goes through `\\wsl.localhost`,
  which is slower for big folders.
- Terminals:
  - The running command, ✓/✗ for each command and the current folder need bash
    or zsh with `integration = true`. With other shells, rows only show new output and
    the shell's own exit.
  - A program still running in a terminal when Supreme quits is stopped with it.
    On Windows this holds even when Supreme is killed (Task Manager, a crash):
    each terminal's shell and console host end with it. Programs that leave the
    terminal on purpose keep running: a tmux server (and everything in its
    panes), or a Windows app started from the shell.
  - On macOS, Option with a letter, digit or punctuation types its symbol
    (`~ @ [ {`, accents) instead of acting as Meta, so Option+B / Option+F
    don't move by word in the shell. With arrows, Backspace or Enter it still
    acts as Alt.
  - On macOS, bash with `integration = true` reads `~/.bashrc` but not
    `~/.bash_profile`. zsh starts as a login shell, as in Terminal.

## Development notes

### Logo and icons

`assets/` holds the logo: `icon.png` (the 1024 px app icon), `mark.png` (the
bubble alone) and the two wordmarks. After changing `icon.png`, run
`scripts/make-icons.sh` to regenerate the window and Linux desktop icon
(`icon-256.png`) and the Windows exe icon (`assets/windows/`). The Linux
desktop entry lives in `assets/linux/dev.reisraff.supreme.desktop`.

### How `-a` works

The open window listens on `127.0.0.1` on a random port. It writes the port
and a random token to a per-user file (`%TEMP%` on Windows, `$XDG_RUNTIME_DIR`
on Linux). `sup -a` reads that file, sends the token and paths, and exits. If
no window answers, it opens a new one.

### CI and builds

Five GitHub Actions workflows:

- **CI** (`.github/workflows/ci.yml`) runs `cargo clippy -D warnings` and
  `cargo test` on Linux, macOS and Windows for every pull request and push to
  `master`, with Rust 1.84, the version the project builds with. A change that
  breaks the macOS or Windows build or its tests shows up here, without a Mac
  or a Windows machine.
- **macOS build**, **Windows build** and **Linux build** (below) run once CI
  has passed on a push to `master` (never for a pull request), or by hand from
  the Actions tab, only on `master`. When two pushes land close together, only
  the newer one is built. Each uploads its file as an artifact with a build
  provenance attestation.
- **Release** (`.github/workflows/release.yml`) runs
  [release-please](https://github.com/googleapis/release-please) on every push
  to `master`. It keeps a release pull request open with the next version
  (`0.1.0-beta.N`) and its `CHANGELOG.md` entry, built from the Conventional
  Commit titles merged since the last release (`feat:` and `fix:` start a
  release; `docs:` and `ci:` are listed in it too). Merging
  that pull request bumps the version in `Cargo.toml`, `Cargo.lock`, the
  README and `.claude/CLAUDE.md`, tags `v0.1.0-beta.N`, publishes the
  release, and runs the three builds, which attach their attested files to
  it under versioned names: `supreme-<version>-windows-x86_64.exe`,
  `supreme-<version>-linux-x86_64` (and `.tar.gz`) and
  `Supreme-<version>-macos.zip`. A last job adds `SHA256SUMS` and names the
  release `Supreme v<version>`. Renaming a file keeps its attestation, which
  names the file's SHA-256.
  Releases are full releases, so GitHub shows the newest one as Latest, even
  though the version stays `0.1.0-beta.N` until 0.1.0. To release without a
  `feat:` or `fix:`, put `Release-As: <version>` in a merged commit's body.

To install a build, download the artifact from the run, then check that
GitHub built it from this repository before opening it. A download from the
browser is the artifact name plus `.zip` (for example
`Supreme-windows-<commit>.zip`) with the file below inside, because GitHub
zips artifacts again. `gh run download <run id> -R reisraff/supreme -n
<artifact name>` saves the inner file in the current folder.

| Build | Artifact name | File inside |
|-------|---------------|-------------|
| macOS | `Supreme-macos-<commit>` | `Supreme-macos.zip` |
| Windows | `Supreme-windows-<commit>` | `supreme.exe` |
| Linux | `Supreme-linux-x86_64-<commit>` | `supreme` and `Supreme-linux-x86_64.tar.gz` |

A release has the same files under versioned names, so you can download them
from the release page instead and verify them the same way.

### macOS builds

**macOS build** (`.github/workflows/macos-build.yml`) runs
`scripts/bundle-macos.sh --universal` (Apple Silicon and Intel), checks the
result, and uploads `Supreme-macos.zip`.

```bash
gh attestation verify Supreme-macos.zip -R reisraff/supreme --source-ref refs/heads/master
unzip Supreme-macos.zip -d ~/Applications
xattr -dr com.apple.quarantine ~/Applications/Supreme.app
```

The app is signed ad hoc, not with an Apple Developer ID, and isn't notarized,
so macOS blocks a downloaded copy until the quarantine flag is removed (or
until you allow it in System Settings → Privacy & Security).
`scripts/install-macos.sh` builds on your own Mac and needs none of this.

### Windows builds

**Windows build** (`.github/workflows/windows-build.yml`) runs
`scripts/build-windows.sh` on Linux, the same zig cross-build as
`scripts/install-wsl.sh`, checks that the result is a 64-bit GUI exe, and
uploads `supreme.exe`. A second job starts it on a Windows runner and checks
that it prints its version; only then does a third job attest that same exe,
so a build that doesn't start is never attested.

```powershell
gh attestation verify supreme.exe -R reisraff/supreme --source-ref refs/heads/master
New-Item -ItemType Directory -Force "$env:LOCALAPPDATA\Programs\Supreme" | Out-Null
Move-Item supreme.exe "$env:LOCALAPPDATA\Programs\Supreme\supreme.exe" -Force
```

The exe isn't code-signed, so SmartScreen may warn the first time it runs
(**More info → Run anyway**). `scripts/install-wsl.sh` builds it locally and
also links the `sup` launcher.

### Linux builds

**Linux build** (`.github/workflows/linux-build.yml`) runs
`scripts/build-linux.sh`, which builds with zig against glibc 2.17, so
the one binary runs on any x86_64 distribution from about 2014 on, whatever
the build machine's glibc. The workflow checks that the binary needs nothing
newer than glibc 2.17 and prints its version, then uploads
the binary itself, `supreme`, and `Supreme-linux-x86_64.tar.gz` (the binary
with its executable bit, `LICENSE`, the `.desktop` entry and the 256 px icon),
both attested.

```bash
gh attestation verify supreme -R reisraff/supreme --source-ref refs/heads/master
chmod +x supreme
mkdir -p ~/.local/bin
mv supreme ~/.local/bin/supreme
```

Or from the tar.gz, which keeps the executable bit and includes the desktop
entry and icon:

```bash
gh attestation verify Supreme-linux-x86_64.tar.gz -R reisraff/supreme --source-ref refs/heads/master
tar -xzf Supreme-linux-x86_64.tar.gz
install -Dm755 supreme/supreme ~/.local/bin/supreme
install -Dm644 supreme/dev.reisraff.supreme.png ~/.local/share/icons/hicolor/256x256/apps/dev.reisraff.supreme.png
install -Dm644 supreme/dev.reisraff.supreme.desktop ~/.local/share/applications/dev.reisraff.supreme.desktop
```

`scripts/install-linux.sh` builds locally and installs the binary, the `sup`
launcher, the desktop entry (pointing directly at `~/.local/bin/supreme`) and
the icon.

### Screenshots

The images in `docs/images/` show a made-up project (`acme-shop`). Retake them
with a throwaway `SUPREME_CONFIG` and dummy files only.
