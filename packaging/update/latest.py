"""Writes latest.json and latest.json.sig, the two files Pixie's update check reads from
https://github.com/Nukvah/Pixie/releases/latest/download/.

    python packaging/update/latest.py VERSION DIST_DIR KEY_FILE [BASE_URL]

DIST_DIR holds Pixie-VERSION-setup-x64.exe; the two files are written next to it. KEY_FILE is
the Ed25519 private key (PEM) whose public half is built into Pixie (`PUBLIC_KEY` in
crates/pixie/src/update.rs). The notes shown in Settings are the "- " lines of
docs/releases/VERSION.md, if it exists. BASE_URL replaces the release's download folder
(for a local test server). Signing uses the openssl command (3.x; Git for Windows has one).
"""

import base64
import datetime
import hashlib
import json
import os
import subprocess
import sys


def main():
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    version, dist, key = sys.argv[1:4]
    base = sys.argv[4] if len(sys.argv) > 4 else f"https://github.com/Nukvah/Pixie/releases/download/v{version}/"
    root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

    name = f"Pixie-{version}-setup-x64.exe"
    with open(os.path.join(dist, name), "rb") as f:
        data = f.read()
    notes = []
    notes_file = os.path.join(root, "docs", "releases", f"{version}.md")
    if os.path.exists(notes_file):
        with open(notes_file, encoding="utf-8") as f:
            notes = [line[2:].strip() for line in f if line.startswith("- ")]
    manifest = {
        "version": version,
        "date": datetime.date.today().isoformat(),
        "notes": notes[:6],
        "page": f"https://github.com/Nukvah/Pixie/releases/tag/v{version}",
        "windows": {
            "url": base + name,
            "size": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
        },
    }
    out = os.path.join(dist, "latest.json")
    with open(out, "w", encoding="utf-8", newline="\n") as f:
        json.dump(manifest, f, indent=1)

    # Ed25519 over the whole file, base64.
    sig = subprocess.run(
        ["openssl", "pkeyutl", "-sign", "-inkey", key, "-rawin", "-in", out],
        check=True,
        capture_output=True,
    ).stdout
    with open(out + ".sig", "w", encoding="ascii", newline="\n") as f:
        f.write(base64.b64encode(sig).decode())
    print(out)


if __name__ == "__main__":
    main()
