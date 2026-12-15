#!/bin/sh
# Regenerates the Swift contract + gRPC client code from contracts/proto.
# `gen_swift_contracts.sh --check` fails if the committed code is stale (contract drift gate).
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
app="$root/apps/macos/JarvisApp"
out="$app/Sources/JarvisCoreAPI/Generated"
export PATH="$(brew --prefix 2>/dev/null || echo /opt/homebrew)/bin:$PATH"
# One invocation per product: on a clean clone a combined invocation left the first plugin unbuilt.
for plugin in protoc-gen-swift protoc-gen-grpc-swift-2; do
  (cd "$app" && swift build --product "$plugin" >/dev/null)
  [ -x "$app/.build/debug/$plugin" ] || { echo "could not build $plugin"; exit 1; }
done
dest="$out"
[ "${1:-}" = "--check" ] && dest=$(mktemp -d)
mkdir -p "$dest"
protoc -I "$root/contracts/proto" \
  --plugin=protoc-gen-swift="$app/.build/debug/protoc-gen-swift" \
  --plugin=protoc-gen-grpc-swift-2="$app/.build/debug/protoc-gen-grpc-swift-2" \
  --swift_out="$dest" --swift_opt=Visibility=Public \
  --grpc-swift-2_out="$dest" --grpc-swift-2_opt=Visibility=Public,Server=false \
  "$root"/contracts/proto/jarvis/v1/*.proto
if [ "${1:-}" = "--check" ]; then
  diff -r "$dest" "$out" >/dev/null || { echo "Swift contracts are stale: run scripts/gen_swift_contracts.sh"; exit 1; }
  echo "Swift contracts up to date"
fi
