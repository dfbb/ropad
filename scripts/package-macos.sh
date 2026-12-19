#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="$PATH:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin"
TARGET_DIR="${CARGO_TARGET_DIR:-${ROOT_DIR}/target-macos}"
DIST_DIR="${ROOT_DIR}/dist/macos"
APP_BUNDLE="${DIST_DIR}/Ropad.app"
VERSION="$(awk -F '"' '/^version =/{print $2; exit}' "${ROOT_DIR}/Cargo.toml")"

ARCH="$(uname -m)"
if [[ "${ARCH}" == "arm64" ]]; then
  ARCH="aarch64"
fi
RUST_TRIPLE="${ARCH}-apple-darwin"

echo "Building Ropad release binary (${RUST_TRIPLE})..."
(
  cd "${ROOT_DIR}"
  CARGO_TARGET_DIR="${TARGET_DIR}" cargo build --release
)

BIN_PATH="${TARGET_DIR}/release/ropad"
BIN_SIZE_BYTES="$(stat -f%z "${BIN_PATH}")"
BIN_SIZE_MB="$(awk "BEGIN {printf \"%.2f\", ${BIN_SIZE_BYTES} / 1048576}")"
echo "Release binary: ${BIN_PATH} (${BIN_SIZE_MB} MB)"
otool -L "${BIN_PATH}"

rm -rf "${APP_BUNDLE}"
mkdir -p "${APP_BUNDLE}/Contents/MacOS" "${APP_BUNDLE}/Contents/Resources"
cp "${BIN_PATH}" "${APP_BUNDLE}/Contents/MacOS/ropad"
chmod +x "${APP_BUNDLE}/Contents/MacOS/ropad"

ICON_TMP_DIR="$(mktemp -d)"
trap 'rm -rf "${ICON_TMP_DIR}"' EXIT
ICONSET_DIR="${ICON_TMP_DIR}/Ropad.iconset"
"${BIN_PATH}" --dump-iconset "${ICONSET_DIR}"
iconutil -c icns "${ICONSET_DIR}" -o "${APP_BUNDLE}/Contents/Resources/Ropad.icns"

cat > "${APP_BUNDLE}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>Ropad</string>
  <key>CFBundleDisplayName</key>
  <string>Ropad</string>
  <key>CFBundleIdentifier</key>
  <string>app.ropad.notepad</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleExecutable</key>
  <string>ropad</string>
  <key>CFBundleIconFile</key>
  <string>Ropad</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

SIGN_IDENTITY="${ROPAD_CODESIGN_IDENTITY:-${DORAT_CODESIGN_IDENTITY:--}}"
SIGN_MODE="custom-identity"
if [[ "${SIGN_IDENTITY}" == "-" ]]; then
  SIGN_MODE="ad-hoc"
fi
codesign --force --deep --sign "${SIGN_IDENTITY}" "${APP_BUNDLE}"

ZIP_PATH="${DIST_DIR}/Ropad-macos-${ARCH}.zip"
rm -f "${ZIP_PATH}"
ditto -c -k --norsrc --keepParent "${APP_BUNDLE}" "${ZIP_PATH}"
ZIP_SIZE_BYTES="$(stat -f%z "${ZIP_PATH}")"
ZIP_SIZE_MB="$(awk "BEGIN {printf \"%.2f\", ${ZIP_SIZE_BYTES} / 1048576}")"
echo "Packaged ${APP_BUNDLE} and ${ZIP_PATH} (${ZIP_SIZE_MB} MB, signing: ${SIGN_MODE})."
