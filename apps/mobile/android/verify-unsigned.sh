#!/bin/bash
# Print the verified version for packaging. Leave signing to a separate host.
set -euo pipefail
: "${ANDROID_HOME:?Set ANDROID_HOME to the Android SDK with build-tools 35.0.0}"
tools="$ANDROID_HOME/build-tools/35.0.0"
apk=${1:?Pass the unsigned TermFerry APK}
"$tools/zipalign" -c -P 16 4 "$apk"
info=$("$tools/aapt2" dump badging "$apk")
version=$(sed -n "s/^package: name='io\.termferry\.mobile' versionCode='[0-9]*' versionName='\([0-9.]*\)'.*/\1/p" <<<"$info")
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] ||
        ! grep -Fxq "native-code: 'arm64-v8a'" <<<"$info" ||
        grep -q '^application-debuggable' <<<"$info"; then
    echo "Unexpected application ID, version, native ABI or debug flags." >&2
    exit 1
fi
manifest=$("$tools/aapt2" dump xmltree --file AndroidManifest.xml "$apk")
if grep -Eq 'android:(debuggable|testOnly)\(' <<<"$manifest"; then
    echo "The release manifest must omit debuggable and testOnly." >&2
    exit 1
fi
# Verify the specific unsigned output from AGP. A failed Java launch or
# corrupt signature must not be treated as proof that a package is unsigned.
if report=$("$tools/apksigner" verify "$apk" 2>&1) ||
        ! grep -Fxq 'ERROR: Missing META-INF/MANIFEST.MF' <<<"$report"; then
    echo "Expected an unsigned Gradle APK." >&2
    exit 1
fi
unzip -tq "$apk" lib/arm64-v8a/libtermferry_mobile.so >/dev/null
echo "$version"
