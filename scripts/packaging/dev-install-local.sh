#!/usr/bin/env bash
# Fast local WSL -> Windows hot-update script for PecoFence.
# Builds only the requested crates with `[profile.release-fast]` (incremental, no LTO),
# gracefully quits the running Windows instance, overwrites the changed binaries in place,
# relaunches, and verifies `status --json` (plus optional `--verify-ui`).
#
# Usage:
#   scripts/packaging/dev-install-local.sh [--release] [--verify-ui] [--target-dir DIR] [package ...]
set -euo pipefail
cd "$(dirname "$0")/../.."

PROFILE="release-fast"
VERIFY_UI=0
TARGET_DIR=""
PACKAGES=()

while [ "$#" -gt 0 ]; do
  case "$1" in
    --release)
      PROFILE="release"
      shift
      ;;
    --verify-ui)
      VERIFY_UI=1
      shift
      ;;
    --target-dir)
      TARGET_DIR="$2"
      shift 2
      ;;
    -h|--help)
      sed -n '2,10p' "$0"
      exit 0
      ;;
    *)
      PACKAGES+=("$1")
      shift
      ;;
  esac
done

if [ "${#PACKAGES[@]}" -eq 0 ]; then
  PACKAGES=(pecofence)
fi

if [ -d "$PWD/.venv/bin" ]; then
  export PATH="$PWD/.venv/bin:$PATH"
fi

# Auto-detect the latest installed Windows version directory if not provided.
if [ -z "$TARGET_DIR" ]; then
  WIN_LOCAL=$(powershell.exe -NoProfile -Command '[Environment]::GetFolderPath("LocalApplicationData")' < /dev/null | tr -d '\r')
  WSL_VERSIONS=$(wslpath -u "$WIN_LOCAL")/Tinnci/PecoFence/versions
  TARGET_DIR=$(ls -1dt "$WSL_VERSIONS"/*/ 2>/dev/null | head -n 1 | sed 's:/$::')
  if [ -z "$TARGET_DIR" ] || [ ! -d "$TARGET_DIR" ]; then
    echo "No existing PecoFence install found under $WSL_VERSIONS; pass --target-dir or run package_desktop.py install first." >&2
    exit 1
  fi
fi

T0=$(date +%s)
./scripts/packaging/build-windows.sh "$PROFILE" "${PACKAGES[@]}"
T1=$(date +%s)
echo "Build ($PROFILE) finished in $((T1 - T0))s"

OUT_DIR="$PWD/target/x86_64-pc-windows-msvc/$PROFILE"
CLI="$TARGET_DIR/pecofence-cli.exe"
if [ -x "$CLI" ]; then
  "$CLI" quit --wait 60 --json < /dev/null || true
fi

for p in "${PACKAGES[@]}"; do
  case "$p" in
    pecofence)                 cp "$OUT_DIR/pecofence.exe" "$TARGET_DIR/pecofence.exe" ;;
    pecofence-watchdog)        cp "$OUT_DIR/pecofence-watchdog.exe" "$TARGET_DIR/pecofence-watchdog.exe" ;;
    pecofence-cli)             cp "$OUT_DIR/pecofence-cli.exe" "$TARGET_DIR/pecofence-cli.exe" ;;
    pecofence-shell-extension) cp "$OUT_DIR/pecofence_shell_extension.dll" "$TARGET_DIR/pecofence_shell_extension.dll" ;;
    *) echo "Unknown installable package: $p" >&2; exit 1 ;;
  esac
done
chmod +x "$TARGET_DIR"/*.exe "$TARGET_DIR"/*.dll 2>/dev/null || true

WIN_DIR=$(wslpath -w "$TARGET_DIR")
powershell.exe -NoProfile -Command "Start-Process -FilePath '${WIN_DIR}\\pecofence.exe' -WorkingDirectory '${WIN_DIR}'" < /dev/null
sleep 2

if [ -x "$CLI" ]; then
  "$CLI" status --json < /dev/null
fi

if [ "$VERIFY_UI" -eq 1 ]; then
  WIN_SCRIPT=$(wslpath -w "$PWD/scripts/tests/verify-settings-ui.ps1")
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$WIN_SCRIPT" < /dev/null
fi

T2=$(date +%s)
echo "Total hot-update elapsed: $((T2 - T0))s (install+launch: $((T2 - T1))s)"
