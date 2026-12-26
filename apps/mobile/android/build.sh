#!/bin/bash
# Builds a locally debug-signed APK with an optimized native SSH library.
set -euo pipefail

cd "$(dirname "$0")/../../.."
android="$PWD/apps/mobile/android"
skip_ui=${TF_SKIP_UI:-0}
offline=
for arg in "$@"; do
    case "$arg" in
        --skip-ui) skip_ui=1 ;;
        --offline) offline=--offline ;;
        *) echo "Usage: $0 [--skip-ui] [--offline]" >&2; exit 2 ;;
    esac
done

: "${ANDROID_HOME:?Set ANDROID_HOME to the Android SDK with platform and build-tools 35}"
ndk="${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/27.2.12479018}"
case "$(uname -s)" in
    Darwin) host=darwin-x86_64 ;;
    Linux) host=linux-x86_64 ;;
    *) echo "Use a macOS or Linux build host." >&2; exit 1 ;;
esac
tools="$ndk/toolchains/llvm/prebuilt/$host/bin"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export CC_aarch64_linux_android="$tools/aarch64-linux-android30-clang"
export AR_aarch64_linux_android="$tools/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-z,common-page-size=16384"
if [[ ! -x "$CC_aarch64_linux_android" ]]; then
    echo "Set ANDROID_NDK_HOME to an installed Android NDK r27c or newer." >&2
    exit 1
fi

if [[ "$skip_ui" != 1 ]]; then
    (
        cd apps/mobile/ui
        if [[ ! -x node_modules/.bin/vite || package-lock.json -nt node_modules/.package-lock.json ]]; then
            npm ci $offline --ignore-scripts --no-audit --no-fund
        fi
        npm run build
    )
fi
for file in index.html mobile.js mobile.css; do
    if [[ ! -s "apps/mobile/dist/$file" ]]; then
        echo "Missing apps/mobile/dist/$file. Rebuild without --skip-ui." >&2
        exit 1
    fi
done

cargo build $offline --locked --release --target-dir target/mobile-android \
    --target aarch64-linux-android -p termferry-mobile
libs="$android/native-libs/arm64-v8a"
mkdir -p "$libs"
"$tools/llvm-strip" --strip-unneeded -o "$libs/libtermferry_mobile.so" \
    target/mobile-android/aarch64-linux-android/release/libtermferry_mobile.so

"${GRADLE:-gradle}" $offline --max-workers=2 -p "$android" :app:assembleDebug
apk="$android/app/build/outputs/apk/debug/app-debug.apk"
"$ANDROID_HOME/build-tools/35.0.0/zipalign" -c -P 16 4 "$apk"
echo "$apk"
