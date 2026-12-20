# Verify loop for folder-follow. Run from any folder:
#   pwsh -NoProfile -File scripts\verify.ps1 [-SkipSmoke]
# Steps: toolchain env, host check, fmt, clippy, tests, debug build, smoke run.
# Adapted from pane-pogo's scripts\verify.ps1. Reasons: README.md.
param([switch]$SkipSmoke)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)

# Toolchain env, set in-session so a stale shell cannot pick up the MSVC default.
$env:CARGO_HOME  = "$env:USERPROFILE\scoop\persist\rustup\.cargo"
$env:RUSTUP_HOME = "$env:USERPROFILE\scoop\persist\rustup\.rustup"
$env:Path = "$env:CARGO_HOME\bin;$env:USERPROFILE\scoop\apps\mingw\current\bin;$env:Path"

function Invoke-Step([string]$Name, [scriptblock]$Block) {
    Write-Host "==> $Name" -ForegroundColor Cyan
    & $Block
    if ($LASTEXITCODE -ne 0) { throw "$Name failed (exit $LASTEXITCODE)" }
}

# Host must be GNU. An MSVC default fails here: no Visual Studio Build Tools.
$host_line = (rustc -vV | Select-String '^host:').Line
if ($host_line -ne 'host: x86_64-pc-windows-gnu') {
    throw "Wrong toolchain host: '$host_line'. Expected x86_64-pc-windows-gnu. Check RUSTUP_HOME and rustup default."
}

Invoke-Step 'cargo fmt --check' { cargo fmt --check }
Invoke-Step 'cargo clippy' { cargo clippy --all-targets -- -D warnings }
Invoke-Step 'cargo test' { cargo test }

# A running copy locks target\debug\folder-follow.exe. Never stop the user's instance here.
$running = Get-Process folder-follow -ErrorAction SilentlyContinue
if ($running) {
    Write-Warning "folder-follow is running (PID $($running.Id -join ', ')). Exit it from the tray, then rerun. Skipping build and smoke run."
    exit 2
}

Invoke-Step 'cargo build' { cargo build }

if ($SkipSmoke) {
    Write-Host 'Smoke run skipped (-SkipSmoke).' -ForegroundColor Yellow
} else {
    # The smoke run is live: for 5 seconds it redirects any file dialog you open.
    Invoke-Step 'smoke run' {
        $p = Start-Process .\target\debug\folder-follow.exe -PassThru
        if ($p.WaitForExit(5000)) {
            throw "smoke run exited early with code $($p.ExitCode)"
        }
        Stop-Process -Id $p.Id
    }
}

Write-Host 'Automated checks passed. Dialog behaviour still needs a manual test: README.md.' -ForegroundColor Green
