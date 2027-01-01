#!/usr/bin/env bash
# Runs the unit tests in tests/. The last line says how many passed or failed.
cd "$(dirname "$0")"
OUT=$(cargo test --quiet --bin taulu 2>&1); CODE=$?
echo "$OUT" | sed 's/^  left: /  came:     /; s/^ right: /  expected: /'
LINE=$(echo "$OUT" | grep '^test result:' | tail -1)
PASSED=$(echo "$LINE" | sed -n 's/.* \([0-9]*\) passed.*/\1/p')
FAILED=$(echo "$LINE" | sed -n 's/.* \([0-9]*\) failed.*/\1/p')
if [ -z "$LINE" ]; then
  echo "the tests did not run"
  exit 1
fi
if [ "$CODE" -ne 0 ] || [ "$FAILED" -ne 0 ]; then
  echo "$FAILED of $((PASSED + FAILED)) tests failed"
  exit 1
fi
echo "$PASSED tests passed"
