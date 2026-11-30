#!/bin/sh
# Put Disk Scanner in the desktop's launcher, with its icon.
#
# Unpacking the archive is enough to *run* the app; this is only needed for it
# to appear in the applications menu and for its window to wear the sunburst in
# the taskbar. Everything lands under the user's own data directory, so no root
# is needed.
#
#   ./install.sh              install the copy next to this script
#   ./install.sh --uninstall  remove it again
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
bin_dir=$HOME/.local/bin

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$data/applications/disk-scanner.desktop" "$bin_dir/disk-scanner"
    rm -rf "$data/icons/hicolor"/*/apps/disk-scanner.png
    echo "removed Disk Scanner from $data and $bin_dir"
    exit 0
fi

if [ ! -x "$here/disk-scanner" ]; then
    echo "no disk-scanner binary next to this script" >&2
    exit 1
fi

mkdir -p "$bin_dir" "$data/applications" "$data/icons/hicolor"
install -m 755 "$here/disk-scanner" "$bin_dir/disk-scanner"

# The icon theme layout: one directory per size, which is what the desktop's
# icon lookup expects.
for png in "$here"/icons/hicolor/*/apps/disk-scanner.png; do
    [ -f "$png" ] || continue
    size_dir=$(basename "$(dirname "$(dirname "$png")")")
    mkdir -p "$data/icons/hicolor/$size_dir/apps"
    install -m 644 "$png" "$data/icons/hicolor/$size_dir/apps/disk-scanner.png"
done

install -m 644 "$here/disk-scanner.desktop" "$data/applications/disk-scanner.desktop"

# Refresh the caches where the tools exist; a missing one is not an error.
command -v update-desktop-database >/dev/null 2>&1 &&
    update-desktop-database "$data/applications" >/dev/null 2>&1 || true
command -v gtk-update-icon-cache >/dev/null 2>&1 &&
    gtk-update-icon-cache -f -t "$data/icons/hicolor" >/dev/null 2>&1 || true

echo "installed disk-scanner to $bin_dir"
echo "added a launcher entry to $data/applications/disk-scanner.desktop"
case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *) echo "note: $bin_dir is not on PATH" ;;
esac
