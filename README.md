# Taulu

An SQL engine, in memory or in a file that several processes share, written four times from one specification: in
[Blood](blood), in [Rust](rust), in [Ranger](ranger) (`.rgr`) and in Ranger's
strict Rust form ([`.rs`](ranger-rs)). The two Ranger versions are also compiled
to other languages and tested there. All code is written by an AI agent, and the
tokens each language costs are measured for every feature: [docs/TOKENS.md](docs/TOKENS.md).

All four have [the same files and the same kind of unit tests](docs/STRUCTURE.md),
and every build passes the same tests against SQLite.

**Try it in the browser:** [terotests.github.io/Taulu](https://terotests.github.io/Taulu/), a playground
with example data, charts and CSV import, running the WebAssembly builds ([playground/](playground)).

## What it can do

The full description is [docs/SPEC.md](docs/SPEC.md). In short:

- **Tables:** `CREATE TABLE`, `DROP TABLE`, types `INT` and `TEXT`, NULL,
  `PRIMARY KEY`, `UNIQUE`, `NOT NULL`, `DEFAULT`, `CHECK`, and foreign keys with `ON DELETE` /
  `ON UPDATE` `CASCADE`, `SET NULL`, `RESTRICT` and `NO ACTION`
- **Indexes:** `CREATE [UNIQUE] INDEX` on one or more columns, `DROP INDEX`; `WHERE c = value`,
  correlated subqueries, UPDATE and DELETE find rows through them. A correlated lookup on a column
  without an index builds a temporary hash once per statement
- **Changes:** `INSERT` (values or a query), `UPDATE`, `DELETE`; a statement that fails changes nothing
- **Transactions:** `BEGIN`, `COMMIT`, `ROLLBACK`, which also undoes CREATE and DROP
- **Database file:** `taulu db.taulu` keeps the database in a file; several processes can use it at
  the same time, and their transactions run one after another (`flock`). The file is the same for
  every version, and a crash in the middle of a commit leaves the file as it was before it
- **Compaction:** `VACUUM` rewrites the file as one record of the data (written aside, then renamed
  over it, so a crash leaves the old file), and a commit does it by itself when the file has grown
  past 1 MiB and twice the data. Other processes notice the new file and read it.
- **Library interface:** each version has a module `api`: `open(path, user)`, `run(sql, values)` with
  `?` parameters (a value never becomes SQL text) and typed results, `close`. `taulu --api` runs it
  from another program, with requests and results in the file's length-prefixed value form
- **Users and row-level security:** `CREATE ROLE`, `CREATE USER`, and `CREATE POLICY … USING (cond)`,
  which says which rows a role sees and changes, everywhere the table is read or changed
- **Offline copies:** `SYNC 'server.taulu'` makes a copy with only the rows its user may read. It works
  without the server; the transactions wait in the copy's log, and the next SYNC puts each on
  the server whole or hands it back in `taulu_rejected`. Also in a browser (Worker and OPFS)
- **Integers** are exact 64-bit in every build, also in JavaScript; a literal or result past them is
  `error: overflow`, and a statement nested past 500 levels is `error: syntax`, never a crash
- **Text** is UTF-8: `LENGTH`, `SUBSTR` and `LIKE` count characters, and texts sort by code point
- **Queries:** `SELECT`, `DISTINCT`, `WHERE`, `ORDER BY`, `LIMIT`/`OFFSET`, `INNER`, `LEFT` and
  `CROSS JOIN`, subqueries in FROM and in expressions, correlated ones too
- **Grouping:** `GROUP BY`, `HAVING`, `COUNT`, `COUNT(DISTINCT)`, `SUM`, `AVG`, `MIN`, `MAX`
- **Set operations:** `UNION`, `UNION ALL`, `EXCEPT`, `INTERSECT`
- **WITH:** named queries and `WITH RECURSIVE`, where `LIMIT` also ends an endless recursion
- **Views:** `CREATE VIEW`, `DROP VIEW`
- **Window functions:** `ROW_NUMBER`, `RANK`, `DENSE_RANK`, `NTILE`, `LAG`, `LEAD`, `FIRST_VALUE`,
  `LAST_VALUE` and the aggregates, with `PARTITION BY`, `ORDER BY` and `ROWS BETWEEN`
- **Expressions:** three-valued logic, `CASE`, `IN`, `BETWEEN`, `LIKE`, `EXISTS`, `||`, `LENGTH`, `UPPER`,
  `LOWER`, `SUBSTR`, `ABS`, `COALESCE`, `NULLIF`
- **Errors** are found before a statement runs: syntax, unknown or ambiguous names, types, wrong grouping,
  wrong number of values

```sql
WITH totals AS (SELECT city, SUM(price) AS s FROM orders GROUP BY city)
SELECT city, s, RANK() OVER (ORDER BY s DESC) AS place FROM totals ORDER BY place;
```

**Not there:** decimals and dates, ordered indexes (ranges and ORDER BY do not use an index), `ALTER TABLE`,
`RIGHT` and `FULL JOIN`, `GROUP BY` an expression, prepared statements, and the library interface in WebAssembly (the playground still runs whole scripts). The file is read whole into memory
when a process starts; `VACUUM` (also by itself, when the file is twice the data) keeps it near the size of the data; see [docs/STORAGE.md](docs/STORAGE.md). What each gap means in practice, next to SQLite: [docs/SQLiteComparison.md](docs/SQLiteComparison.md).

## Speed against SQLite

Milliseconds, 20,000 customers and 50,000 orders in memory. How it is measured, the other
Ranger targets and what the numbers do not say: [docs/SPEED.md](docs/SPEED.md).

| Workload, ms | SQLite | Blood | Rust | Ranger `.rs`, cargo | Ranger `.rgr`, Rust | Ranger `.rgr`, C++ | Ranger `.rs`, C++ | Ranger `.rgr`, JS | Ranger `.rs`, JS |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| load 70,000 rows | 108 | 91 | 119 | 122 | 283 | 154 | 194 | 342 | 482 |
| filter and sum | 3.6 | 4.1 | 5.1 | 3.4 | 8.4 | 7.0 | 8.8 | 7.3 | 11 |
| LIKE scan | 1.5 | 0.9 | 0.9 | 1.0 | 3.7 | 4.3 | 2.7 | 4.3 | 71 |
| group by, 20,000 groups | 18 | 10 | 9.7 | 9.8 | 28 | 22 | 11 | 65 | 38 |
| join on a key | 39 | 14 | 15 | 31 | 54 | 39 | 37 | 69 | 92 |
| left join without a key | 37 | 14 | 11 | 30 | 52 | 43 | 30 | 77 | 71 |
| correlated lookup | 32 | 18 | 21 | 23 | 40 | 32 | 32 | 91 | 69 |
| IN (query) | 14 | 7.2 | 6.7 | 7.1 | 18 | 14 | 9.2 | 29 | 24 |
| sort 50,000 rows | 36 | 30 | 24 | 41 | 56 | 33 | 52 | 100 | 155 |
| window running sum | 45 | 38 | 31 | 42 | 119 | 70 | 51 | 123 | 158 |
| recursive, 50,000 steps | 8.8 | 11 | 13 | 13 | 27 | 22 | 18 | 32 | 30 |
| 40,000 lookups by key | 333 | 93 | 123 | 130 | 257 | 169 | 257 | 386 | 318 |
| update every row | 8.6 | 11 | 10 | 9.1 | 38 | 21 | 11 | 46 | 28 |
| 40,000 single inserts | 97 | 78 | 115 | 106 | 240 | 145 | 191 | 281 | 237 |

The handwritten versions and the `.rs` source in cargo are mostly as fast as SQLite or faster on these
queries. Rust and C++ written by Ranger mostly take one to four times SQLite's time, JavaScript mostly
two to six times SQLite's time, apart from `LIKE` in the `.rs` source. SQLite does much more, and it
also chooses the join order, which this engine does not.

With indexes (round 5; all numbers and the other targets in [docs/SPEED.md](docs/SPEED.md#indexes)):

| Workload, ms | SQLite | Blood | Rust | Ranger `.rs`, cargo | Ranger `.rgr`, Rust | Ranger `.rgr`, C++ | Ranger `.rs`, C++ | Ranger `.rgr`, JS | Ranger `.rs`, JS |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| correlated lookup, no index | 38,800 | 17 | 16 | 17 | 30 | 25 | 24 | 72 | 48 |
| same with CREATE INDEX | 26 | 16 | 23 | 20 | 47 | 33 | 31 | 94 | 62 |
| 20,000 lookups by indexed text | 214 | 47 | 74 | 66 | 141 | 94 | 130 | 245 | 306 |
| 2,000 updates by indexed column | 232 | 72 | 92 | 71 | 369 | 795 | 121 | 591 | 380 |

The first row is a correlated subquery on a column without an index: this engine hashes the table once
per statement, SQLite reads it again for every outer row.

## Database file

`taulu db.taulu` runs `input.sql` against the file. The file is a log of committed
transactions: the rows each one added and removed, and its CREATE and DROP statements. Opening
reads the log into memory; a commit appends one record and `fsync`s it, under the file's lock.
`VACUUM` rewrites the file as one record of the data, and a commit does that by itself when the
file has grown to twice that. Why it is built so, and the way to readers without a lock, and the browser (OPFS and
Web Locks): [docs/STORAGE.md](docs/STORAGE.md).

Milliseconds for a whole process, 70,000 rows, SQLite 3.45 with its defaults (`bench/storage_speed.py`):

| Workload, ms | SQLite | Blood | Rust | Ranger `.rs`, cargo | Ranger `.rgr`, Go | Ranger `.rgr`, JS | Ranger `.rs`, JS |
| --- | --- | --- | --- | --- | --- | --- | --- |
| load 70,000 rows, one commit | 96 | 100 | 138 | 144 | 281 | 395 | 627 |
| open and count | 2.5 | 39 | 78 | 55 | 119 | 279 | 342 |
| 1,000 single inserts, each a commit | 536 | 142 | 195 | 175 | 204 | 463 | 537 |
| 100 transactions of 100 updates | 108 | 93 | 172 | 135 | 237 | 492 | 609 |
| update every row, one commit | 21 | 91 | 163 | 125 | 278 | 510 | 565 |
| file after loading, MB | 3.0 | 2.7 | 2.7 | 2.7 | 2.7 | 2.7 | 2.7 |

A commit is one append and one `fsync`, where SQLite writes its journal and the pages and syncs
several times, so small commits are faster. Opening reads the whole log, where SQLite reads only
the pages a query needs, so opening a large database is slower. An update writes the old and the
new row, so the log grows, until it is twice the data and compacts itself.

## Offline copies

    taulu server.taulu                # admin: tables, roles, users, policies
    taulu my.taulu --user alice       # SYNC 'server.taulu'; then work offline, SYNC again when online

The server checks the policies again on every pushed transaction. A transaction made from rows that
somebody has changed since is rejected whole: the change that reached the server first stands, and
the statements come back in `taulu_rejected` with the reason. A SYNC that is cut off in the middle can
be run again; no transaction is applied twice. The server is a file the program can open, so for now
SYNC works on one machine (or one browser); [docs/STORAGE.md](docs/STORAGE.md) says what a network needs.

With 20,000 rows on the server, of which the user may read 5,000 (`bench/sync_speed.py`), ms with starting
the program:

| | Blood | Rust | Ranger `.rs`, cargo | Ranger `.rgr`, Rust | Ranger `.rgr`, C++ | Ranger `.rgr`, JS | Rust, WASI in Node |
| --- | --- | --- | --- | --- | --- | --- | --- |
| First SYNC (makes the copy) | 34 | 54 | 43 | 147 | 76 | 234 | 92 |
| Statistics offline, `GROUP BY` | 9 | 15 | 17 | 52 | 31 | 118 | 64 |
| SYNC with 1 transaction waiting | 31 | 54 | 52 | 119 | 86 | 269 | 101 |
| SYNC with 2,000 transactions waiting | 54 | 69 | 73 | 243 | 119 | 359 | 123 |

`tests/sync.py` simulates this: a server and six users on different builds who go offline and online,
with changes on the server meanwhile, processes killed during SYNC, and everybody syncing at once.

## WebAssembly

| | SQLite | Blood | Rust | Ranger `.rs` | Ranger `.rgr` |
| --- | --- | --- | --- | --- | --- |
| kB, built for speed | 909 | 295 | 332 | 250 | 389 |
| kB, built for size | – | 244 | 187 | 157 | 242 |
| the small one, gzip | 417 | 95 | 76 | 62 | 85 |

Milliseconds against SQLite's official WebAssembly build, both in Node:

| Workload, ms | SQLite 3.55.0 | Blood | Rust | Ranger `.rs` | Ranger `.rgr` |
| --- | --- | --- | --- | --- | --- |
| load 70,000 rows | 67 | 243 | 109 | 94 | 633 |
| filter and sum | 3.5 | 5.1 | 5.5 | 3.8 | 16 |
| group by, 20,000 groups | 23 | 23 | 8.9 | 9.9 | 48 |
| join on a key | 42 | 35 | 16 | 35 | 60 |
| sort 50,000 rows | 41 | 54 | 29 | 48 | 91 |
| window running sum | 52 | 80 | 25 | 48 | 126 |
| 40,000 lookups by key | 150 | 249 | 134 | 138 | 369 |
| 40,000 single inserts | 73 | 225 | 93 | 92 | 710 |

Sizes of every build, the rest of the workloads and how to load a module: [docs/WASM.md](docs/WASM.md).

### Playground

[terotests.github.io/Taulu](https://terotests.github.io/Taulu/) runs the Rust, Ranger `.rs` and Ranger `.rgr`
WebAssembly builds in a web worker: example databases (a web shop, a weather year, an org chart), SQL
with results as tables or bar charts, CSV import, a link to share a query, and time for each statement, so
the engines can be compared on the same query. Blood is not there, as its toolchain is not on GitHub's runners.

The engine starts from an empty database on every call, so the page keeps a script that makes the
database as it is now (in the browser's local storage): the CREATE statements still in force and the
rows of each table, read back with `LENGTH` so that any text survives. A table that refers to itself gets
its rows in one INSERT, because foreign keys are judged at the end of each statement. It runs that script
before each query, and the time of that is shown. The examples also show foreign keys, CHECK and 64-bit
integers. `playground/build.sh` builds the site into `out/site`, and `.github/workflows/pages.yml` publishes
it from `main`. `node playground/test.mjs <taulu.wasm>...` runs every example on the given builds and
checks that they agree.

## Versions

| Source | Builds |
| --- | --- |
| `blood/` | `blood`, `blood-wasm` |
| `rust/` | `rust`, `rust-wasm`, `rust-wasi` |
| `ranger/` | `ranger-js`, `-go`, `-cpp`, `-rust`, `-python`, `-php`, `-java`, `-wasm`, `-wasi` |
| `ranger-rs/` | `rangerrs-cargo`, `rangerrs-wasm`, `rangerrs-wasi`, and through Ranger `rangerrs-js`, `-go`, `-cpp`, `-python`, `-php`, `-java` |

## Build and test

    scripts/build.sh                  # every build whose toolchain is installed
    scripts/build.sh rust ranger-go   # only these
    rust/unit.sh                      # unit tests of one version
    tests/run.py                      # all builds in out/, 20 random scripts
    tests/run.py -n 200 rust          # one build, 200 random scripts
    tests/storage.py                  # the database file: parts, all builds on one file, processes at once
    tests/security.py                 # users, roles and policies, with random databases
    tests/sync.py                     # the simulation of a server and offline users
    tests/browser.mjs                 # offline copies in Chromium (needs playwright)
    bench/speed.py                    # times against the sqlite3 shell
    bench/storage_speed.py            # the database file against sqlite3 with a file
    bench/sync_speed.py rust          # offline copies and SYNC
    bench/wasm.mjs                    # times against SQLite's WebAssembly build
    bench/size.mjs                    # sizes of the builds

The Ranger compiler comes from npm (`ranger-compiler`); set `RGRC` to use another
one. A build runs `input.sql` from the current directory: `cd` to the script's
folder and run the command in `out/<build>/run`.

`tests/gen.py` writes random scripts. SQLite, through Python, computes the right
answers of the queries; constraints, transactions and errors are modelled in the
generator. `tests/cases.py` has the cases the generator does not reach. The engine
itself uses no SQL library.

Differences between Ranger's targets that came up here are in
[docs/RANGER.md](docs/RANGER.md).
