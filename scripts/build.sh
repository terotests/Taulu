#!/usr/bin/env bash
# Builds the engine into out/<build>/, with the command that runs it in out/<build>/run.
#   scripts/build.sh                 every build whose toolchain is installed
#   scripts/build.sh rust ranger-go  only these
# RGRC is the Ranger compiler, default `npx ranger-compiler`.
set -u
cd "$(dirname "$0")/.."; ROOT=$PWD
RGRC=${RGRC:-npx --yes ranger-compiler@4.4.0}
RANGER="js go cpp rust python php java"
ALL="blood rust rangerrs-cargo"
for t in $RANGER; do ALL="$ALL ranger-$t"; done
for t in js go cpp python php java; do ALL="$ALL rangerrs-$t"; done
ALL="$ALL blood-wasm rust-wasm rangerrs-wasm ranger-wasm rust-wasi rangerrs-wasi ranger-wasi"

# ranger <source> <target> <dir>: source -> target language -> program
ranger() {
  local src=$1 t=$2 d=$3 l=$2 f=main.$2
  case $t in js) l=es6;; rust) f=main.rs;; python) f=main.py;; java) l=java7; f=Main.java;; esac
  # one thread: reference counts need no atomics, and freed blocks are kept in lists for reuse
  local x=; case $t in cpp) x="-cpp-single-thread -native-fast-alloc";; rust) x=-native-fast-alloc;; esac
  # rgrc exits with 0 also when it fails, so look at what it says
  $RGRC -l=$l $x "$src" -d="$d" -o=$f -nodecli > "$d/rgrc.log" 2>&1
  if grep -q FAIL "$d/rgrc.log"; then grep -A3 FAIL "$d/rgrc.log"; return 1; fi
  cd "$d" || return 1
  case $t in
    js) echo "node $d/main.js" > run;;
    go) go build -o taulu main.go && echo "$d/taulu" > run;;
    cpp) ${CXX:-g++} -O2 -std=c++17 -w main.cpp -o taulu && echo "$d/taulu" > run;;
    rust) rustc -O --edition 2021 -A warnings main.rs -o taulu && echo "$d/taulu" > run;;
    python) # deeply nested SQL needs more frames than Python's default
        sed -i '/^from __future__/a import sys; sys.setrecursionlimit(20000)' main.py
        echo "python3 $d/main.py" > run;;
    php) echo "php -d xdebug.mode=off -d memory_limit=4G $d/main.php" > run;;
    java) javac -nowarn -d classes ./*.java && echo "java -Xss64m -cp $d/classes $(grep -l 'void main(' ./*.java | xargs basename -s .java)" > run;;
  esac
}
cargo_() { (cd "$1" && CARGO_TARGET_DIR=$2/target cargo build --release -q) && cp "$2/target/release/taulu" "$2/taulu" && echo "$2/taulu" > "$2/run"; }
# the WebAssembly modules, see wasm/: taulu.wasm for speed, taulu-small.wasm for size
wasm() {
  local b=$1 d=$2 p=$1 o f
  case $b in
    blood) mkdir -p "$d/pkg" && cp -r blood/src wasm/blood/package.blood "$d/pkg/" && cp wasm/blood/wasm.blood "$d/pkg/src/" || return 1;;
    rangerrs) p=ranger-rs;;
    ranger) # Ranger writes Rust; its `#![allow]` lines go as the file is included in another
      $RGRC -l=rust ranger/src/main.rgr -d="$d" -o=main.rs -nodecli > "$d/rgrc.log" 2>&1
      grep -v '^#!\[' "$d/main.rs" > "$d/taulu.rs" || return 1;;
  esac
  for o in 3 z; do
    f=$d/taulu.wasm; [ $o = z ] && f=$d/taulu-small.wasm
    if [ "$b" = blood ]; then
      (cd "$d/pkg" && blood build . --release --opt $o --target wasm32-unknown-unknown --emit cdylib --wasm-stack-size 16777216 -o "$f") || return 1
    else
      (cd "wasm/$p" && TAULU_RGR=$d/taulu.rs CARGO_PROFILE_RELEASE_OPT_LEVEL=$o CARGO_TARGET_DIR=$d/target RUSTFLAGS="-A warnings -C link-arg=-zstack-size=16777216" \
        cargo build --release -q --target wasm32-unknown-unknown) && cp "$d/target/wasm32-unknown-unknown/release/taulu_wasm.wasm" "$f" || return 1
    fi
  done
  echo "node $ROOT/wasm/run.mjs $d/taulu.wasm" > "$d/run"
}
# the whole program for WebAssembly with files (WASI), see wasm/wasi.mjs
wasi() {
  local b=$1 d=$2 p=$1; [ $b = rangerrs ] && p=ranger-rs
  local flags="-A warnings -C link-arg=-zstack-size=16777216"
  if [ $b = ranger ]; then
    $RGRC -l=rust ranger/src/main.rgr -d="$d" -o=main.rs -nodecli > "$d/rgrc.log" 2>&1
    # no threads there: main runs on the stack set by the flag above
    sed -i '/let __rg_main_thread = std::thread::Builder/,/__rg_main_thread.join()/c\  __rg_main_body();' "$d/main.rs"
    rustc -O --edition 2021 $flags --target wasm32-wasip1 "$d/main.rs" -o "$d/taulu.wasm" || return 1
  else
    (cd "$p" && CARGO_TARGET_DIR=$d/target RUSTFLAGS="$flags" cargo build --release -q --target wasm32-wasip1) && cp "$d/target/wasm32-wasip1/release/taulu.wasm" "$d/taulu.wasm" || return 1
  fi
  echo "node $ROOT/wasm/wasi-run.mjs $d/taulu.wasm" > "$d/run"
}
need() { case $1 in blood|blood-wasm) echo blood;; *-js) echo node;; *-go) echo go;; *-cpp) echo "${CXX:-g++}";; *-python) echo python3;; *-php) echo php;; *-java) echo javac;; *) echo cargo;; esac; }
one() {
  local b=$1 d=$ROOT/out/$1
  if ! command -v "$(need "$b")" > /dev/null; then echo "skip $b: no $(need "$b")"; return 0; fi
  mkdir -p "$d"; find "$d" -mindepth 1 -maxdepth 1 ! -name target -exec rm -rf {} +
  case $b in
    *-wasm) wasm "${b%-wasm}" "$d";;
    *-wasi) wasi "${b%-wasi}" "$d";;
    blood) (cd blood && blood build --release -o "$d/taulu") && echo "$d/taulu" > "$d/run";;
    rust) cargo_ rust "$d";;
    rangerrs-cargo) cargo_ ranger-rs "$d";;
    rangerrs-*) ranger "$ROOT/ranger-rs/src/main.rs" "${b#rangerrs-}" "$d";;
    ranger-*) ranger "$ROOT/ranger/src/main.rgr" "${b#ranger-}" "$d";;
    *) echo "unknown build $b"; return 1;;
  esac > "$d/build.log" 2>&1
  if [ -f "$d/run" ]; then echo "ok   $b"; else echo "FAIL $b"; tail -15 "$d/build.log"; return 1; fi
}
export -f one ranger wasm wasi cargo_ need; export ROOT RGRC
# shellcheck disable=SC2086
printf '%s\n' ${@:-$ALL} | xargs -P "${JOBS:-4}" -I{} bash -c 'one {}'
