# Builds the Download Craft APK: the Rust library for phones (arm64, and 32-bit armv7 for older ones) and
# emulators (x86_64), then the Android package.
#   .\build.ps1            release APK (release key from DC_KEYSTORE..., else the debug key)
#   .\build.ps1 -Debug     debug APK
param([switch]$Debug)
$ErrorActionPreference = "Stop"
$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { "$env:LOCALAPPDATA\Android\Sdk" }
$env:ANDROID_HOME = $sdk
if (-not $env:ANDROID_NDK_HOME) {
    $env:ANDROID_NDK_HOME = (Get-ChildItem "$sdk\ndk" | Sort-Object Name | Select-Object -Last 1).FullName
}
# Rust's build scripts run on this PC and need a C linker (gcc for the
# windows-gnu toolchain): use C:\mingw64 when none on PATH works.
if (-not (Get-Command gcc.exe -ErrorAction SilentlyContinue) -and (Test-Path C:\mingw64\bin\gcc.exe)) {
    $env:PATH = "C:\mingw64\bin;$env:PATH"
}
Push-Location "$PSScriptRoot\rust"
try {
    # Same dependency versions as the desktop build.
    Copy-Item ..\..\Cargo.lock . -Force
    # Not $profile: that is PowerShell's own $PROFILE (case-insensitive).
    $buildArgs = if ($Debug) { @() } else { @("--release") }
    cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 --platform 26 -o ..\app\src\main\jniLibs build @buildArgs
    if ($LASTEXITCODE) { throw "cargo ndk failed" }
    # cargo ndk also copies sevenz-rust2's own .so; the app has it built in.
    Get-ChildItem ..\app\src\main\jniLibs -Recurse -Filter "libsevenz_rust2*.so" | Remove-Item
} finally { Pop-Location }
# Python, which yt-dlp needs (python.org's Android build, checked by its SHA-256).
python "$PSScriptRoot\phone_python.py"
if ($LASTEXITCODE) { throw "phone_python.py failed" }
Push-Location $PSScriptRoot
try {
    $task = if ($Debug) { "assembleDebug" } else { "assembleRelease" }
    .\gradlew.bat $task
    if ($LASTEXITCODE) { throw "gradle failed" }
} finally { Pop-Location }
Get-ChildItem "$PSScriptRoot\app\build\outputs\apk" -Recurse -Filter *.apk | Select-Object FullName, Length
