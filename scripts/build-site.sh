#!/usr/bin/env bash
# Build the static browser version into site-dist/. Any static host can serve that folder.
#
#   scripts/build-site.sh            needs: rustup target add wasm32-unknown-unknown
#   python3 -m http.server -d site-dist 8080     then open http://127.0.0.1:8080
#
# The page and its engine make no network requests of their own beyond loading these files.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=site-dist
# A toolchain without the prebuilt wasm standard library can build it from source instead:
#   DOWNRANGE_BUILD_STD=1 scripts/build-site.sh
EXTRA=()
if [ "${DOWNRANGE_BUILD_STD:-0}" = "1" ]; then
  export RUSTC_BOOTSTRAP=1
  EXTRA=(-Z build-std=std,panic_abort)
fi
cargo build --profile web -p downrange-wasm --target wasm32-unknown-unknown --locked "${EXTRA[@]}"
rm -rf "$OUT"
mkdir -p "$OUT"
cp target/wasm32-unknown-unknown/web/downrange_wasm.wasm "$OUT/downrange.wasm"
cp apps/downranged/web/app.js apps/downranged/web/app.css site/engine.js site/sample.csv "$OUT/"
# Same page as the daemon serves, with the engine loaded first and relative paths so it works
# under any path prefix (GitHub Pages serves a project at /<repo>/).
sed -e 's#<script src="/app.js"></script>#<script src="engine.js"></script>\n<script src="app.js"></script>#' \
    -e 's#href="/app.css"#href="app.css"#' apps/downranged/web/index.html > "$OUT/index.html"
grep -q 'engine.js' "$OUT/index.html"
# Hosts that run Jekyll would skip nothing here, but say so anyway.
touch "$OUT/.nojekyll"
ls -la "$OUT"
