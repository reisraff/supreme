# Supreme

A personal text editor in Rust on **egui/eframe 0.31**. One window: a folder
sidebar (several folders), tabbed editor, status bar. Version `0.4.0`. <!-- x-release-please-version -->

## Layout

| File | Role |
|------|------|
| `src/main.rs` | CLI parsing (`[-a] [PATH...]`), single-instance handoff, eframe launch |
| `src/app.rs` | `Supreme` app state and all UI: menu, sidebar, tabs, editor, status bar, modal dialogs |
| `src/document.rs` | `Document`: one buffer (path, text, saved hash, encoding, line endings, disk `Stamp`, read-only for files over `READ_ONLY_ABOVE`, cursor line/col); `reload`, `changed_on_disk` |
| `src/fileio.rs` | `decode`/`encode` (UTF-8, UTF-8 BOM, UTF-16 with BOM, Windows-1252; CRLF files edited as LF), `write_atomic` (temp file + fsync + rename, keeps permissions and symlinks), `stamp` (mtime + length) |
| `src/recovery.rs` | Panic hook → `crash.log` (+ `crash.unread` until reported); `Recovery`: unsaved buffers copied every 5 s to `recovery/<pid-ms>/`, a heartbeat thread touches `alive`; sessions whose heartbeat is older than 20 s are offered on the next start |
| `src/pick.rs` | System file dialogs on a thread: `rfd` on Windows/Linux (XDG portal), `osascript` on macOS. On Linux `available()` first checks for the portal service and a FileChooser backend (WSLg has neither, and the D-Bus call would hang); without them, or with an answer within 250 ms, it falls back to the typed-path dialog |
| `src/fonts.rs` | Font setup: system CJK/emoji fonts added behind every family, and the `mono-bold` family (bundled Hack Bold, `assets/fonts/`) for bold scopes and terminal bold |
| `src/format/mod.rs` | Format File / Format Selection: `Style` (settings), `Layer` and `Config` (`format.toml`: `[default]`, `[language.X]`, `[[file]]`), `run` (one formatter: base rules or a replacing plugin, then "on top" plugins), `base_format` (refuses any result that changes more than whitespace), `start` (thread) |
| `src/format/passes.rs` | The base rules: the `Pass` trait and the passes in order (line endings, brace lines, value lines for `expand` languages like JSON, statement lines, punctuation / brace / operator spacing, re-indent, trailing whitespace, blank lines, final newline) |
| `src/format/tokens.rs` | Tokenizer driven by a language table: strings (raw, multi-line, regex), comments, words, punctuation, operators; Rust `macro_rules!` bodies fold into one token |
| `src/format/lang.rs` | Per-language tables (`for_syntax`): comment and quote styles, operators that are spaced, unary-or-binary, tight or left alone, keywords, `case` style, built-in defaults (Go tabs, C# braces on the next line) |
| `src/format/editorconfig.rs` | `.editorconfig` lookup up to `root = true`, section globs, keys mapped onto a `Layer` |
| `src/format/plugin.rs` | External formatters: stdin → stdout, run in the file's folder (inside the distro for WSL files), 10 s timeout, "not installed" (exit 127/9009) told apart from failures |
| `src/highlight.rs` | `Syntaxes` (grammars incl. the user's `syntaxes/`, the theme built from `theme.toml`, `languages.toml` rules, `detect()`) and `Cache` (per-line highlighting state, `scopes_at`) |
| `src/detect.rs` | `Detector`: guesses a language from text with weighted regex rules; built-ins in `src/detect_default.toml`, user's in `detect.toml` |
| `src/config.rs` | Config folder (`SUPREME_CONFIG`, `%APPDATA%\supreme`, `~/.config/supreme`), file templates, `State` (`state.toml`: font size, languages set by hand, terminal sessions, open files with cursors, sidebar folders), `terminal.toml` template, `Watch` (mtime polling), `glob` |
| `src/palette.rs` | Command palette UI, `Command` enum, fuzzy `score`/`filter` |
| `src/cursors.rs` | `Multi`: several selections edited together (insert, delete, paste, moves, Ctrl+D `select_next`, `add_line`); `CharMap` char↔byte |
| `src/editing.rs` | Glue to the single-cursor `TextEdit`: takes editing events away from it while there are several cursors, and paints extra carets, selections and find matches (`Rows`) |
| `src/find.rs` | `Query` (plain or regex, case), `find_all`, `replace_all`, `next_after`/`prev_before`, `search_folder` (background thread) |
| `src/findbar.rs` | The find panel UI (find, replace, folder results); returns `BarAction`s that `Supreme::find_action` applies |
| `src/term/mod.rs` | Terminal `Session`s (name, status for the sidebar row, start/restart, `poll`), `resolve` (printed path → openable file), `assign_names` |
| `src/term/engine.rs` | `Engine`: one shell on `alacritty_terminal` (Term + PTY thread), resize, write, `poll` (answers color/size requests itself); `TeePty` wraps the PTY so every read also feeds the `Transcript`; `output_count` changes with each output batch |
| `src/term/blocks.rs` | Command blocks found in the grid: `parse` (`supreme:p?n=&s=`, `supreme:c`, `supreme:r` link addresses), `scan` (prompts → `Block`s, incl. the one whose prompt left the scrollback), `text` (prompt + command + output, wrapped rows joined), `oldest_prompt` |
| `src/term/transcript.rs` | `Transcript`: plain text of each block, parsed from the PTY bytes by a text-only vte `Handler` (CR, BS, erase, cursor moves within the last 64 rows, wrapping at the terminal's width; no alt screen), split at `supreme:p` links; 64 MB per block, 256 MB in all |
| `src/term/job.rs` | Windows only: a job object (kill on close, silent breakaway) that Supreme's direct children (ConPTY `conhost.exe` + shell) join after each start, so they die with Supreme even when it is killed; children started after Supreme only (PID reuse) |
| `src/term/view.rs` | Draws the grid (ASCII runs per colour, other chars per cell), keyboard/mouse/selection/links, right-click menu, the hovered command block's border and Copy / Open in new file buttons |
| `src/term/shell.rs` | `terminal.toml` `Settings`, `launch` (program, args, cwd; WSL `-d`/`--cd`; bash hooks passed as base64), `parse_mark`, `token_at` (links), WSL path conversion |
| `src/term/keys.rs` | Keys → xterm byte sequences |
| `src/tree.rs` | `Node`: lazily read folder tree (dirs first, `.git` hidden) |
| `src/ipc.rs` | `-a` support: running window listens on 127.0.0.1, port + token in a per-user file |
| `scripts/build-windows.sh` | Cross-compiles `supreme.exe` from WSL via `cargo-zigbuild` |
| `scripts/build-linux.sh` | Linux binary via `cargo-zigbuild` against glibc 2.17 (runs on old distros); shares `scripts/zig-setup.sh` (venv + pinned `ziglang`, rustup target, `cargo-zigbuild`) with `build-windows.sh` |
| `scripts/install-wsl.sh` | Builds and installs the exe, links the launcher to `~/.local/bin/sup` |
| `scripts/install-linux.sh` | Builds and installs `~/.local/bin/supreme`, links `~/.local/bin/sup`, installs the `.desktop` entry and hicolor icon |
| `build.rs` | Links `assets/windows/supreme.res` (the exe icon) into Windows builds |
| `assets/` | Logo: `icon.png` (1024 px app icon), `mark.png`, `wordmark-{light,dark}.png`; `icon-256.png` is embedded as the window icon and installed on Linux; `assets/linux/dev.reisraff.supreme.desktop` is the Linux desktop entry |
| `scripts/make-icons.sh` | Regenerates `icon-256.png`, `windows/supreme.ico` and `windows/supreme.res` from `icon.png` (Pillow + `zig rc`) |
| `scripts/sup` | Launcher (`sup`), like `subl`: on WSL converts paths with `wslpath -w` and starts the exe detached; on macOS/Linux runs the native binary |
| `scripts/bundle-macos.sh` | Builds `Supreme.app` (`--universal`: arm64 + x86_64 via `lipo`), Info.plist, icon, ad-hoc signature |
| `scripts/install-macos.sh` | Bundles the app into `~/Applications`, links the launcher to `~/.local/bin/sup` |
| `.github/workflows/` | `ci.yml`: clippy + tests on Linux, macOS and Windows (Rust 1.84); after CI passes on `master`: `macos-build.yml` (attested universal `Supreme-macos.zip`), `windows-build.yml` (zig cross-build → `supreme.exe`, `--version` on a Windows runner, then attested), `linux-build.yml` (glibc 2.17 → attested `supreme` binary and `Supreme-linux-x86_64.tar.gz`); `release.yml`: release-please on each push to `master` (release PR → tag `v…`, full release shown as Latest though versions stay `0.1.0-beta.N`; then calls the three builds with `release-tag`, each attaches its files as `supreme-<version>-windows-x86_64.exe`, `supreme-<version>-linux-x86_64[.tar.gz]`, `Supreme-<version>-macos.zip`; `finish` adds `SHA256SUMS` and titles it `Supreme v…`) |
| `docs/FEATURES.md`, `docs/images/` | The full user guide and its screenshots |
| `scripts/ui-drive.py` | Drives the Linux build through XTEST (typing, shortcuts, screenshots) for UI checks |

## How the app works

- **Highlighting:** each `Document` has a `language` (with its `Source`) and a `highlight::Cache`. The editor's layouter calls `Cache::update` with an 8 ms budget per frame, then `Cache::layout`. `update` keeps unchanged lines at the top and bottom, re-highlights from the first changed line, and stops once a line starts in the same parser state as before. The invariant, tested in `incremental_matches_fresh_after_edits`: after any edit the cache equals a fresh highlight. Timing (release, 10,000 lines): about 1.3 ms per keystroke, 287 ms for a full first pass (spread over frames), 3 ms to build the layout. Run it with `cargo test --release -- --ignored --nocapture timing`.
- **Language order** (`Syntaxes::detect`): forced (palette "Set Syntax", stored per file in `state.toml`) → `languages.toml` → file name → first line → content guess → Plain Text. `Language::is_settled()` (forced, config, file name) means edits can't change it. Otherwise a first-line change re-detects at once and other edits re-detect 400 ms after typing stops (`Document::detect_due`).
- **Content guess:** each matching pattern adds its weight; the winner needs ≥ `min_score` (6) and ≥ `margin` (1.5×) the runner-up, and 3+ non-empty lines. Patterns use the `regex` crate (linear time) so a user rule can't hang the UI. Measured: ~7 ms for 20 KB in release. `detect::tests::CORPUS` is the regression set; add a snippet there when a guess goes wrong.
- **Config:** `Syntaxes::load(Some(dir))` never fails; problems are collected in `syntaxes.problems` (shown in the status bar and the Problems dialog) and the bad part is skipped. `config::Watch` polls mtimes once a second; `Supreme::reload` rebuilds everything, and `Cache` notices a new load through its generation number.
- **Theme overrides:** syntect keeps the first rule on a score tie, so user `[scopes]` rules are placed first, latest first. `shadow()` strips the user-set properties from base rules for narrower scopes inside a user single-scope selector, so `"string" = …` beats the base's `string.quoted.double`. Tests: `theme_toml_overrides_base_and_editor_colours`, `later_user_rule_wins_a_tie`.
- **Multiple cursors:** `Document::multi` is `Some` only with 2+ selections. Then `editing::apply_events` removes Text/Paste/Copy/Cut and editing-key events from `ctx.input` before the `TextEdit` runs and applies them to `Multi`; the TextEdit only shows the primary. Esc, a click in the editor, Ctrl+A/Z/Y drop back to one cursor. Ctrl+D from a bare caret remembers `Document::word_sel` so the next Ctrl+D matches whole words.
- **Selections from outside the TextEdit** (find, Ctrl+D, folder hits) go through `Document::select` (applied next frame, then `scroll`). Never write `doc.text` without also giving the cursor a valid place.
- **Focus quirks:** egui drops a widget's focus on Escape and moves it on Tab before widgets run. The editor and the find field call `set_focus_lock_filter` after showing to keep Escape/Tab. One-line fields lose focus on Enter, so check `lost_focus() && Enter` **before** `request_focus()`, and read modifiers from the Enter event, not `i.modifiers`.
- **Painting under the text:** reserve `painter().add(Shape::Noop)` before the TextEdit and `painter().set(idx, …)` after, so match outlines and extra selections sit under the glyphs.
- **Terminals:** `Supreme::shown_term` set means the central panel shows that session instead of the editor (`terminal_area`): file tabs stay, none selected; `activate()` clears it. While it is set, `shortcuts()` only handles the palette (Ctrl+Shift+P, not Ctrl+P) and font size; every other key reaches the shell. Sessions are polled every frame in `update()` (marks, clipboard, exit) whether shown or not. Output wakes the UI at once only for the shown session (`Engine::set_shown`, set in `Session::poll`); hidden ones wake it after `HIDDEN_WAKE` (500 ms), so busy background terminals don't redraw the window every line.
- **Terminal hooks:** with bash, `shell::BASH_HOOKS` (base64 in the args, no temp file) sources `~/.bashrc`, then sets a `DEBUG` trap and `PROMPT_COMMAND` that write OSC 2 titles `__supreme__:run:<cmd>` and `__supreme__:prompt:<status>:<distro>:<pwd>`. `parse_mark` reads them; other titles are ignored. On Windows the args go through `win_quote` because alacritty joins them with plain spaces.
- **Command blocks:** the bash/zsh hooks wrap the prompt in an OSC 8 link `supreme:p?n=<counter>&s=<previous status>` (PS2 in `supreme:c`, zsh RPROMPT in `supreme:r`), re-wrapped on every prompt after themes ran and unwrapped before the command runs. alacritty keeps links on cells, so blocks are never stored as line numbers: `blocks::scan` reads the grid (cached in `ViewState`, at most every 100 ms while output arrives). `blocks = false` in `terminal.toml` hides them and starts shells without the wrapping (`hooks_text`). Copy/Open use the grid when the block's prompt is still there, else the transcript; `Session::prune` drops transcripts of blocks gone from the scrollback. Test with real shells: `bash_hooks_make_blocks` / `zsh_hooks_make_blocks`.
- **Copy/Paste in terminals:** egui-winit turns Ctrl+C/X/V into `Event::Copy/Cut/Paste` with no key event, so `view::show` sends ^C/^X/^V itself unless Shift is held, reading Shift from the key's own event when the frame's modifiers have already reset.
- egui's `consume_shortcut` ignores extra Shift/Alt, so check the most specific shortcut first (Ctrl+Alt+Shift+P before Ctrl+Shift+P before Ctrl+P; Ctrl+Shift+S before Ctrl+S).
- Text shown in egui's proportional font (tabs, menus) must use glyphs Ubuntu-Light has: `•` works, `●` shows as a box on Windows.

- UI code never mutates state while drawing: it pushes `Action`s, applied after the panels in `update()`. Follow that pattern for new UI.
- Modals live in `Dialog`. They refer to documents by `doc_id`, not tab index, because indexes shift when tabs close.
- "Unsaved" compares a hash of the text with the hash at the last save, so undoing back to the saved text clears it.
- The editor layouter turns off wrapping, so the line-number gutter (a label next to the `TextEdit`) stays in line with the text. Keep gutter and editor on the same `FontId`.
- `-a` paths arrive on an `mpsc` channel that `update()` drains every frame.
- **Files on disk:** every write of a user file goes through `fileio::write_atomic` and `Document::save_as`; never `fs::write` a user's file. `check_disk` runs on focus gain, every 2 s for the active tab, and on tab switch; `save()` asks (`Dialog::DiskChanged`) before writing over an outside change.
- **Session and recovery:** `save_session` (open files, cursors, folders → `state.toml`) runs on the recovery tick (5 s) and in `on_exit`; `on_exit` also clears this run's recovery folder, so only a crash or kill leaves one behind.
- **Large files:** `large_file_timing` (ignored test) measures editor frames headless. egui re-lays out the whole galley on each edit (~200 ms at 1 MB), hence read-only above 1 MB. Run it capped: `systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 cargo test --release -- --ignored --nocapture large_file_timing` (WSL has 6 GB; an 8 MB case once thrashed it).
- **Formatting:** the base rules must only move whitespace (`base_format` checks it and refuses otherwise). Changing a pass, check it on real code: `FORMAT_CORPUS=<file listing paths> cargo test --release -- --ignored --nocapture corpus` formats each file, checks a second format changes nothing, and prints changed lines (`FORMAT_DIFF=<path suffix>` shows them). Supreme's own `src/` (rustfmt-clean) must come out unchanged.
- `Supreme::open_paths`: folders join the sidebar, files open in tabs, and a missing file whose folder exists opens as a new empty buffer.

## Toolchain constraints

- The local Rust is **1.84** and `rust-version = "1.81"`. `.cargo/config.toml` makes the resolver choose versions that work with that Rust. Don't bump eframe past 0.31, which is the last release supporting Rust < 1.85, without upgrading Rust.
- Clippy enforces the minimum Rust version: avoid newer std APIs (for example, use `map_or(true, …)`, not `is_none_or`).
- The Windows build is `x86_64-pc-windows-gnu`, linked by zig from pip (`ziglang` in `.local-venv`). `cargo-zigbuild` is pinned to 0.20.1 (newer needs Rust 1.88). A shim gives Rust zig's `dlltool`. There is no sudo, so no mingw/GTK.
- Release builds on Windows use the GUI subsystem, so no console window opens.
- The exe icon is a prebuilt `.res` committed in `assets/windows/`, so builds need no resource compiler; regenerate it with `scripts/make-icons.sh`, never edit it by hand.
- The logo was designed by dot (ChatGPT) through llm-relay, thread `supreme-logo` (messages 275-284): a yellow "?!" speech bubble on navy #292A3D, "!" drawn as a text cursor.

## Commands

```bash
cargo run -- .                  # Linux build (WSLg)
cargo test                      # unit tests in every module (detect corpus, theme overrides, cache, palette ranking…)
cargo clippy                    # must stay warning-free
scripts/build-windows.sh        # → target/x86_64-pc-windows-gnu/release/supreme.exe
scripts/build-linux.sh          # → target/x86_64-unknown-linux-gnu/release/supreme (glibc 2.17+)
scripts/install-wsl.sh          # build + install exe + link launcher
scripts/install-linux.sh        # Linux: build + install binary, launcher, .desktop entry and icon
scripts/install-macos.sh        # macOS: build + install Supreme.app + link launcher
```

## Verifying UI changes

- Linux (preferred): run the build inside a nested X server (Xephyr), so keyboard focus doesn't depend on what the user is doing in Windows, with a throwaway config, then drive it:
  ```bash
  Xephyr :7 -screen 1000x720 -ac -br -noreset &
  DISPLAY=:7 SUPREME_CONFIG=/tmp/sup-cfg WAYLAND_DISPLAY= ./target/debug/supreme <path> &
  DISPLAY=:7 .local-venv/bin/python scripts/ui-drive.py OUTDIR click:600,300 sleep:0.5 key:ctrl+f type:foo key:alt+Return shot:after
  ```
  It clicks (`click:X,Y[,right][,ctrl][,double]`), scrolls (`wheel:X,Y,up|down[,N]`), types, sends shortcuts and screenshots only the Supreme window. Click into the editor first. On WSLg's own display (no Xephyr) keys only arrive while the window has Windows focus, so runs are flaky. Stop it with `pkill -x supreme` (not `pkill -f`, which matches your own shell).
- Windows: capture only the Supreme window's rectangle with PowerShell (`GetWindowRect` + `CopyFromScreen`), never the full screen; SendKeys can type. Both fail while the screen is locked (`LogonUI` running). Close with `taskkill.exe /F /IM supreme.exe` after typing tests (unsaved buffers block a normal close).
- Always test with `SUPREME_CONFIG` set to a temp folder, never the user's real config.
- Screenshot coordinates are window pixels: the Supreme window is 1000×700 by default, whatever the Xephyr screen size. Scale back from any resized screenshot before clicking.
- The Windows terminal command line can be checked without the GUI: start `wsl.exe` from PowerShell with `ProcessStartInfo.Arguments` set to the args `launch` builds, feed commands on stdin, and read the output.

## Conventions

- Commit messages and PR titles: [Conventional Commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `docs:`, `ci:`, `chore:`, …) with a short imperative summary, for example `fix: expand ~\ on Windows`. release-please builds the version and changelog from them; with squash merges the PR title becomes the commit.
- Releases: never bump the version by hand. Merge the release PR that release-please keeps open (`release-please-config.json`, `.release-please-manifest.json`, `.github/workflows/release.yml`); lines marked `x-release-please-version` (README, this file) are updated with it.
- Default branch `master`; commits are GPG-signed, never bypass signing.
- The README stays short (intro, screenshot, feature list, install, development). Every detail (features, shortcuts, settings, known limits) goes in `docs/FEATURES.md`; keep it up to date when behaviour changes.
- Screenshots in `docs/images/` use the made-up `acme-shop` project only, never real files, names, hostnames or paths. The clean `/home/dev/...` paths came from running Supreme inside `unshare -rm` with a tmpfs over `/home` and a fake `HOME` whose `.bashrc` sets `PS1` (the namespace makes you uid 0, so hardcode `$` and avoid `ls -l`).
