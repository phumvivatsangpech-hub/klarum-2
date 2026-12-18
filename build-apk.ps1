# Builds Klarum2.apk for Android phones without Android Studio or Gradle.
# Needs: Rust, the Android SDK (build-tools 34 + platform android-34 + NDK) and any Java 17+ JDK.
# Output: dist\Klarum2.apk
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $here

# ---- find the tools ----
$sdk = $env:ANDROID_HOME
if (-not $sdk) { $sdk = "$env:LOCALAPPDATA\Android\Sdk" }
$bt = Get-ChildItem "$sdk\build-tools" | Sort-Object Name -Descending | Select-Object -First 1
$plat = Get-ChildItem "$sdk\platforms" | Sort-Object Name -Descending | Select-Object -First 1
$androidJar = "$($plat.FullName)\android.jar"
$ndk = Get-ChildItem "$sdk\ndk" | Sort-Object Name -Descending | Select-Object -First 1

$jdk = $env:JAVA_HOME
if (-not $jdk -or -not (Test-Path "$jdk\bin\javac.exe")) {
    $cands = @("$env:APPDATA\craft-anything\engines\jdk", "$env:ProgramFiles\Android\Android Studio\jbr", "$env:ProgramFiles\Java", "$env:ProgramFiles\Eclipse Adoptium")
    foreach ($c in $cands) {
        if (Test-Path $c) {
            $j = Get-ChildItem $c -Recurse -Filter javac.exe -ErrorAction SilentlyContinue | Select-Object -First 1
            if ($j) { $jdk = Split-Path (Split-Path $j.FullName) ; break }
        }
    }
}
if (-not $jdk) { Write-Error "No Java JDK found. Install Android Studio or a JDK 17+ and set JAVA_HOME." }
$env:JAVA_HOME = $jdk
$env:PATH = "$jdk\bin;$env:PATH"
Write-Host "SDK $sdk | build-tools $($bt.Name) | $($plat.Name) | NDK $($ndk.Name) | JDK $jdk"

# ---- 1. Rust synth library ----
$bin = "$($ndk.FullName)\toolchains\llvm\prebuilt\windows-x86_64\bin"
$env:CC_aarch64_linux_android = "$bin\aarch64-linux-android26-clang.cmd"
$env:AR_aarch64_linux_android = "$bin\llvm-ar.exe"
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = "$bin\aarch64-linux-android26-clang.cmd"
cargo build --release --target aarch64-linux-android --lib
if ($LASTEXITCODE -ne 0) { Write-Error "Rust build failed" }

# ---- 2. staging folder ----
$main = "android\app\src\main"
$b = "target\apk"
if (Test-Path $b) { Remove-Item -Recurse -Force $b }
New-Item -ItemType Directory -Force "$b\classes", "$b\dex", "$b\stage\lib\arm64-v8a" | Out-Null
Copy-Item "target\aarch64-linux-android\release\libwavecraft.so" "$b\stage\lib\arm64-v8a\"
New-Item -ItemType Directory -Force "$main\jniLibs\arm64-v8a" | Out-Null
Copy-Item "target\aarch64-linux-android\release\libwavecraft.so" "$main\jniLibs\arm64-v8a\" -Force

# manifest with the package name (Gradle normally adds it)
$man = Get-Content "$main\AndroidManifest.xml" -Raw
$man = $man -replace '<manifest xmlns:android="http://schemas.android.com/apk/res/android">', '<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.wavecraft.synth">'
[IO.File]::WriteAllText("$here\$b\AndroidManifest.xml", $man)

# ---- 3. resources + manifest ----
& "$($bt.FullName)\aapt2.exe" compile --dir "$main\res" -o "$b\res.zip"
if ($LASTEXITCODE -ne 0) { Write-Error "aapt2 compile failed" }
& "$($bt.FullName)\aapt2.exe" link -o "$b\base.apk" -I $androidJar --manifest "$b\AndroidManifest.xml" `
    --min-sdk-version 26 --target-sdk-version 34 --version-code 1 --version-name 1.0 "$b\res.zip"
if ($LASTEXITCODE -ne 0) { Write-Error "aapt2 link failed" }

# ---- 4. Java (MIDI + Bluetooth part) ----
$srcs = Get-ChildItem "$main\java" -Recurse -Filter *.java | ForEach-Object { $_.FullName }
& javac --release 11 -classpath $androidJar -d "$b\classes" -nowarn $srcs
if ($LASTEXITCODE -ne 0) { Write-Error "javac failed" }
$classes = Get-ChildItem "$b\classes" -Recurse -Filter *.class | ForEach-Object { $_.FullName }
& "$($bt.FullName)\d8.bat" --release --min-api 26 --lib $androidJar --output "$b\dex" $classes
if ($LASTEXITCODE -ne 0) { Write-Error "d8 failed" }
Copy-Item "$b\dex\classes.dex" "$b\stage\"

# ---- 5. pack, align, sign ----
Push-Location "$b\stage"
& "$($bt.FullName)\aapt.exe" add -0 so ..\base.apk classes.dex lib/arm64-v8a/libwavecraft.so | Out-Null
$rc = $LASTEXITCODE
Pop-Location
if ($rc -ne 0) { Write-Error "aapt add failed" }
& "$($bt.FullName)\zipalign.exe" -f -p 4 "$b\base.apk" "$b\aligned.apk"
if ($LASTEXITCODE -ne 0) { Write-Error "zipalign failed" }

$ks = "android\wavecraft-debug.keystore"
if (-not (Test-Path $ks)) {
    & keytool -genkeypair -keystore $ks -storepass android -keypass android -alias wavecraft `
        -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=WaveCraft Debug" | Out-Null
}
New-Item -ItemType Directory -Force "dist" | Out-Null
Remove-Item "dist\Klarum2.apk*" -ErrorAction SilentlyContinue
& "$($bt.FullName)\apksigner.bat" sign --v4-signing-enabled false --ks $ks --ks-pass pass:android --key-pass pass:android `
    --out "dist\Klarum2.apk" "$b\aligned.apk"
if ($LASTEXITCODE -ne 0) { Write-Error "apksigner failed" }
& "$($bt.FullName)\apksigner.bat" verify "dist\Klarum2.apk"
if ($LASTEXITCODE -ne 0) { Write-Error "APK signature check failed" }
Write-Host ""
Write-Host "APK ready: $here\dist\Klarum2.apk"
