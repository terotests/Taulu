#!/usr/bin/env bash
# Runs the unit tests in tests/. Prints the name of each test that fails with what was
# expected and what came; the last line is `N tests passed` or `M of N tests failed`.
cd "$(dirname "$0")" || exit 1
OUT=$(blood --no-color test --all-reaching 2>&1)
printf '%s\n' "$OUT" | awk '
  # name of the test, then its failure, then the two sides of the assertion: came != expected
  / \(depth [0-9]+, / { name = $0; sub(/ \(depth [0-9]+, .*/, "", name); sub(/^taulu\./, "", name); next }
  /^ *fail cases=/ {
    failed = 1; print "FAIL " name
    if ($0 !~ /assert failed/) { sub(/^ *fail cases=[0-9]+: */, ""); print "  came:     " $0; failed = 0 }
    next
  }
  failed && / != / {
    at = index($0, " != ")
    print "  expected: " substr($0, at + 4); print "  came:     " substr($0, 1, at - 1); failed = 0; next
  }
  failed && /rerun:/ { print "  expected: the condition to hold"; print "  came:     false"; failed = 0; next }
  failed && NF { print "  " $0; next }
  /^refused/ { refusing = 1 }
  refusing && !/listed=[0-9]+ picked=/ { print }
  /listed=[0-9]+ picked=/ {
    for (i = 1; i <= NF; i++) { split($i, kv, "="); n[kv[1]] = kv[2] }
    bad = n["failed"] + n["refused"]; all = n["passed"] + bad; seen = 1
  }
  END {
    if (!seen || all == 0) { print "the tests did not run"; exit 1 }
    if (bad) { print bad " of " all " tests failed"; exit 1 }
    print all " tests passed"
  }'
