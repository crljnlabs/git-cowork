# Builds the Windows installer and a portable .zip, on Windows:
#
#   pwsh scripts/package-windows.ps1 [-Version 0.1.0] [-OutDir dist]
#   -> OUTDIR\git-cowork-VERSION-windows-x86_64-setup.exe
#      OUTDIR\git-cowork-VERSION-windows-x86_64.zip
#      and a .sha256 for each
#
# Needs Rust (MSVC) and Inno Setup 6 (https://jrsoftware.org/isinfo.php, or
# `winget install JRSoftware.InnoSetup`). Without Inno Setup only the .zip is
# made. Not signed: SmartScreen warns once.
param(
    [string]$Version,
    [string]$OutDir = "dist"
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not $Version) {
    $Version = (Select-String -Path crates/app/Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
}
$Version = $Version -replace '^v', ''
$name = "git-cowork-$Version-windows-x86_64"

Write-Host "==> Building release binaries"
# The C runtime is linked in (.cargo/config.toml), so a fresh Windows needs no
# Visual C++ Redistributable.
cargo build --release --locked -p git-cowork -p git-cowork-cli
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

# The tree of the Linux packages (scripts/package.sh), where `git cowork open`
# finds the app (crates/cli/src/open.rs).
$stage = Join-Path ([System.IO.Path]::GetTempPath()) "git-cowork-stage-$PID"
$tree = Join-Path $stage $name
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force "$tree\bin", "$tree\lib\git-cowork", "$tree\doc" | Out-Null
Copy-Item target\release\git-cowork-cli.exe "$tree\bin\git-cowork.exe"
Copy-Item target\release\git-cowork.exe "$tree\lib\git-cowork\git-cowork.exe"
Copy-Item LICENSE, THIRD-PARTY.md, crates\app\assets\fonts\Inter-LICENSE.txt, crates\app\assets\fonts\JetBrainsMono-LICENSE.txt "$tree\doc\"

New-Item -ItemType Directory -Force $OutDir | Out-Null
$out = (Resolve-Path $OutDir).Path

Write-Host "==> Making $name.zip"
Compress-Archive -Path $tree -DestinationPath "$out\$name.zip" -Force

$iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source
if (-not $iscc) {
    $iscc = @(
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if ($iscc) {
    Write-Host "==> Making $name-setup.exe"
    & $iscc /Q "/DAppVersion=$Version" "/DSourceDir=$tree" "/DOutputDir=$out" "/DOutputName=$name-setup" packaging\windows\git-cowork.iss
    if ($LASTEXITCODE -ne 0) { throw "iscc failed" }
} else {
    Write-Warning "Inno Setup 6 not found: only the portable .zip was made"
}

Remove-Item -Recurse -Force $stage
# FILE.sha256 next to each, as sha256sum writes it ("HASH  NAME"); install.ps1 checks it.
Get-ChildItem $out -Filter "$name*" | Where-Object { $_.Extension -ne ".sha256" } | ForEach-Object {
    $hash = (Get-FileHash -Algorithm SHA256 $_.FullName).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText("$($_.FullName).sha256", "$hash  $($_.Name)`n")
    Write-Host "    $($_.Name)  $([math]::Round($_.Length / 1MB, 1)) MB"
}
