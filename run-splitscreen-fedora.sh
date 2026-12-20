#!/usr/bin/env bash
set -euo pipefail

# Second-Play Fedora launcher: runs LarpXmem (larp.exe) with Windows VISE v0.9.0
# inside GE-Proton11-17 (RADV / vkd3d-proton).
#
# Reads defaults from ~/.config/larp/linux.env so changing LARP_FRAME_GENERATOR
# (e.g. fsr <-> mvfg), LARP_FRAME_GENERATION (2x <-> 4x), etc. applies here too.

CFG="${LARP_LINUX_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/larp/linux.env}"
if [[ -f "$CFG" ]]; then
  set -a
  # shellcheck source=/dev/null
  source "$CFG"
  set +a
fi

unset LARP_FRAME_GENERATION LARP_FRAME_GENERATOR
export LARP_UPSCALER="fsr"
export LARP_UPSCALER_SCALE="quality"
export LARP_SHARPENING="0.3"
unset LARP_FSR4_MODEL LARP_MIP_BIAS
export LARP_LINUX_DATA="${LARP_LINUX_DATA:-${LARP_HOME:-$HOME/.local/share/larp}}"
export LARP_LINUX_CACHE="${LARP_LINUX_CACHE:-$LARP_LINUX_DATA/cache}"
export WINEPREFIX="${WINEPREFIX:-$LARP_LINUX_DATA/pfx}"
export PROTONPATH="${PROTONPATH:-$HOME/.local/share/Steam/compatibilitytools.d/GE-Proton11-17}"
export GAMEID="${GAMEID:-umu-default}"

BIN_DIR="$LARP_LINUX_DATA/bin"
LARP_EXE="$BIN_DIR/larp.exe"
GAME_EXE="${1:-${LARP_GAME_EXE:-/mnt/ortak_ssd/GTA6.Xbox.v1.0.2.1-CYBERLEEK/game_scarlett_master.exe}}"
GAME_DIR="$(dirname "$GAME_EXE")"
LOG_FILE="${LARP_LINUX_LOG:-$LARP_LINUX_DATA/play.log}"

if [[ ! -f "$LARP_EXE" ]]; then
  echo "error: larp.exe not found at $LARP_EXE" >&2
  exit 1
fi
if [[ ! -f "$GAME_EXE" ]]; then
  echo "error: game executable not found at $GAME_EXE" >&2
  exit 1
fi

UMU_BIN="$(command -v umu-run || echo "$HOME/.local/bin/umu-run")"
if [[ ! -x "$UMU_BIN" ]]; then
  echo "error: umu-run not found" >&2
  exit 1
fi

to_wine() {
  local p
  p="$(realpath -m "$1")"
  printf 'Z:%s' "${p//\//\\}"
}

# AMD RADV / FSR 4 defaults (matching LarpXmem's linux/run.sh)
export AMD_VULKAN_ICD="${AMD_VULKAN_ICD:-RADV}"
export LARP_AMD_GLASS_PREPASS="${LARP_AMD_GLASS_PREPASS:-1}"
export LARP_SUBRENDER_WORKERS="${LARP_SUBRENDER_WORKERS:-5}"
export LARP_DEFER_LISTS="${LARP_DEFER_LISTS:-1}"
export LARP_COALESCE_THIN_LISTS="${LARP_COALESCE_THIN_LISTS:-1}"
export LARP_SUBMIT_AHEAD="${LARP_SUBMIT_AHEAD:-1}"
export VKD3D_CONFIG="${VKD3D_CONFIG:-pipeline_library_app_cache}"
export PROTON_FSR4_UPGRADE="${PROTON_FSR4_UPGRADE:-1}"
export PROTON_ENABLE_WAYLAND="${PROTON_ENABLE_WAYLAND:-1}"
export PROTON_ENABLE_HDR="${PROTON_ENABLE_HDR:-1}"

export LARP_CACHE_DIR="${LARP_CACHE_DIR:-$(to_wine "$LARP_LINUX_CACHE")}"
export LARP_DATA_DIR="${LARP_DATA_DIR:-$(to_wine "$LARP_LINUX_DATA/data")}"
if [[ -f "$LARP_LINUX_DATA/fsr/amd_fidelityfx_loader_dx12.dll" ]]; then
  export LARP_FSR_PATH="${LARP_FSR_PATH:-$(to_wine "$LARP_LINUX_DATA/fsr")}"
fi
if [[ -f "$LARP_LINUX_DATA/xess/libxell.dll" ]]; then
  export LARP_XESS_PATH="${LARP_XESS_PATH:-$(to_wine "$LARP_LINUX_DATA/xess")}"
fi

# Fast boot using all 18 logical cores (Core Ultra 5 250KF Plus)
export LARP_PRELOAD_THREADS="${LARP_PRELOAD_THREADS:-18}"
export LARP_DSTORAGE_WORKERS="${LARP_DSTORAGE_WORKERS:-6}"
export LARP_DSTORAGE_STAGING_MB="${LARP_DSTORAGE_STAGING_MB:-128}"
export LARP_DSTORAGE_CACHE_GB="${LARP_DSTORAGE_CACHE_GB:-64}"

# Load Windows VISE via xinput1_4.dll inside Proton
export WINEDLLOVERRIDES="xinput1_4=n,b;d3dcompiler_47=n,b;mmdevapi=b;winemenubuilder.exe=d${WINEDLLOVERRIDES:+;$WINEDLLOVERRIDES}"
export PRESSURE_VESSEL_FILESYSTEMS_RW="$GAME_DIR"

mkdir -p "$LARP_LINUX_CACHE" "$LARP_LINUX_DATA/data"
: > "$LOG_FILE"

BATCH_FILE="$(mktemp -p "$LARP_LINUX_CACHE" secondplay-launch.XXXXXX.cmd)"
trap 'rm -f "$BATCH_FILE"' EXIT

LARP_WIN="$(to_wine "$LARP_EXE")"
GAME_WIN="$(to_wine "$GAME_EXE")"
LOG_WIN="$(to_wine "$LOG_FILE")"
BATCH_WIN="$(to_wine "$BATCH_FILE")"

cat > "$BATCH_FILE" <<EOF
@echo off
cd /d "$(to_wine "$BIN_DIR")"
"$LARP_WIN" run "$GAME_WIN" --execute > "$LOG_WIN" 2>&1
set LARP_RC=%ERRORLEVEL%
echo [larp exited with code %LARP_RC%] >> "$LOG_WIN"
exit /b %LARP_RC%
EOF

echo "Launching Second-Play (VISE + Native / No-FSR / No-FG)..."
echo "  larp.exe : $LARP_EXE"
echo "  game     : $GAME_EXE"
echo "  play.log : $LOG_FILE"
echo "  vise.log : $BIN_DIR/vise.log"

exec "$UMU_BIN" cmd /c "$BATCH_WIN"
