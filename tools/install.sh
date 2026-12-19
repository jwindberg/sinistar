#!/bin/bash
# Build Sinistar and install it for this user:
# - Installs the self-contained `sinistar` binary into ~/.cargo/bin
# - On Linux, also updates the .desktop menu entry and app icon via
#   tools/install_desktop.sh.
#
# Rerun to upgrade. Works from any folder: tools/install.sh, ../tools/install.sh, etc.
# On a Mac, use tools/make_mac_app.sh to install Sinistar.app into /Applications.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
PACKAGES=(build-essential pkg-config curl libasound2-dev)

ask() {
    [ -t 0 ] || return 1
    printf '%s [Y/n] ' "$1"
    read -r answer
    case "$answer" in [Nn]*) return 1 ;; *) return 0 ;; esac
}

if [ "$(uname -s)" = Linux ] && command -v dpkg-query >/dev/null && command -v apt-get >/dev/null; then
    missing=()
    for pkg in "${PACKAGES[@]}"; do
        dpkg-query -W -f='${Status}' "$pkg" 2>/dev/null | grep -q "install ok installed" || missing+=("$pkg")
    done
    if [ ${#missing[@]} -gt 0 ]; then
        echo "Building needs these packages, which aren't installed: ${missing[*]}"
        if ask "Install them now (with sudo apt)?"; then
            sudo apt-get update
            sudo apt-get install -y "${missing[@]}"
        else
            echo "Install them with: sudo apt install ${missing[*]}" >&2
            exit 1
        fi
    fi
fi

if [ "$(uname -s)" = Darwin ] && ! xcode-select -p >/dev/null 2>&1; then
    echo "Building needs Apple's command line tools; macOS will offer to install them." >&2
    xcode-select --install || true
    echo "Run tools/install.sh again once they're installed." >&2
    exit 1
fi

cargo_bin="${CARGO_HOME:-$HOME/.cargo}/bin"
if ! command -v cargo >/dev/null && [ -x "$cargo_bin/cargo" ]; then
    export PATH="$cargo_bin:$PATH"
fi
if ! command -v cargo >/dev/null; then
    echo "Rust isn't installed."
    if ask "Install it now with rustup (from https://rustup.rs)?"; then
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
        export PATH="$cargo_bin:$PATH"
    else
        echo "Install Rust from https://rustup.rs first." >&2
        exit 1
    fi
fi

cargo install --locked --path "$ROOT"

if [ "$(uname -s)" != Darwin ]; then
    "$ROOT/tools/install_desktop.sh"
else
    echo "Tip: run tools/make_mac_app.sh to install Sinistar.app into /Applications."
fi
