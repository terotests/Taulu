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
| `.rgr` | Rust | `Constructor () { this.clear() }` in a class whose methods take `__self_rc`: the constructor calls `Engine::clear(__self_rc)`, which does not exist yet, and rustc refuses it (4.4.0, round 10) | the method's body written out in the constructor | open |
| `.rgr`, `.rs` | all | the standard library reads and writes whole files only: no appending at an offset, `fsync` or lock | `vfs` defines them with a template (`.rgr`) or `native!` arm (`.rs`) per target; JavaScript and Java have no `flock` and do not lock | by design |

## 64-bit integers (round 7)

Ranger's `int` is 64 bits on Go, Rust,
Python and PHP, **32 bits on C++ and Java**, and a double (exact only to 2^53) in
JavaScript. With it `SELECT 2147483647 + 1` printed 2147483648, −2147483648 or crashed,
depending on the build. Ranger 4.4 adds an exact 64-bit integer:

| | `.rgr` | `.rs` |
| --- | --- | --- |
| the type | `i64` | `long` (in `ranger::prelude`, `i64` for cargo) |
| C++ / Java / Go / Rust | `int64_t` / `long` / `int64` / `i64` | the same |
| JavaScript | a number while the value is a safe integer, a BigInt past 2^53 | the same |

- Use it for every SQL integer: the value, literals read by the lexer, sums, the
  positions SUBSTR, LIMIT and window frames compute. Keep `int` for indexes, lengths and
  counters that cannot pass 2^31.
- `+ - * % idiv` (`.rs`: `+ - * / %`) with an i64 operand give an i64. An expression of
  `int`s only is still computed as `int`, also when the result goes into an i64: in
  `def x:i64 (a * b)` with `a`, `b` ints, C++ and Java multiply in 32 bits. Put one operand
  in an i64 first.
- An i64 stands wherever an int is expected, but in JavaScript a BigInt then reaches code
  that expects a number (an array index, `substring`, a loop bound) and throws "Cannot mix
  BigInt and other types". Narrow to `int` only values known to be small.
- Overflow wraps in C++, Java, Go, Rust and JavaScript, grows without bound in Python and
  becomes a float in PHP. So check before computing: `(b > 0) && (a > (9223372036854775807 - b))`
  for `a + b`, and the like for `-` and `*`, never after.
- Parse digits into an i64 yourself (`v * 10 + d`, or `v * 10 - d` counting down so that
  −9223372036854775808 fits); `to_int` / `str2int` go through a double in JavaScript.
  `"" + v` prints any i64 exactly. Use `0 - v` for a negation and compare for the sign;
  `abs` is not an i64 operator.
- Literals past 2^53 are exact since 4.4 (the compiler read them as doubles before).
