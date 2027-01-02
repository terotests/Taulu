# Taulu and SQLite: what is missing and what it means in practice

Taulu answers like SQLite inside [its specification](SPEC.md): every build passes the same random
scripts whose answers SQLite computes, and the native builds are about as fast as SQLite on the
measured queries. It is not yet a replacement for SQLite. The gaps below are what stands between the
two, each with what it means for a program that would use Taulu today.

Checked against `main` on 2027-01-02 (after round 6). The findings marked *tried* were run on the
`rust`, `ranger-js` and `rangerrs-js` builds; the rest come from [SPEC.md](SPEC.md),
[STORAGE.md](STORAGE.md) and the code.

## In short

| Area | What is missing | Practical effect | Weight |
| --- | --- | --- | --- |
| Access | Library API, `?` parameters | Done in each language (round 10); not yet for WebAssembly/JavaScript, no prepared statements | Limits browser use |
| Access | Server and network | Row-level security protects nothing from someone who can open the file | Blocks multi-user use |
| Access | Authentication | `--user` and `SET USER` take any name | Blocks multi-user use |
| Storage | ~~Compaction~~ (done) | `VACUUM`, and by itself when the file is twice the data | — |
| Storage | Page file | The whole database is read into memory at every start | Limits size |
| Storage | SYNC of changes only | Every SYNC sends the user's whole visible data again | Limits size of offline copies |
| SQL | REAL, decimals, dates, BLOB | Money, measurements, times and files need workarounds | Limits applications |
| SQL | Ordered indexes | Ranges and `ORDER BY` read and sort the whole table | Slow on large tables |
| SQL | `ALTER TABLE` | Schema changes mean copying tables | Hard to evolve an app |
| SQL | Other forms (below) | Queries must be rewritten | Inconvenience |
| Planner | Join order, statistics | A query is as fast as the order it is written in | Slow queries, not wrong |
| Robustness | Error detail, row and memory limits, interrupt | Hard to debug; a runaway query cannot be stopped | Operations |
| Project | Blood not in CI, Blood has no files in the browser | Blood can break unnoticed; the browser works only with Rust and Ranger | Maintenance |

## Access: how a program uses the database

### Library interface and query parameters

SQLite is a library: a program opens a database once, prepares a statement, binds values to `?`,
steps through typed rows and keeps the connection open. Taulu is a program: it reads `input.sql`,
prints text and exits. The WebAssembly module also starts from an empty database on every call,
which is why the playground stores the changing statements and runs them again before each query.

In practice:

- **Each use costs a process start and reading the whole file.** With 70,000 rows, "open and count"
  takes 39–78 ms natively against SQLite's 2.5 ms, and it grows with the file (below).
- **No parameters means building SQL from strings.** A name such as `O'Brien` must be quoted by
  hand, and a value from a user that is not quoted right becomes SQL (SQL injection). With `?` the
  value never passes through the parser.
- **Results are text.** `NULL` and the text `'NULL'` print the same, and so do a text containing
  `|` and two columns (*tried*: `SELECT 'a|b', 'NULL', NULL` prints `a|b|NULL|NULL`). A caller cannot
  read results back reliably; a library returns typed values.
- **No prepared statements.** SQLite parses and plans a statement once and runs it many times;
  Taulu parses every statement every time.

