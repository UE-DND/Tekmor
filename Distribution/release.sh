#!/bin/bash
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo_root"

signing_allowed=YES
expected_version=
if [[ $# -eq 2 && "$1" == --ad-hoc ]]; then
    expected_version="$2"
    if [[ ! "$expected_version" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
        echo "Expected an app version in X.Y.Z format." >&2
        exit 1
    fi
elif [[ $# -eq 0 ]]; then
    : "${TEKMOR_SIGN_IDENTITY:?Set the Developer ID Application signing identity.}"
    : "${TEKMOR_NOTARY_PROFILE:?Set the notarytool keychain profile.}"
    if [[ "$TEKMOR_SIGN_IDENTITY" != "Developer ID Application:"* ]]; then
        echo "A Developer ID Application identity is required." >&2
        exit 1
    fi
    signing_allowed=NO
else
    echo "Usage: $0 [--ad-hoc X.Y.Z]" >&2
    exit 1
fi

release_dir="$repo_root/.build/release"
mkdir -p "$release_dir"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir "$work/disk"
xcodebuild -project Tekmor.xcodeproj -scheme Tekmor -configuration Release \
    -destination 'platform=macOS,arch=arm64' -derivedDataPath "$release_dir/xcode" \
    -disableAutomaticPackageResolution -skipPackagePluginValidation \
    ARCHS=arm64 CODE_SIGNING_ALLOWED="$signing_allowed" build
app="$work/disk/Tekmor.app"
ditto "$release_dir/xcode/Build/Products/Release/Tekmor.app" "$app"
version="$(plutil -extract CFBundleShortVersionString raw -o - "$app/Contents/Info.plist")"
if [[ ! "$version" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
    echo "The app version must be in X.Y.Z format." >&2
    exit 1
fi
if [[ -n "$expected_version" && "$version" != "$expected_version" ]]; then
    echo "The tag version $expected_version differs from the app version $version." >&2
    exit 1
fi
test "$(lipo -archs "$app/Contents/MacOS/Tekmor")" = arm64
if [[ "$signing_allowed" == YES ]]; then
    signature="$(codesign -dvv "$app" 2>&1)"
    grep -Fx 'Signature=adhoc' <<< "$signature"
else
    codesign --force --options runtime --timestamp --sign "$TEKMOR_SIGN_IDENTITY" "$app"
fi
codesign --verify --deep --strict --verbose=2 "$app"

ln -s /Applications "$work/disk/Applications"
package="Tekmor-$version-arm64.dmg"
dmg="$release_dir/$package"
hdiutil create -ov -volname Tekmor -srcfolder "$work/disk" -format UDZO "$dmg"
hdiutil verify "$dmg"
if [[ "$signing_allowed" == NO ]]; then
    notary=(--keychain-profile "$TEKMOR_NOTARY_PROFILE")
    if [[ -n "${TEKMOR_NOTARY_KEYCHAIN:-}" ]]; then
        notary+=(--keychain "$TEKMOR_NOTARY_KEYCHAIN")
    fi
    codesign --force --timestamp --sign "$TEKMOR_SIGN_IDENTITY" "$dmg"
    xcrun notarytool submit "$dmg" "${notary[@]}" --wait --output-format json > "$release_dir/dmg-notarization.json"
    python3 -c 'import json,sys; assert json.load(open(sys.argv[1]))["status"] == "Accepted"' "$release_dir/dmg-notarization.json"
    xcrun stapler staple "$dmg"
    xcrun stapler validate "$dmg"
fi
(
    cd "$release_dir"
    shasum -a 256 "$package" > SHA256SUMS.txt
)
printf 'Release candidate: %s\n' "$release_dir"
