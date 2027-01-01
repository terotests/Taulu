# Speed against SQLite

`bench/speed.py` gives the same script to each build and to the `sqlite3` shell
(3.45.1, `:memory:`) and checks that the results are the same. Tables: 20,000 customers and
50,000 orders. A query's time is that of a script that loads the tables and repeats the
query, minus a script that only loads them, divided by the repeats. The two rows with
40,000 statements are the time of all of them, parsing included. Measured 2027-01-01 on a shared
2.1 GHz Xeon cloud machine, so differences under about 20 % mean nothing, and the load row and the two
rows of 40,000 statements vary more than the others.

Milliseconds, best of four:

| Workload, ms | SQLite | Blood | Rust | Ranger `.rs`, cargo | Ranger `.rgr`, JS | Ranger `.rs`, JS |
| --- | --- | --- | --- | --- | --- | --- |
| load 70,000 rows | 101 | 76 | 105 | 98 | 341 | 391 |
| filter and sum | 3.3 | 3.8 | 4.5 | 3.1 | 8.0 | 10 |
| LIKE scan | 1.0 | 0.9 | 0.9 | 0.9 | 2.5 | 85 |
| group by, 20,000 groups | 13 | 9.2 | 11 | 10 | 65 | 42 |
| join on a key | 30 | 14 | 16 | 27 | 72 | 87 |
| left join without a key | 32 | 15 | 11 | 32 | 85 | 85 |
| correlated lookup | 29 | 15 | 16 | 16 | 82 | 67 |
| IN (query) | 11 | 7.0 | 5.9 | 7.2 | 29 | 19 |
| sort 50,000 rows | 30 | 34 | 25 | 46 | 127 | 174 |
| window running sum | 40 | 42 | 32 | 51 | 143 | 174 |
| recursive, 50,000 steps | 6.9 | 8.2 | 8.1 | 12 | 34 | 33 |
| 40,000 lookups by key | 214 | 81 | 103 | 119 | 328 | 435 |
| update every row | 7.2 | 11 | 8.6 | 7.1 | 42 | 25 |
| 40,000 single inserts | 75 | 62 | 91 | 85 | 301 | 316 |

The other Ranger targets, best of two:

| Workload, ms | ranger-go | ranger-cpp | ranger-rust | ranger-java | rangerrs-go | rangerrs-cpp | rangerrs-java |
| --- | --- | --- | --- | --- | --- | --- | --- |
| load 70,000 rows | 305 | 391 | 415 | 396 | 592 | 554 | 692 |
| filter and sum | 12 | 27 | 20 | 14 | 7.8 | 14 | 19 |
| LIKE scan | 2.3 | 4.5 | 4.0 | 4.7 | 1.6 | 2.6 | 5.4 |
| group by, 20,000 groups | 50 | 60 | 62 | 51 | 25 | 28 | 58 |
| join on a key | 71 | 95 | 92 | 78 | 90 | 85 | 78 |
| left join without a key | 63 | 92 | 93 | 71 | 85 | 75 | 76 |
| correlated lookup | 74 | 78 | 73 | 85 | 68 | 48 | 71 |
| IN (query) | 26 | 52 | 40 | 37 | 14 | 21 | 34 |
| sort 50,000 rows | 68 | 130 | 98 | 124 | 79 | 118 | 186 |
| window running sum | 117 | 183 | 152 | 108 | 111 | 110 | 186 |
| recursive, 50,000 steps | 30 | 40 | 41 | 56 | 20 | 36 | 46 |
| 40,000 lookups by key | 281 | 286 | 355 | 446 | 633 | 390 | 4,316 |
| update every row | 32 | 90 | 121 | 35 | 22 | 25 | 22 |
| 40,000 single inserts | 179 | 211 | 242 | 273 | 543 | 366 | 1,873 |

Python and PHP are not in the table; they are several times slower.

## What to read from it

- The engine does far less than SQLite: 32-bit integers and text, no files, no concurrent use, no
  collations, no indexes other than on PRIMARY KEY and UNIQUE columns. Rows are
  plain arrays in memory, which SQLite's pages are not. That it keeps up is because of
  that, not because it is a better database.
- Joins on equality use a hash table here. SQLite walks a B-tree, and builds one first
  when the column has no index.
- The plan is fixed: sources are joined in the order they are written. SQLite chooses the
  order, and wins where the order written is a bad one. That is not measured here.
- `LIKE` is slow in the JavaScript build of the `.rs` source (85 ms, 3 ms from `.rgr`).