[STORAGE.md](STORAGE.md#several-processes) lists `open`, `prepare`, `step`, `?` and typed rows as step 4.

*Fixed in round 10* ([the rules](rounds/10-api.md)), except where said: every version has a module
`api`: `open(path, user)`, `run(sql, values)` with one statement and its `?` values, typed results
(rows of NULL, 64-bit INT or TEXT, counts, SYNC's numbers, or an error kind), and `close`. A session
keeps its transaction, lock and user between statements, so a program reads the file once. A value
is never SQL text, so `O'Brien` needs no quoting and cannot change the statement. `taulu --api` runs
the same interface from outside (requests and results in the file's length-prefixed value form, so
`NULL`, `'NULL'` and `|` stay apart). Still missing: the WebAssembly modules and the playground
still take a whole script per call, and a statement is parsed again on every run (no prepared
statements).

### Server and network connection

SYNC and row-level security work only against a file the program can open. Whoever can open the
server's file can read all of it, and can pass any `--user`. Policies therefore protect data only when
a server process holds the file, knows who is asking and sends out only snapshots; that process and
its connection do not exist yet ([STORAGE.md](STORAGE.md#offline-copies)). Until they do, SYNC works
on one machine or in one browser, and row-level security is a way to hand out partial copies, not a
security boundary.

SQLite has no server either, but it does not claim one: access control is left to the file system
and the application. Taulu's policies need the server to mean anything.

### Authentication

A user is a name. `--user alice` and `SET USER alice` accept any name, also one that was never
created, and no password or key is checked. Even with a server, something must prove who a client is
(a token, a certificate) before the policies are applied.

## Storage

### Compaction

The file is a log of every committed change, and an UPDATE writes the old and the new row. Nothing is
ever removed from it. *Tried* with the Rust build: loading 1,000,000 rows makes a 29 MB file; after
five `UPDATE t SET v = v + 1` it is 329 MB, and opening it to count the rows takes 7.8 s. SQLite
updates pages in place, so its file stays near the size of the data and opening takes milliseconds
whatever the history.

*Fixed in round 9* ([VACUUM](rounds/9-vacuum.md)): `VACUUM` rewrites the file as one record of the
data, and a commit runs it by itself when the file is over 1 MiB and twice the data. The same test
now ends with a 24 MB file, and opening it takes 1.5 s (the time of reading 24 MB of log, not of
its history). An offline copy keeps only its last snapshot and its pending work.

In practice (before round 9): a database that is changed every day got slower to open every day, until
it was rebuilt by hand (dump and load). The 7.8 s and 1.5 s are from different machines; the sizes compare.

### The whole database in memory

Opening reads the whole log and builds every table in memory. *Tried*: 1,000,000 short rows take
about 610 MB of memory in the Rust build (each row and each text is its own allocation), where SQLite
reads only the pages a query touches and works in a few MB of cache. The database must fit in RAM,
and a phone or a browser tab reaches that limit far sooner than a server. The next format step, a page
file with the log as its write-ahead log, is "most of what SQLite is" ([STORAGE.md](STORAGE.md)).

### SYNC that fetches only changes

Every SYNC sends the full snapshot of what the user may read, so its cost is the size of the user's
data, not the size of what changed. With 5,000 visible rows this is 30–70 ms natively; with a user
who sees a million rows it would be the whole million each time. Sending only the records after the
last SYNC, filtered by the policies, is the planned next step.

Other SYNC limits, from [STORAGE.md](STORAGE.md#offline-copies): a transaction is checked only for
rows it changed, not rows it read (a total computed from rows changed meanwhile is accepted), and a
copy file must not be duplicated to a second device.

### Concurrency

Writers take an exclusive `flock` for the whole transaction and readers a shared one, so one writer
blocks all readers, and waiting never times out. SQLite in WAL mode lets readers go on during a write
and has a busy timeout. The Ranger builds to JavaScript and Java have no file lock at all and may be
used by only one process at a time ([SPEC.md](SPEC.md#locking)); two processes on one file with those
builds can lose commits.

## SQL

### Types: REAL, decimals, dates, BLOB

Taulu has `INT` (64 bits) and `TEXT`. SQLite also has `REAL`, `BLOB`, and date and time functions
over text or numbers.

In practice: prices must be stored in cents, measurements in fixed units, times as integers or
`'2027-01-02'` texts that can be compared but not computed with (no "plus 30 days", no day of the
week), and pictures or files cannot be stored.

### INT overflow check (fixed in round 7)

Before round 7 the specification promised results within 32 bits and nothing checked it: *tried*,
`SELECT 2147483647 + 1` gave `2147483648` in Go, Rust, Python and JavaScript, `-2147483648` in the
C++ and Java builds, a crash in PHP and a trap in Blood; JavaScript rounded literals past 2^53 and
the `.rs` source cut `12345678901` to `1234567890`. Now INT is 64 bits in every build, exact also
in JavaScript (Ranger's new `i64` type uses BigInt past 2^53), and a literal or result outside the
range fails with `error: overflow` and changes nothing. SQLite differs in one way: a result that
overflows becomes a REAL there, and `SUM` overflow is an error in both. *Tried*: `tests/ints.py`
(42 cases and 300 random expressions against a Python model) gives the same answers in all 23 builds.

### Ordered indexes

Indexes are hash indexes: `WHERE c = value` finds rows at once, but `c > value`, `BETWEEN`,
`LIKE 'abc%'`, `ORDER BY c` and `MIN(c)` read the whole table and sort it. SQLite's indexes are
B-trees and serve all of these. In practice, "the last 20 orders", "events this week" or "names from
M to P" cost the whole table on every query.

### `ALTER TABLE`

No way to add, rename or drop a column, or rename a table. An application whose schema changes
between versions must create a new table, copy the rows and drop the old one, inside a transaction,
and recreate views, indexes and policies. SQLite has `ADD COLUMN`, `RENAME COLUMN`, `RENAME TO` and
`DROP COLUMN`.

### Foreign keys and `CHECK` (added in round 8)

Before round 8 nothing stopped an order for a customer that was deleted, or a negative amount. Now
`CHECK (cond)` and foreign keys with `NO ACTION`, `RESTRICT`, `CASCADE` and `SET NULL` work in every
build, always on (SQLite needs `PRAGMA foreign_keys = ON`). *Tried*: `tests/fkeys.py` compares with
SQLite on hand-made cases and 100 random scripts in all 23 builds. The differences are on purpose:
CREATE TABLE fails when the parent is missing or its columns are not a key (SQLite notices only when a
row is written), DROP TABLE of a parent fails while a child refers to it (SQLite deletes the rows and
runs the actions), and `RESTRICT` is judged at the end of the statement like `NO ACTION`.

### Other SQL forms SQLite has

| Missing | Effect, or the workaround |
| --- | --- |
| `RIGHT JOIN`, `FULL JOIN` | Swap the sources for RIGHT; FULL needs a LEFT JOIN `UNION` the unmatched other side |
| `GROUP BY` an expression | Group in a subquery that computes the expression as a column |
| `UPSERT` (`ON CONFLICT DO UPDATE`), `INSERT OR REPLACE` | Two statements in a transaction |
| `RETURNING` | A second query to read back what was inserted or changed |
| `UNIQUE (a, b)` and `PRIMARY KEY (a, b)` in `CREATE TABLE` | `CREATE UNIQUE INDEX` on both columns |
| Triggers | The application repeats the side effects itself |
| `SAVEPOINT` | No partial rollback inside a transaction |
| Generated columns, `STRICT` tables, collations (`NOCASE`) | Compute in queries; `LOWER()` for case-free compares |
| `LIMIT` with an expression or parameter | Only integer literals |
| Window frames `RANGE` and `GROUPS`, `FILTER`, `EXCLUDE` | Only `ROWS BETWEEN` |
| Functions: `ROUND`, `MAX(a, b)`, `INSTR`, `REPLACE`, `TRIM`, `printf`, `IIF`, date, JSON, math | Only `LENGTH`, `UPPER`, `LOWER`, `SUBSTR`, `ABS`, `COALESCE`, `NULLIF`; no user-defined functions |
| Quoted names (`"order"`) | A keyword can never be a name |
| `ATTACH`, virtual tables, full-text search (FTS5), R*Tree, JSON | None |
| `VACUUM`, `ANALYZE`, `EXPLAIN QUERY PLAN`, `PRAGMA` | No way to see or tune what a query does |

## Query planning

Taulu runs sources in the order they are written, hashes equality joins and uses an index only for
`=`. SQLite keeps statistics, chooses the join order and the indexes, and shows its choice with
`EXPLAIN QUERY PLAN`. The answers are the same; the time is not. A three-table join written with the
largest table first, or a filter that SQLite would push into an index, can cost many times what it
costs in SQLite, and the only fix is to rewrite the query. The speed tables measure queries written in
a good order, so they do not show this.

Taulu wins one case on purpose: a correlated subquery on a column without an index hashes the table
once per statement (17 ms), where SQLite reads it again for every outer row (38,800 ms).

## Robustness

- **Errors carry only their kind.** `error: syntax` does not say where; SQLite says
  `near "FORM": syntax error`. In a script of hundreds of statements a mistake is hard to find.
- **No limits and no way to stop.** A cross join of six 10-row tables makes a million rows without
  complaint, and nothing can interrupt a long query or cap its memory. SQLite has
  `sqlite3_interrupt`, a progress handler, and documented limits (`SQLITE_MAX_EXPR_DEPTH` 1000, lengths,
  number of columns) that fail with a clear error.
- **Deep nesting** (fixed in round 7). Before, 5,000 nested parentheses stopped `ranger-js` and
  `rangerrs-js` with a JavaScript stack overflow. Now every build handles 400 levels and answers
  `error: syntax` past 500 (SQLite's limit is 1000), also at 20,000 levels.
- **Testing depth.** Taulu's random testing against SQLite is the right method, and no run has given a
  wrong answer. SQLite's own tests are hundreds of times the size of its code, reach 100 % of its
  branches, and include fuzzing, out-of-memory and I/O-error injection and crash tests. Taulu's tests
  stayed inside the specification, which is why the overflow and literal faults were not caught
  before; `tests/ints.py` now tests the edges on purpose.

Fixed since the review of 2027-01-01: `LIMIT` now ends an endless `WITH RECURSIVE`, and `LENGTH`,
`SUBSTR` and `LIKE` count UTF-8 characters the same way in every build (*tried*: `LENGTH('äö€')` is 3
and `SUBSTR('äö€', 2, 1)` is `ö` in all three).

## Project and builds

- **Blood is not in CI.** Its toolchain is not on GitHub's runners, so `.github/workflows/ci.yml`
  tests only the Rust and Ranger builds. A change that breaks Blood is found only when someone builds it
  by hand.
- **Blood has no file layer in the browser.** The browser runs the `-wasi` builds with OPFS files and
  Web Locks ([wasm/opfs.mjs](../wasm/opfs.mjs)); Blood's compiler has no WASI target that has worked,
  so its WebAssembly module has no database file, and the playground does not include Blood.
- **Ecosystem.** SQLite's file format is stable and read by hundreds of tools (DB Browser, `sqlite3`,
  every language's driver, backups, replication such as Litestream). Taulu's file is read only by Taulu.

## Speed

The handwritten versions and the `.rs` source in cargo are mostly as fast as SQLite or faster on these
queries. Rust and C++ written by Ranger mostly take one to four times SQLite's time, JavaScript mostly
two to six times SQLite's time, apart from `LIKE` in the `.rs` source. SQLite does much more, and it
also chooses the join order, which this engine does not. ([README](../README.md#speed-against-sqlite),
[SPEED.md](SPEED.md))

What that comparison leaves out, from the sections above:

- The measured queries are written in a good join order and use `=` lookups; ranges, `ORDER BY` on a
  large table and badly ordered joins are where SQLite's planner and B-trees win.
- Everything is in memory in both. With a file, SQLite opens in milliseconds whatever the size, while
  Taulu reads the whole file (kept within about twice the data by compaction).
- Taulu keeps rows as plain arrays; that is part of why it is fast and why it takes several times
  SQLite's memory.

## What would make it usable, in order

1. ~~A library API with `?` parameters and typed rows~~ (done in each language; WebAssembly still to do).
2. ~~Compaction~~, so the file and the opening time follow the size of the data (done: `VACUUM`).
3. Errors with a position, and an interrupt. (One integer rule and a nesting limit are done.)
4. A server process with authentication, so that row-level security and SYNC work across a network.
5. `REAL`, dates, ordered indexes and `ALTER TABLE`. (Foreign keys and `CHECK` are done.)
6. A page file and a planner, for databases that do not fit in memory and queries not written for
   the engine.

Items 1–3 are enough to embed Taulu in one application, such as a game or a browser app with an
offline copy. Items 4–6 are what it takes to replace SQLite.
