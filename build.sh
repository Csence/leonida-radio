#!/usr/bin/env bash
# Builds dist/RadioPlayer: one file with the player, the server and the two Rust parts, the extraction
# (radio_extract) and the runtime audio layer (libradio_runtime.so). People who use it need nothing else
# installed. It's the Linux counterpart of build.ps1, which builds RadioPlayer.exe on Windows.
# Building it needs Node.js, Python 3.12+ and Rust (cargo, https://rustup.rs/).
#
#   ./build.sh [--python python3] [--skip-player]
#
#   --python       the Python to build with (default: python3)
#   --skip-player  reuse build/web instead of rebuilding the Angular player
set -euo pipefail

PYTHON=python3
SKIP_PLAYER=0
while [ $# -gt 0 ]; do
  case "$1" in
    --python) PYTHON="$2"; shift 2 ;;
    --skip-player) SKIP_PLAYER=1; shift ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done

ROOT="$(cd "$(dirname "$0")" && pwd)"
BUILD="$ROOT/build"
WEB="$BUILD/web"
VENV="$BUILD/venv-linux"   # the Windows build keeps its own venv in build/venv
PY="$VENV/bin/python"

step() { printf '\n== %s\n' "$1"; }
fail() { echo "$1" >&2; exit 1; }

# 1. The player (Angular) -> build/web
if [ "$SKIP_PLAYER" -eq 0 ]; then
  step 'Building the player'
  command -v npm >/dev/null || fail 'Node.js is needed to build the player: https://nodejs.org/'
  if [ ! -d "$ROOT/player/node_modules" ]; then
    npm --prefix "$ROOT/player" ci
  fi
  npm --prefix "$ROOT/player" run build
fi
[ -f "$WEB/index.html" ] || fail "The player isn't built: $WEB/index.html is missing"

# 2. The Rust parts -> runtime/target/release/libradio_runtime.so and radio_extract
step 'Building the extraction and the runtime audio layer'
command -v cargo >/dev/null || fail 'Rust is needed to build the extraction: https://rustup.rs/'
cargo build --release --manifest-path "$ROOT/runtime/Cargo.toml"
LIB="$ROOT/runtime/target/release/libradio_runtime.so"
EXTRACTOR="$ROOT/runtime/target/release/radio_extract"
[ -f "$LIB" ] || fail "The runtime audio layer wasn't built: $LIB is missing"
[ -f "$EXTRACTOR" ] || fail "The extraction wasn't built: $EXTRACTOR is missing"

# 3. Build tools
if [ ! -x "$PY" ]; then
  step "Creating the build environment with $PYTHON"
  "$PYTHON" -m venv "$VENV"
fi
step 'Installing the build tools'
"$PY" -m pip install --disable-pip-version-check -q -r "$ROOT/requirements.txt"

# 4. The executable (PyInstaller separates source and destination with a colon on Linux)
step 'Building RadioPlayer'
"$PY" -m PyInstaller --noconfirm --clean --onefile --console --name RadioPlayer \
  --distpath "$ROOT/dist" --workpath "$BUILD/pyinstaller" --specpath "$BUILD" \
  --paths "$ROOT/server" \
  --add-data "$WEB:web" --add-data "$ROOT/content:content" \
  --add-binary "$LIB:." --add-binary "$EXTRACTOR:." \
  --add-data "$ROOT/LICENSE:." --add-data "$ROOT/THIRD_PARTY_NOTICES.md:." \
  --exclude-module tkinter --log-level WARN \
  "$ROOT/server/main.py"

OUT="$ROOT/dist/RadioPlayer"
[ -f "$OUT" ] || fail "PyInstaller didn't produce $OUT"
step "Done: $OUT ($(du -h "$OUT" | cut -f1))"
