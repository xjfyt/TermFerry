#!/bin/bash
# Compile for an Apple Silicon simulator (default) or produce an unsigned
# device .app. Set TF_SKIP_UI=1 to reuse an already built mobile UI.
set -euo pipefail

cd "$(dirname "$0")/../../.."
ios="$PWD/apps/mobile/ios"
case "${1:-simulator}" in
    simulator) sdk=iphonesimulator; target=aarch64-apple-ios-sim; destination="generic/platform=iOS Simulator"; signing=YES ;;
    device) sdk=iphoneos; target=aarch64-apple-ios; destination="generic/platform=iOS"; signing=NO ;;
    *) echo "Usage: $0 [simulator|device]" >&2; exit 2 ;;
esac

if [[ "${TF_SKIP_UI:-0}" != 1 ]]; then
    (
        cd apps/mobile/ui
        if [[ ! -x node_modules/.bin/vite || package-lock.json -nt node_modules/.package-lock.json ]]; then
            npm ci --ignore-scripts --no-audit --no-fund
        fi
        npm run build
    )
fi
for file in index.html mobile.js mobile.css; do
    if [[ ! -s "apps/mobile/dist/$file" ]]; then
        echo "Missing apps/mobile/dist/$file. Run without TF_SKIP_UI to rebuild." >&2
        exit 1
    fi
done

# Keep both SDK builds under target/ so Xcode can link the same library later.
export IPHONEOS_DEPLOYMENT_TARGET=16.0
jobs=${CARGO_BUILD_JOBS:-2}
cargo build --locked --jobs "$jobs" --target-dir target -p termferry-mobile --target "$target"
cp assets/TermFerry.png "$ios/Assets.xcassets/AppIcon.appiconset/"
xcodebuild -quiet -jobs "$jobs" -project "$ios/TermFerry.xcodeproj" -scheme TermFerry \
    -configuration Debug -destination "$destination" -derivedDataPath "$ios/.build" \
    CODE_SIGNING_ALLOWED="$signing" build
app="$ios/.build/Build/Products/Debug-$sdk/TermFerry.app"
test -s "$app/TermFerry" && test -s "$app/dist/index.html" || exit 1
plutil -lint "$app/Info.plist"
if otool -L "$app/TermFerry" | grep -F 'libtermferry_mobile.dylib'; then
    echo "Expected a statically linked Rust library" >&2
    exit 1
fi
echo "$app"
