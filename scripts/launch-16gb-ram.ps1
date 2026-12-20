# Low-RAM helper launcher for 16GB RAM + RX 9070 XT (16GB VRAM)
# Usage: .\scripts\launch-16gb-ram.ps1 -GameExe "D:\Games\GTA6\game_scarlett_master.exe" -Console series-x
param(
    [Parameter(Mandatory = $true)]
    [string]$GameExe,
    [ValidateSet("series-x", "series-s")]
    [string]$Console = "series-x",
    [string]$Resolution = "2560x1440",
    [string]$FrameRate = "60",
    [string]$DataDir = ""
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$VodkaDir = Join-Path $Root "vodka-win64"

if ($DataDir -ne "") {
    $env:LARP_DATA_DIR = $DataDir
} elseif (Test-Path (Join-Path $Root "7952987A")) {
    # Automatically use the local 7952987A save directory without touching %LOCALAPPDATA%
    $env:LARP_DATA_DIR = $Root
    Write-Host "[SecondPlay] Using local save dir: $Root\7952987A"
}

# Only set safe AMD default + local save dir; let VODKA manage pipelines/RAM normally
$env:LARP_AMD_GLASS_PREPASS = "0"
$env:LARP_FSR_PATH = Join-Path $VodkaDir "fsr"
$env:LARP_MODS_DIR = Join-Path $VodkaDir "mods"

Write-Host "[SecondPlay] Launching VODKA ($Console) with default pipeline/memory settings..."
& (Join-Path $VodkaDir "vodka.exe") run "$GameExe" --execute --console $Console
