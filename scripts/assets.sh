#!/usr/bin/env bash
# Rebuild every generated README asset from its source.
#
# Needs: bash, resvg, Python 3.11+ with Pillow, and the kiconmaker CLI.
# Set KICONMAKER to the path of kiconmaker.py when it is not in the default
# skill folder. Runs on Linux, macOS and Git Bash on Windows.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BRAND="$ROOT/assets/brand"
ICONS="$ROOT/assets/icons"

# Icon theme colours. They come from the mark palette in assets/brand/build.py.
INK_LIGHT="#3d2412"
INK_DARK="#f4e8cc"

die() {
  echo "assets.sh: $*" >&2
  exit 1
}

find_python() {
  local cand
  for cand in python3 python; do
    if command -v "$cand" >/dev/null 2>&1 && "$cand" -c "import PIL" >/dev/null 2>&1; then
      echo "$cand"
      return 0
    fi
  done
  return 1
}

PY="$(find_python)" || die "No Python with Pillow found. Install it with: python3 -m pip install pillow"
command -v resvg >/dev/null 2>&1 || die "resvg is not on PATH. Install it from https://github.com/linebender/resvg"
KICONMAKER="${KICONMAKER:-$HOME/.claude/skills/kiconmaker/scripts/kiconmaker.py}"
[ -f "$KICONMAKER" ] || die "kiconmaker.py not found. Set KICONMAKER to its path."

echo "brand: mark, banner (SVG and GIF), social card"
"$PY" "$BRAND/build.py" "$BRAND"
resvg "$BRAND/social.svg" "$BRAND/social.png"

echo "icons: lint and build"
(cd "$ICONS" && "$PY" "$KICONMAKER" lint >/dev/null && "$PY" "$KICONMAKER" build >/dev/null)

echo "icons: themed copies for <picture>"
for theme in light dark; do
  mkdir -p "$ICONS/build/$theme"
  if [ "$theme" = light ]; then ink="$INK_LIGHT"; else ink="$INK_DARK"; fi
  for src in "$ICONS"/build/*.svg; do
    sed "s/currentColor/$ink/g" "$src" >"$ICONS/build/$theme/$(basename "$src")"
  done
done

echo "done"
