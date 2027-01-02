# Round 10: the engine as a library, with `?` parameters

Everything in SPEC.md still holds, except where this round changes it. Until now a
program used Taulu by writing a script and reading the printed text. This round gives
every version an interface that a program in the same language calls: open a database,
run one statement at a time with its values given apart from the SQL text (`?`), and get
typed results. The values never become SQL text, so a value cannot change what a statement
does (no SQL injection), and a program needs no quoting of its own.

New module `api` (its row and its test file `api_test` are in STRUCTURE.md): the interface
below, over `engine`. `main` gets the `--api` mode (section 4). Every new rule gets unit
tests in the test file of the module that carries it out; `api_test` calls the interface
directly, as a program would.

## 1. `?` in SQL

- `?` is a new token: a **parameter**. It may stand wherever an expression may stand, in
  SELECT, INSERT, UPDATE, DELETE and WITH statements (as in a select item, WHERE, ON,
  HAVING, VALUES, SET, a function argument, IN (…), CASE, BETWEEN, LIKE, a subquery, and an
  ORDER BY key, where it is a value, never a column position). Where the grammar asks for a
  literal (LIMIT, OFFSET, DEFAULT, NTILE, LAG and LEAD's n, the path of SYNC) or a name, it is
  a `syntax` error, as any other expression there is.
- The parameters of a statement are numbered 1, 2, … from left to right as written. Running
  a statement takes one value per parameter; parameter k stands for value k exactly as the
  literal of that value would (INT, TEXT, or NULL), with the same types, checks and errors.
  So `SELECT ? + 1` with the value `'a'` fails with `type`, and with 9223372036854775807 with
  `overflow`.
- A `?` in a statement that is kept (CREATE VIEW, CREATE TABLE, CREATE INDEX, CREATE POLICY),
  or in a statement of a script (section 4 is not a script), is the new error `parameter`.
- `parameter` also when the number of values given differs from the number of `?`.
  `parameter` is found before the statement runs, after `syntax` and before every other kind.
- The output name of a select item that is a parameter is `?`, as for any expression.
- The `sql` that `taulu_pending` keeps of a statement with parameters is its text with each
  `?` replaced by the literal of its value: `NULL`, the decimal INT (with `-` when negative),
  or the TEXT between single quotes with each `'` doubled.

## 2. The interface

In each language's own style (names below are the meaning; use that language's cases):

- `open(path, user) -> Db`: a session on the database file at `path`, or without a file when
  `path` is empty. `user` empty means `admin`; otherwise as `--user` (a user that was never
  created has no roles). A file that is not a database fails with `storage`. Failures are returned
  as the language returns errors, with the error kind.
- `Db.run(sql, values) -> Result`: runs one statement. `sql` is one statement, with or
  without a final `;` and white space or comments around it; none or more than one is
  `syntax`. `values` is a list of values (NULL, INT, TEXT). The session keeps everything a
  script keeps between statements: SET USER, an open transaction and its lock. A `Result`
  is one of:
  - ok (what prints `ok`),
  - a count with its word (`inserted`, `updated` or `deleted`) and the number,
  - pushed and rejected, of a SYNC,
  - rows: the column names and the rows, each a list of values, typed as the query gives
    them (an INT stays a 64-bit integer, a TEXT its text, NULL a NULL),
  - an error with its kind (`syntax` … `parameter`).
  An error is a result, not a failure of `run`: the session goes on as after a failed
  statement in a script.
- `Db.close()`: ends the session as the end of a script does (an open transaction is rolled
  back, locks are let go). A program that forgets it gets the same when the Db is dropped or
  the program ends, where the language can do that.
- The printed output of a script is still made by `engine`, from the same results.

A program can open several Db on the same file at once; they behave as separate
processes do (locks, reading what the others appended).

## 3. What stays as before

Scripts, the database file, locking, SYNC and the printed output are as in SPEC.md. A
script that has no `?` prints exactly what it printed before.

## 4. `taulu --api`

`taulu --api [<database file>] [--user <name>]` runs the interface from outside, for tests
and for programs in other languages. Instead of a script, `input.sql` holds **requests**,
each one line in the value form of the database file:

    <text sql> <value> ... \n         (values are N, I<decimal>, T<n>:<bytes>; one space between items)

Each request is `Db.run(sql, values)` on one session opened as `open(file or '', user)`, and
prints its result:

    ok
    inserted N | updated N | deleted N
    pushed A rejected B
    error: KIND
    rows C R          then one line with the C column names as T values, then R lines of C values

with items separated by one space, each line ending with `\n`. Values print in the value
form, so a TEXT with a newline stays on its line as part of the value (`T3:a\nb`). A request
line that is not in this form prints `error: syntax` and the next line is read. After the
last request the session is closed. If `open` fails the program prints `error: KIND`
and stops with exit code 1, as the script mode does.

Example (`input.sql`):

    T42:CREATE TABLE t (a INT PRIMARY KEY, b TEXT)
    T27:INSERT INTO t VALUES (?, ?) I1 T4:it's
    T27:SELECT a, b, ? AS c FROM t; N
    T15:SELECT ? FROM t I1 I2

prints

    ok
    inserted 1
    rows 3 1
    T1:a T1:b T1:c
    I1 T4:it's N
    error: parameter

## 5. Errors

- `parameter`: a `?` in a kept statement or in a script, or a count of values that differs
  from the count of `?`.
