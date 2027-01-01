# Taulu

An in-memory SQL engine, written four times from one specification: in
[Blood](blood), in [Rust](rust), in [Ranger](ranger) (`.rgr`) and in Ranger's
strict Rust form ([`.rs`](ranger-rs)). The two Ranger versions are also compiled
to other languages and tested there. All code is written by an AI agent, and the
tokens each language costs are measured for every feature: [docs/TOKENS.md](docs/TOKENS.md).

What the engine does is in [docs/SPEC.md](docs/SPEC.md): joins, grouping,
correlated subqueries, set operations, constraints, transactions, and errors
found before a statement runs.

| Source | Builds |
| --- | --- |
| `blood/` | `blood` |
| `rust/` | `rust` |
| `ranger/taulu.rgr` | `ranger-js`, `-go`, `-cpp`, `-rust`, `-python`, `-php`, `-java` |
| `ranger-rs/src/main.rs` | `rangerrs-cargo`, and through Ranger `rangerrs-js`, `-go`, `-cpp`, `-python`, `-php`, `-java` |

## Build and test

    scripts/build.sh                  # every build whose toolchain is installed
    scripts/build.sh rust ranger-go   # only these
    tests/run.py                      # all builds in out/, 20 random scripts
    tests/run.py -n 200 rust          # one build, 200 random scripts

The Ranger compiler comes from npm (`ranger-compiler`); set `RGRC` to use another
one. A build runs `input.sql` from the current directory: `cd` to the script's
folder and run the command in `out/<build>/run`.

`tests/gen.py` writes random scripts. SQLite, through Python, computes the right
answers of the queries; constraints, transactions and errors are modelled in the
generator. `tests/cases.py` has the cases the generator does not reach. The engine
itself uses no SQL library.

Differences between Ranger's targets that came up here are in
[docs/RANGER.md](docs/RANGER.md).
