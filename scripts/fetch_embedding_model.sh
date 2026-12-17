#!/usr/bin/env bash
# Downloads intfloat/multilingual-e5-small (MIT) once into $1 (default: models/e5-small), pinned revision.
# The Rust crate refuses any file whose SHA-256 differs from the pinned value, so a wrong download fails loudly.
set -euo pipefail
dir="${1:-models/e5-small}"
rev="614241f622f53c4eeff9890bdc4f31cfecc418b3"
mkdir -p "$dir"
for f in config.json tokenizer.json model.safetensors; do
  [ -s "$dir/$f" ] || curl -fL --retry 3 -o "$dir/$f" "https://huggingface.co/intfloat/multilingual-e5-small/resolve/$rev/$f"
done
echo "downloaded to $dir; verify with: JARVIS_EMBED_DIR=$dir cargo test -p jarvis-embed --release"
