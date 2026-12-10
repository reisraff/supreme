# Sourced by build-windows.sh and build-linux.sh: zig (from pip, in
# .local-venv) and cargo-zigbuild, so builds need no system packages or sudo.
# Expects to run from the repository root, with TARGET set.

if [[ ! -d .local-venv ]]; then
    python3 -m venv .local-venv
fi
# shellcheck disable=SC1091
source .local-venv/bin/activate
# The zig the builds are tested with, in CI and in an existing venv alike;
# pip does nothing when this version is already installed.
pip install -q ziglang==0.17.1

rustup target list --installed | grep -qx "${TARGET%%.[0-9]*}" || rustup target add "${TARGET%%.[0-9]*}"
# 0.20.x is the last cargo-zigbuild that builds on Rust < 1.88.
command -v cargo-zigbuild >/dev/null || cargo install --locked cargo-zigbuild@0.20.1
