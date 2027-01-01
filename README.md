# Taulu

An in-memory SQL engine, written four times from one specification: in
[Blood](blood), in [Rust](rust), in [Ranger](ranger) (`.rgr`) and in Ranger's
strict Rust form ([`.rs`](ranger-rs)). The two Ranger versions are also compiled
to other languages and tested there. All code is written by an AI agent, and the
tokens each language costs are measured for every feature: [docs/TOKENS.md](docs/TOKENS.md).

All four have [the same files and the same kind of unit tests](docs/STRUCTURE.md),
and every build passes the same tests against SQLite.

## What it can do

The full description is [docs/SPEC.md](docs/SPEC.md). In short:

- **Tables:** `CREATE TABLE`, `DROP TABLE`, types `INT` (32 bits) and `TEXT`, NULL,
  `PRIMARY KEY`, `UNIQUE`, `NOT NULL`, `DEFAULT`
- **Changes:** `INSERT` (values or a query), `UPDATE`, `DELETE`; a statement that fails changes nothing
- **Transactions:** `BEGIN`, `COMMIT`, `ROLLBACK`, which also undoes CREATE and DROP
- **Queries:** `SELECT`, `DISTINCT`, `WHERE`, `ORDER BY`, `LIMIT`/`OFFSET`, `INNER`, `LEFT` and
  `CROSS JOIN`, subqueries in FROM and in expressions, correlated ones too
- **Grouping:** `GROUP BY`, `HAVING`, `COUNT`, `COUNT(DISTINCT)`, `SUM`, `AVG`, `MIN`, `MAX`
- **Set operations:** `UNION`, `UNION ALL`, `EXCEPT`, `INTERSECT`
- **WITH:** named queries and `WITH RECURSIVE`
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

**Not there:** saving to a file, decimals and dates, `CREATE INDEX`, `ALTER TABLE`, foreign keys, `CHECK`,
`RIGHT` and `FULL JOIN`, `GROUP BY` an expression, parameters, and a database that stays open: one call runs one script.

## Speed against SQLite

Milliseconds, 20,000 customers and 50,000 orders in memory. How it is measured, the other
Ranger targets and what the numbers do not say: [docs/SPEED.md](docs/SPEED.md).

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

The native builds are mostly as fast as SQLite or faster on these queries, and JavaScript takes about
two to six times SQLite's time, apart from `LIKE` in the `.rs` source. SQLite does much more, and it
also chooses the join order, which this engine does not.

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

## Versions

| Source | Builds |
| --- | --- |
| `blood/` | `blood`, `blood-wasm` |
| `rust/` | `rust`, `rust-wasm` |
| `ranger/` | `ranger-js`, `-go`, `-cpp`, `-rust`, `-python`, `-php`, `-java`, `-wasm` |
| `ranger-rs/` | `rangerrs-cargo`, `rangerrs-wasm`, and through Ranger `rangerrs-js`, `-go`, `-cpp`, `-python`, `-php`, `-java` |

## Build and test

    scripts/build.sh                  # every build whose toolchain is installed
    scripts/build.sh rust ranger-go   # only these
    rust/unit.sh                      # unit tests of one version
    tests/run.py                      # all builds in out/, 20 random scripts
    tests/run.py -n 200 rust          # one build, 200 random scripts
    bench/speed.py                    # times against the sqlite3 shell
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
