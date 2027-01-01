#!/usr/bin/env bash
# Copies the agents' code of a round back into the repository: bench/take.sh <round> <folder>
set -euo pipefail
cd "$(dirname "$0")/.."
for l in blood rust rgr rs; do
  to=$l; [ $l = rgr ] && to=ranger; [ $l = rs ] && to=ranger-rs
  rm -rf "${to:?}"; mkdir "$to"
  tar c -C "$2/r$1/$l" --exclude=.check --exclude=check.sh --exclude=SPEC.md --exclude=ROUND.md --exclude=target --exclude=bin --exclude=.blood . | tar x -C "$to"
done
git status --short
