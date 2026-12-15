#!/bin/sh
# Builds AppIcon.icns from the generated 1024px master. usage: make_icns.sh <out.icns>
set -eu
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
export PATH="$(brew --prefix 2>/dev/null || echo /opt/homebrew)/bin:$PATH"
swift "$here/make_icon.swift" "$tmp/master.png"
set_dir="$tmp/AppIcon.iconset"; mkdir "$set_dir"
for s in 16 32 128 256 512; do
  sips -z $s $s "$tmp/master.png" --out "$set_dir/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2)); sips -z $d $d "$tmp/master.png" --out "$set_dir/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$set_dir" -o "$1"
