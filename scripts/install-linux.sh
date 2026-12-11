#!/usr/bin/env bash
# Builds the Linux binary, installs it to ~/.local/bin/supreme, links the `sup`
# launcher into ~/.local/bin, and installs the desktop entry and icon so
# Supreme appears in application launchers with its icon. Re-run to update.
set -euo pipefail

cd "$(dirname "$0")/.."
repo=$PWD

cargo build --release --locked

bin="$HOME/.local/bin/supreme"
install -Dm755 target/release/supreme "$bin"

config="${XDG_CONFIG_HOME:-$HOME/.config}/supreme"
mkdir -p "$config"
printf '%s\n' "$bin" > "$config/exe-path"

ln -sf "$repo/scripts/sup" "$HOME/.local/bin/sup"

data="${XDG_DATA_HOME:-$HOME/.local/share}"
icon="$data/icons/hicolor/256x256/apps/dev.reisraff.supreme.png"
desktop="$data/applications/dev.reisraff.supreme.desktop"

install -Dm644 assets/icon-256.png "$icon"
mkdir -p "$(dirname "$desktop")"

# Point Exec at the installed binary so launchers work even when
# ~/.local/bin is not in the graphical session's PATH.
exec_bin=$bin
if [[ $exec_bin == *[' 	"'\''\><~|&;$*?()#`']* ]]; then
    exec_bin=${exec_bin//\\/\\\\}
    exec_bin=${exec_bin//\"/\\\"}
    exec_bin=${exec_bin//\$/\\\$}
    exec_bin=${exec_bin//\`/\\\`}
    exec_bin="\"$exec_bin\""
fi
exec_bin=${exec_bin//%/%%}

{
    while IFS= read -r line || [[ -n $line ]]; do
        if [[ $line == Exec=* ]]; then
            printf 'Exec=%s %%F\n' "$exec_bin"
        else
            printf '%s\n' "$line"
        fi
    done < assets/linux/dev.reisraff.supreme.desktop
} > "$desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q "$data/applications" 2>/dev/null || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f "$data/icons/hicolor" 2>/dev/null || true
fi

echo "installed $bin"
echo "launcher  ~/.local/bin/sup -> $repo/scripts/sup"
echo "desktop   $desktop"
echo "icon      $icon"
case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) echo "note: add ~/.local/bin to your PATH" ;;
esac
