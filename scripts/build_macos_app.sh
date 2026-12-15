#!/bin/sh
# Builds apps/macos/JarvisApp in release mode and assembles an ad-hoc signed JARVIS.app
# (needed so macOS can show the microphone permission prompt). Output: apps/macos/JarvisApp/.build/JARVIS.app
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
app="$root/apps/macos/JarvisApp"
export PATH="$(brew --prefix 2>/dev/null || echo /opt/homebrew)/bin:$PATH"
(cd "$app" && swift build -c release)
bin=$(cd "$app" && swift build -c release --show-bin-path)
out="$app/.build/JARVIS.app"
rm -rf "$out"; mkdir -p "$out/Contents/MacOS"
cp "$bin/JarvisApp" "$out/Contents/MacOS/JARVIS"
cat > "$out/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>JARVIS</string>
<key>CFBundleDisplayName</key><string>JARVIS</string>
<key>CFBundleIdentifier</key><string>invalid.jarvis.dashboard</string>
<key>CFBundleExecutable</key><string>JARVIS</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.3.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>LSMinimumSystemVersion</key><string>15.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSPrincipalClass</key><string>NSApplication</string>
<key>NSMicrophoneUsageDescription</key><string>JARVIS measures the microphone level to show that it is listening. Audio is not recorded or sent anywhere.</string>
</dict></plist>
PLIST
codesign --force --sign - "$out" >/dev/null 2>&1
echo "$out"
