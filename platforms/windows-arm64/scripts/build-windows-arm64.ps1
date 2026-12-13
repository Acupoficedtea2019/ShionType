<#
.SYNOPSIS
    One-click native Windows ARM64 (Snapdragon X Elite / Oryon) build script for ShionType.
.DESCRIPTION
    Pre-caches the prebuilt sherpa-onnx ARM64 static library, builds the frontend,
    runs Rust tests, and packages the NSIS Windows ARM64 installer.
#>
[CmdletBinding()]
param(
    [switch]$SkipTests,
    [switch]$OfficialGithubOnly
)

$ErrorActionPreference = "Stop"

$RootDir = Split-Path -Parent $PSScriptRoot
Set-Location $RootDir

if (Test-Path "$env:USERPROFILE\.cargo\bin") {
    $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
}

Write-Host "==> Checking prerequisites (Node.js, Rust, VS C++ ARM64 build tools)..." -ForegroundColor Cyan
if (-not (Get-Command npm.cmd -ErrorAction SilentlyContinue)) {
    throw "Node.js / npm.cmd not found. Install Node.js 20+ (ARM64 recommended) first."
}
if (-not (Get-Command rustup -ErrorAction SilentlyContinue) -or -not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "Rust toolchain not found. Install rustup first (https://rustup.rs)."
}

$Target = "aarch64-pc-windows-msvc"
Write-Host "==> Ensuring Rust target: $Target" -ForegroundColor Cyan
rustup target add $Target

$SherpaCache = Join-Path $env:USERPROFILE "sherpa-cache"
New-Item -ItemType Directory -Force -Path $SherpaCache | Out-Null
$ArchiveName = "sherpa-onnx-v2.0.4-win-arm64-static-MT-Release-lib.tar.bz2"
$ArchivePath = Join-Path $SherpaCache $ArchiveName
$GhUrl = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/$ArchiveName"
$MirrorUrl = "https://gh-proxy.com/$GhUrl"

if (-not (Test-Path $ArchivePath) -or ((Get-Item $ArchivePath).Length -lt 1MB)) {
    Write-Host "==> Downloading prebuilt sherpa-onnx ARM64 static library..." -ForegroundColor Cyan
    $Urls = if ($OfficialGithubOnly) { @($GhUrl) } else { @($MirrorUrl, $GhUrl) }
    $Downloaded = $false
    foreach ($Url in $Urls) {
        try {
            Write-Host "    Trying $Url"
            & curl.exe -fL --retry 2 --connect-timeout 20 $Url -o "$ArchivePath.part"
            if ($LASTEXITCODE -eq 0 -and (Test-Path "$ArchivePath.part") -and ((Get-Item "$ArchivePath.part").Length -gt 1MB)) {
                Move-Item -Force "$ArchivePath.part" $ArchivePath
                $Downloaded = $true
                break
            }
        } catch {
            Write-Warning "Download attempt failed: $_"
        } finally {
            if (Test-Path "$ArchivePath.part") { Remove-Item -Force "$ArchivePath.part" -ErrorAction SilentlyContinue }
        }
    }
    if (-not $Downloaded) {
        throw "Failed to download $ArchiveName. Please download it manually into $SherpaCache and re-run."
    }
}

$env:SHERPA_ONNX_ARCHIVE_DIR = $SherpaCache
Write-Host "==> Using SHERPA_ONNX_ARCHIVE_DIR=$SherpaCache" -ForegroundColor Green

Write-Host "==> Installing npm dependencies..." -ForegroundColor Cyan
& npm.cmd ci
if ($LASTEXITCODE -ne 0) { throw "npm ci failed" }

Write-Host "==> Building frontend..." -ForegroundColor Cyan
& npm.cmd run build
if ($LASTEXITCODE -ne 0) { throw "Frontend build failed" }

if (-not $SkipTests) {
    Write-Host "==> Running Rust unit tests for $Target..." -ForegroundColor Cyan
    & cargo test --release --target $Target --manifest-path src-tauri/Cargo.toml
    if ($LASTEXITCODE -ne 0) {
        Write-Warning "Note: cross-testing from x64 requires executing ARM64 binaries or running directly on Windows ARM64. Pass -SkipTests if building setup bundle on x64 with MSVC ARM64 build tools installed."
        throw "cargo test failed"
    }
}

Write-Host "==> Building Tauri Windows ARM64 installer..." -ForegroundColor Cyan
& npm.cmd run tauri build -- --target $Target
if ($LASTEXITCODE -ne 0) { throw "Tauri Windows ARM64 build failed. Ensure 'MSVC v143 - VS 2022 C++ ARM64 build tools' is installed in Visual Studio Installer." }

$BundleDir = Join-Path $RootDir "src-tauri\target\$Target\release\bundle\nsis"
Write-Host "`n==> Windows ARM64 build completed!" -ForegroundColor Green
if (Test-Path $BundleDir) {
    Get-ChildItem -Path $BundleDir -Filter "*.exe" | ForEach-Object {
        Write-Host "    Installer: $($_.FullName)" -ForegroundColor Yellow
    }
}
