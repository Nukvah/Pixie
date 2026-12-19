# Copies the icons Pixie draws from quiet-icons (https://github.com/Nukvah/quiet-icons) into
# icons/quiet/, so the build needs nothing but this repository.
#
#   pwsh crates/pixie/icons/sync.ps1                  # the latest main from GitHub
#   pwsh crates/pixie/icons/sync.ps1 -Source ..\quiet-icons   # a local checkout
#
# Writes the SVGs from its svg/ folder, extensions.txt (the extension to file-kind map from
# src/files.ts) and VERSION (the commit they came from). Commit the result.
param([string]$Source)

$ErrorActionPreference = "Stop"
$dest = Join-Path $PSScriptRoot "quiet"
$repo = "Nukvah/quiet-icons"

if ($Source) {
    $root = (Resolve-Path $Source).Path
    $commit = (git -C $root rev-parse HEAD).Trim()
} else {
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("quiet-icons-" + [Guid]::NewGuid())
    New-Item -ItemType Directory $tmp | Out-Null
    $commit = (Invoke-RestMethod "https://api.github.com/repos/$repo/commits/main" `
        -Headers @{ Accept = "application/vnd.github.sha" }).Trim()
    $zip = Join-Path $tmp "src.zip"
    Invoke-WebRequest "https://codeload.github.com/$repo/zip/$commit" -OutFile $zip
    Expand-Archive $zip $tmp
    $root = (Get-ChildItem $tmp -Directory | Select-Object -First 1).FullName
}

if (Test-Path $dest) { Remove-Item $dest -Recurse -Force }
New-Item -ItemType Directory $dest | Out-Null
foreach ($set in "ui", "files", "files-dark") {
    Copy-Item (Join-Path $root "svg/$set") (Join-Path $dest $set) -Recurse
}

# Lines like: add("video", "mkv mp4 m4v");
$ts = Get-Content (Join-Path $root "src/files.ts") -Raw
$lines = [regex]::Matches($ts, 'add\("([a-z]+)",\s*"([^"]+)"\)') |
    ForEach-Object { "$($_.Groups[1].Value): $($_.Groups[2].Value)" }
if (-not $lines) { throw "no extensions found in src/files.ts" }
$header = "# Extension to file kind, from quiet-icons' src/files.ts. Written by sync.ps1."
Set-Content (Join-Path $dest "extensions.txt") (@($header) + $lines) -Encoding utf8NoBOM
Set-Content (Join-Path $dest "VERSION") $commit -Encoding utf8NoBOM

if (-not $Source) { Remove-Item $tmp -Recurse -Force }
Write-Host "icons/quiet now matches $repo at $commit"
