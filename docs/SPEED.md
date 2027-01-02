# Speed against SQLite

`bench/speed.py` gives the same script to each build and to the `sqlite3` shell
(3.45.1, `:memory:`) and checks that the results are the same. Tables: 20,000 customers and
50,000 orders. A query's time is that of a script that loads the tables and repeats the
query, minus a script that only loads them, divided by the repeats. The two rows with
40,000 statements are the time of all of them, parsing included. Measured 2027-01-01 on a shared
2.1 GHz Xeon cloud machine, so differences under about 20 % mean nothing, and the load row and the two
rows of 40,000 statements vary more than the others.

The handwritten versions and SQLite, milliseconds, best of three:

| Workload, ms | SQLite | Blood | Rust |
| --- | --- | --- | --- |
| load 70,000 rows | 103 | 80 | 111 |
| filter and sum | 3.3 | 3.0 | 4.3 |
| LIKE scan | 1.0 | 0.8 | 0.7 |
| group by, 20,000 groups | 14 | 11 | 9.9 |
| join on a key | 34 | 14 | 16 |
| left join without a key | 26 | 15 | 9.6 |
| correlated lookup | 29 | 15 | 16 |
| IN (query) | 11 | 7.5 | 5.1 |
| sort 50,000 rows | 31 | 39 | 24 |
| window running sum | 40 | 41 | 31 |
| recursive, 50,000 steps | 3.6 | 7.3 | 11 |
| 40,000 lookups by key | 295 | 79 | 104 |
| update every row | 5.3 | 11 | 9.9 |
| 40,000 single inserts | 77 | 62 | 96 |

The two Ranger sources side by side on each target. The Rust column of the `.rs` source is that
source compiled by cargo directly, as strict `.rs` is also plain Rust:

| Workload, ms | Rust: `.rgr` | `.rs` | C++: `.rgr` | `.rs` | Go: `.rgr` | `.rs` | JS: `.rgr` | `.rs` | Java: `.rgr` | `.rs` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| load 70,000 rows | 241 | 95 | 160 | 227 | 258 | 581 | 353 | 371 | 388 | 652 |
| filter and sum | 10 | 3.0 | 7.8 | 10 | 13 | 8.0 | 7.1 | 11 | 15 | 16 |
| LIKE scan | 2.4 | 1.0 | 4.7 | 2.6 | 3.0 | 1.6 | 2.9 | 86 | 4.8 | 5.6 |
| group by, 20,000 groups | 37 | 12 | 32 | 16 | 39 | 20 | 66 | 40 | 55 | 61 |
| join on a key | 63 | 28 | 57 | 52 | 68 | 84 | 65 | 92 | 74 | 75 |
| left join without a key | 57 | 35 | 56 | 44 | 65 | 83 | 82 | 75 | 74 | 81 |
| correlated lookup | 50 | 17 | 41 | 27 | 76 | 64 | 86 | 67 | 80 | 74 |
| IN (query) | 24 | 7.4 | 19 | 6.5 | 25 | 12 | 30 | 21 | 35 | 39 |
| sort 50,000 rows | 57 | 45 | 42 | 75 | 66 | 78 | 121 | 167 | 123 | 184 |
| window running sum | 125 | 46 | 111 | 70 | 108 | 108 | 136 | 179 | 114 | 199 |
| recursive, 50,000 steps | 31 | 13 | 21 | 18 | 31 | 17 | 28 | 31 | 51 | 43 |
| 40,000 lookups by key | 209 | 122 | 144 | 266 | 273 | 609 | 253 | 366 | 441 | 4,494 |
| update every row | 54 | 7.4 | 31 | 13 | 33 | 22 | 41 | 23 | 33 | 30 |
| 40,000 single inserts | 250 | 89 | 146 | 157 | 216 | 424 | 269 | 291 | 239 | 1,973 |

Python and PHP are not in the table; they are several times slower.

