# Mu Mobile: signing the release APK

For maintainers. To build the app for yourself, see [README.md](README.md).

Without a stable signing key every CI build is signed with a throwaway debug key, so a new APK cannot
update the installed one: you would have to uninstall (and lose the pairing). Do the following once.

## 1. Create the keystore (once, keep the file safe)

Run in PowerShell (JDK `keytool` is installed with Android Studio / any JDK). Pick your own passwords:

    keytool -genkeypair -v -keystore mu-release.jks -alias mu -keyalg RSA -keysize 2048 -validity 10000

Remember the keystore password, the key password (you may press Enter to reuse the keystore password; then
use the same value for both secrets below) and the alias (`mu` above). Back up `mu-release.jks` somewhere
private (password manager / encrypted drive). If it is lost, installed phones cannot be updated. Never commit it.

## 2. Encode it as base64 (PowerShell)

    [Convert]::ToBase64String([IO.File]::ReadAllBytes("mu-release.jks")) | Set-Clipboard

(The base64 text is now on your clipboard; paste it into the secret in step 3.)

## 3. Add four repository secrets

GitHub repo -> Settings -> Secrets and variables -> Actions -> New repository secret:

| Secret name | Value |
|---|---|
| `MU_KEYSTORE_BASE64` | the base64 text from step 2 |
| `MU_KEYSTORE_PASSWORD` | keystore password |
| `MU_KEY_ALIAS` | the alias (`mu`) |
| `MU_KEY_PASSWORD` | key password |

## 4. Build

Actions -> "Build Mu Mobile Android APK" -> Run workflow (or push to `main`). The job summary says
"Signing with the repository release keystore" and prints the certificate SHA-256. If any secret is missing the
job still builds (branch / manual runs only) with the debug key, but the APK file and the artifact are named
`...-UNSIGNED-debugkey...`, and the job summary starts with "UNSIGNED BUILD ... DO NOT RELEASE". A run for a release tag
(`mobile-v*`) FAILS instead of falling back to the debug key. Only publish APKs without `UNSIGNED-debugkey` in the name.
CI also builds only `android-arm` and `android-arm64`, passes `--dart-define=MU_APP_VERSION=<pubspec version>`, and
checks the native library for 16 KB page alignment (Android 15+).

A release-signed APK cannot update a debug-signed one: uninstall that first. Later builds update in place. Android needs each new build to have a higher version code: CI sets it to the run number plus 100.
