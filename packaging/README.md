# Packaging

Pixie ships as one Windows installer, `Pixie-1.1.0-setup-x64.exe`, about 3 MB (pixie.exe and
pixie-indexer.exe, about 10 MB unpacked). It is built by [`build.ps1`](build.ps1) into
`target\package\`, and by the **Packages** workflow on GitHub (Actions › Packages › Run
workflow), which keeps it as a downloadable artifact. Pushing a version tag (`v1.1.0`, or run
`tag-release.bat`) also drafts a GitHub release with the installer and the update manifest;
nothing reaches users until the draft is published.

```powershell
cargo install cargo-about --version 0.9.3 --features cli --locked   # licence list (optional locally)
powershell -ExecutionPolicy Bypass -File packaging\build.ps1                                # needs NSIS 3 (makensis)
```

## Versions

Pixie starts at **1.0**; the next releases are 1.1, 1.2 and so on (1.1.1 for a quick fix).
The version lives in `[workspace.package]` in the root `Cargo.toml`. Each release has its notes in
`docs/releases/X.Y.Z.md`; their `- ` lines are what Settings shows about a new version
(the first six), and the whole file is the text of the GitHub release.

## The installer

For the whole computer, so it asks for administrator rights once:

- Pixie goes in `C:\Program Files\Pixie`. The folder can't be changed: the indexer service runs
  as SYSTEM, so its program must sit where ordinary users can't replace it, and it is the folder
  `pixie-indexer install` has always used.
- **Whole-drive file search (Pixie Indexer service)** (ticked) runs the new
  `pixie-indexer install`, which stops the running service, puts the new program in place,
  registers the service if needed and starts it. Unticked on a later run, the service is removed.
- **Start menu shortcut** (ticked), **Desktop shortcut** (not ticked), for all users.
- **Start Pixie when I sign in** (ticked): the same `Pixie` value under
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` that Settings changes, for the user who
  runs the installer. If an older Pixie (run from a build folder) had it set, it is pointed at
  the installed one.
- A running Pixie is asked to quit first (`pixie --quit`, which waits until it has), so
  installing over a running copy works.
- Pixie is started through Explorer, never by the installer itself, so it runs as the
  signed-in user and not as administrator.
- Installed apps lists Pixie with its icon, version and size.
- `NOTICE.txt`, `LICENSE-MIT.txt` and `LICENSE-APACHE.txt` (the files in the repository root)
  are installed next to the program, with `THIRD-PARTY-LICENSES.txt`.
- Wisp (the clipboard manager that became part of Pixie) is not touched by the installer. It is
  installed per user, while this one runs as administrator, maybe as another account, and
  silently in an update. Instead Pixie itself, the first time it starts in the open, offers to
  uninstall it, after copying its clips (`crates/pixie/src/clips/wisp.rs`).

A silent run (`/S`, what the updater does) keeps the choices as they are: the service if it
is installed, the shortcuts that exist, start-up as it is set. `/RELAUNCH` starts Pixie
afterwards.

The uninstaller quits Pixie, removes the service, the program, the shortcuts, the start-up
entry (if it points at this Pixie), the saved index and log in `C:\ProgramData\Pixie`, and
downloaded updates. Its one choice, **Settings and history** (not ticked), also removes
`%APPDATA%\pixie` (hotkey, theme, the list of things opened often).

`pixie.ico` is drawn by [`windows/make_icon.py`](windows/make_icon.py), the same picture as
the tray icon.

## Updates

Pixie's updater (`crates/pixie/src/update.rs`) works only in the installed copy:

- 20 seconds after start, then whenever a day has passed (looked at hourly), it fetches
  `latest.json` and `latest.json.sig` from
  `https://github.com/Nukvah/Pixie/releases/latest/download/`. The manifest is signed with
  Ed25519, and the public key is built into Pixie; the manifest names the installer's size
  and SHA-256. Nothing about the user is sent (User-Agent `Pixie/x.y.z`).
- A newer installer is downloaded right away into `%LOCALAPPDATA%\pixie\updates` (it is
  about 3 MB, so there's no reason to wait) and checked against the manifest.
- The search bar then says "Pixie 1.1 is ready", and the command **Update Pixie to 1.1** (type
  `update`) or **Restart to update** in Settings installs it: Pixie checks the file once more,
  runs `setup.exe /S /RELAUNCH`, which asks Windows for administrator rights once, and quits.
  Declining the prompt changes nothing.
- After the update, the search bar says "Pixie was updated to 1.1" once.
- Settings › Updates shows the version and what's happening, has **Check now**, and the box
  **Look for updates daily and download them in the background** (`updates = on` in
  `config.txt`).

A draft or a pre-release is never offered: `releases/latest` only points at published releases.

### One-time setup (repository owner)

Settings › Secrets and variables › Actions › New repository secret: `UPDATE_SIGNING_KEY`, the
whole PEM text of the Ed25519 private key. Keep a private copy: a lost key means the versions
already out there can no longer be updated.

### Each release

1. Raise `version` in the root `Cargo.toml` and add `docs/releases/X.Y.Z.md`.
2. Run `tag-release.bat` (or push the tag `vX.Y.Z`). Packages builds the installer and drafts
   the release with it, `latest.json` and `latest.json.sig`.
3. Publish the draft. From then on installed copies see the update within a day, or at once
   with Check now.

### Testing without a release

From Git Bash:

```sh
openssl genpkey -algorithm ed25519 -out test.pem
export PIXIE_UPDATE_KEY=$(openssl pkey -in test.pem -pubout -outform DER | tail -c 32 | base64)
# dist/ holds Pixie-9.9.0-setup-x64.exe
python packaging/update/latest.py 9.9.0 dist test.pem http://127.0.0.1:8765/
(cd dist && python -m http.server 8765) &
PIXIE_UPDATE_URL=http://127.0.0.1:8765/ ./target/release/pixie.exe
```

`PIXIE_UPDATE_URL` also makes a copy outside Program Files update itself, for this test.

## Code signing

The installer and the programs are not signed, so SmartScreen shows "Windows protected your
PC" on the first downloads until the file builds up reputation (**More info › Run anyway**),
and the administrator prompt names an unknown publisher. Signing would need a certificate
(a yearly fee, or a free open-source signing service with its own rules). Updates downloaded by Pixie carry no Mark of the
Web, so SmartScreen doesn't step in for them.
