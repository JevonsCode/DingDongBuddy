#!/bin/bash
set -euo pipefail
case "$1:$(uname -m)" in arm64:arm64|x64:x86_64) ;; *) exit 1;; esac
bin=desktop-rust/target/release/dingdong
lipo "$bin" -verify_arch "$(uname -m)"
file "$bin"
otool -L "$bin"
stage=$(mktemp -d "${RUNNER_TEMP:?}/dingdong-mac.XXXXXX")
app="$stage/DingDong.app"
licenses="$app/Contents/Resources/Licenses"
mkdir -p "$app/Contents/MacOS" "$licenses" dist
install -m644 desktop-rust/LICENSE "$licenses/DingDong.txt"
install -m644 desktop-rust/assets/licenses/{lucide,selection-hook}.txt "$licenses/"
install -m755 "$bin" "$app/Contents/MacOS/DingDong"
entry=Contents/MCP/bundle/bin/dingdong_mcp
launcher="$app/$entry"
mkdir -p "$(dirname "$launcher")"
rustc --edition 2024 --test scripts/rust-beta-mcp.rs -o "$stage/mcp-tests"
"$stage/mcp-tests"
rustc --edition 2024 -C opt-level=s -C strip=symbols scripts/rust-beta-mcp.rs -o "$launcher"
chmod 755 "$launcher"
lipo "$launcher" -verify_arch "$(uname -m)"
codesign --force --sign - --timestamp=none "$launcher"
codesign --verify --strict "$launcher"
icons="$stage/AppIcon.iconset"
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
import os, plistlib, re, sys

version, build = os.environ['APP_VERSION'], os.environ['APP_BUILD']
beta = re.fullmatch(r'2\.0\.0-beta\.([1-9][0-9]{0,3})', version)
if (version, build) == ('2.0.0', '20004'):
    identifier, display_name = 'com.dingdongbuddy.app', 'DingDong'
elif beta and build == str(20000 + int(beta[1])):
    identifier, display_name = 'com.dingdongbuddy.beta', 'DingDong Beta'
else:
    raise ValueError(f'Unexpected macOS version/build: {version}/{build}')

with open(sys.argv[1], 'wb') as f:
    plistlib.dump(dict(CFBundleIdentifier=identifier, CFBundleName='DingDong',
        CFBundleDisplayName=display_name, CFBundlePackageType='APPL',
        CFBundleExecutable='DingDong', CFBundleIconFile='AppIcon.icns', CFBundleInfoDictionaryVersion='6.0',
        CFBundleShortVersionString=version.split('-')[0], CFBundleVersion=build,
        CFBundleDevelopmentRegion='en', CFBundleLocalizations=['en', 'zh-Hans', 'es'],
        LSMinimumSystemVersion='13.0', NSHighResolutionCapable=True,
        NSDocumentsFolderUsageDescription='Import selected Skill packages from Documents.',
        NSDesktopFolderUsageDescription='Import selected Skill packages from the Desktop.',
        NSDownloadsFolderUsageDescription='Import selected Skill packages from Downloads.',
        NSLocalNetworkUsageDescription='Pair devices and sync clipboard items on your local network.'),f)
PY
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict "$app"
python3 -m venv "$stage/dmgbuild"
"$stage/dmgbuild/bin/python" -m pip install -q dmgbuild==1.6.7
image="dist/DingDong-${APP_VERSION}-macos-$1.dmg"
DMGBUILD_BIN="$stage/dmgbuild/bin/dmgbuild" bash scripts/create_macos_dmg.sh "$app" "$image"
hdiutil verify "$image"
mount="$stage/check dmg"
mkdir -p "$mount"
hdiutil attach -readonly -nobrowse -mountpoint "$mount" "$image"
trap 'hdiutil detach "$mount"' EXIT
test "$(readlink "$mount/Applications")" = /Applications
codesign --verify --deep --strict "$mount/DingDong.app"
cmp "$mount/DingDong.app/Contents/Info.plist" "$app/Contents/Info.plist"
test -x "$mount/DingDong.app/Contents/MacOS/DingDong"
cmp "$mount/DingDong.app/Contents/MacOS/DingDong" "$app/Contents/MacOS/DingDong"
test -x "$mount/DingDong.app/$entry"
cmp "$mount/DingDong.app/$entry" "$launcher"
codesign --verify --strict "$mount/DingDong.app/$entry"
python3 scripts/test-rust-beta-mcp.py "$mount/DingDong.app"
python3 scripts/test-rust-mac-shortcuts.py "$mount/DingDong.app"
(cd dist && shasum -a 256 "$(basename "$image")" | tee "$(basename "$image").sha256")
