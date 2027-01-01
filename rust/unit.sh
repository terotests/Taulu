#!/usr/bin/env bash
# Runs the unit tests. The last line is "N tests passed" or "M of N tests failed".
cd "$(dirname "$0")"
# Nested expressions are walked by recursion, so the test threads get a large stack.
OUT=$(RUST_MIN_STACK=268435456 cargo test --quiet 2>&1)
CODE=$?
SUMMARY=$(grep '^test result:' <<<"$OUT" | tail -1)
if [ -z "$SUMMARY" ]; then
  echo "$OUT"
  echo "the tests could not be run"
  exit 1
fi
PASSED=$(sed 's/.* \([0-9]*\) passed.*/\1/' <<<"$SUMMARY")
FAILED=$(sed 's/.* \([0-9]*\) failed.*/\1/' <<<"$SUMMARY")
if [ "$FAILED" -gt 0 ] || [ "$CODE" -ne 0 ]; then
  echo "$OUT"
  echo "$FAILED of $((PASSED + FAILED)) tests failed"
  exit 1
fi
echo "$PASSED tests passed"
