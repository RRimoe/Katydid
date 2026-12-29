#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

ARCH="${ARCH:-$(uname -m)}"
swift build -c release --arch "$ARCH" --product Katydid
swift build -c release --product KatydidIcon
BIN=$(swift build -c release --arch "$ARCH" --show-bin-path)
HOST_BIN=$(swift build -c release --show-bin-path)

APP=build/Katydid.app
ICONSET=build/AppIcon.iconset
rm -rf "$APP" "$ICONSET" build/Katydid.app build/LiveSubs.app
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp "$BIN/Katydid" "$APP/Contents/MacOS/Katydid"
cp Resources/Info.plist "$APP/Contents/Info.plist"
cp Resources/sample/sample.m4a "$APP/Contents/Resources/"
cp -R Resources/models/SpeakerEmbedding.mlpackage "$APP/Contents/Resources/"
if command -v cargo >/dev/null 2>&1 && [ -f sidecar/Cargo.toml ]; then
  RUST_TARGET=aarch64-apple-darwin; [[ "$ARCH" == x86_64 ]] && RUST_TARGET=x86_64-apple-darwin
  if [[ "$ARCH" == "$(uname -m)" ]]; then
    cargo build --release --manifest-path sidecar/Cargo.toml && cp sidecar/target/release/katydid-sidecar "$APP/Contents/Resources/katydid-sidecar" || true
  else
    { ! command -v rustup >/dev/null 2>&1 || rustup target add "$RUST_TARGET"; } \
      && cargo build --release --target "$RUST_TARGET" --manifest-path sidecar/Cargo.toml \
      && cp "sidecar/target/$RUST_TARGET/release/katydid-sidecar" "$APP/Contents/Resources/katydid-sidecar" || true
  fi
fi
cp -R Resources/*.lproj "$APP/Contents/Resources/"
cp -R Resources/zh-Hans.lproj "$APP/Contents/Resources/zh-Hant.lproj"

PLIST="$APP/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $(tr -d '[:space:]' < VERSION)" "$PLIST"
if [[ "${RELEASE:-}" != 1 ]]; then
  STAMP="$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo local) @ $(git rev-parse --short HEAD 2>/dev/null || echo none)"
  [[ -n "$(git status --porcelain --untracked-files=no 2>/dev/null)" ]] && STAMP+="+"
  /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier com.rrimoe.katydid.dev" \
    -c "Set :CFBundleName Katydid Dev" -c "Set :CFBundleDisplayName Katydid Dev" \
    -c "Add :LiveSubsDev string $STAMP" "$PLIST"
  sed -i '' -E 's/^(CFBundle(Display)?Name = ")([^"]*)";/\1\3 Dev";/' \
    "$APP"/Contents/Resources/*.lproj/InfoPlist.strings
fi
if [[ -n "${BUILD_NUMBER:-}" ]]; then
  /usr/libexec/PlistBuddy -c "Set :CFBundleVersion $BUILD_NUMBER" "$PLIST"
fi

ICON_FLAGS=()
[[ "${RELEASE:-}" == 1 ]] || ICON_FLAGS=(--dev)
"$HOST_BIN/KatydidIcon" ${ICON_FLAGS[@]+"${ICON_FLAGS[@]}"} "$ICONSET"
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

ID=$(/usr/libexec/PlistBuddy -c "Print CFBundleIdentifier" "$PLIST")
SIGN_FLAGS=(--sign -)
if [[ -n "${SIGN_IDENTITY:-}" ]]; then
  SIGN_FLAGS=(--sign "$SIGN_IDENTITY" --options runtime --timestamp --entitlements Resources/Katydid.entitlements)
fi
codesign --force "${SIGN_FLAGS[@]}" --requirements "=designated => identifier \"$ID\"" "$APP" >/dev/null
echo "Built $APP ($ID, signed by ${SIGN_IDENTITY:-ad hoc})"
