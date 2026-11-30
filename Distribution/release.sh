#!/bin/bash
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo_root"

release_dir="$repo_root/.build/release"
version_pattern='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

if [[ $# -eq 2 && "$1" == --sign-update ]]; then
    version="$2"
    if [[ ! "$version" =~ $version_pattern ]]; then
        echo "Expected an app version in X.Y.Z format." >&2
        exit 1
    fi
    : "${SPARKLE_ED25519_PRIVATE_KEY:?Set the Sparkle signing key for this release.}"
    sparkle_tools="$release_dir/xcode/SourcePackages/artifacts/sparkle/Sparkle/bin"
    package="Tekmor-$version-arm64.dmg"
    download_prefix="https://github.com/${GITHUB_REPOSITORY:-UE-DND/Tekmor}/releases/download/v$version/"
    # Only this release's finalized DMG belongs in the new feed.
    cp "$release_dir/$package" "$work/$package"
    cd "$work"
    with_update_key() {
        printf '%s\n' "$SPARKLE_ED25519_PRIVATE_KEY" | "$@"
    }
    with_update_key "$sparkle_tools/generate_appcast" --ed-key-file - --maximum-deltas 0 \
        --download-url-prefix "$download_prefix" -o appcast.xml "$work"
    enclosure='/rss/channel/item/enclosure'
    test "$(xmllint --xpath "count($enclosure)" appcast.xml)" = 1
    test "$(xmllint --xpath "string(/rss/channel/item/*[local-name()='version'])" appcast.xml)" = "$version"
    test "$(xmllint --xpath "string($enclosure/@url)" appcast.xml)" = "$download_prefix$package"
    test "$(xmllint --xpath "string($enclosure/@length)" appcast.xml)" = "$(stat -f '%z' "$package")"
    signature="$(xmllint --xpath "string($enclosure/@*[local-name()='edSignature'])" appcast.xml)"
    if [[ -z "$signature" ]]; then
        echo 'The DMG is missing an EdDSA signature. Check that the signing key matches SUPublicEDKey.' >&2
        exit 1
    fi
    with_update_key "$sparkle_tools/sign_update" --ed-key-file - --verify "$package" "$signature"
    with_update_key "$sparkle_tools/sign_update" --ed-key-file - --verify appcast.xml
    shasum -a 256 "$package" appcast.xml > SHA256SUMS.txt
    mv appcast.xml SHA256SUMS.txt "$release_dir/"
    exit 0
fi

signing_allowed=YES
expected_version=
if [[ $# -eq 2 && "$1" == --ad-hoc ]]; then
    expected_version="$2"
    if [[ ! "$expected_version" =~ $version_pattern ]]; then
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
    echo "Usage: $0 [--ad-hoc X.Y.Z | --sign-update X.Y.Z]" >&2
    exit 1
fi

mkdir -p "$release_dir"

mkdir "$work/disk"
xcodebuild -project Tekmor.xcodeproj -scheme Tekmor -configuration Release \
    -destination 'platform=macOS,arch=arm64' -derivedDataPath "$release_dir/xcode" \
    -disableAutomaticPackageResolution -skipPackagePluginValidation \
    ARCHS=arm64 CODE_SIGNING_ALLOWED="$signing_allowed" build
app="$work/disk/Tekmor.app"
ditto "$release_dir/xcode/Build/Products/Release/Tekmor.app" "$app"
version="$(plutil -extract CFBundleShortVersionString raw -o - "$app/Contents/Info.plist")"
if [[ ! "$version" =~ $version_pattern ]]; then
    echo "The app version must be in X.Y.Z format." >&2
    exit 1
fi
build_version="$(plutil -extract CFBundleVersion raw -o - "$app/Contents/Info.plist")"
if [[ "$build_version" != "$version" ]]; then
    echo "The build version $build_version differs from the app version $version." >&2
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
    framework="$app/Contents/Frameworks/Sparkle.framework"
    helpers="$framework/Versions/Current"
    sign=(codesign --force --options runtime --timestamp --sign "$TEKMOR_SIGN_IDENTITY")
    "${sign[@]}" "$helpers/XPCServices/Installer.xpc"
    "${sign[@]}" --preserve-metadata=entitlements "$helpers/XPCServices/Downloader.xpc"
    "${sign[@]}" "$helpers/Autoupdate" "$helpers/Updater.app"
    "${sign[@]}" "$framework"
    "${sign[@]}" "$app"
fi
codesign --verify --deep --strict --verbose=2 "$app"

ln -s /Applications "$work/disk/Applications"
package="Tekmor-$version-arm64.dmg"
dmg="$work/$package"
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
    cd "$work"
    shasum -a 256 "$package" > SHA256SUMS.txt
)
# Rebuilding a DMG invalidates any feed signed for the previous candidate.
rm -f "$release_dir/appcast.xml"
mv "$dmg" "$work/SHA256SUMS.txt" "$release_dir/"
printf 'Release candidate: %s\n' "$release_dir"
