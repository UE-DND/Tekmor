#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VERSION="${1:-0.5.2}"
OUT_DIR="${2:-${ROOT_DIR}/dist}"
TARGET="aarch64-apple-darwin"

cd "${ROOT_DIR}"

cargo build --locked --release -p ochetos-app -p ochetos-cli --target "${TARGET}"

BIN_PATH="${ROOT_DIR}/target/${TARGET}/release/ochetos-app"
CLI_PATH="${ROOT_DIR}/target/${TARGET}/release/ochetos"
if [[ ! -f "${BIN_PATH}" ]]; then
  echo "error: missing release binary at ${BIN_PATH}" >&2
  exit 1
fi
if [[ ! -f "${CLI_PATH}" ]]; then
  echo "error: missing release CLI binary at ${CLI_PATH}" >&2
  exit 1
fi

STAGE_DIR="${OUT_DIR}/macos-stage"
APP_BUNDLE="${STAGE_DIR}/Ochetos.app"
rm -rf "${STAGE_DIR}"
mkdir -p "${APP_BUNDLE}/Contents/MacOS" "${APP_BUNDLE}/Contents/Resources/skills/ochetos/references" "${APP_BUNDLE}/Contents/Resources/en.lproj" "${APP_BUNDLE}/Contents/Resources/zh-Hans.lproj" "${OUT_DIR}"

cp "${BIN_PATH}" "${APP_BUNDLE}/Contents/MacOS/OchetosApp"
cp "${CLI_PATH}" "${APP_BUNDLE}/Contents/MacOS/ochetos"
chmod +x "${APP_BUNDLE}/Contents/MacOS/OchetosApp" "${APP_BUNDLE}/Contents/MacOS/ochetos"
cp "${ROOT_DIR}/assets/icons/ochetos.icns" "${APP_BUNDLE}/Contents/Resources/ochetos.icns"
cp "${ROOT_DIR}/skills/ochetos/SKILL.md" "${APP_BUNDLE}/Contents/Resources/skills/ochetos/SKILL.md"
cp "${ROOT_DIR}/skills/ochetos/references/cli-contract.md" "${APP_BUNDLE}/Contents/Resources/skills/ochetos/references/cli-contract.md"

cat > "${APP_BUNDLE}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleAllowMixedLocalizations</key>
  <true/>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleLocalizations</key>
  <array>
    <string>en</string>
    <string>zh-Hans</string>
  </array>
  <key>CFBundleExecutable</key>
  <string>OchetosApp</string>
  <key>CFBundleIconFile</key>
  <string>ochetos</string>
  <key>CFBundleIdentifier</key>
  <string>com.ochetos.Ochetos</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Ochetos</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>15.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key>
      <string>STM32 Firmware Image</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array>
        <string>elf</string>
        <string>hex</string>
        <string>bin</string>
      </array>
    </dict>
  </array>
</dict>
</plist>
EOF

# Case-insensitive volumes can silently overwrite the GUI with the CLI.
EXECUTABLE="$(plutil -extract CFBundleExecutable raw "${APP_BUNDLE}/Contents/Info.plist")"
cmp "${BIN_PATH}" "${APP_BUNDLE}/Contents/MacOS/${EXECUTABLE}"
cmp "${CLI_PATH}" "${APP_BUNDLE}/Contents/MacOS/ochetos"
cmp "${ROOT_DIR}/skills/ochetos/SKILL.md" "${APP_BUNDLE}/Contents/Resources/skills/ochetos/SKILL.md"
cmp "${ROOT_DIR}/skills/ochetos/references/cli-contract.md" "${APP_BUNDLE}/Contents/Resources/skills/ochetos/references/cli-contract.md"

if [[ -n "${CODESIGN_IDENTITY:-}" ]]; then
  # Sign inside-out without --deep or GUI entitlements on the headless CLI binary.
  codesign --force --options runtime --timestamp --sign "${CODESIGN_IDENTITY}" "${APP_BUNDLE}/Contents/MacOS/ochetos"
  codesign --force --options runtime --timestamp --sign "${CODESIGN_IDENTITY}" "${APP_BUNDLE}"
else
  codesign --force --sign - "${APP_BUNDLE}/Contents/MacOS/ochetos"
  codesign --force --sign - "${APP_BUNDLE}"
fi
codesign --verify --strict "${APP_BUNDLE}/Contents/MacOS/ochetos"
codesign --verify --strict "${APP_BUNDLE}"

DMG_PATH="${OUT_DIR}/Ochetos-${VERSION}-macos-arm64.dmg"
rm -f "${DMG_PATH}"
ln -s /Applications "${STAGE_DIR}/Applications"
hdiutil create -volname "Ochetos" -srcfolder "${STAGE_DIR}" -ov -format UDZO "${DMG_PATH}"

if [[ -n "${CODESIGN_IDENTITY:-}" ]]; then
  codesign --force --timestamp --sign "${CODESIGN_IDENTITY}" "${DMG_PATH}"
  if [[ -n "${NOTARY_PROFILE:-}" ]]; then
    xcrun notarytool submit "${DMG_PATH}" --keychain-profile "${NOTARY_PROFILE}" --wait
    xcrun stapler staple "${DMG_PATH}"
  fi
fi

shasum -a 256 "${DMG_PATH}" | tee "${DMG_PATH}.sha256"
echo "Packaged macOS DMG: ${DMG_PATH}"
