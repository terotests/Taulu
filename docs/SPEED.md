# Speed against SQLite

`bench/speed.py` gives the same script to each build and to the `sqlite3` shell
(3.45.1, `:memory:`) and checks that the results are the same. Tables: 20,000 customers and
50,000 orders. A query's time is that of a script that loads the tables and repeats the
query, minus a script that only loads them, divided by the repeats. The two rows with
40,000 statements are the time of all of them, parsing included. Measured 2027-01-02 in one run on a shared
2.1 GHz Xeon cloud machine, so differences under about 20 % mean nothing, and the load row and the two
rows of 40,000 statements vary more than the others.

The handwritten versions and SQLite, milliseconds, best of three:

| Workload, ms | SQLite | Blood | Rust |
| --- | --- | --- | --- |
| load 70,000 rows | 108 | 91 | 119 |
| filter and sum | 3.6 | 4.1 | 5.1 |
| LIKE scan | 1.5 | 0.9 | 0.9 |
| group by, 20,000 groups | 18 | 10 | 9.7 |
| join on a key | 39 | 14 | 15 |
| left join without a key | 37 | 14 | 11 |
| correlated lookup | 32 | 18 | 21 |
| IN (query) | 14 | 7.2 | 6.7 |
| sort 50,000 rows | 36 | 30 | 24 |
| window running sum | 45 | 38 | 31 |
| recursive, 50,000 steps | 8.8 | 11 | 13 |
| 40,000 lookups by key | 333 | 93 | 123 |
| update every row | 8.6 | 11 | 10 |
| 40,000 single inserts | 97 | 78 | 115 |

The two Ranger sources side by side on each target. The Rust column of the `.rs` source is that
source compiled by cargo directly, as strict `.rs` is also plain Rust:

| Workload, ms | Rust: `.rgr` | `.rs` | C++: `.rgr` | `.rs` | Go: `.rgr` | `.rs` | JS: `.rgr` | `.rs` | Java: `.rgr` | `.rs` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| load 70,000 rows | 283 | 122 | 154 | 194 | 255 | 487 | 342 | 482 | 451 | 738 |
| filter and sum | 8.4 | 3.4 | 7.0 | 8.8 | 12 | 8.6 | 7.3 | 11 | 14 | 17 |
| LIKE scan | 3.7 | 1.0 | 4.3 | 2.7 | 8.3 | 1.8 | 4.3 | 71 | 10 | 6.5 |
| group by, 20,000 groups | 28 | 9.8 | 22 | 11 | 40 | 19 | 65 | 38 | 62 | 54 |
| join on a key | 54 | 31 | 39 | 37 | 61 | 87 | 69 | 92 | 71 | 99 |
| left join without a key | 52 | 30 | 43 | 30 | 55 | 73 | 77 | 71 | 70 | 95 |
| correlated lookup | 40 | 23 | 32 | 32 | 69 | 64 | 91 | 69 | 72 | 89 |
| IN (query) | 18 | 7.1 | 14 | 9.2 | 22 | 11 | 29 | 24 | 39 | 39 |
| sort 50,000 rows | 56 | 41 | 33 | 52 | 61 | 68 | 100 | 155 | 121 | 158 |
| window running sum | 119 | 42 | 70 | 51 | 107 | 93 | 123 | 158 | 121 | 200 |
| recursive, 50,000 steps | 27 | 13 | 22 | 18 | 39 | 18 | 32 | 30 | 58 | 67 |
| 40,000 lookups by key | 257 | 130 | 169 | 257 | 281 | 537 | 386 | 318 | 527 | 3,891 |
| update every row | 38 | 9.1 | 21 | 11 | 32 | 24 | 46 | 28 | 30 | 39 |
| 40,000 single inserts | 240 | 106 | 145 | 191 | 239 | 405 | 281 | 237 | 309 | 1,727 |

Python and PHP are not in the table; they are several times slower.

All Ranger columns are from ranger-compiler 4.3.3. In a side-by-side run on the same machine 4.3.3 loads the tables in
149 and 195 ms in C++ (`.rgr` and `.rs`), 4.3.2 in 172 and 259 ms. 4.3.3 keeps `Result` values and small unchanging
objects in place where 4.3.2 made heap objects, and moves a value at its last use. The C++ and Rust builds were made with `-native-fast-alloc` (freed blocks go to lists for reuse and not back to the system)
and C++ with `-cpp-single-thread` (reference counts without atomics). The first round used
ranger-compiler 4.2.0 without these flags: loading took 391 ms in C++ and 415 ms in Rust, sorting
130 and 98 ms.

## Indexes

Round 5, measured 2027-01-02 in the same run, best of three (`bench/speed.py -w index -w correlated -w 'same with'`).
"Correlated lookup, no index" is `SELECT COUNT(*) FROM cust c WHERE (SELECT COUNT(*) FROM ord o
WHERE o.cust = c.id AND o.qty > 5) > 1`, where `ord.cust` has no index: every version builds a
temporary hash of `ord` once per statement. SQLite has no automatic index for a correlated subquery
and reads `ord` for each customer: 39 s for one run (measured 2027-01-01). The next row is the same after
`CREATE INDEX oc ON ord (cust)`.

| Workload, ms | SQLite | Blood | Rust | `.rs` cargo | `.rgr` JS | `.rgr` C++ | `.rgr` Rust | `.rgr` Go | `.rs` JS | `.rs` C++ | `.rs` Go |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| correlated lookup by key | 32 | 18 | 21 | 23 | 91 | 32 | 40 | 69 | 69 | 32 | 64 |
| correlated lookup, no index | 38,800 | 17 | 16 | 17 | 72 | 25 | 30 | 51 | 48 | 24 | 48 |
| same with CREATE INDEX | 26 | 16 | 23 | 20 | 94 | 33 | 47 | 64 | 62 | 31 | 61 |
| 20,000 lookups by indexed text | 214 | 47 | 74 | 66 | 245 | 94 | 141 | 202 | 306 | 130 | 299 |
| 2,000 updates by indexed column | 232 | 72 | 92 | 71 | 591 | 795 | 369 | 392 | 380 | 121 | 208 |

The last row changes about 100 rows per statement. It is slow in C++ from `.rgr` for the reason below:
each row is a heap object, and an UPDATE makes new ones.

## Why C++ from `.rgr` is slower than Rust

- The `.rgr` source makes an object on the heap of every token, value and row, 3 to 6 million
  for loading the tables, and every handle is counted. The handwritten Rust and the `.rs` source
  compiled by cargo keep values inside their vectors. Without the flags above about 45 % of
  the C++ time was `malloc` and `free`.
- JavaScript makes the same objects, but V8 takes them from a moving pointer and frees them in bulk, which is
  cheaper than `malloc`. That is why C++ was no faster than JavaScript in the first round. It
  now is faster on every row but the filter and `LIKE`, which are equal, and the 2,000 updates by an indexed column.
- The compiler added work of its own: objects passed by value (a count up and down per call),
  a `std::string` made for each `switch` case, and on Rust a clone of every returned value.
  PR #1365 removes these: 2-16 % on C++ and 2-7 % on Rust.
- C++ from the `.rs` source takes 1 to 1.8 times the time of the same source in cargo on most rows, and 2 to 2.7
  times on the filter, `LIKE` and the 40,000 lookups. Structs that change are still counted heap objects in C++
  where Rust keeps them inside their owner.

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
- `LIKE` is slow in the JavaScript build of the `.rs` source (71 ms, 4.3 ms from `.rgr`).

What each missing feature means in practice: [SQLiteComparison.md](SQLiteComparison.md).
