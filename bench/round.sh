#!/usr/bin/env bash
# Sets up one work folder per language for a round, and prints the prompt each agent gets.
#   bench/round.sh <round> <docs/rounds/file.md> <folder> [git revision to start from]
set -euo pipefail
cd "$(dirname "$0")/.."; R=$1; DOC=$2; W=$3/r$1; REV=${4:-origin/main}; BINS=${BINS:-/opt/bench/bin}; RG=${RG:-/opt/ranger-pin}
mkdir -p "$W"; git archive "$REV" third_party | tar x -C "$W"
for l in blood rust rgr rs; do
  d=$W/$l; mkdir "$d" "$d/.check"; src=$l; [ $l = rgr ] && src=ranger; [ $l = rs ] && src=ranger-rs
  git archive "$REV:$src" | tar x -C "$d"; git archive "$REV" tests | tar x -C "$d/.check"; git show "$REV:docs/SPEC.md" > "$d/SPEC.md"; git show "$REV:docs/STRUCTURE.md" > "$d/STRUCTURE.md"; git show "$REV:docs/RANGER.md" > "$d/RANGER.md"; cp "$DOC" "$d/ROUND.md"
  case $l in
    blood) lang=Blood; file="this Blood package"; b='blood build --release -o .check/out/blood/taulu && echo $PWD/.check/out/blood/taulu > .check/out/blood/run'
      docs="\`blood guide\`, \`blood guide std\`, and the skill /root/.blood/toolchains/v0.0.28/share/skill/SKILL.md";;
    rust) lang=Rust; file="this cargo crate (standard library only)"; b='cargo build --release && cp target/release/taulu .check/out/rust/ && echo $PWD/.check/out/rust/taulu > .check/out/rust/run'
      docs="\`rustc --explain\`, /root/.rustup";;
    rgr) lang=Ranger; file="\`src/main.rgr\` and the modules it imports, compiled to JavaScript"; b='rgr build src/main.rgr -d=.check/out/rgr && echo "node $PWD/.check/out/rgr/main.js" > .check/out/rgr/run'
      docs="the skill $RG/plugins/ranger/skills/ranger-lang/SKILL.md, $RG/AGENTS.md, $RG/ai/QUICKREF.md";;
    rs) lang="Ranger's strict Rust form"; file="this cargo crate (\`src/main.rs\`), which must build both with cargo and with Ranger to JavaScript"
      b='mkdir -p .check/out/rs-js && cargo build --release && cp target/release/taulu .check/out/rs/ && echo $PWD/.check/out/rs/taulu > .check/out/rs/run && rgrc -l=es6 src/main.rs -d=.check/out/rs-js -o=main.js -nodecli | tee .check/rgrc.log && ! grep -q FAIL .check/rgrc.log && echo "node $PWD/.check/out/rs-js/main.js" > .check/out/rs-js/run'
      docs="$RG/docs/plans/PLAN_RUST_SYNTAX.md (the subset is §3.4) and the \`.rs\` notes in $RG/AGENTS.md";;
  esac
  cat > "$d/check.sh" <<X
#!/usr/bin/env bash
# Builds the program and runs the tests of everything before this round.
cd "\$(dirname "\$0")" && export PATH=$BINS:\$PATH && rm -rf .check/out && mkdir -p .check/out/$l && $b && python3 .check/tests/run.py -n 20
X
  chmod +x "$d/check.sh"
  cat > "$W/$l.prompt" <<X
You are adding a feature to an existing SQL engine written in $lang.

Working directory: $d (write only there). The program is $file.
SPEC.md describes what the engine does now; ROUND.md describes the feature to add. Implement all of ROUND.md and keep everything in SPEC.md working.
STRUCTURE.md says which files the code is in and which unit tests it has; follow it, also for the new modules, and add the unit tests of everything new. \`./unit.sh\` runs the unit tests and must pass.
RANGER.md lists forms that Ranger's other targets get wrong (it matters for the Ranger versions, whose source is later compiled to Go, C++, Rust, Python, PHP and Java too).
Language documentation: $docs.
Run \`export PATH=$BINS:\$PATH\` at the start of every shell command; that puts the toolchain on PATH.
\`./check.sh\` builds the program and runs the tests of the old features. There are no tests of the new feature there.

Rules:
- Write everything in $lang, in the style of the existing code. Keep the program one coherent engine: change existing code where that is the better design.
- Do not run any SQL database (sqlite3, Python's sqlite3, DuckDB...) yourself to check results, and do not edit .check.
- Do not read other directories under $3, nor /opt/bench/runs, /root/.benchvault, /home/user or /mnt. No web access. Do not start subagents. Do not use git.
- Hidden tests check the new feature on many inputs, including the edge cases ROUND.md describes. Test the program yourself before you finish.

When done, reply with only two lines: \`STATUS: DONE\` or \`STATUS: GAVE UP\`, then one sentence on what remains uncertain.
X
done
ls "$W"
