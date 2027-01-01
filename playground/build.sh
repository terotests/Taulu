#!/usr/bin/env bash
# Builds the playground into out/site: the page, and the WebAssembly engines from
# scripts/build.sh. Serve out/site with any static web server.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
scripts/build.sh rust-wasm rangerrs-wasm ranger-wasm
SITE=out/site
rm -rf "$SITE"; mkdir -p "$SITE/wasm"
cp playground/index.html playground/app.js playground/lib.mjs playground/examples.mjs playground/worker.js wasm/taulu.mjs "$SITE/"
for b in rust rangerrs ranger; do cp "out/$b-wasm/taulu.wasm" "$SITE/wasm/$b.wasm"; done
node playground/test.mjs out/rust-wasm/taulu.wasm out/rangerrs-wasm/taulu.wasm out/ranger-wasm/taulu.wasm > out/playground-test.log || { cat out/playground-test.log; exit 1; }
echo "site in $SITE"
