# Builds target\gitnewton-setup.exe: one file that installs gitnewton for the current user.
# The programs in it carry the C runtime, so they also run on a PC without Visual C++.

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$triple = 'x86_64-pc-windows-msvc'
$output = Join-Path $root "target\installer\$triple\release"

function Invoke-Build([string[]] $What) {
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    cargo build --release --locked -j 4 --target $triple --target-dir "$root\target\installer" @What
    if ($LASTEXITCODE -ne 0) { throw "cargo build $What failed" }
}

Push-Location $root
$flags = $env:RUSTFLAGS
try {
    Invoke-Build '-p', 'gitnewton'
    Invoke-Build '-p', 'gitnewton-setup', '--bin', 'uninstall'
    $env:GITNEWTON_APP = "$output\gitnewton.exe"
    $env:GITNEWTON_UNINSTALL = "$output\uninstall.exe"
    Invoke-Build '-p', 'gitnewton-setup', '--bin', 'gitnewton-setup'
    Copy-Item "$output\gitnewton-setup.exe" "$root\target\gitnewton-setup.exe"
    Get-Item "$root\target\gitnewton-setup.exe" | Select-Object FullName, Length
} finally {
    $env:RUSTFLAGS = $flags
    $env:GITNEWTON_APP = $null
    $env:GITNEWTON_UNINSTALL = $null
    Pop-Location
}
