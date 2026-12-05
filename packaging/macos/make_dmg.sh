#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Unsigned, not notarized .dmg: make_dmg.sh <version> <dir with ddc-app and ddc> <out.dmg>
set -e
ver=$1; bin=$2; out=$3
st=$(mktemp -d)
app="$st/OpenConstructionDesign.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin/ddc-app" "$app/Contents/MacOS/ddc-app"
cp "$bin/ddc" "$app/Contents/Resources/ddc"
cat > "$app/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>OpenConstructionDesign</string>
<key>CFBundleIdentifier</key><string>io.datadrivenconstruction.openconstructiondesign</string>
<key>CFBundleExecutable</key><string>ddc-app</string>
<key>CFBundleVersion</key><string>$ver</string>
<key>CFBundleShortVersionString</key><string>$ver</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSHighResolutionCapable</key><true/>
<key>CFBundleDocumentTypes</key><array><dict>
<key>CFBundleTypeName</key><string>OpenConstructionDesign project</string>
<key>CFBundleTypeExtensions</key><array><string>ddc</string></array>
<key>CFBundleTypeRole</key><string>Editor</string>
</dict></array>
</dict></plist>
PL
chmod +x "$app/Contents/MacOS/ddc-app" "$app/Contents/Resources/ddc"
ln -s /Applications "$st/Applications"
cat > "$st/HOW-TO-OPEN.txt" <<TX
This app is not signed or notarized. On first start: right-click OpenConstructionDesign.app,
choose Open, then Open again. If macOS still refuses: xattr -dr com.apple.quarantine /Applications/OpenConstructionDesign.app
TX
rm -f "$out"
hdiutil create -volname OpenConstructionDesign -srcfolder "$st" -ov -format UDZO "$out"
rm -rf "$st"
