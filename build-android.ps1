# Builds the WaveCraft synth for Android phones (arm64).
# 1) compiles the Rust synth library with the Android NDK
# 2) copies it into the Android project
# 3) builds the APK with Gradle if Java 17 + Gradle are available
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $here

$sdk = $env:ANDROID_HOME
if (-not $sdk) { $sdk = "$env:LOCALAPPDATA\Android\Sdk" }
if (-not (Test-Path "$sdk\ndk")) { Write-Error "Android NDK not found under $sdk\ndk. Install it from Android Studio > SDK Manager > SDK Tools > NDK." }
$ndk = Get-ChildItem "$sdk\ndk" | Sort-Object Name -Descending | Select-Object -First 1
Write-Host "Using NDK $($ndk.FullName)"
$bin = "$($ndk.FullName)\toolchains\llvm\prebuilt\windows-x86_64\bin"
$env:CC_aarch64_linux_android = "$bin\aarch64-linux-android26-clang.cmd"
$env:AR_aarch64_linux_android = "$bin\llvm-ar.exe"
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = "$bin\aarch64-linux-android26-clang.cmd"

rustup target add aarch64-linux-android | Out-Null
cargo build --release --target aarch64-linux-android --lib
if ($LASTEXITCODE -ne 0) { Write-Error "Rust build failed" }

$jni = "android\app\src\main\jniLibs\arm64-v8a"
New-Item -ItemType Directory -Force $jni | Out-Null
Copy-Item "target\aarch64-linux-android\release\libwavecraft.so" $jni -Force
Write-Host "Copied libwavecraft.so into the Android project."

Set-Content -Path "android\local.properties" -Value ("sdk.dir=" + ($sdk -replace '\\','\\')) -Encoding ascii

$gradle = Get-Command gradle -ErrorAction SilentlyContinue
$java = Get-Command java -ErrorAction SilentlyContinue
if ($gradle -and $java) {
    Push-Location android
    gradle assembleRelease
    Pop-Location
    $apk = "android\app\build\outputs\apk\release\app-release.apk"
    if (Test-Path $apk) {
        Write-Host "APK ready: $apk"
        $adb = "$sdk\platform-tools\adb.exe"
        if (Test-Path $adb) { Write-Host "Install on a connected phone with:  `"$adb`" install -r $apk" }
    }
} else {
    Write-Host ""
    Write-Host "Java 17 / Gradle not found on PATH."
    Write-Host "Open the 'android' folder in Android Studio and press Run (or Build > Build APK)."
}
