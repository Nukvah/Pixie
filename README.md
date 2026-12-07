# Pixie

A keyboard-first launcher. Press **Alt+Space** in any app, type a few letters,
press **Enter**.

Pixie searches apps, settings, system commands and your files together, and
forgives skipped letters: `dwnld rpt` finds `Downloads/report-2026-q3.pdf`.
Things you open often move to the top.

## Keys

| Key | Does |
| --- | --- |
| Enter | Open the selected result |
| Ctrl+Enter | Show it in its folder |
| Ctrl+C | Copy its full path |
| Ctrl+1 … Ctrl+9 | Open the nth result |
| Tab | More actions: open with, copy path, move to Recycle Bin |
| Up / Down | Move the selection |
| Esc | Clear the query, then hide |

## Prefixes

| Type | To |
| --- | --- |
| `= 128 * 1.2 + 15%` | Calculate; Enter copies the result |
| `> sleep` | Search system commands only (lock, sleep, restart, shut down, sign out) |
| `ext:pdf report` | Only files with that extension |

When nothing matches, the last row searches the web.

## Build and run

Needs Rust (stable). On Debian or Ubuntu also install
`libxkbcommon-dev libfontconfig1-dev`.

```sh
cargo run --release -p pixie
```

Pixie opens once at start, then hides until you press the hotkey.
Type `> quit` to stop it.

## Settings

`config.txt` in `%APPDATA%\pixie` (Windows) or `~/.config/pixie` (Linux):

```text
hotkey = Alt+Space
scan_limit = 400000
```

The hotkey takes names like `Ctrl+Space` or `Ctrl+Shift+K`. If another app
already owns it, Pixie says so when it starts.

## How it is built

| Crate | What it holds |
| --- | --- |
| `crates/pixie-core` | Query parsing, fuzzy ranking (on top of `nucleo-matcher`), frecency, calculator. No OS calls. |
| `crates/pixie` | The Slint window, global hotkey, sources of results, and launching. |
| `crates/speed-spike` | Throwaway benchmark: reads every file name on a drive from the NTFS file table and times search per keystroke. |

In this first version, files come from a background scan of the home folder
(hidden folders and folders such as `node_modules` are skipped). The planned
indexer service, which reads the NTFS file table and change journal on
Windows and uses fanotify on Debian, will replace that scan and feed the same
index.

### Not done yet

- Tray icon and starting with the computer
- The indexer service (whole drives, live updates)
- Typo tolerance (one wrong letter), Shift+Enter to run as administrator, rename
- `pixie toggle` for Wayland desktops, where apps can't grab a global key
- Light theme and a settings window
