# Builds Pixie's Windows installer into target\package\Pixie-VERSION-setup-x64.exe.
#
#   powershell -ExecutionPolicy Bypass -File packaging\build.ps1 [-Makensis C:\path\to\makensis.exe] [-NoBuild]
#
# Builds pixie.exe and pixie-indexer.exe (release) unless -NoBuild, writes
# THIRD-PARTY-LICENSES.txt when cargo-about 0.9.3 is installed, then runs NSIS.
# See packaging\README.md.
param(
    [string]$Makensis = "",
    [switch]$NoBuild
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$out = Join-Path $root "target\package"
New-Item -ItemType Directory -Force $out | Out-Null

$version = (Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
Write-Host "Pixie $version"

if (-not $NoBuild) {
    cargo build --release --locked -p pixie -p pixie-indexer --manifest-path (Join-Path $root "Cargo.toml")
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
}
$dist = Join-Path $root "target\release"
foreach ($f in "pixie.exe", "pixie-indexer.exe") {
    if (-not (Test-Path (Join-Path $dist $f))) { throw "$f is missing in $dist" }
}

$defines = @("-DVERSION=$version", "-DDIST=$dist", "-DOUTFILE=$out\Pixie-$version-setup-x64.exe")
if (Get-Command cargo-about -ErrorAction SilentlyContinue) {
    $lic = Join-Path $out "THIRD-PARTY-LICENSES.txt"
    cargo about generate --manifest-path (Join-Path $root "Cargo.toml") `
        -c (Join-Path $root "packaging\about.toml") (Join-Path $root "packaging\about.hbs") -o $lic
    if ($LASTEXITCODE -ne 0) { throw "cargo about failed" }
    $defines += "-DLICENSES=$lic"
} else {
    Write-Warning "cargo-about is not installed: the installer leaves out THIRD-PARTY-LICENSES.txt"
}

if (-not $Makensis) {
    $cmd = Get-Command makensis -ErrorAction SilentlyContinue
    if ($cmd) { $Makensis = $cmd.Source }
    elseif (Test-Path "${env:ProgramFiles(x86)}\NSIS\makensis.exe") { $Makensis = "${env:ProgramFiles(x86)}\NSIS\makensis.exe" }
    else { throw "makensis was not found: install NSIS 3 or pass -Makensis" }
}
& $Makensis -V2 @defines (Join-Path $root "packaging\windows\pixie.nsi")
if ($LASTEXITCODE -ne 0) { throw "makensis failed" }
Get-Item "$out\Pixie-$version-setup-x64.exe" | Select-Object FullName, Length
