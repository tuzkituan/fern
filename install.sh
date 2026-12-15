#!/bin/sh
# Install Fern for the current user (or under PREFIX), building it first in a
# source checkout.
set -eu
cd "$(dirname "$0")"
prefix="${PREFIX:-$HOME/.local}"
id=io.github.tuzkituan.Fern

# From a source checkout, build; from a release download, use its binary.
if [ -f Cargo.toml ]; then
    cargo build --release
    bin=target/release/fern
else
    bin=fern
fi
install -Dm755 "$bin" "$prefix/bin/fern"
# GNOME Shell's PATH often lacks ~/.local/bin and hides launchers it cannot
# resolve, so point the launcher at the installed binary directly.
mkdir -p "$prefix/share/applications"
sed -e "s|^Exec=fern |Exec=$prefix/bin/fern |" \
    -e "/^Exec=/a TryExec=$prefix/bin/fern" \
    "data/$id.desktop" > "$prefix/share/applications/$id.desktop"
install -Dm644 "data/icons/$id.svg" "$prefix/share/icons/hicolor/scalable/apps/$id.svg"

update-desktop-database "$prefix/share/applications" 2>/dev/null || true
gtk-update-icon-cache -qtf "$prefix/share/icons/hicolor" 2>/dev/null || true
echo "Installed Fern to $prefix"
