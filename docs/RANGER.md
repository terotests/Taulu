# What the Ranger targets did differently

Found by running the same engine on every target with `ranger-compiler` 4.2.0.
Each has a workaround in this repository. [Ranger PR #1365](https://github.com/terotests/Ranger/pull/1365)
fixes those marked so; the workarounds stay until a version with them is on npm.

| Source | Target | What happens | Workaround | State |
| --- | --- | --- | --- | --- |
| `.rs` | C++, PHP | `self.tables[t].idx[c].insert(k, v)`, where `idx` is a `Vec<HashMap<…>>`, inserts into a copy of the map. The insert is lost without an error | the map is a field of a struct (`KeySet`) | fixed |
| `.rs` | Go | `for _x in v.iter()` with an unused variable: Go refuses the unused index (`declared and not used`) | `for _ in 0..v.len()` | fixed |
| `.rs` | Go, C++ | `native!` code cannot name the package or header it needs | `scripts/build.sh` adds `os` and `<fstream>` | fixed, `go_import:` and `cpp_import:` arms |
| `.rs` | Rust | the `rust` arm of `native!` must be a string for Ranger and an expression for rustc | not built; cargo compiles the source directly | fixed |
| `.rgr` | Rust | a method named `func` is declared as `func` and called as `_func` | the method is named `callFn` | fixed |
| `.rgr` | Python | `idiv` and `%` round down for negative numbers, the other targets towards zero | `Exec.quot` | `%` fixed; `idiv` was right |
| `.rgr` | Scala | `continue` in a `for` loop is not supported | not built | fixed, checked by reading the output only |
| `.rgr` | Rust | `this.f((itemAt this.cx.list i))`: the list stays borrowed during the call, and rustc refuses it when `f` changes `this` | the item in a local first | not reproduced with the current compiler |
| `.rgr` | Rust | `for list c:T i` copies each `c` with everything in it when `T` is a plain value class. Inside another loop this made window functions 19 s instead of 0.1 s for 50,000 rows | the loop over the big objects outside | fixed in [#1366](https://github.com/terotests/Ranger/pull/1366), for loops like this one |
| `.rgr` | PHP | `a == b` of two strings is PHP's loose `==`, which compares numeric strings as numbers: `'0' == '00'` and `'1e1' == '10'` are true | texts are compared unit by unit (`Val.cmpText`), never with `==` | fixed in [#1366](https://github.com/terotests/Ranger/pull/1366) |
| `.rs` | Go | `native!` code cannot import `syscall`, so it has no `flock` | Go runs `/usr/bin/flock` on the open file it passes on; the lock belongs to the open file, so it stays when `flock` exits | `go_import:` arms now exist; not used yet |
| `.rgr`, `.rs` | all | the standard library reads and writes whole files only: no appending at an offset, `fsync` or lock | `vfs` defines them with a template (`.rgr`) or `native!` arm (`.rs`) per target; JavaScript and Java have no `flock` and do not lock | by design |
