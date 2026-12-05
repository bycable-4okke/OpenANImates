# Android ARM64

The Android module packages the same Rust scene and interaction state machine as the desktop host. The launcher opens a foreground NativeActivity using OpenGL ES 3. The manifest requests Internet access for the configurable HTTP(S) chat provider. The mobile adapter list offers HTTP(S). External programs are a desktop feature.

## Build a local debug APK

Use a Linux or macOS host, Python 3, a working JDK with `keytool`, Android SDK Platform 35, Build Tools 35.0.0 and NDK r27c (27.2.12479018). The workspace lockfile pins Rust dependency versions. The toolchain used for the host build was Rust 1.95.0. Install the matching Android standard library and point the build at your SDK.

```sh
rustup target add aarch64-linux-android
export ANDROID_HOME=/path/to/android-sdk
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.2.12479018"
sh android/package.sh
```

The script builds `libopenanimates_android.so` against API 26, compiles the manifest, stores the ARM64 library uncompressed, aligns the APK and verifies its debug signature. The output defaults to `target/android/OpenANImates-debug.apk`. Each build directory keeps its local debug keystore for subsequent updates. A generated debug key identifies only local builds. The output targets API 35 and requires Android 8.0 or later, ARM64 and OpenGL ES 3.

To install a built package on a user-selected device, use `adb -s SERIAL install -r target/android/OpenANImates-debug.apk`. Building the package does not install or start it. For a headless compiler check of just the platform-independent state machine:

```sh
cargo build --locked --no-default-features --lib --target aarch64-linux-android
```

The pure core uses no external crates. On a separate machine with an older compiler, it can also be compiled directly, independently of Cargo's lockfile format:

```sh
rustc --edition 2021 --crate-name openanimates --crate-type rlib src/lib.rs -o /tmp/libopenanimates.rlib
```

## Device acceptance

1. Open **Меню** or hold the background or torso still for 550 ms. Select **Наряд → Кимоно**, then select the base costume to keep the bun.
2. Select **Поза → Спиной**, then return to **Обычная**. Pinch with two fingers to adjust scale.
3. Press a hand, stay still, slowly reverse horizontal direction, then release. Long-held hand and head interactions take precedence over the background menu gesture.
4. In **Настройки**, choose the dialogue model and the HTTP(S) endpoint. Loopback means the Android device itself. Open **Диалог** to send or cancel a message.

Touch dispatch, graphics, application lifecycle and keyboard entry require device or emulator verification. The package has a foreground activity. Display over other applications would require a separate Android overlay implementation.
