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

# The console itself, compiled for the browser, with the daemon running in the tab. Served at /app/.
# Needs wasm-bindgen at the version in Cargo.lock:
#   cargo install wasm-bindgen-cli --version "$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/version = "\(.*\)"/\1/p')" --locked
cargo build --profile web -p downrange-ui --target wasm32-unknown-unknown --locked "${EXTRA[@]}"
want=$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/version = "\(.*\)"/\1/p')
have=$(wasm-bindgen --version 2>/dev/null | awk '{print $2}')
[ "$have" = "$want" ] || { echo "wasm-bindgen $want is needed (found: ${have:-none}); see the comment above"; exit 1; }
wasm-bindgen --target web --no-typescript --out-dir "$OUT/app" --out-name downrange target/wasm32-unknown-unknown/web/downrange-ui.wasm
cp site/app.html "$OUT/app/index.html"
# Map imagery for the templates, one pack each (scripts/build-template-imagery.sh makes them).
# The console fetches a template's pack from tiles/<template>.pmtiles beside the page.
for p in templates/*/imagery.pmtiles; do
  [ -f "$p" ] || continue
  id=$(basename "$(dirname "$p")")
  mkdir -p "$OUT/app/tiles"
  cp "$p" "$OUT/app/tiles/$id.pmtiles"
done
ls -la "$OUT"
