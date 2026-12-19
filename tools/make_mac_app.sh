#!/bin/bash
# Builds "Sinistar.app" from this checkout and installs it in /Applications,
# bundling the self-contained release binary and arcade app icon.
#
#   tools/make_mac_app.sh            # into /Applications
#   tools/make_mac_app.sh ~/Applications
#   UNIVERSAL=1 tools/make_mac_app.sh
#
# Signs with this Mac's Developer ID or Apple Development identity (or
# SINISTAR_SIGN_IDENTITY), falling back to ad-hoc signing when none is installed.
#
# Written for the bash 3.2 that comes with macOS.
set -euo pipefail

if [ "$(uname -s)" != "Darwin" ]; then
    echo "make_mac_app.sh makes a Mac app, so it runs on a Mac." >&2
    exit 1
fi

cd "$(dirname "$0")/.."
dest="${1:-/Applications}"
version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -n 1)

if [ "${UNIVERSAL:-0}" = "1" ]; then
    cargo build --release --locked --target aarch64-apple-darwin
    cargo build --release --locked --target x86_64-apple-darwin
else
    cargo build --release --locked
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

app_name="Sinistar.app"
app="$work/$app_name/Contents"
mkdir -p "$app/MacOS" "$app/Resources"

if [ "${UNIVERSAL:-0}" = "1" ]; then
    lipo -create \
        target/aarch64-apple-darwin/release/sinistar \
        target/x86_64-apple-darwin/release/sinistar \
        -output "$app/MacOS/sinistar"
else
    cp target/release/sinistar "$app/MacOS/sinistar"
fi
chmod 755 "$app/MacOS/sinistar"
sed "s/VERSION/$version/g" packaging/macos/Info.plist > "$app/Info.plist"

iconset="$work/Sinistar.iconset"
mkdir "$iconset"
for size in 16 32 128 256 512; do
    sips -s format png -z "$size" "$size" packaging/icon.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
    size2=$((size * 2))
    sips -s format png -z "$size2" "$size2" packaging/icon.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Resources/Sinistar.icns"

identity="${SINISTAR_SIGN_IDENTITY:-}"
if [ -z "$identity" ]; then
    identities=$(security find-identity -v -p codesigning 2>/dev/null || true)
    for kind in "Developer ID Application" "Apple Development"; do
        identity=$(printf '%s\n' "$identities" | grep -o "\"$kind: [^\"]*\"" | head -n 1 | tr -d '"' || true)
        [ -n "$identity" ] && break
    done
fi
if [ -n "$identity" ]; then
    codesign --force --deep --sign "$identity" "$work/$app_name"
    echo "Signed by $identity"
else
    codesign --force --deep --sign - "$work/$app_name"
    echo "No signing identity: signed ad hoc" >&2
fi

mkdir -p "$dest"
rm -rf "$dest/$app_name"
ditto "$work/$app_name" "$dest/$app_name"
touch "$dest/$app_name"

echo "Sinistar $version is in $dest/$app_name"
