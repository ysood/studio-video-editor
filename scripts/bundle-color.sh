#!/usr/bin/env bash
# Freeze the frame server and its native libraries together for Finder-launched builds.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
"$root/scripts/setup-color.sh"
python="$root/.toolchain/color/bin/python"
build="$root/.toolchain/color-bundle"
destination="$root/src-tauri/resources/color"
mkdir -p "$build" "$destination"
if ! "$python" -c 'import PyInstaller; assert PyInstaller.__version__ == "6.16.0"' 2>/dev/null; then
  if command -v uv >/dev/null; then
    UV_CACHE_DIR="$root/.toolchain/uv-cache" uv pip install --python "$python" 'pyinstaller==6.16.0'
  else
    "$python" -m pip install 'pyinstaller==6.16.0'
  fi
fi
sources="$root/crates/studio-core/src/export/managed"
cat "$sources/processor.py" "$sources/composite.py" "$sources/worker.py" > "$build/studio-color.py"
export PYINSTALLER_CONFIG_DIR="$build/cache"
"$python" -m PyInstaller --noconfirm --onedir --noupx --log-level WARN --name studio-color \
  --collect-all PyOpenColorIO --distpath "$destination" --workpath "$build/work" \
  --specpath "$build" "$build/studio-color.py"
