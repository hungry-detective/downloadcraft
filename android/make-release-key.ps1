# Makes the Android release key once and gives it to GitHub, so every
# release's APK is signed with the same key (phones then update it in
# place). Run it yourself in a terminal: keytool and gh ask for the
# password, and nobody else ever sees it.
#   powershell -ExecutionPolicy Bypass -File android\make-release-key.ps1
# Keep the .jks file and its password safe (a password manager and a backup):
# a lost key means users must uninstall to get the next version.
$ErrorActionPreference = "Stop"
$repo = "hungry-detective/downloadcraft"
$jks = Join-Path $env:USERPROFILE "downloadcraft-release.jks"
if (Test-Path $jks) { throw "$jks already exists: keep using it." }
$keytool = Get-Command keytool -ErrorAction SilentlyContinue
if (-not $keytool) {
    $studio = "C:\Program Files\Android\Android Studio\jbr\bin\keytool.exe"
    if (Test-Path $studio) { $keytool = $studio } else { throw "keytool not found (it comes with Java 17 / Android Studio)" }
}
Write-Host "Choose a keystore password (keytool asks twice)."
& $keytool -genkeypair -keystore $jks -alias downloadcraft -keyalg RSA -keysize 4096 -validity 36500 -dname "CN=Download Craft"
if ($LASTEXITCODE) { throw "keytool failed" }
[Convert]::ToBase64String([IO.File]::ReadAllBytes($jks)) | gh secret set ANDROID_KEYSTORE_BASE64 --repo $repo
gh secret set ANDROID_KEY_ALIAS --repo $repo --body downloadcraft
Write-Host "Now type the same keystore password once more, for GitHub:"
gh secret set ANDROID_KEYSTORE_PASSWORD --repo $repo
Write-Host "Done. Key saved at $jks. Back it up."
