# Build the Per-User NSIS installer from the same verified binaries as the portable ZIP.
#
#   ./scripts/packaging/make-nsis.ps1                 # build release + verified NSIS setup EXE
#   ./scripts/packaging/make-nsis.ps1 -SkipBuild      # reuse target/package/release from make-portable.ps1
#
# Requires NSIS (makensis.exe, preinstalled on GitHub Actions windows-latest).
[CmdletBinding()]
param(
  [string]$Version = "",
  [string]$TargetDir = "target/package",
  [string]$Python = "python",
  [switch]$SkipBuild,
  [switch]$RequireCleanSource
)
$ErrorActionPreference = "Stop"
. (Join-Path (Split-Path -Parent $PSScriptRoot) "repo-root.ps1")
$root = Get-PecoFenceRepoRoot $PSScriptRoot
Set-Location $root

function Find-MakeNsis {
  $cmd = Get-Command "makensis.exe" -ErrorAction SilentlyContinue
  if ($cmd) { return $cmd.Source }
  foreach ($candidate in @(
    (Join-Path ${env:ProgramFiles(x86)} "NSIS\makensis.exe"),
    (Join-Path $env:ProgramFiles "NSIS\makensis.exe")
  )) {
    if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Leaf)) { return $candidate }
  }
  throw "makensis.exe not found. Install NSIS (winget install NSIS.NSIS)."
}

$makensis = Find-MakeNsis

if (-not $SkipBuild) {
  & (Join-Path $PSScriptRoot "build-desktop.ps1") -TargetDir $TargetDir -Python $Python
}

if (-not $Version) {
  $Version = (Select-String -Path "Cargo.toml" -Pattern '^version = "([^"]+)"').Matches[0].Groups[1].Value
}

$distRoot = [IO.Path]::GetFullPath((Join-Path $root "dist"))
New-Item -ItemType Directory -Path $distRoot -Force | Out-Null
$stage = [IO.Path]::GetFullPath((Join-Path $distRoot (".nsis-" + [guid]::NewGuid().ToString("N"))))
if (-not $stage.StartsWith($distRoot + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
  throw "Unsafe NSIS staging destination"
}

$setup = Join-Path $distRoot "pecofence-$Version-x64-setup.exe"
$script = [IO.Path]::GetFullPath((Join-Path $root "packaging/nsis/pecofence.nsi"))

try {
  $stageArgs = @(
    "scripts/packaging/package_desktop.py", "stage-nsis",
    "--release", (Join-Path $TargetDir "release"),
    "--version", $Version,
    "--out", $stage
  )
  if ($RequireCleanSource) { $stageArgs += "--require-clean" }
  & $Python @stageArgs
  if ($LASTEXITCODE -ne 0) { throw "Verified NSIS payload staging failed." }

  if (Test-Path -LiteralPath $setup) { Remove-Item -LiteralPath $setup }
  & $makensis "/V2" "/DPRODUCT_VERSION=$Version" "/DSTAGE_DIR=$stage" "/DOUT_FILE=$setup" $script
  if ($LASTEXITCODE -ne 0) { throw "makensis failed with exit code $LASTEXITCODE." }
  if (-not (Test-Path -LiteralPath $setup -PathType Leaf)) { throw "Missing NSIS output: $setup" }

  $hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
  "$hash  $(Split-Path $setup -Leaf)" | Set-Content -LiteralPath "$setup.sha256" -Encoding ascii
  $size = (Get-Item -LiteralPath $setup).Length
  Write-Output "packed $setup ($size bytes)"
  Write-Output "SHA256 $hash"
} finally {
  if (Test-Path -LiteralPath $stage) {
    Remove-Item -LiteralPath $stage -Recurse -Force
  }
}
