#!/usr/bin/env bash
# Usage: build.sh <dir>
# Builds cap-harness-arch and, on top of it, cap-harness-arch-niri with the
# patched niri from this folder's Dockerfile. niri takes about five minutes to
# compile, so <dir>/niri is used when it is there and starts on the image's
# current packages. Otherwise niri is compiled into <dir>.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1"
dir=$(cd "$1" && pwd)

docker build -q -f "$here/../arch.Dockerfile" -t cap-harness-arch "$here/.." >/dev/null
# LD_BIND_NOW looks up every symbol at start, so a library that changed under
# the compiled niri shows here and not in the middle of a test.
starts() {
  docker run --rm -e LD_BIND_NOW=1 -v "$dir":/prebuilt:ro cap-harness-arch /prebuilt/niri --version
}
if [[ -f "$dir/niri" ]] && starts; then
  echo "niri image: using the compiled niri"
else
  echo "niri image: compiling niri"
  docker build -q --output "type=local,dest=$dir" "$here" >/dev/null
  starts
fi
docker build -q -t cap-harness-arch-niri -f - "$dir" >/dev/null <<'DOCKERFILE'
FROM cap-harness-arch
COPY niri /usr/bin/niri
DOCKERFILE
