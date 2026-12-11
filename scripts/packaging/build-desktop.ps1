# Compile once and bind the exact outputs to source/toolchain fingerprints.
[CmdletBinding()]
param([string]$TargetDir = "target/package", [string]$Python = "python")
$ErrorActionPreference = "Stop"
. (Join-Path (Split-Path -Parent $PSScriptRoot) "repo-root.ps1")
Set-Location (Get-PecoFenceRepoRoot $PSScriptRoot)
$captured = Join-Path $TargetDir "build-inputs.json"
& $Python scripts/packaging/package_desktop.py capture --out $captured
if ($LASTEXITCODE -ne 0) { throw "Cannot capture build inputs." }
cargo build --locked --release -p pecofence -p pecofence-watchdog -p pecofence-cli -p pecofence-shell-extension --target-dir $TargetDir
if ($LASTEXITCODE -ne 0) { throw "Cargo desktop build failed." }
& $Python scripts/packaging/stage-winappsdk-runtime.py stage --target-dir $TargetDir --profile release
if ($LASTEXITCODE -ne 0) { throw "Pinned Windows App SDK runtime staging failed." }
& $Python scripts/packaging/package_desktop.py record-build --release (Join-Path $TargetDir "release") --captured $captured
if ($LASTEXITCODE -ne 0) { throw "Cannot verify/stamp desktop build outputs." }
