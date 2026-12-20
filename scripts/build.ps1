$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$Sysroot = (& rustc --print sysroot).Trim()
$Lld = Join-Path $Sysroot "lib\rustlib\x86_64-pc-windows-msvc\bin\rust-lld.exe"
$SdkLib = "C:\Program Files (x86)\Windows Kits\10\Lib\10.0.26100.0\um\x64"

if (-not (Test-Path $Lld)) {
    throw "rust-lld.exe not found at $Lld"
}
if (-not (Test-Path $SdkLib)) {
    throw "Windows 10/11 SDK x64 lib dir not found at $SdkLib"
}

$BuildDir = Join-Path $Root "build"
$ModsDir = Join-Path $Root "vodka-win64\mods"
New-Item -ItemType Directory -Force -Path $BuildDir | Out-Null
New-Item -ItemType Directory -Force -Path $ModsDir | Out-Null

$OutAsi = Join-Path $BuildDir "SecondPlay.asi"
$SrcLib = Join-Path $Root "src\lib.rs"

Write-Host "[SecondPlay] Building ultra-low-RAM no_std x64 ASI..."
& rustc `
    --edition 2021 `
    --crate-type cdylib `
    -C opt-level=s `
    -C lto=fat `
    -C codegen-units=1 `
    -C panic=abort `
    -C strip=symbols `
    -C linker="$Lld" `
    -C linker-flavor=lld-link `
    -C link-arg="/NODEFAULTLIB" `
    -C link-arg="/ENTRY:_DllMainCRTStartup" `
    -C link-arg="/SUBSYSTEM:WINDOWS" `
    -C link-arg="/LIBPATH:$SdkLib" `
    -C link-arg="kernel32.lib" `
    -C link-arg="user32.lib" `
    -C link-arg="gdi32.lib" `
    "$SrcLib" `
    -o "$OutAsi"

if ($LASTEXITCODE -ne 0) {
    throw "rustc failed with exit code $LASTEXITCODE"
}

Copy-Item -Force "$OutAsi" (Join-Path $ModsDir "SecondPlay.asi")
Copy-Item -Force (Join-Path $Root "SecondPlay.ini") (Join-Path $ModsDir "SecondPlay.ini")

$Size = (Get-Item $OutAsi).Length
Write-Host "[SecondPlay] Built & deployed successfully: $ModsDir\SecondPlay.asi ($Size bytes)"
