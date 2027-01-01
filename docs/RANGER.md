# What the Ranger targets did differently

Found by running the same engine on every target with `ranger-compiler` 4.2.0.
Each has a workaround in this repository.

| Source | Target | What happens | Workaround |
| --- | --- | --- | --- |
| `.rs` | C++, PHP | `self.tables[t].idx[c].insert(k, v)`, where `idx` is a `Vec<HashMap<…>>`, inserts into a copy of the map. The insert is lost without an error | the map is a field of a struct (`KeySet`) |
| `.rs` | Go | `for _x in v.iter()` with an unused variable: Go refuses the unused index (`declared and not used`) | `for _ in 0..v.len()` |
| `.rs` | Go, C++ | `native!` code cannot name the package or header it needs | `scripts/build.sh` adds `os` and `<fstream>` |
| `.rs` | Rust | the `rust` arm of `native!` must be a string for Ranger and an expression for rustc | not built; cargo compiles the source directly |
| `.rgr` | Rust | a method named `func` is declared as `func` and called as `_func` | the method is named `callFn` |
| `.rgr` | Python | `idiv` and `%` round down for negative numbers, the other targets towards zero | `Exec.quot` |
| `.rgr` | Scala | `continue` in a `for` loop is not supported | not built |
| `.rgr` | Rust | `this.f((itemAt this.cx.list i))`: the list stays borrowed during the call, and rustc refuses it when `f` changes `this` | the item in a local first |
| `.rgr` | Rust | `for list c:T i` copies each `c` with everything in it when `T` is a plain value class. Inside another loop this made window functions 19 s instead of 0.1 s for 50,000 rows | the loop over the big objects outside |
