# WebAssembly and sizes

Four WebAssembly modules, one from each source: Blood's own wasm32 target, `rust/` and
`ranger-rs/` with cargo, and `ranger/` as the Rust that Ranger writes from it. `wasm/taulu.mjs` loads
one; it works in Node and in a browser:

    const taulu = load(bytes);            // bytes of out/<build>/taulu.wasm
    taulu("SELECT 1 + 1 AS two;");        // "two\n2\n(1 rows)\n"

Each call starts from an empty database. `tests/run.py` runs the modules with the same scripts as the
other builds. `scripts/build.sh` makes two of each: `taulu.wasm` for speed (`-O3`) and
`taulu-small.wasm` for size (`-Oz`).

## With database files

`rust-wasi`, `rangerrs-wasi` and `ranger-wasi` are the program itself, with the database file, `--user` and SYNC, for
WASI (`wasm32-wasip1`). `wasm/wasi.mjs` gives it the few system calls it makes; `wasm/wasi-run.mjs` runs it in
Node, and `wasm/opfs.mjs` in a browser's Worker, with files in OPFS and Web Locks as file locks:

    const run = taulu(bytes);          // in a Worker
    await run("SYNC 'server.taulu'; SELECT COUNT(*) AS n FROM sales;", 'my.taulu', { user: 'alice', server: 'server.taulu' });

## Sizes

From `bench/size.mjs`. 1 kB is 1,000 bytes. Native programs are stripped; gzip and brotli are
what a web server would send. SQLite's WebAssembly is `sqlite3.wasm` of the official npm package
`@sqlite.org/sqlite-wasm` 3.55.0, without its JavaScript, and the native one is Ubuntu's
library 3.45.1.

| WebAssembly | kB | gzip | brotli |
| --- | --- | --- | --- |
| Blood | 295 | 109 | 88 |
| Blood, for size | 244 | 95 | 79 |
| Rust | 332 | 110 | 86 |
| Rust, for size | 187 | 76 | 64 |
| Ranger `.rs` | 250 | 87 | 70 |
| Ranger `.rs`, for size | 157 | 62 | 53 |
| Ranger `.rgr` | 389 | 120 | 93 |
| Ranger `.rgr`, for size | 242 | 85 | 71 |
| SQLite | 909 | 417 | 360 |

| Native, Linux x86-64 | kB | gzip | brotli |
| --- | --- | --- | --- |
| blood | 420 | 210 | 175 |
| rust | 614 | 304 | 254 |
| rangerrs-cargo | 675 | 314 | 257 |
| rangerrs-cpp | 641 | 255 | 201 |
| rangerrs-go | 2,084 | 933 | 773 |
| ranger-rust | 872 | 388 | 318 |
| ranger-cpp | 408 | 165 | 134 |
| ranger-go | 1,912 | 868 | 722 |
| SQLite, libsqlite3.so | 1,468 | 774 | 654 |

| Needs a runtime | kB | gzip | brotli |
| --- | --- | --- | --- |
| ranger-js | 106 | 22 | 19 |
| ranger-python | 98 | 21 | 19 |
| ranger-php | 124 | 23 | 20 |
| ranger-java, classes | 156 | 64 | 52 |
| rangerrs-js | 333 | 58 | 46 |
| rangerrs-python | 282 | 53 | 42 |
| rangerrs-php | 316 | 50 | 39 |
| rangerrs-java, classes | 294 | 111 | 87 |

SQLite does much more, so its size is not waste. The native programs also hold the standard
library of their language, and the C++ and SQLite builds use the system's shared libraries, which are not counted.

## Speed against SQLite's WebAssembly

`bench/wasm.mjs`, with the workloads of [SPEED.md](SPEED.md), everything in one Node 22 process.
The script goes in as text and the rows come back as text. SQLite runs it with one
`sqlite3_exec()`, which calls JavaScript once for each row; here the whole output comes at once. This matters only
for the 40,000 lookups, the only workload with many result rows. All results were the same as SQLite's.
Measured 2027-01-01 on the same shared machine as SPEED.md, best of four, milliseconds:

| Workload, ms | SQLite 3.55.0 | Blood | Rust | Ranger `.rs` | Ranger `.rgr` |
| --- | --- | --- | --- | --- | --- |
| load 70,000 rows | 67 | 243 | 109 | 94 | 633 |
| filter and sum | 3.5 | 5.1 | 5.5 | 3.8 | 16 |
| LIKE scan | 1.8 | 1.2 | 1.0 | 1.1 | 2.7 |
| group by, 20,000 groups | 23 | 23 | 8.9 | 9.9 | 48 |
| join on a key | 42 | 35 | 16 | 35 | 60 |
| left join without a key | 42 | 40 | 15 | 33 | 84 |
| correlated lookup | 35 | 37 | 20 | 18 | 49 |
| IN (query) | 17 | 13 | 6.8 | 5.8 | 27 |
| sort 50,000 rows | 41 | 54 | 29 | 48 | 91 |
| window running sum | 52 | 80 | 25 | 48 | 126 |
| recursive, 50,000 steps | 8.2 | 23 | 14 | 12 | 104 |
| 40,000 lookups by key | 150 | 249 | 134 | 138 | 369 |
| update every row | 7.1 | 19 | 10 | 6.9 | 62 |
| 40,000 single inserts | 73 | 225 | 93 | 92 | 710 |

The modules built for size, best of two:

| Workload, ms | SQLite 3.55.0 | Blood | Rust | Ranger `.rs` | Ranger `.rgr` |
| --- | --- | --- | --- | --- | --- |
| load 70,000 rows | 69 | 275 | 195 | 170 | 1041 |
| filter and sum | 3.8 | 7.4 | 8.4 | 7.0 | 38 |
| LIKE scan | 2.0 | 1.2 | 1.6 | 1.5 | 7.1 |
| group by, 20,000 groups | 24 | 27 | 14 | 16 | 80 |
| join on a key | 48 | 42 | 20 | 53 | 112 |
| left join without a key | 45 | 48 | 19 | 57 | 149 |
| correlated lookup | 36 | 44 | 36 | 36 | 116 |
| IN (query) | 17 | 12 | 11 | 10.0 | 59 |
| sort 50,000 rows | 41 | 58 | 36 | 65 | 167 |
| window running sum | 60 | 93 | 41 | 79 | 225 |
| recursive, 50,000 steps | 9.8 | 34 | 28 | 24 | 193 |
| 40,000 lookups by key | 180 | 335 | 218 | 250 | 820 |
| update every row | 8.9 | 25 | 14 | 15 | 119 |
| 40,000 single inserts | 93 | 274 | 147 | 172 | 1045 |

- The Ranger `.rgr` module is slow because of the Rust that Ranger writes: it copies and allocates much more
  than handwritten Rust, and is slower as a native program too (`ranger-rust` in SPEED.md).
- The caveats of [SPEED.md](SPEED.md) hold here too: this engine does far less than SQLite.
