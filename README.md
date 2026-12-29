<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/wordmark-light.png">
    <img alt="Supreme" src="assets/wordmark-dark.png" width="420">
  </picture>
</h1>

My own text editor: small, fast to start, and keyboard-driven. Written in Rust
with [egui/eframe](https://github.com/emilk/egui). Runs on Linux, macOS, and Windows,
with a `subl`-style launcher (`sup`).

> **Status:** `0.4.0`, an MVP beta. Expect rough edges. <!-- x-release-please-version -->

**Website and live demo: [reisraff.github.io/supreme](https://reisraff.github.io/supreme/)**. Try the editor, the palette and the terminals in your browser.

![Supreme with a project open and two terminal sessions](docs/images/editor.png)

## Features

- Folder sidebar and tabs
- Find and replace, with regex, and Find in Folder
- Multiple cursors
- Syntax highlighting for 194 languages, guessed from the text when there's no file name
- Command palette
- Built-in terminals, with WSL bash on Windows, that show what's running and whether it worked
- Command blocks: copy a command with its whole output, or open it as a new file, even past the scrollback
- Colours, languages and the shell set in plain TOML files that apply on save

The full guide, with every feature, shortcut, setting and known limit, is in
**[docs/FEATURES.md](docs/FEATURES.md)**.

## Install

### Windows, launched from WSL (recommended)

```bash
scripts/install-wsl.sh
```

This script:

1. cross-compiles `supreme.exe` (see [Development](#development)),
2. installs it to `%LOCALAPPDATA%\Programs\Supreme\supreme.exe`,
3. links the `sup` launcher into `~/.local/bin`.

Re-run it to update; close Supreme first, because Windows can't replace a running exe.
CI also builds `supreme.exe` from every commit on `master`; see
[docs/FEATURES.md](docs/FEATURES.md#windows-builds) to download and verify it.

### macOS

```bash
scripts/install-macos.sh
```

This builds the release binary, bundles `~/Applications/Supreme.app`, and links the `sup` launcher into `~/.local/bin`.
CI also builds a universal app from every commit on `master`; see
[docs/FEATURES.md](docs/FEATURES.md#macos-builds) to download and verify it.

### Linux

```bash
scripts/install-linux.sh
```

This builds the release binary, installs `~/.local/bin/supreme`, links the `sup`
launcher, and installs the desktop entry and application icon into
`~/.local/share`.

`scripts/build-linux.sh` builds a binary that also runs on older distributions
(glibc 2.17 or newer). CI builds one from every commit on `master`; see
[docs/FEATURES.md](docs/FEATURES.md#linux-builds).

## Usage

```bash
sup .                   # open this folder
sup src/main.rs         # open a file
sup -a ../other-repo    # add to the window that's already open
```

## Development

Requires Rust 1.81 or newer. There are no system build dependencies (no GTK).

```bash
cargo run -- .               # run the Linux build (under WSLg on WSL)
cargo test
cargo clippy
scripts/build-windows.sh     # → target/x86_64-pc-windows-gnu/release/supreme.exe
scripts/build-linux.sh       # → target/x86_64-unknown-linux-gnu/release/supreme (glibc 2.17+)
```

The Windows and portable Linux builds use [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild),
with zig installed from pip into `.local-venv`, so it needs no `sudo` and no mingw.
The script installs anything missing on its first run.

## License

[MIT](LICENSE)

## Credits

- Rafael Reis ([@reisraff](https://reisraff.github.io/))
- Terminals run on [alacritty_terminal](https://github.com/alacritty/alacritty) (Apache-2.0). The terminal widget started from [egui_term](https://github.com/Harzu/egui_term) by Ilia Shvyrialkin (MIT).
