#!/bin/bash
# Builds the distributable macOS app and a drag-to-Applications DMG.
#   scripts/build_release_dmg.sh <version>      output: dist/JARVIS-<version>-macos-arm64.dmg (+ .sha256)
# The app bundles the Core and a relocated PostgreSQL 17, so it runs on a Mac with nothing else installed.
# Signing: ad-hoc. A Developer ID certificate and Apple notarization are NOT used (none is configured),
# so macOS asks for a one-time "Open" confirmation on first launch.
set -euo pipefail
ver="${1:?usage: build_release_dmg.sh <version>}"
root=$(cd "$(dirname "$0")/.." && pwd)
export PATH="$(brew --prefix 2>/dev/null || echo /opt/homebrew)/bin:$HOME/.cargo/bin:$PATH"
pkg="$root/apps/macos/Packaging"; appdir="$root/apps/macos/JarvisApp"
# Build outside iCloud-synced folders: File Provider attributes on the bundle make codesign fail.
work="/private/tmp/jarvis-build-$ver"; out="$root/dist"; chmod -R u+w "$work" 2>/dev/null || true; rm -rf "$work"; mkdir -p "$work" "$out"
app="$work/JARVIS.app"

echo "== core (release)"; (cd "$root/core" && cargo build --release -p jarvis-core)
echo "== app (release)"; (cd "$appdir" && swift build -c release)
bin=$(cd "$appdir" && swift build -c release --show-bin-path)

mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/runtime"
cp "$bin/JarvisApp" "$app/Contents/MacOS/JARVIS"
cp "$root/core/target/release/jarvis-core" "$app/Contents/Resources/runtime/jarvis-core"
echo "== speech engine (whisper.cpp, pinned)"
whisper=$("$root/scripts/build_whisper.sh"); mkdir -p "$app/Contents/Resources/bin"
cp "$whisper" "$app/Contents/Resources/bin/whisper-cli"
echo "== postgres (relocatable)"
python3 "$pkg/bundle_postgres.py" "$(brew --prefix postgresql@17)" "$app/Contents/Resources/runtime/pg"
echo "== legal and provenance (inside the app, so the release needs a single file)"
legal="$app/Contents/Resources/legal"; mkdir -p "$legal"
(cd "$root/core" && cargo cyclonedx --format json --spec-version 1.5 --all >/dev/null 2>&1) || { echo "cyclonedx failed" >&2; exit 1; }
python3 - "$root/core/crates/jarvis-core/jarvis-core.cdx.json" "$legal/sbom-jarvis-core.cdx.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1])); d.pop("serialNumber", None); d.get("metadata", {}).pop("timestamp", None)
open(sys.argv[2], "w").write(json.dumps(d, indent=1, sort_keys=True) + "\n")
PY
rm -f "$root"/core/crates/*/*.cdx.json
cp "$root/release/minisign.pub" "$root/docs/release/INSTALL_macOS.md" "$root/docs/release/NEW_MAC.md" "$root/docs/security/RELEASE_RISK_REGISTER_0.3.0.md" "$legal/"
pgv=$("$(brew --prefix postgresql@17)/bin/postgres" --version)
cat > "$legal/THIRD_PARTY.md" <<TP
# Bundled third-party software
- $pgv (PostgreSQL License) with its runtime libraries copied from Homebrew: ICU, OpenSSL, zstd, lz4, MIT Kerberos, gettext (their own permissive licenses).
- The Rust dependencies of the Core are listed in sbom-jarvis-core.cdx.json (CycloneDX 1.5).
- whisper.cpp v1.9.6 (MIT, ggml-org), the local speech recognizer in Resources/bin/whisper-cli; the Whisper models are downloaded by the owner from Settings.
- Swift packages: grpc-swift, swift-protobuf, swift-nio (Apache-2.0).
JARVIS itself is a private project; see INSTALL_macOS.md and RELEASE_RISK_REGISTER_0.3.0.md for limits.
TP
echo "== icon"; "$pkg/make_icns.sh" "$app/Contents/Resources/AppIcon.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>JARVIS</string>
<key>CFBundleDisplayName</key><string>JARVIS</string>
<key>CFBundleIdentifier</key><string>invalid.jarvis.dashboard</string>
<key>CFBundleExecutable</key><string>JARVIS</string>
<key>CFBundleIconFile</key><string>AppIcon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$ver</string>
<key>CFBundleVersion</key><string>$ver</string>
<key>LSMinimumSystemVersion</key><string>15.0</string>
<key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSPrincipalClass</key><string>NSApplication</string>
<key>NSHumanReadableCopyright</key><string>JARVIS is a private, local-first assistant.</string>
<key>NSMicrophoneUsageDescription</key><string>JARVIS measures the microphone level to show that it is listening. Audio is not recorded or sent anywhere.</string>
</dict></plist>
PLIST
xattr -cr "$app"
echo "== sign (ad-hoc)"
codesign --force --sign - "$app/Contents/Resources/runtime/jarvis-core"
codesign --force --sign - "$app/Contents/Resources/bin/whisper-cli"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"

echo "== dmg"
swift "$pkg/make_dmg_background.swift" "$work/bg"
tiffutil -cathidpicheck "$work/bg.png" "$work/bg@2x.png" -out "$work/background.tiff" >/dev/null
JARVIS_APP="$app" JARVIS_DMG_BG="$work/background.tiff" JARVIS_ICNS="$app/Contents/Resources/AppIcon.icns" \
  uvx --from "dmgbuild==2.0.0" dmgbuild -s "$pkg/dmg_settings.py" "JARVIS" "$out/JARVIS-$ver-macos-arm64.dmg"
(cd "$out" && shasum -a 256 "JARVIS-$ver-macos-arm64.dmg" > "JARVIS-$ver-macos-arm64.dmg.sha256")
echo "built $out/JARVIS-$ver-macos-arm64.dmg"
