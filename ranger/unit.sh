#!/usr/bin/env bash
# Builds and runs the unit tests. RGRC is the Ranger compiler; it needs i64 (4.4),
# which the pinned `rgrc` on PATH has.
cd "$(dirname "$0")" && mkdir -p bin && ${RGRC:-rgrc} -l=es6 tests/main.rgr -d="$PWD/bin" -o=tests.js -nodecli > bin/tests.log 2>&1
# rgrc exits with 0 also when it fails, so look at what it says
if grep -q FAIL bin/tests.log || [ ! -f bin/tests.js ]; then cat bin/tests.log; echo "the tests do not compile"; exit 1; fi
node bin/tests.js
