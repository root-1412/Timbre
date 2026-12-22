# Building the Android app

The Android app is a native **Kotlin + Jetpack Compose** shell. It shares the
model catalog JSON with the desktop app and implements the same model-manager
flow: hardware probe → recommendation → open install page → SAF import →
SHA-256 verify → installed list.

## Toolchain

- **JDK 21** (`mise use java@21`)
- **Android SDK** at `~/Android/Sdk`
  - Build tools 35.0.0
  - Platform 35
  - Emulator + a system image
- Gradle 8.9 via the wrapper

`local.properties` must point at the SDK:

```properties
sdk.dir=/home/<user>/Android/Sdk
```

## Install the SDK

```bash
export ANDROID_HOME="$HOME/Android/Sdk"
export PATH="$ANDROID_HOME/cmdline-tools/latest/bin:$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$PATH"

yes | sdkmanager --licenses
sdkmanager \
  "platform-tools" \
  "platforms;android-35" \
  "build-tools;35.0.0" \
  "emulator" \
  "system-images;android-35;google_apis;x86_64"

echo no | avdmanager create avd \
  -n timbre \
  -k "system-images;android-35;google_apis;x86_64" \
  -d pixel_6
```

## Build

```bash
cd apps/android
./gradlew :app:assembleDebug
```

Output:

```
apps/android/app/build/outputs/apk/debug/app-debug.apk
```

## Run on the emulator

```bash
emulator -avd timbre -gpu swiftshader_indirect -no-snapshot &
adb wait-for-device
adb install -r apps/android/app/build/outputs/apk/debug/app-debug.apk
adb shell am start -n com.timbre.app/.MainActivity
```

For a headless test environment, add `-no-window`; screenshots come from:

```bash
adb exec-out screencap -p > /tmp/timbre.png
```

## Permissions

- The app does not declare `INTERNET`; it makes no network requests.
- Model downloads happen in the browser; model files are imported through the
  Storage Access Framework, so no storage permission is needed.
- The app does not request `READ_MEDIA_AUDIO` or broad storage access.

## What is implemented

- Device panel: RAM, CPU/SoC, ABI, free disk, low-RAM flag.
- Model catalog parsed from the shared repository `assets/catalog/models.json`.
- Recommendation ranking for each task.
- Open install page in the browser.
- Import a model file (single-file models) or a folder (multi-file models).
- SHA-256 verification before copying into app-private storage.
- Installed model list and removal.

## Next

- Wire the Rust separation engine through a JNI bridge (`timbre-engine`).
- Foreground service + progress notification for long separations.
- Audio playback and the Stem Mixer.
- In-app APK update flow.
