#!/usr/bin/env bash
# Sets up an empty work folder per language for writing the engine from nothing, and the
# prompt each agent gets: bench/rewrite.sh <folder>
set -euo pipefail
cd "$(dirname "$0")/.."; W=$1; BINS=${BINS:-/opt/bench/bin}; RG=${RG:-/opt/ranger-pin}
mkdir -p "$W"; cp -r third_party "$W/"
for l in blood rust rgr rs; do
  d=$W/$l; mkdir "$d" "$d/src" "$d/tests"; cp docs/SPEC.md docs/STRUCTURE.md "$d/"; cp tests/example.* "$d/tests/"; extra=
  case $l in
    blood) lang=Blood; e=blood; printf 'Package {\n    name: "taulu"\n    version: "0.1.0"\n    entry: "taulu.main"\n}\n' > "$d/package.blood"
      b='blood build --release -o bin/taulu'; r='$PWD/bin/taulu'; file="a Blood package (package.blood is there; every file is in namespace taulu)"
      docs="\`blood guide\`, \`blood guide std\`, and the skill /root/.blood/toolchains/v0.0.28/share/skill/SKILL.md";;
    rust) lang=Rust; e=rs; cp rust/Cargo.* "$d/"; b='cargo build --release'; r='$PWD/target/release/taulu'; file="a cargo crate, standard library only (Cargo.toml is there)"
      docs="\`rustc --explain\`, /root/.rustup";;
    rgr) lang=Ranger; e=rgr; b='rgr build src/main.rgr -d=bin'; r='node $PWD/bin/main.js'; file="a Ranger program (\`src/main.rgr\` imports the other files), run as JavaScript; the unit tests are a second program, \`tests/main.rgr\`, which is allowed besides the files listed in STRUCTURE.md"
      docs="the skill $RG/plugins/ranger/skills/ranger-lang/SKILL.md, $RG/AGENTS.md, $RG/ai/QUICKREF.md"; cp docs/RANGER.md "$d/"; extra="RANGER.md lists where Ranger's other targets differ; avoid those forms, because the same source is later compiled to them too.";;
    rs) lang="Ranger's strict Rust form"; e=rs; cp ranger-rs/Cargo.* "$d/"; b='cargo build --release && rgrc -l=es6 src/main.rs -d=bin -o=main.js -nodecli | tee bin.log && ! grep -q FAIL bin.log'; r='$PWD/target/release/taulu'; file="a cargo crate (Cargo.toml is there, with the \`ranger\` prelude crate), which must build both with cargo and with Ranger to JavaScript; the unit tests run with cargo"
      docs="$RG/docs/plans/PLAN_RUST_SYNTAX.md (the subset is §3.4, modules §9) and the \`.rs\` notes in $RG/AGENTS.md"; cp docs/RANGER.md "$d/"; extra="RANGER.md lists where Ranger's other targets differ; avoid those forms, because the same source is later compiled to them too. To read input.sql, \`ranger::native!\` needs the arms rust, es6, go, cpp, python, php and java7; copy read_input from READ_INPUT.txt.";
      awk '/^fn read_input/,/^}/' ranger-rs/src/main.rs > "$d/READ_INPUT.txt";;
  esac
  printf '#!/usr/bin/env bash\n# Builds the program and compares it with tests/example.txt.\ncd "$(dirname "$0")" && export PATH=%s:$PATH && %s || exit 1\nT=$(mktemp -d) && cp tests/example.sql $T/input.sql && P="%s" && (cd $T && $P) | diff - tests/example.txt && echo "example ok"\n' "$BINS" "$b" "$r" > "$d/check.sh"; chmod +x "$d/check.sh"
  cat > "$W/$l.prompt" <<X
You are writing a small SQL engine in $lang, from nothing. You may not know this language well; learn what you need from its documentation.

Working directory: $d (write only there). The program is $file.
SPEC.md says what the engine does. STRUCTURE.md says which files the code is in and which unit tests it has. Follow both; the file names and the unit tests are part of the task. $extra
Language documentation: $docs.
Run \`export PATH=$BINS:\$PATH\` at the start of every shell command; that puts the toolchain on PATH.
\`./check.sh\` builds the program and runs the example. Write \`./unit.sh\` yourself, as STRUCTURE.md says.

Rules:
- Write the SQL engine yourself. Do not run any SQL database (sqlite3, Python's sqlite3, DuckDB...) to check results.
- Write the engine and its unit tests in $lang. You may use shell tools and small scripts to create test inputs and compare outputs.
- Do not read other directories under $W (third_party is allowed), nor /opt/bench/runs, /opt/bench/taulu, /root/.benchvault, /home/user or /mnt. No web access. Do not start subagents. Do not use git.
- Hidden tests check the program on many more inputs than the example, including the edge cases and the speed SPEC.md describes. Test the program yourself before you finish.

When done, reply with only two lines: \`STATUS: DONE\` or \`STATUS: GAVE UP\`, then one sentence on what remains uncertain.
X
done
