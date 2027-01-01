#!/usr/bin/env bash
# Copies the agents' code back into the repository: bench/take.sh <folder with blood, rust, rgr, rs>
set -euo pipefail
cd "$(dirname "$0")/.."
for l in blood rust rgr rs; do
  to=$l; [ $l = rgr ] && to=ranger; [ $l = rs ] && to=ranger-rs
  rm -rf "${to:?}"; mkdir "$to"
  tar c -C "$1/$l" --exclude=.check --exclude=check.sh --exclude=SPEC.md --exclude=ROUND.md --exclude=STRUCTURE.md --exclude=RANGER.md --exclude=READ_INPUT.txt --exclude=bin.log --exclude=example.sql --exclude=example.txt --exclude=target --exclude=bin --exclude=.blood . | tar x -C "$to"
  sed -i "s#export PATH=/opt/bench/bin:.PATH && ##; s# && export PATH=/opt/bench/bin:.PATH##" "$to"/unit.sh
done
git status --short
