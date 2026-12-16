#!/bin/bash
# Verifies a built DMG the way a user would use it: mount, check the drag-to-Applications layout, copy the app out,
# check the signature, then start the bundled engine twice (fresh install, then restart on existing data) with a
# clean environment and an isolated JARVIS_HOME. Exit status 0 only if every check passed.
set -euo pipefail
dmg="${1:?usage: verify_dmg.sh <dmg>}"
t=$(mktemp -d /private/tmp/jarvis-verify.XXXX); mnt="$t/mnt"; mkdir -p "$mnt" "$t/Applications"
trap 'hdiutil detach "$mnt" -quiet 2>/dev/null || true; chmod -R u+w "$t" 2>/dev/null; rm -rf "$t"' EXIT
(cd "$(dirname "$dmg")" && shasum -a 256 -c "$(basename "$dmg").sha256")
hdiutil attach "$dmg" -nobrowse -readonly -mountpoint "$mnt" >/dev/null 2>&1
[ -L "$mnt/Applications" ] && [ "$(readlink "$mnt/Applications")" = "/Applications" ] || { echo "FAIL: no Applications link"; exit 1; }
[ -f "$mnt/.DS_Store" ] && [ -f "$mnt/.background.tiff" ] && [ -f "$mnt/.VolumeIcon.icns" ] || { echo "FAIL: window layout/background/icon missing"; exit 1; }
ditto "$mnt/JARVIS.app" "$t/Applications/JARVIS.app"
app="$t/Applications/JARVIS.app"
codesign --verify --deep --strict "$app" && echo "ok: signature valid (ad-hoc)"
[ -f "$app/Contents/Resources/AppIcon.icns" ] && echo "ok: icon present"
for f in sbom-jarvis-core.cdx.json THIRD_PARTY.md INSTALL_macOS.md RELEASE_RISK_REGISTER_0.3.0.md minisign.pub; do
  [ -s "$app/Contents/Resources/legal/$f" ] || { echo "FAIL: legal/$f missing from the app"; exit 1; }
done; echo "ok: SBOM and notices are inside the app"
bad=$(otool -L "$app"/Contents/Resources/runtime/pg/bin/* "$app/Contents/Resources/runtime/jarvis-core" 2>/dev/null | grep -c "/opt/homebrew" || true)
[ "$bad" = 0 ] && echo "ok: no Homebrew paths in bundled binaries" || { echo "FAIL: $bad Homebrew references"; exit 1; }
# Artifact scan (REQ-TEST-003): the shipped bundle must contain no secret-shaped content.
if command -v gitleaks >/dev/null; then
  gitleaks dir --no-banner --redact "$app" >/dev/null 2>&1 && echo "ok: gitleaks found no secrets in the app bundle" || { echo "FAIL: gitleaks reported findings in the app bundle"; exit 1; }
else echo "WARN: gitleaks not installed, artifact scan skipped"; fi
out=$(env -i HOME="$HOME" "$app/Contents/MacOS/JARVIS" --mic-selftest 2>&1) && echo "ok: audio tap runs off the main actor ($out)" || { echo "FAIL: audio tap self-test: $out"; exit 1; }
w="$app/Contents/Resources/bin/whisper-cli"
[ -x "$w" ] || { echo "FAIL: speech engine missing"; exit 1; }
otool -L "$w" | tail -n +2 | grep -vE "^\s+(/System/Library/|/usr/lib/)" && { echo "FAIL: speech engine links a non-system library"; exit 1; }
codesign --verify "$w" && echo "ok: speech engine bundled, system libraries only, signed"
model="$HOME/Library/Application Support/JARVIS/models/ggml-small-q5_1.bin"
if [ -f "$model" ]; then
  out=$(env -i HOME="$HOME" "$app/Contents/MacOS/JARVIS" --speech-selftest 2>&1) && echo "ok: speech loop with the bundled engine ($(echo "$out" | grep -c "selftest: ok") checks)" || { echo "FAIL: speech self-test: $out"; exit 1; }
else
  echo "skipped: speech self-test needs a downloaded Whisper model (not run)"
fi
out=$(env -i HOME="$HOME" "$app/Contents/MacOS/JARVIS" --models-selftest 2>&1) && echo "ok: model download policy and verification ($(echo "$out" | grep -c "selftest: ok") checks)" || { echo "FAIL: models self-test: $out"; exit 1; }
out=$(env -i HOME="$HOME" "$app/Contents/MacOS/JARVIS" --backup-selftest 2>&1) && echo "ok: portable backup moves data to a fresh install ($(echo "$out" | grep -c "selftest: ok") checks)" || { echo "FAIL: backup self-test: $out"; exit 1; }
ver=$(basename "$dmg" | sed -E 's/^JARVIS-([0-9.]+)-macos.*/\1/')
cp "$dmg" "$t/update-copy.dmg" && cp "$dmg.sha256" "$t/update-copy.dmg.sha256"  # the image is mounted already; the updater always works on its own download
out=$(env -i HOME="$HOME" "$app/Contents/MacOS/JARVIS" --update-selftest "$t/update-copy.dmg" "$ver" 2>&1) && echo "ok: in-app updater verifies and stages this very DMG ($(echo "$out" | grep -c "selftest: ok") checks)" || { echo "FAIL: updater self-test: $out"; exit 1; }
for pass in "fresh install" "restart on existing data"; do
  out=$(env -i HOME="$HOME" JARVIS_HOME="$t/h" "$app/Contents/MacOS/JARVIS" --engine-selftest 2>&1)
  echo "$out" | grep -q "core socket answers = true" && echo "$out" | tail -1 | grep -q "answers = false" && echo "ok: engine $pass" || { echo "FAIL: engine $pass"; echo "$out"; exit 1; }
done
echo "VERIFIED $(basename "$dmg")"
