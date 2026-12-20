$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
& (Join-Path $PSScriptRoot "build.ps1")

$Sysroot = (& rustc --print sysroot).Trim()
$Lld = Join-Path $Sysroot "lib\rustlib\x86_64-pc-windows-msvc\bin\rust-lld.exe"
$SdkLib = "C:\Program Files (x86)\Windows Kits\10\Lib\10.0.26100.0\um\x64"
$TestExe = Join-Path $Root "build\smoke_test.exe"

Write-Host "[SmokeTest] Compiling D3D12 host test harness..."
& rustc `
    --edition 2021 `
    -C opt-level=s `
    -C lto=fat `
    -C codegen-units=1 `
    -C panic=abort `
    -C linker="$Lld" `
    -C linker-flavor=lld-link `
    -C link-arg="/NODEFAULTLIB" `
    -C link-arg="/ENTRY:mainCRTStartup" `
    -C link-arg="/SUBSYSTEM:CONSOLE" `
    -C link-arg="/LIBPATH:$SdkLib" `
    -C link-arg="kernel32.lib" `
    -C link-arg="user32.lib" `
    -C link-arg="gdi32.lib" `
    (Join-Path $Root "tests\smoke_test.rs") `
    -o "$TestExe"

if ($LASTEXITCODE -ne 0) {
    throw "smoke_test.rs compilation failed ($LASTEXITCODE)"
}

Write-Host "[SmokeTest] Running live D3D12 + DXGI hook verification..."
Push-Location $Root
try {
    & "$TestExe"
    $code = $LASTEXITCODE
} finally {
    Pop-Location
}

Write-Host "`n--- SecondPlay.log ---"
$LogPath = Join-Path $Root "vodka-win64\mods\SecondPlay.log"
if (Test-Path $LogPath) {
    Get-Content $LogPath
}

if ($code -ne 0) {
    throw "SmokeTest failed with exit code $code"
}
