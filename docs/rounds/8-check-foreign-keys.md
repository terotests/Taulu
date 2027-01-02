# Round 8: CHECK constraints and foreign keys

Everything in SPEC.md still holds, except where this round changes it. No module is
added: the constraints are parsed in `parser`, checked and bound in `binder`, kept with
the table in `catalog`, evaluated in `eval` and enforced where the engine already
enforces NOT NULL and UNIQUE (`engine`; `security` and `sync` as for the other
constraints). Every new rule gets unit tests in the test file of the module that
carries it out.

New keywords: `CHECK`, `REFERENCES`, `FOREIGN`, `KEY` (already one), `CASCADE`,
`RESTRICT`, `ACTION`, `NO`, `SET` (already one). None of them is a name.

SQLite enforces the same rules (foreign keys after `PRAGMA foreign_keys = ON`), and the
tests compare with it where the two agree; the differences are listed at the end.

## 1. CHECK

    CREATE TABLE t (c TYPE ... CHECK (cond) ..., ..., CHECK (cond), ...)

A CHECK is a column constraint (among the others, in any order) or a table constraint
(an item of the column list that is not a column; table constraints may stand between
columns and after them). A table may have any number of them.

- `cond` is an INT condition over the columns of the table (by name, or `t.c`), literals,
  operators, CASE and the functions that are not aggregates. A column constraint's
  condition may use every column of the table, not only its own.
- A row **breaks** a CHECK when its condition is 0. A condition that is NULL passes, as
  in SQLite: `CHECK (amount > 0)` lets a NULL amount through.
- INSERT and UPDATE whose new rows break a CHECK fail with `constraint` and change
  nothing, like NOT NULL. An overflow while evaluating a condition is `overflow`.
- Errors in CREATE TABLE, found before anything is made: `column` for an unknown column,
  `type` when `cond` is not INT (as in WHERE), `aggregate` for an aggregate or window
  function, `syntax` for a subquery.

## 2. Foreign keys

    c TYPE ... REFERENCES parent [(p)] [ON DELETE action] [ON UPDATE action]
    FOREIGN KEY (c, ...) REFERENCES parent [(p, ...)] [ON DELETE action] [ON UPDATE action]

    action: NO ACTION | RESTRICT | CASCADE | SET NULL

The first form is a column constraint, the second a table constraint. `ON DELETE` and
`ON UPDATE` may come in either order, each at most once; both default to `NO ACTION`.

- **The key.** The child columns `(c, ...)` refer to the parent columns `(p, ...)`, in
  order. Without `(p, ...)` the parent's PRIMARY KEY is meant (then the parent must have
  one, and the child has one column). The parent columns must be exactly the columns of
  the parent's PRIMARY KEY, of a UNIQUE column, or of a UNIQUE index (in any order), and
  each child column must have the type of its parent column.
- **The rule.** After every INSERT, UPDATE and DELETE, each row of a child table whose
  key columns are all non-NULL has a row in the parent table with equal values in the
  parent columns. A child row with a NULL in any key column is never checked. A table
  may refer to itself (`REFERENCES t` in `t`): a row may refer to itself, and the rule
  is judged on the finished table, so one INSERT may add a parent and its child in any
  order, and one UPDATE may change both.
- **INSERT or UPDATE of a child** whose new rows break the rule fails with
  `constraint` and changes nothing.
- **DELETE of parent rows, and UPDATE of parent key columns.** For each child table
  and each of its foreign keys, the child rows that referred to a parent row that is
  gone (deleted, or its key changed) get the key's action:
  - `NO ACTION` and `RESTRICT`: nothing; if such a child row remains, the statement
    fails with `constraint` and changes nothing.
  - `CASCADE`: on delete, the child rows are deleted too; on update, their key columns
    get the parent's new values.
  - `SET NULL`: their key columns become NULL.

  The changes an action makes are checked and cascaded in turn, through any number of
  tables; a cycle stops when there is nothing left to change. Everything the statement
  changes, in every table, is judged together at the end (NOT NULL, UNIQUE, CHECK, the
  rule above): if anything breaks, the statement fails with `constraint` and nothing
  changes. An UPDATE that writes the same key value back changes no key, so no action
  runs. `deleted N` and `updated N` count only the rows of the table the statement
  names.
- **Row-level security.** Actions change child rows whatever the policies of the user
  (as constraints see every row); the policies decide only which rows the statement
  itself names.
- **DROP TABLE** of a table that another table refers to fails with `constraint`
  (a table that refers only to itself can be dropped). Dropping the child first is fine.

### Errors in CREATE TABLE

Found before the table is made, in this order, the first that applies is printed:

- `table`: the parent table does not exist, or is a view. (`REFERENCES` its own name
  is the table being made.)
- `column`: a child column that is not a column of the table, a parent column that is
  not one of the parent, a column named twice in one key, or the lists have different
  lengths; a parent without a PRIMARY KEY when `(p, ...)` is left out, or whose PRIMARY
  KEY does not have as many columns as the child key.
- `type`: a child column whose type is not that of its parent column.
- `constraint`: the parent columns are not exactly a PRIMARY KEY, a UNIQUE column or a
  UNIQUE index of the parent.

A foreign key stays tied to its parent columns: DROP INDEX of the UNIQUE index it uses
fails with `constraint` while the foreign key exists.

## 3. The database file and SYNC

The constraints are part of the `CREATE TABLE` text in the `Q` op, as written; nothing
else changes in the format. Applying a record applies its ops as written; the
constraints are not checked again when a file is opened. On the server of a SYNC, a
pushed transaction that breaks a CHECK or a foreign key is rejected with reason
`constraint`, as any other constraint.

## Where this differs from SQLite

- SQLite lets a table refer to a parent that does not exist yet and finds the problem
  when a row is written ("foreign key mismatch"); here CREATE TABLE fails.
- SQLite's DROP TABLE of a parent deletes its rows first (running the actions); here it
  fails while a child refers to it.
- SQLite checks `NO ACTION` at the end of the statement and `RESTRICT` at once; with one
  statement they give the same result, and here both are judged at the end.
