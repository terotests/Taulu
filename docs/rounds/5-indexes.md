# Round 5: indexes

Everything in SPEC.md still holds, except where this round changes it. STRUCTURE.md
says where the code goes: indexes are kept in `catalog`, parsed in `parser`, checked in
`binder`, used in `exec` (and `eval` for subqueries), written by `journal`. Every new
rule gets unit tests in the test file of the module that carries it out. New keyword:
`INDEX`; it is not used as a table, column or alias name.

## 1. CREATE INDEX and DROP INDEX

    CREATE [UNIQUE] INDEX name ON table (column, ...)
    DROP INDEX name

Both print `ok`.

- An index belongs to one table and has one or more of its columns, in the order given.
  No column is listed twice.
- Index names are names like table names (ASCII, any case, printed and compared in
  lower case). Tables, views and indexes share one set of names.
- `DROP TABLE t` also drops every index of `t`; their names are free again.
- ROLLBACK undoes CREATE INDEX and DROP INDEX, and brings back the indexes of a
  table dropped in the transaction.
- An index never changes what a statement prints. Rows of a query without ORDER BY may
  still come in any order.

### UNIQUE

A `UNIQUE` index is a constraint, like a UNIQUE column, over all its columns together:
two rows may not have equal values in every column of the index. A row with NULL in
any of those columns is never a duplicate (so `(1, NULL)` may be there twice).

- INSERT and UPDATE that would break it fail with `constraint` and change nothing.
  As for UNIQUE columns, UPDATE is judged on the finished table, so
  `UPDATE t SET a = a + 1` is fine when the new values are all different.
- `CREATE UNIQUE INDEX` on a table whose rows already break it fails with `constraint`;
  no index is made.

### Errors

Checked in this order; the first that applies is printed and nothing changes:

- CREATE INDEX: `table` when the name already names a table, a view or an index;
  `table` when the table does not exist or is a view; `column` when a column is not a
  column of the table; `constraint` as above.
- DROP INDEX: `table` when the name is not an index (also when it is a table or a view).
- DROP TABLE and DROP VIEW of an index name: `table`, as for any name that is not a
  table or not a view.
- `CREATE INDEX` without a name, without `ON`, with an empty column list or anything
  else that is not the form above: `syntax`.

## 2. The database file

`Q` now also holds CREATE INDEX and DROP INDEX statements, as written:

    Q <text>     a CREATE TABLE, DROP TABLE, CREATE VIEW, DROP VIEW, CREATE INDEX or DROP INDEX statement

Applying the `Q` of a CREATE INDEX builds the index from the table as it is at that
point of the file, in one pass over the table; UNIQUE is not checked again. Nothing
else in the format changes, and files written by round 4 are read as before.

## 3. What an index makes fast

With 20,000 rows in each table, and for any table, whether or not the column is a
PRIMARY KEY or UNIQUE:

- **Finding rows by equality.** When a table is read as a source of a query (alone or
  in a join, also inside a subquery, a view or a WITH query), in UPDATE or in DELETE,
  and the WHERE, taken as `term AND term AND ...`, has a term `c = e` (or `e = c`)
  for every column `c` of one of its indexes, where `e` uses no column of that source
  (a literal, a column of an outer query, a column of a source to its left in a join,
  or an expression of those), the matching rows are found through the index without
  reading the other rows. The other terms are checked on the rows found. An `e` that is
  NULL finds no rows. This also holds for the keys that have been indexed already
  (PRIMARY KEY and UNIQUE columns).
- **A correlated lookup without an index.** A subquery that runs once for each row of
  an outer query and whose WHERE has a term `c = e` as above, on a column with no
  index, reads its table once per statement, not once per outer row: it builds a
  temporary hash of the table on `c` (the table does not change while a statement runs),
  as an equality join does, and uses it for every outer row. The same holds for a view
  or WITH name read that way. `SELECT COUNT(*) FROM ord o WHERE
  (SELECT age FROM cust c WHERE c.city = o.city) > 60` must not cost 20,000 × 20,000.
- **Keeping indexes up to date.** INSERT, UPDATE and DELETE keep every index of the
  table current. What this costs for a changed row does not grow with the size of the
  table, beyond the rows that share its key in an index that is not UNIQUE. A DELETE
  or UPDATE whose rows are found through an index does not read the rest of the table.
- `CREATE INDEX` costs one pass over the table (a sort is fine too).
- Queries that use no index get no slower, and without any CREATE INDEX nothing gets
  slower.

Ranges (`<`, `BETWEEN`, `LIKE 'a%'`) and ORDER BY do not need to use an index in this
round; an ordered index is a later round.

## Unit tests

Besides a test for every rule above in the module that carries it out:

- `parser_test`: every form of CREATE INDEX and DROP INDEX, and the syntax errors.
- `binder_test` (or the module that finds them): every error of section 1, in the order given.
- `catalog_test`: an index finds the same rows as a scan after inserts, updates, deletes,
  ROLLBACK and DROP TABLE; UNIQUE with NULLs; a multi-column index.
- `exec_test`: each case of section 3 gives the same rows as without an index, and
  reads only the rows it finds. For that, keep a count of the rows read from tables
  (in `catalog` or `exec`, wherever fits the code) that the test can look at.
- `journal_test`: a file with CREATE INDEX and DROP INDEX, read back, gives the same
  indexes.
- `engine_test`: a script with indexes run in parts against one file gives what it gives
  in one run.
