#!/bin/bash
# Compile for an Apple Silicon simulator (default) or produce an unsigned
# device .app. Use 'device --release' for a production build and ZIP.
# Set TF_SKIP_UI=1 to reuse an already built mobile UI.
set -euo pipefail

cd "$(dirname "$0")/../../.."
ios="$PWD/apps/mobile/ios"
usage() { echo "Usage: $0 [simulator|device [--release]]" >&2; exit 2; }
case "${1:-simulator}" in
    simulator) sdk=iphonesimulator; target=aarch64-apple-ios-sim; destination="generic/platform=iOS Simulator"; signing=YES ;;
    device) sdk=iphoneos; target=aarch64-apple-ios; destination="generic/platform=iOS"; signing=NO ;;
    *) usage ;;
esac
configuration=Debug
profile=dev
if [[ "$#" -gt 1 ]]; then
    [[ "$#" -eq 2 && "$sdk" == iphoneos && "$2" == --release ]] || usage
    configuration=Release
    profile=release
fi

# Keep Xcode and Android in sync with the version inherited from Cargo.
package=$(cargo pkgid --locked -p termferry-mobile)
version=${package##*@}
if [[ ! "$version" =~ ^([0-9]{1,4})\.([0-9]{1,3})\.([0-9]{1,3})$ ]]; then
    echo "Expected a numeric mobile version, got $version" >&2
    exit 1
fi
build=$((BASH_REMATCH[1] * 1000000 + BASH_REMATCH[2] * 1000 + BASH_REMATCH[3]))
if (( build < 1 || build > 2100000000 )); then
    echo "Version $version is outside the supported build number range." >&2
    exit 1
fi
mkdir -p "$ios/.build"
printf 'MARKETING_VERSION = %s\nCURRENT_PROJECT_VERSION = %s\n' \
    "$version" "$build" > "$ios/.build/Version.xcconfig"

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
cargo build --locked --jobs "$jobs" --profile "$profile" --target-dir target -p termferry-mobile --target "$target"
cp assets/TermFerry.png "$ios/Assets.xcassets/AppIcon.appiconset/"
xcodebuild -quiet -jobs "$jobs" -project "$ios/TermFerry.xcodeproj" -scheme TermFerry \
    -configuration "$configuration" -destination "$destination" -derivedDataPath "$ios/.build" \
    CODE_SIGNING_ALLOWED="$signing" build
app="$ios/.build/Build/Products/$configuration-$sdk/TermFerry.app"
plist="$app/Info.plist"
plutil -lint "$plist"
if [[ "$(plutil -extract CFBundleIdentifier raw "$plist")" != io.termferry.mobile ||
      "$(plutil -extract CFBundleShortVersionString raw "$plist")" != "$version" ||
      "$(plutil -extract CFBundleVersion raw "$plist")" != "$build" ||
      "$(plutil -extract DTPlatformName raw "$plist")" != "$sdk" ||
      "$(xcrun lipo -archs "$app/TermFerry")" != arm64 ]]; then
    echo "Unexpected app identifier, version or target." >&2
    exit 1
fi
for file in index.html mobile.js mobile.css; do
    cmp "apps/mobile/dist/$file" "$app/dist/$file"
done
libraries=$(xcrun otool -L "$app/TermFerry")
if grep -Fq 'libtermferry_mobile.dylib' <<<"$libraries"; then
    echo "Expected a statically linked Rust library" >&2
    exit 1
fi
echo "$app"

if [[ "$configuration" == Release ]]; then
    commands=$(xcrun otool -l "$app/TermFerry")
    if [[ -e "$app/_CodeSignature" || -e "$app/embedded.mobileprovision" ]] ||
            grep -Fq LC_CODE_SIGNATURE <<<"$commands"; then
        echo "Expected an unsigned device build." >&2
        exit 1
    fi
    mkdir -p dist/mobile/ios
    cd dist/mobile/ios
    archive="TermFerry-$version-ios-arm64-unsigned.app.zip"
    ditto -c -k --norsrc --noextattr --keepParent "$app" "$archive"
    unzip -tq "$archive"
    shasum -a 256 "$archive" > SHA256SUMS
    shasum -a 256 -c SHA256SUMS
    echo "$PWD/$archive"
fi
