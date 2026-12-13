<#
.SYNOPSIS
    One-click Windows x64 build script for ShionType.
.DESCRIPTION
    Installs npm packages if needed, builds frontend, runs Rust release unit tests,
    creates the NSIS x64 setup installer, and copies it into releases/.
#>
[CmdletBinding()]
param(
    [switch]$SkipTests
)

$ErrorActionPreference = "Stop"

$RootDir = Split-Path -Parent $PSScriptRoot
Set-Location $RootDir

if (Test-Path "$env:USERPROFILE\.cargo\bin") {
    $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
}

Write-Host "==> Checking prerequisites (Node.js, Rust)..." -ForegroundColor Cyan
if (-not (Get-Command npm.cmd -ErrorAction SilentlyContinue)) {
    throw "Node.js / npm.cmd not found. Install Node.js 20+ first."
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "Rust toolchain not found. Install rustup first (https://rustup.rs)."
}

Stop-Process -Name "shion-type","llama-server" -Force -ErrorAction SilentlyContinue

Write-Host "==> Installing npm dependencies..." -ForegroundColor Cyan
& npm.cmd ci
if ($LASTEXITCODE -ne 0) { throw "npm ci failed" }

Write-Host "==> Building frontend..." -ForegroundColor Cyan
& npm.cmd run build
if ($LASTEXITCODE -ne 0) { throw "Frontend build failed" }

if (-not $SkipTests) {
    Write-Host "==> Running Rust unit tests..." -ForegroundColor Cyan
    & cargo test --release --manifest-path src-tauri/Cargo.toml
    if ($LASTEXITCODE -ne 0) { throw "cargo test failed" }
}

Write-Host "==> Building Tauri Windows x64 installer..." -ForegroundColor Cyan
& npm.cmd run tauri build
if ($LASTEXITCODE -ne 0) { throw "Tauri Windows x64 build failed" }

$BundleDir = Join-Path $RootDir "src-tauri\target\release\bundle\nsis"
$ReleasesDir = Join-Path $RootDir "releases"
New-Item -ItemType Directory -Force -Path $ReleasesDir | Out-Null

Write-Host "`n==> Windows x64 build completed!" -ForegroundColor Green
if (Test-Path $BundleDir) {
    Get-ChildItem -Path $BundleDir -Filter "*.exe" | ForEach-Object {
        $dest = Join-Path $ReleasesDir $_.Name
        Copy-Item -Force $_.FullName $dest
        Write-Host "    Installer copied to: $dest" -ForegroundColor Yellow
    }
}
