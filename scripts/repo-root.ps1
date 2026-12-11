# Locate the PecoFence repository root regardless of script nesting depth.
function Get-PecoFenceRepoRoot {
  param([string]$StartDir = $PSScriptRoot)
  $dir = [System.IO.DirectoryInfo]$StartDir
  while ($null -ne $dir) {
    if ((Test-Path (Join-Path $dir.FullName "Cargo.toml")) -and (Test-Path (Join-Path $dir.FullName "scripts"))) {
      return $dir.FullName
    }
    $dir = $dir.Parent
  }
  throw "Could not locate repository root from $StartDir"
}
