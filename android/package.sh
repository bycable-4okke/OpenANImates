#!/bin/sh
set -eu

# Build and sign a local debug APK for ARM64 without running the app.
cd "$(dirname "$0")/.."
: "${ANDROID_HOME:?Set ANDROID_HOME to the Android SDK}"
: "${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME to the Android NDK}"
sdk_tools="$ANDROID_HOME/build-tools/${ANDROID_BUILD_TOOLS_VERSION:-35.0.0}"
platform="$ANDROID_HOME/platforms/android-35/android.jar"
case "$(uname -s)" in
    Linux) host=linux-x86_64 ;;
    Darwin) host=darwin-x86_64 ;;
    *) echo "Use a Linux or macOS build host." >&2; exit 1 ;;
esac
llvm="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$host/bin"
cc="$llvm/aarch64-linux-android26-clang"
for path in "$platform" "$cc" "$sdk_tools/aapt2" "$sdk_tools/zipalign" "$sdk_tools/apksigner"; do
    [ -e "$path" ] || { echo "Missing Android tool or platform: $path" >&2; exit 1; }
done
export CC_aarch64_linux_android="$cc"
export AR_aarch64_linux_android="$llvm/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$cc"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --locked -p openanimates-android --target aarch64-linux-android
out="$CARGO_TARGET_DIR/android"
mkdir -p "$out"
out=$(cd "$out" && pwd)
stage=$(mktemp -d "$out/package.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/lib/arm64-v8a"
"$llvm/llvm-strip" -o "$stage/lib/arm64-v8a/libopenanimates_android.so" \
    "$CARGO_TARGET_DIR/aarch64-linux-android/debug/libopenanimates_android.so"
"$sdk_tools/aapt2" link -I "$platform" --manifest android/AndroidManifest.xml --debug-mode -o "$stage/base.apk"
(cd "$stage" && python3 -c 'from zipfile import ZipFile, ZIP_STORED
with ZipFile("base.apk", "a", ZIP_STORED) as apk:
    apk.write("lib/arm64-v8a/libopenanimates_android.so")')
"$sdk_tools/zipalign" -P 16 -f 4 "$stage/base.apk" "$stage/aligned.apk"
key="$out/debug.keystore"
if [ ! -f "$key" ]; then
    keytool -genkeypair -keystore "$key" -storepass android -keypass android \
        -alias androiddebugkey -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug"
fi
"$sdk_tools/apksigner" sign --ks "$key" --ks-pass pass:android --key-pass pass:android \
    --ks-key-alias androiddebugkey --out "$stage/OpenANImates-debug.apk" "$stage/aligned.apk"
"$sdk_tools/apksigner" verify "$stage/OpenANImates-debug.apk"
mv "$stage/OpenANImates-debug.apk" "$out/OpenANImates-debug.apk"
echo "$out/OpenANImates-debug.apk"
