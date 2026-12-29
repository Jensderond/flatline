#!/usr/bin/env bash
# Makes target/Flatline.app: the window, `flatline web` and `flatline inspect` in one release build.
# Signed for this Mac only (ad hoc), or with the certificate in FLATLINE_SIGN. Needs what ./install.sh checks.
set -euo pipefail
cd "$(dirname "$0")/.."

# The oldest macOS that Rune draws on.
export MACOSX_DEPLOYMENT_TARGET=13.0
# Everything below expects it here.
export CARGO_TARGET_DIR=$PWD/target
# Never from a compile cache: one gave another page than a fresh build of the same source.
export RUSTC_WRAPPER=''

scripts/build-web.sh
# Messages in the program don't have to say where this Mac keeps its files.
export RUSTFLAGS="--remap-path-prefix=$HOME=/home --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$PWD=/flatline"
cargo build --release --locked -p flatline

version=$(sed -n '/^\[workspace.package\]$/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
app=target/Flatline.app
new=$app.new
rm -rf "$new"
mkdir -p "$new/Contents/MacOS" "$new/Contents/Resources"
cp target/release/flatline "$new/Contents/MacOS/flatline"
cp assets/icon/Flatline.icns LICENSE THIRD-PARTY-LICENSES.txt "$new/Contents/Resources/"
cat > "$new/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Flatline</string>
  <key>CFBundleExecutable</key>
  <string>flatline</string>
  <key>CFBundleIconFile</key>
  <string>Flatline.icns</string>
  <key>CFBundleIdentifier</key>
  <string>nl.jensderond.flatline</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Flatline</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$version</string>
  <key>CFBundleVersion</key>
  <string>$version</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key>
  <string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
</dict>
</plist>
PLIST
plutil -lint -s "$new/Contents/Info.plist"
if [[ -n ${FLATLINE_SIGN:-} ]]; then
  codesign --force --options runtime --timestamp --sign "$FLATLINE_SIGN" "$new"
else
  codesign --force --sign - "$new"
fi
codesign --verify --strict "$new"
rm -rf "$app"
mv "$new" "$app"
echo "$app: $("$app/Contents/MacOS/flatline" --version), $(du -sh "$app" | cut -f1)"