The two C++ columns, also in the table of indexes below, were measured again with ranger-compiler 4.3.2 after round 6.
It makes a counted pointer one word and creates no object for an unset `Result` value (load: 234 and 349 ms with 4.3.0,
187 and 306 ms with 4.3.1, 160 and 227 ms now). The other
Ranger columns are from 4.3.0. The C++ and Rust builds were made with `-native-fast-alloc` (freed blocks go to lists for reuse and not back to the system)
and C++ with `-cpp-single-thread` (reference counts without atomics). The first round used
ranger-compiler 4.2.0 without these flags: loading took 391 ms in C++ and 415 ms in Rust, sorting
130 and 98 ms.

## Indexes

Round 5, measured 2027-01-01 the same way, best of three (`bench/speed.py -w index -w correlated -w 'same with'`).
"Correlated lookup, no index" is `SELECT COUNT(*) FROM cust c WHERE (SELECT COUNT(*) FROM ord o
WHERE o.cust = c.id AND o.qty > 5) > 1`, where `ord.cust` has no index: every version builds a
temporary hash of `ord` once per statement. SQLite has no automatic index for a correlated subquery
and reads `ord` for each customer: 39 s for one run. The next row is the same after
`CREATE INDEX oc ON ord (cust)`.

| Workload, ms | SQLite | Blood | Rust | `.rs` cargo | `.rgr` JS | `.rgr` C++ | `.rgr` Rust | `.rgr` Go | `.rs` JS | `.rs` C++ | `.rs` Go |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| correlated lookup by key | 34 | 17 | 23 | 23 | 101 | 41 | 53 | 68 | 66 | 27 | 74 |
| correlated lookup, no index | 38,800 | 17 | 17 | 19 | 82 | 28 | 41 | 48 | 54 | 12 | 54 |
| same with CREATE INDEX | 25 | 17 | 22 | 21 | 77 | 39 | 50 | 57 | 64 | 24 | 67 |
| 20,000 lookups by indexed text | 201 | 54 | 72 | 77 | 239 | 100 | 166 | 135 | 263 | 155 | 333 |
| 2,000 updates by indexed column | 228 | 85 | 98 | 79 | 549 | 520 | 487 | 382 | 349 | 179 | 268 |

The last row changes about 100 rows per statement. It is slow in C++ from `.rgr` for the reason below:
each row is a heap object, and an UPDATE makes new ones.

## Why C++ from `.rgr` is slower than Rust

- The `.rgr` source makes an object on the heap of every token, value and row, 3 to 6 million
  for loading the tables, and every handle is counted. The handwritten Rust and the `.rs` source
  compiled by cargo keep values inside their vectors. Without the flags above about 45 % of
  the C++ time was `malloc` and `free`.
- JavaScript makes the same objects, but V8 takes them from a moving pointer and frees them in bulk, which is
  cheaper than `malloc`. That is why C++ was no faster than JavaScript in the first round. It
  now is on most rows; the filter and the window row are still slower.
- The compiler added work of its own: objects passed by value (a count up and down per call),
  a `std::string` made for each `switch` case, and on Rust a clone of every returned value.
  PR #1365 removes these: 2-16 % on C++ and 2-7 % on Rust.
- C++ from the `.rs` source still is two to four times slower than the same source in cargo. The likely reason, not
  profiled yet, is that struct values are copied or counted where Rust moves or borrows them.

## What to read from it

- The engine does far less than SQLite: 32-bit integers and text, no collations, and hash indexes only,
  so ranges and `ORDER BY` read the whole table. Since round 4 it has a database file that several
  processes share (transactions one after another, under `flock`), but the file is a log that is read
  whole into memory when a process starts. Rows are plain arrays in memory, which SQLite's pages are
  not. That it keeps up is because of that, not because it is a better database. These tables are
  `:memory:` in both; with a file, see the [README](../README.md#database-file).
- Joins on equality use a hash table here. SQLite walks a B-tree, and builds one first
  when the column has no index.
- The plan is fixed: sources are joined in the order they are written. SQLite chooses the
  order, and wins where the order written is a bad one. That is not measured here.
- `LIKE` is slow in the JavaScript build of the `.rs` source (86 ms, 2.9 ms from `.rgr`).

What each missing feature means in practice: [SQLiteComparison.md](SQLiteComparison.md).
