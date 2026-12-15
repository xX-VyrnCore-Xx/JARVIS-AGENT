#!/bin/sh
# Builds the speech-to-text engine bundled in the app: whisper.cpp (MIT), pinned to one release and one commit.
# Prints the path of the resulting `whisper-cli` (a static arm64 binary with the Metal shaders embedded; it needs only
# system frameworks). The build is cached per tag under /private/tmp. Needs: git, cmake, Xcode command line tools.
set -eu
tag="v1.9.6"
commit="96ec4d9823e9d0211944172da35f9f29134af990"
export PATH="$(brew --prefix 2>/dev/null || echo /opt/homebrew)/bin:$PATH"
work="/private/tmp/jarvis-whisper-$tag"
bin="$work/build/bin/whisper-cli"
if [ ! -x "$bin" ]; then
  rm -rf "$work"
  git clone --quiet --depth 1 --branch "$tag" https://github.com/ggml-org/whisper.cpp.git "$work" >&2
  got=$(git -C "$work" rev-parse HEAD)
  [ "$got" = "$commit" ] || { echo "whisper.cpp $tag resolved to $got, expected $commit: refusing to build" >&2; exit 1; }
  cmake -S "$work" -B "$work/build" -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF \
    -DGGML_METAL=ON -DGGML_METAL_EMBED_LIBRARY=ON -DWHISPER_BUILD_TESTS=OFF -DWHISPER_BUILD_SERVER=OFF \
    -DWHISPER_SDL2=OFF -DCMAKE_OSX_DEPLOYMENT_TARGET=15.0 >&2
  cmake --build "$work/build" --config Release -j 8 --target whisper-cli >&2
fi
[ -x "$bin" ] || { echo "whisper-cli was not built" >&2; exit 1; }
echo "$bin"
