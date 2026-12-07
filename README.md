# Disk Scanner

[![Latest release](https://img.shields.io/github/v/release/spajce/disk-scanner)](https://github.com/spajce/disk-scanner/releases/latest)

A native desktop app that shows where the space on a drive went. It reads a volume or a
folder in one pass and draws the result eight ways: a zoomable sunburst, a treemap, a heatmap,
a sortable details table, a list of the biggest files on the whole volume, a ranking of the
biggest folders (with a list of the empty ones beside it), a breakdown by kind of file or by
extension, and a report of what is old, what changed since the last scan and how the volume
has grown. It runs on Windows, macOS and Linux.

![Disk Scanner](docs/screenshot.png)

| Sunburst | Treemap | Heatmap | Details |
| --- | --- | --- | --- |
| ![Sunburst](docs/screenshot.png) | ![Treemap](docs/treemap.png) | ![Heatmap](docs/heatmap.png) | ![Details](docs/details.png) |

## Download

Grab the archive for your platform from the
[releases page](https://github.com/spajce/disk-scanner/releases/latest), unpack it and run
the app inside. No installer and nothing else to install; the Linux archive carries an
optional `install.sh` that only adds a launcher entry and the icon.

| Platform | Archive | Note |
| --- | --- | --- |
| Windows | `disk-scanner-*-windows-x64.zip` | run `disk-scanner.exe` |
| macOS (Apple silicon) | `disk-scanner-*-macos-arm64.tar.gz` | open `Disk Scanner.app`; not notarised, so the first launch needs *right-click → Open* |
| Linux | `disk-scanner-*-linux-x64.tar.gz` | run `./disk-scanner`, or `./install.sh` for the launcher entry and icon; needs the distribution's X11/Wayland, font and GL libraries, which a desktop install already has |

Building from source — including Intel Macs — is described [below](#building).

## What it does

- **One pass, cancellable.** A volume or a folder, stoppable at any time; *Stop* parks the
  walk with its counters and *Continue* resumes it.
- **Leave folders out.** An exclude list of folder names, wildcards or paths is checked
  before the walker enters a directory, so build caches, version-control folders and backup
  volumes never reach the tree, the totals or the file index.
- **Nine views of the same tree** (`1` – `9`, or the buttons in the top bar):
  - **Rings** — a zoomable sunburst, one ring per folder level. Click a slice to open a
    folder; hover to trace its ancestry.
  - **Treemap** — nested rectangles sized by the space used, so the big items read at a
    glance.
  - **Heatmap** — one cell per item in the open folder, coloured by size on a log scale, so
    a thousand small files stand out as clearly as one big folder.
  - **Details** — a sortable table of the open folder: name, size, change since the last
    scan, file and folder counts, date modified and type. Click a header to sort, double-click
    or `Enter` to open. The rows scroll with a bar on the right, the divider between two
    headers drags to set that column's width, and a right click hands the folder or file to
    the shell's own menu.
  - **Files** — the biggest files anywhere in the scan, whatever folder they sit in, with
    their folder, size, date modified and kind. Sort on any column, filter to one kind or
    extension, narrow the list by minimum size, by last-write age, or to temporary files and
    cache folders, type in the search box to narrow it by name or folder, then open the
    containing folder, reveal the file, move it to the Recycle Bin, or export the list as
    CSV. The rows are virtualised, so the whole list scrolls smoothly.
  - **Folders** — the folders holding the most space anywhere in the scan, biggest first,
    with the files and subfolders below each one; the second list shows every empty folder,
    which is what to look at when a folder should have been removed long ago. Both lists
    open a folder in the details table, reveal it in the file manager, delete it, and export
    as CSV.
  - **Types** — the scan's total size split by kind of file (documents, images, video, audio,
    archives, installers, code, disk images, backups, fonts), largest first, each with its
    share of the volume and file count. One switch lists the same totals by file extension
    instead, including the files with no extension at all; click a kind or an extension to
    list just those files.
  - **Insights** — how old the files are, what changed since the scan before this one, and
    how the volume has grown. The age chart groups the scan by last-write year, so a drive
    full of untouched archives reads differently from one holding this week's downloads.
    A second chart groups every counted file into eight size classes, which separates a
    volume made of many tiny files from one holding a few huge videos. Below them, the
    oldest large files are listed with their age and folder (the same reveal and Recycle Bin
    actions as the Files view), the biggest added, removed, grown and shrunk folders are one
    click from the details table, and a growth line plots every saved scan. *Export report*
    writes the whole thing to a self-contained HTML file.
  - **Stats** — the scan activity of this volume: a year calendar of the days it was walked
    (days before the history began stay blank rather than reading as idle), the hours and
    weekdays the scans finished, the current and longest streak with its date range, and the
    busiest day. Beside that, the page breaks the current scan into the kinds of file it
    holds, its biggest folders and extensions, how much of the volume's used space the scan
    covers, and how long the walks took and how fast they read. The time-of-day chart can
    plot scans, bytes or files; click a calendar day or an hour bar to read its numbers in
    the status bar. *Refresh* re-reads the volume's saved scan history.
- **Duplicate finder** — from the Files view, compare the files of 1 MB and up by their
  contents: sizes first, then the start of each file, then the whole file for the survivors
  only. Identical copies are grouped with the space they waste, and the same toolbar reveals
  or deletes a copy. The search reads from the disk, can be stopped, and only runs when asked.
- **Navigation pane** — the volumes with their free and total space and a usage bar, and under
  each one a tree of its folders, opened down to the folder on screen, so any drive, ancestor
  or sibling folder is one click away.
- **Size or file count** — the chart can be weighted either way; the details table shows
  both, so the toggle is hidden there.
- **Breakdown panel** — the biggest items in the open folder, colour-matched to the chart and
  highlighted in step with the pointer.
- **Act on what you find** — reveal an item in the file manager, or move it to the Recycle
  Bin (the Trash on macOS) after a confirmation. In the details and files views the same
  actions sit in the toolbar, and a right click opens the desktop's menu for that item: on
  Windows the shell's own, with whatever the machine has registered — rename, properties,
  *Open with*, *Send to*, third-party verbs; on macOS a native menu with Open, Open With,
  Show in Finder, Copy Path and Move to Trash. The navigation pane and the chart answer a
  right click the same way, so a volume or a folder in the tree can be renamed, moved or
  deleted without leaving the window.
- **Live progress** — files, bytes and the folder being read, with a *Stop* button, in the
  card over the chart.
- **Light, dark, or follow the system** — the choice is remembered.
- **Checks for updates** — GitHub's newest release is looked up shortly after the window opens.
  When it is newer, the version in the status bar picks up the accent and a click offers to
  download it; *Restart and install* closes the window, lets a small script swap the binary and
  starts the new build again.
- **Keyboard** — `Backspace` / `↑` / `←` go up, `1` – `9` switch views, `Enter` opens the
  selected folder (in Files, its containing folder), `F5` or `Ctrl+R` (`Cmd+R` on macOS)
  rescans, `/` or `Ctrl+F` (`Cmd+F`) starts searching the file list, and `Esc` dismisses,
  pauses or clears the search.

Everything is drawn by the app itself; there is no webview in the window.

## How it works

The walk is a single pass: each directory is listed with one call that already carries names,
sizes and attributes, and its subdirectories are handed to a work-stealing pool. Folders on
the exclude list are pruned at the directory boundary, so the walker never opens them and
their bytes stay out of the tree, the file index and every ranking. Before anything is drawn
the tree is compacted — children sorted, items too small to draw folded into their folder,
single-child chains merged, depth and node count capped — so a volume with millions of files
still lays out smoothly.

Sizes are what the disk actually holds: compressed, sparse and cloud placeholder files are
measured by their allocated size, hard links are counted once, and symlinks and other reparse
points are skipped so nothing is counted twice.

The same pass keeps a small index beside the tree: the largest files on the whole volume, the
total size and count of each kind of file and of each extension, the bytes written per
calendar year, the distribution of files across size classes, the biggest folders, and the
folders that hold nothing at all. It is capped on
purpose — tens of thousands of rows, not millions — so it fits in the snapshot, and the
Files, Folders, Types, Insights and Stats views are ready as soon as the walk finishes, or on
the first frame after a restart. The duplicate search is the one thing that reads files again:
only the indexed files of a megabyte and up, and only their first block before the few
survivors are hashed whole.

Before a finished walk replaces the snapshot, the one it replaces is kept as the baseline, so
the next window can compare the two trees: the details table shows each row's change, and the
Insights view ranks what appeared, disappeared, grew or shrank. Each finished walk also
appends a line to the volume's small growth file; the Insights line chart and the Stats
calendar and hour histogram are drawn from it.

## Layout

```
apps/desktop-gpui/src/app.rs     window, views, details and files tables, panel, scan plumbing
apps/desktop-gpui/src/model.rs   tree model, chart geometry, hit testing
apps/desktop-gpui/src/stats.rs   scan-activity statistics for the Stats view
apps/desktop-gpui/src/theme.rs   palettes and number formatting
apps/desktop-gpui/src/sys.rs     shell integration, theme probe, file dates
apps/desktop-gpui/src/update.rs  release lookup, download, installer hand-off
crates/disk-scan/src/scanner.rs  parallel walk and tree compaction
crates/disk-scan/src/index.rs    largest files, per-kind and per-extension totals, the age
                                 histogram, and the folder rankings
crates/disk-scan/src/cache.rs    snapshot format for the tree and the index
crates/disk-scan/src/drives.rs   volume enumeration
scripts/rust-env.ps1             builds through a complete C++ toolchain
scripts/make-icon.py             draws the icon, in every format the three desktops read
vendor/xattr/                    one-crate patch, see the note in Cargo.toml
```

### Icons

One drawing, four containers, all written by `scripts/make-icon.py` (Pillow):

| File | Platform | Used by |
| --- | --- | --- |
| `assets/icon.ico` | Windows | embedded in the executable by `build.rs`, then set on the window with `WM_SETICON`; entries for 16 – 256 px, two DPI steps included |
| `assets/AppIcon.icns` | macOS | `Contents/Resources` of the `.app` bundle, 16 – 1024 px with the Retina slots |
| `assets/icon.png` | macOS | embedded in the binary, so a copy started straight from the archive or by `cargo run` still gets the sunburst in the Dock |
| `assets/linux/hicolor/` | Linux | the freedesktop theme tree shipped in the archive; the window's app id (`disk-scanner`) is what links it to the running window |

Regenerate them all after changing the mark:

```sh
python3 scripts/make-icon.py
```

## Building

Requires Rust 1.85+ and a C/C++ toolchain:

- **Windows** — the MSVC toolchain and the Windows SDK.
- **macOS** — the Xcode command line tools, which supply the SDK and the linker. The window
  layer's Metal shaders are compiled on the first launch instead of at build time, so the
  Metal toolchain that only a full Xcode has is not needed.
- **Linux** — a C toolchain plus the development packages the window layer needs: X11 or
  Wayland, xkbcommon, fontconfig/freetype, and the GL/Vulkan drivers.

On Windows, run cargo through the environment wrapper. When several C++ toolchains are
installed it picks a complete one and then starts cargo; with a single, complete toolchain
plain `cargo` behaves the same. On macOS and Linux the wrapper is not needed.

```powershell
scripts\rust-env.ps1 cargo build --release   # target/release/disk-scanner.exe
scripts\rust-env.ps1 cargo run               # debug build, opens the last scanned folder
scripts\rust-env.ps1 cargo test
```

The app remembers the last scanned folder in `last-root.txt` and rescans it on start; the
folder exclusion list lives beside it in `exclusions.txt`. That folder is
`%APPDATA%\disk-scanner` on Windows, `~/Library/Application Support/disk-scanner` on macOS
and `$XDG_CONFIG_HOME/disk-scanner` (or `~/.config/disk-scanner`) on Linux. A volume already
walked in this session repaints instantly from memory. A finished walk is also written
to the `snapshots` folder there, so the first frame of the next run draws the previous tree
instead of waiting for the walk to finish; the newest four snapshots are kept, the tree each
one replaced is kept beside it as the comparison baseline, and the walk refreshes them behind
the window. A downloaded update waits in `updates` until the restart installs it. A file list
exported from the Files view and an HTML report exported from Insights land in the Downloads
folder.

For reference, a full `C:\` walk here (3.25 M files, 532 K folders) takes about 7 s with the
parallel walker and about 22 s single-threaded.

## Support

If this tool saves you time, you can support its development.

<!-- TODO: put the donation link here -->

*Donation link coming soon.*

## Notes

- Symlinks and every other reparse point are skipped, so nothing is counted twice and a
  junction loop cannot trap the walk.
- Paths longer than `MAX_PATH` are handled through the `\\?\` form on Windows; elsewhere the
  operating system has no such limit.
- Files that vanish or are locked mid-scan are counted as skipped instead of aborting.
- Deletes go wherever the desktop puts them — the Recycle Bin, the Trash, or the freedesktop
  trash — and volume roots are refused. On macOS the move is done by `NSFileManager`, the
  same call Finder makes, so *Put Back* restores the item; the AppleScript route it replaced
  needed permission to control Finder the first time anything was deleted.
- macOS has no way to borrow Finder's menu: the entries that applications add to it are
  Finder Sync extensions, which only load inside a signed bundle. The right-click menu there
  is the app's own `NSMenu` with the standard verbs instead.
