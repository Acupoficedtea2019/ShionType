param(
    [Parameter(Position = 0)]
    [string]$Command = "serve",
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$Rest
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    if ($env:PATH -notlike "*$env:USERPROFILE\.cargo\bin*") {
        $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
    }

    Write-Host "[shion_bench] Building release shion_bench binary..." -ForegroundColor Cyan
    cargo build --release --manifest-path "src-tauri/Cargo.toml" --bin shion_bench
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    $BinPath = Join-Path $RepoRoot "src-tauri\target\release\shion_bench.exe"
    if ($Command -eq "serve" -and -not ($Rest -contains "--no-open")) {
        $Rest = @("--open") + $Rest
    }

    & $BinPath $Command @Rest
    exit $LASTEXITCODE
}
finally {
    Pop-Location
}
