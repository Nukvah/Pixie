# Pixie

A keyboard-first launcher and clipboard history for Windows.

- **Alt+Space** finds things: type a few letters in any app and press
  **Enter** to open an app, a setting or any file on your drives.
- **Alt+V** brings back what you copied: search it, and press **Enter** to
  paste it.

[Download Pixie](https://github.com/Nukvah/Pixie/releases/latest), or see
[what's new in 1.1](docs/releases/1.1.0.md). The launcher also builds and
runs on Linux, without the clipboard history.

Pixie searches apps, settings, system commands and your files together. It
forgives skipped letters (`dwnld rpt` finds `Downloads/report-2026-q3.pdf`)
and, in words of four letters or more, one wrong letter (`raport` finds
`report.pdf`). Things you open often move to the top.

## Keys

| Key | Does |
| --- | --- |
| Enter | Open the selected result |
| Ctrl+Enter | Paste it into the app you were in: a file, folder or app as the file itself (as if copied in File Explorer), a calculation's result as text |
| Alt+Enter | Show it in its folder |
| Shift+Enter | Run an app or file as administrator |
| F2 | Rename a file or folder |
| Ctrl+C | Copy its full path |
| Ctrl+1 … Ctrl+9 | Open the nth result |
| Tab | All actions for the result, also open with and move to Recycle Bin |
| Up / Down | Move the selection |
| Esc | Clear the query, then hide |

On Linux, Ctrl+Enter shows the result in its folder, as Alt+Enter does, and
there is no paste or run as administrator.

## Prefixes

| Type | To |
| --- | --- |
| `= 128 * 1.2 + 15%` | Calculate; Enter copies the result, Ctrl+Enter pastes it |
| `> sleep` | Search system commands only (lock, sleep, restart, shut down, sign out) |
| `ext:pdf report` | Only files with that extension |

When nothing matches, the last row searches the web.

## Clipboard history (Windows)

Pixie remembers what you copy: text, links, colours, code, files and
folders, and images, with the app they came from. Press **Alt+V** in any app
to see them, type to search, and press **Enter** to paste the clip into the
app you were in. Copying the same thing again moves it to the top instead of
adding it twice, and content that password managers mark as private is
skipped.

| Key | Does |
| --- | --- |
| Enter, double-click | Paste into the app you were in; the clip moves to the top |
| Shift+Enter | Paste as plain text (files as their paths) |
| Ctrl+click, Shift+click, Shift+Up / Down | Select several clips; Enter pastes them together (text one per line, files as files), and Ctrl+P and Ctrl+Delete act on all of them |
| Ctrl+A | Select every listed clip |
| Right-click, Menu key, Shift+F10 | Paste, Paste as plain text, Compare (two texts or text files), Pin or Unpin, Show in File Explorer, Forget |
| Ctrl+S | Save the clips as a named set |
| Tab, Shift+Tab | Show only text, links, images, files, colours, code or pinned clips |
| Ctrl+P | Pin or unpin; pinned clips stay on top and are never removed |
| Ctrl+Delete | Forget the clip |
| Ctrl+O | Show a file or image clip in File Explorer |
| Up / Down, Page Up / Page Down | Move the selection |
| Esc | Clear the selection, then the search, then the filter, then hide |

With exactly two texts selected (links, code and colours count too), the
right-click menu has **Compare**: a window with the older clip on the left
and the newer one on the right, and the words that differ marked. It also
works for text files, whether the two were copied together as one clip or
separately, and for a text and a text file; files are read as they are now,
up to 20 MB each. Long stretches where both agree are folded. Up / Down, Page Up / Page Down, Home
and End scroll it, and Esc closes it.

The history is kept in `%APPDATA%\pixie\clips` (`clips.db`, with images as
PNG files beside it). Unpinned clips are forgotten after 30 days or beyond
5,000 clips; Settings changes both. The tray menu has **Clipboard history**,
**Clip sets…** and **Pause recording**.

### Clip sets

A clip set is a named copy of all your clips, pinned ones and images
included, for example one set of snippets per project. The list button in
the popup's header (or Ctrl+S, the tray's **Clip sets…**, or Settings) opens
the sets page:

- **Save** stores the current clips under a name; saving under a name that
  exists replaces that set.
- **Load** replaces the current clips with the set's. A set whose clips are
  exactly the current ones says "same as now".
- Before every load, the clips as they were are kept under **Previous
  clips** (the newest 5), and **Back to previous clips** undoes the last
  switch.
- **Update** replaces a set with the current clips, and **Delete** removes
  it; both ask first.

Each set is one `.wisp` file in `%APPDATA%\pixie\clips\Clip sets`; copy it
to another computer's folder to move it.

The clipboard history began as Wisp, a separate app. The first time Pixie
starts on a computer with Wisp's history, it copies the clips, images, clip
sets and Wisp's settings over; Wisp's own folder is left as it was. Both
apps want Alt+V, so if Wisp is still installed Pixie also offers, once, to
uninstall it. Say no and you can still remove it later in Settings › Apps ›
Installed apps.

## Install (Windows)

Download `Pixie-1.1.0-setup-x64.exe` from the
[releases](https://github.com/Nukvah/Pixie/releases) and run it. It asks for
administrator rights once, because it also installs the indexer service that
makes whole-drive file search fast. Pixie goes in `C:\Program Files\Pixie`;
uninstall it from Settings › Apps › Installed apps.

The installer isn't signed, so Windows may show "Windows protected your PC":
choose **More info**, then **Run anyway**.

Pixie looks for a new version once a day and downloads it in the background
(about 4 MB). When one is ready, the search bar says so: type `update` and
press Enter, or use **Restart to update** in Settings. Windows asks for
administrator rights again, and Pixie comes back on the new version.
Settings › Updates can turn this off. Details: [packaging/README.md](packaging/README.md).

## Build and run

Needs Rust (stable). On Debian or Ubuntu also install
`libxkbcommon-dev libfontconfig1-dev`.

```sh
cargo run --release -p pixie
```

On Windows, `build.bat` does it in one go: it gets the latest `main` from
GitHub (or a branch you name, such as a pull request's), builds
`target\release\pixie.exe` and offers to start it. It stops rather than
overwrite changes of your own in the folder.

Pixie opens once at start, then hides until you press the hotkey.

## Tray icon and settings

On Windows Pixie puts an icon in the notification area. Click it to open the
search bar; right-click it for **Open Pixie**, **Clipboard history**, **Clip sets…**,
**Pause recording**, **Settings…** and **Quit Pixie**.
Typing `pixie settings` or `> quit` in the search bar does the same.

Settings has these, all saved as soon as you change them:

- **Hotkey.** Click **Change** and press the new keys, such as Ctrl+Alt+P.
  Hold Ctrl, Alt or Win with the key (F1 to F24 also work alone). If another
  app already uses that combination, Pixie says so and keeps the old one.
  **Reset** goes back to Alt+Space. If the hotkey isn't working at start,
  Settings opens by itself so you can pick another.
- **Clipboard history.** Whether Pixie remembers what you copy (off frees
  its hotkey too), its hotkey (Alt+V unless changed), where it opens (the
  centre of the screen like the search bar, at the text cursor, or as a
  drawer by the tray), how long and how many clips it keeps, whether it
  also keeps images and files, **Clip sets…**, **Clear history** (pinned
  clips stay) and **Open folder**.
- **Theme.** Dark (the default), Light, or Follow system.
- **Start Pixie when I sign in.** Adds Pixie to your start-up apps (on
  Windows, the `Pixie` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`;
  on Linux, `~/.config/autostart/pixie.desktop`). It starts hidden, with
  `--background`, and waits for the hotkey. It points at the `pixie.exe` you
  turned it on from, so turn it on from the copy you keep.
- **Updates** (installed copy on Windows). The version, **Check now**,
  **Restart to update** once a new version is downloaded, and whether to look
  for updates daily.

`pixie --quit` closes a running Pixie and waits until it has (the installer
uses it).

Settings are stored in [`config.txt`](#configtxt), which you can also edit by
hand.

## Whole-drive file search (Windows)

Files come from **pixie-indexer**, a small Windows service. It reads each
NTFS drive's file table once at start (a few seconds for a million files),
keeps every name in memory (roughly 50 MB per million files), and follows the
drive's change journal, so new, renamed and deleted files show up at once
without rescanning. The launcher asks it on every keystroke over a local
pipe; the launcher itself never runs as administrator.

The installer sets it up. To install it by hand instead, from a terminal
opened with **Run as administrator**:

```powershell
cargo build --release -p pixie-indexer
.\target\release\pixie-indexer.exe install
```

`install` copies the program to `C:\Program Files\Pixie`, registers the
"Pixie Indexer" service and starts it; it then starts with Windows. Run
`install` again after building a new version to update it, and
`pixie-indexer uninstall` to remove it. The log is
`C:\ProgramData\Pixie\indexer.log`.

Without the service, Pixie falls back to scanning your home folder.

Other commands (no administrator needed unless noted):

| Command | Does |
| --- | --- |
| `pixie-indexer status` | Shows whether the indexer is ready, how many names it holds and its memory |
| `pixie-indexer query dwnld rpt` | Searches through the running indexer, as the launcher does, and times it (`--recent` to favour recent files) |
| `pixie-indexer run` | Runs the indexer in the terminal instead of as a service (administrator) |
| `pixie-indexer bench C:` | Reads a drive and times search per keystroke, without starting a server (administrator) |
| `pixie-indexer run --dir PATH` | Indexes one folder with a plain walk, on any OS (no live updates) |

What the indexer does with what it sees:

- Only names are indexed, never file contents.
- Only local, signed-in users can connect. Other people's profile folders
  in `C:\Users` are left out of each user's results.
- Hidden and system folders, and folders such as `node_modules`, `.git`,
  `target`, temp folders and caches, are kept but ranked low.

### How search works

Each keystroke checks every name with a 64-bit "which letters does it
contain" mask, then a letters-in-order check, then scores what survives
with fzf-style matching (nucleo). One or two letters leave half the drive,
so a rough pre-rank keeps the best 2,000 first. Folder paths are searched
only when names alone give fewer than 50 results, or when a word contains
`\` or `/`: `proj\rep` means a folder matching `proj`, then a name
matching `rep`.

Files you changed lately come first among names that match about equally
well (setting `recent_files`, on by default). The indexer reads when each
file was last written, created or renamed from the drive's change journal,
which usually reaches back days to weeks, and keeps those times for the
last 30 days. A file changed in the last hour gets the most, one changed a
few weeks ago a little; the folder holding it counts as changed too. It is
not enough to lift a poorly matching name above a good one. Files in
`Windows`, `Program Files`, `ProgramData`, `AppData`, hidden folders,
caches and temp or build folders get nothing, since apps change those all
day.

## config.txt

Pixie's settings file, in `%APPDATA%\pixie` (Windows) or `~/.config/pixie` (Linux):

```text
hotkey = Alt+Space
# Only used without the indexer service
scan_limit = 400000
# Put files you changed lately first (on or off)
recent_files = on
# Colours: dark, light, or system (as Windows' app mode is)
theme = dark
# Installed copy: look for new versions daily and download them (on or off)
updates = on
# Clipboard history (Windows): remember copies (on or off), and its hotkey
clips = on
clips_hotkey = Alt+V
# Where it opens: beam-centre, beam-cursor or drawer
clips_style = beam-centre
# Forget unpinned clips after this many days, and beyond this many (0 = never)
clips_keep_days = 30
clips_max = 5000
# Also remember copied images, and copied files and folders (on or off)
clips_images = on
clips_files = on
```

The hotkeys take names like `Ctrl+Space` or `Ctrl+Shift+K`. If another app
already owns one, Pixie says so when it starts.

## How it is built

| Crate | What it holds |
| --- | --- |
| `crates/pixie-core` | Query parsing, fuzzy ranking (on top of `nucleo-matcher`), frecency, calculator. No OS calls. |
| `crates/pixie-index` | The whole-drive name index and its per-keystroke search, and the messages between launcher and indexer. No OS calls beyond the standard library. |
| `crates/pixie-indexer` | The indexer service: NTFS file table and change journal, named pipe, service install. |
| `crates/pixie-clips` | The clipboard history: storage in SQLite, search, filters, clip sets, images, where the popup goes, and reading what Wisp left. No OS calls. |
| `crates/pixie` | The window ([iced](https://iced.rs), MIT), global hotkeys, sources of results, launching, and the clipboard listener and pasting (`src/clips`). |

### The window

The window is drawn in software (iced's tiny-skia renderer), so no GPU driver
loads into the process: Pixie stays around 40 MB of memory, also at 4K. On
Windows the system blurs what is behind the window (acrylic) and draws its
rounded corners and shadow; elsewhere the panel is drawn opaque.

### Icons

Icons come from [quiet-icons](https://github.com/Nukvah/quiet-icons): stroke
icons for settings, commands and the search bar, and colour icons for file
types, picked by extension. Where quiet-icons has nothing that fits, Pixie
shows the system's own icon: each app's icon, and the icon Windows uses for
file types quiet-icons doesn't know (on Linux these keep the plain file icon
for now). A few rows that neither has an icon for (sums, Shut down, Sign out)
keep a glyph of Pixie's own.

The icons are copied into `crates/pixie/icons/quiet/`, so building needs
nothing else. To pick up new or changed icons, run
`pwsh crates/pixie/icons/sync.ps1` (add `-Source ..\quiet-icons` for a local
checkout) and commit the result.

### Not done yet

- Indexing on Debian (fanotify), drives that are not NTFS, and network drives
- `pixie toggle` for Wayland desktops, where apps can't grab a global key

## Licence

Pixie is licensed under either of [MIT](LICENSE-MIT) or
[Apache 2.0](LICENSE-APACHE), at your option. Copyright 2026 xzpy; the
[NOTICE](NOTICE) file also credits the projects Pixie includes work from.
