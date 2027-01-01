# What the Ranger targets did differently

Found by running the same engine on every target with `ranger-compiler` 4.2.0.
[4.3.0](https://github.com/terotests/Ranger/releases/tag/v4.3.0) fixes them
([PR #1365](https://github.com/terotests/Ranger/pull/1365), [#1366](https://github.com/terotests/Ranger/pull/1366)),
and this repository now builds with it. "Here" says what is left of each workaround.

| Source | Target | What happens | Here | State |
| --- | --- | --- | --- | --- |
| `.rs` | C++, PHP | `self.tables[t].idx[c].insert(k, v)`, where `idx` is a `Vec<HashMap<…>>`, inserts into a copy of the map. The insert is lost without an error | nothing left | fixed in 4.3.0 |
| `.rs` | Go | `for _x in v.iter()` with an unused variable: Go refuses the unused index (`declared and not used`) | `for _ in 0..v.len()` stays, it reads as well | fixed in 4.3.0 |
| `.rs` | Go, C++ | `native!` code cannot name the package or header it needs | removed: the source names them | fixed in 4.3.0, `go_import:` and `cpp_import:` arms |
| `.rs` | Rust | the `rust` arm of `native!` must be a string for Ranger and an expression for rustc | cargo compiles the source directly | fixed in 4.3.0 |
| `.rgr` | Rust | a method named `func` is declared as `func` and called as `_func` | nothing left | fixed in 4.3.0 |
| `.rgr` | Python | `idiv` and `%` round down for negative numbers, the other targets towards zero | removed: `idiv` and `%` are used as they are | `%` fixed in 4.3.0; `idiv` was right |
| `.rgr` | Scala | `continue` in a `for` loop is not supported | not built | fixed in 4.3.0, checked by reading the output only |
| `.rgr` | Rust | `this.f((itemAt this.cx.list i))`: the list stays borrowed during the call, and rustc refuses it when `f` changes `this` | the item in a local first | not reproduced with the current compiler |
| `.rgr` | Rust | `for list c:T i` copies each `c` with everything in it when `T` is a plain value class. Inside another loop this made window functions 19 s instead of 0.1 s for 50,000 rows | the loop over the big objects stays outside | fixed in 4.3.0, for loops like this one |
| `.rgr` | PHP | `a == b` of two strings is PHP's loose `==`, which compares numeric strings as numbers: `'0' == '00'` and `'1e1' == '10'` are true | removed: equality is `==`. `Val.cmpText` stays for the order of texts | fixed in 4.3.0 |
| `.rs` | Go | `native!` code cannot import `syscall`, so it has no `flock` | removed: Go calls `syscall.Flock` | fixed in 4.3.0, `go_import:` arms |
| `.rgr`, `.rs` | all | the standard library reads and writes whole files only: no appending at an offset, `fsync` or lock | `vfs` defines them with a template (`.rgr`) or `native!` arm (`.rs`) per target; JavaScript and Java have no `flock` and do not lock | by design |
