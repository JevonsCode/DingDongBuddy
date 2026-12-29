#!/bin/bash
set -euo pipefail
test "$1" = arm64
bin=desktop-rust/target/aarch64-apple-darwin/release/dingdong
lipo "$bin" -verify_arch arm64
file "$bin"
otool -L "$bin"
app="$RUNNER_TEMP/DingDong.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" dist
install -m755 "$bin" "$app/Contents/MacOS/DingDong"
icons="$RUNNER_TEMP/AppIcon.iconset"
mkdir -p "$icons"
for n in 16 32 128 256 512; do
  for scale in 1 2; do
    suffix=""
    if [[ $scale == 2 ]]; then suffix="@2x"; fi
    dim=$((n * scale))
    sips -z "$dim" "$dim" desktop-rust/assets/dingdong.png --out "$icons/icon_${n}x${n}${suffix}.png" >/dev/null
  done
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/AppIcon.icns"
python3 - "$app/Contents/Info.plist" <<'PY'
import plistlib,sys
with open(sys.argv[1],'wb') as f:
    plistlib.dump(dict(CFBundleIdentifier='com.dingdongbuddy.beta', CFBundleName='DingDong',
        CFBundleDisplayName='DingDong Beta', CFBundlePackageType='APPL',
        CFBundleExecutable='DingDong', CFBundleIconFile='AppIcon.icns', CFBundleInfoDictionaryVersion='6.0',
        CFBundleShortVersionString='2.0.0', CFBundleVersion='20001',
        LSMinimumSystemVersion='13.0', NSHighResolutionCapable=True,
        NSLocalNetworkUsageDescription='Pair devices and sync clipboard items on your local network.'),f)
PY
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict "$app"
python3 -m venv "$RUNNER_TEMP/dmgbuild"
"$RUNNER_TEMP/dmgbuild/bin/python" -m pip install -q dmgbuild==1.6.7
image="dist/DingDong-2.0.0-beta.1-macos-$1.dmg"
DMGBUILD_BIN="$RUNNER_TEMP/dmgbuild/bin/dmgbuild" bash scripts/create_macos_dmg.sh "$app" "$image"
hdiutil verify "$image"
mount="$RUNNER_TEMP/check-dmg"
mkdir -p "$mount"
hdiutil attach -readonly -nobrowse -mountpoint "$mount" "$image"
trap 'hdiutil detach "$mount"' EXIT
test "$(readlink "$mount/Applications")" = /Applications
codesign --verify --deep --strict "$mount/DingDong.app"
cmp "$mount/DingDong.app/Contents/MacOS/DingDong" "$app/Contents/MacOS/DingDong"
lipo "$mount/DingDong.app/Contents/MacOS/DingDong" -verify_arch arm64
shasum -a 256 "$image"
