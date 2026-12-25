# mu for Android

A Flutter app that follows and steers mu from your phone. `mu_mobile/` is the app, `mu_remote_ffi/` is the Rust library for its encrypted link to the PC, and [PROTOCOL.md](PROTOCOL.md) describes what they say to each other.

## Get an APK without installing anything

Fork the repository, open **Actions**, choose **Build Mu Mobile Android APK** and press **Run workflow**. When it finishes, the APK is under *Artifacts*. It is signed with a throwaway key, so its name says `UNSIGNED-debugkey`, and it can't update a copy of mu installed from a release: uninstall that first and pair again.

## Build it yourself

The `android/` folder is not in the repository; Flutter makes it and a script adjusts it. You need Flutter 3.50.3, Java 21, the Android SDK with an NDK, Python 3 with Pillow, Rust and `cargo-ndk`. The [workflow](../.github/workflows/android-apk.yml) runs these steps on Linux and is the reference if something differs:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi
cargo install cargo-ndk

cd mobile/mu_mobile
flutter create --platforms=android --org dev.mu --project-name mu_mobile .
git checkout -- pubspec.yaml analysis_options.yaml lib test
rm -f test/widget_test.dart
mkdir -p android/app/src/main/jniLibs

cd ../mu_remote_ffi
RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" \
  cargo ndk -t arm64-v8a -t armeabi-v7a -o ../mu_mobile/android/app/src/main/jniLibs build --release --locked

cd ../mu_mobile
python3 ../ci/patch_android.py
flutter pub get
flutter build apk --release --target-platform android-arm,android-arm64
```

The APK is then in `build/app/outputs/flutter-apk/`.

## Tests

```bash
cd mobile/mu_mobile && flutter analyze --no-fatal-infos && flutter test --exclude-tags golden
cd ../mu_remote_ffi && cargo test --locked
```
