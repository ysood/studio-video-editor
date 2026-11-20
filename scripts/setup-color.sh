#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
runtime="$root/.toolchain/color"
requirements="$root/tools/color/requirements.txt"
if [[ -x "$runtime/bin/python" && "$runtime/.installed" -nt "$requirements" ]]; then exit 0; fi
if command -v uv >/dev/null; then
  export UV_CACHE_DIR="${UV_CACHE_DIR:-$root/.toolchain/uv-cache}"
  [[ -x "$runtime/bin/python" ]] || uv venv --python 3.13 "$runtime"
  uv pip install --python "$runtime/bin/python" -r "$requirements"
else
  for candidate in python3.13 python3.12 python3.11 python3.10 python3; do
    if command -v "$candidate" >/dev/null && "$candidate" -c 'import sys; sys.exit(not ((3,10) <= sys.version_info[:2] <= (3,13)))'; then
      "$candidate" -m venv "$runtime"
      break
    fi
  done
  [[ -x "$runtime/bin/python" ]] || { echo 'Studio color requires uv or Python 3.10 through 3.13.' >&2; exit 1; }
  "$runtime/bin/python" -m pip install --only-binary=:all: -r "$requirements"
fi
touch "$runtime/.installed"
