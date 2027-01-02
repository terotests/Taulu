# Taulu: what the engine does

Every implementation in this repository follows this document. The program
reads the script `input.sql` from the current working directory, runs its
statements in order against an in-memory database that starts empty, and prints
one result per statement to standard output. With a path as its argument it keeps the
database in that file instead ([Database file](#database-file)). No implementation uses an SQL
library.

## Script

Statements end with `;`. White space and newlines separate tokens; `--` starts
a comment that runs to the end of the line. Keywords, function, table, column
and alias names are case-insensitive. Names are `[A-Za-z_][A-Za-z0-9_]*` and
never a keyword. Keywords are the capitalised words of this document other than
function names and error kinds; no name is the name of a function either. Literals: non-negative integers
(leading zeros allowed; [Integers](#integers) for the largest), `'text'` (`''` inside is one
quote; a text may contain `;` and `--`), `NULL`. Names and keywords are ASCII; texts are UTF-8 ([Text](#text)). Empty
statements are ignored and print nothing.

## Types

`INT` and `TEXT`; any value may be NULL. An INT is a signed 64-bit integer
([Integers](#integers)). Every expression has a static type: INT, TEXT, or untyped (the literal
`NULL`, and expressions all of whose possible results are it), which fits
everywhere. Comparisons and logic give INT: 1 true, 0 false, NULL unknown.
There is no implicit conversion except in `||`.

## Statements and what they print

- `CREATE TABLE t (c TYPE [constraint...], ...)` prints `ok`. Constraints, in
  any order: `PRIMARY KEY` (implies NOT NULL and UNIQUE; at most one column),
  `NOT NULL`, `UNIQUE` (any number of NULLs is allowed), `DEFAULT literal` (the
  literal may have a leading `-`), `CHECK (cond)` and `REFERENCES`; `CHECK (cond)` and
  `FOREIGN KEY (c, ...) REFERENCES ...` may also stand as items of the list
  ([CHECK and foreign keys](#check-and-foreign-keys)).
- `DROP TABLE t` prints `ok`. It also drops the indexes of `t`. It fails with `constraint`
  while another table refers to `t`.
- `INSERT INTO t [(c, ...)] VALUES (expr, ...), ...` and
  `INSERT INTO t [(c, ...)] SELECT ...` print `inserted N`. Columns not listed
  get their default, or NULL. A SELECT that reads `t` sees it as it was before.
- `UPDATE t SET c = expr, ... [WHERE cond]` prints `updated N`, N = rows that
  matched. All expressions, subqueries included, see the data as it was before
  the statement. UNIQUE is judged on the finished table, so
  `SET id = id + 1` is fine.
- `DELETE FROM t [WHERE cond]` prints `deleted N`, N = rows removed. The
  condition sees the data as it was before the statement.
- `BEGIN`, `COMMIT`, `ROLLBACK` print `ok`. ROLLBACK undoes everything since
  BEGIN, also CREATE and DROP. A failed statement does not end the transaction.
  There is no nesting. A transaction left open at the end needs nothing.
- A query prints a header line with the column names joined by `|`, one line
  per row with the values joined by `|` (NULL prints `NULL`), then `(N rows)`.

The name of an output column: its alias; otherwise, if the expression is just a
column, that column's name; otherwise `?`. Names print in lower case. In a set
operation the names come from the first SELECT.

## CHECK and foreign keys

- **CHECK (cond):** an INT condition over the table's columns, literals, operators, CASE and
  functions that are not aggregates. A row whose condition is 0 fails the INSERT or UPDATE with
  `constraint`; NULL passes. In CREATE TABLE: `column` for an unknown column, `type` for a
  condition that is not INT, `aggregate` for an aggregate or window function, `syntax` for a
  subquery.
- **Foreign keys:** `c TYPE REFERENCES parent [(p)]` or `FOREIGN KEY (c, ...) REFERENCES parent
  [(p, ...)]`, each with optional `ON DELETE action` and `ON UPDATE action` in either order;
  action is `NO ACTION` (default), `RESTRICT`, `CASCADE` or `SET NULL`. Without `(p, ...)` the
  parent's PRIMARY KEY is meant. The parent columns must be exactly a PRIMARY KEY, a UNIQUE
  column or a UNIQUE index of the parent; each child column has its parent column's type.
- **The rule:** after every statement, each child row whose key columns are all non-NULL has a
  parent row with equal values. A table may refer to itself. Deleting a parent row or changing
  its key gives each child row that referred to it the action: nothing (NO ACTION, RESTRICT:
  the statement then fails if such a child remains), delete or take the new key (CASCADE), or
  NULL (SET NULL). Actions cascade through any number of tables. Everything a statement changes
  is judged together at its end (NOT NULL, UNIQUE, CHECK, foreign keys); if anything breaks it
  fails with `constraint` and nothing changes. Writing the same key back runs no action.
  `deleted N` and `updated N` count only the named table. Actions change child rows whatever
  the user's policies.
- **Errors in CREATE TABLE**, the first that applies: `table` (parent missing or a view),
  `column` (unknown child or parent column, a column twice, lists of different length, no
  PRIMARY KEY to refer to or one of another length), `type`, `constraint` (the parent columns
  are not a PRIMARY KEY, UNIQUE column or UNIQUE index). DROP INDEX of a UNIQUE index a foreign
  key uses fails with `constraint`.
- The constraints are kept in the `CREATE TABLE` text of the database file and are not
  checked again when a file is opened. On a SYNC server a pushed transaction that breaks one is
  rejected with reason `constraint`.

## Indexes

    CREATE [UNIQUE] INDEX name ON table (column, ...)
    DROP INDEX name

- Both print `ok`. An index belongs to one table and has one or more of its columns, in
  the order given; no column is listed twice. Tables, views and indexes share one set of
  names. ROLLBACK undoes CREATE INDEX and DROP INDEX, and brings back the indexes of a
  table dropped in the transaction. `INDEX` is a keyword.
- An index never changes what a statement prints.
- A UNIQUE index is a constraint over all its columns together: two rows may not have
  equal values in every one of them. A row with NULL in any of them is never a
  duplicate. INSERT and UPDATE that would break it fail with `constraint` (UPDATE is
  judged on the finished table), and so does CREATE UNIQUE INDEX on rows that already
  break it.
- Errors, checked in this order: `table` when the name names a table, view or index,
  or the table does not exist or is a view; `column` for a column the table does not
  have; `constraint` as above. DROP INDEX of a name that is not an index: `table`.

## Queries

    SELECT [DISTINCT] item, ...
      [FROM source [join ...]] [WHERE cond]
      [GROUP BY column, ...] [HAVING cond]
    [UNION | UNION ALL | EXCEPT | INTERSECT  SELECT ...] ...
    [ORDER BY key [ASC|DESC], ...] [LIMIT n [OFFSET m]]

- item: `*`, `name.*`, or `expr [[AS] alias]`. source: `table [[AS] alias]` or
  `(query) [AS] alias`. join: `, source`, `CROSS JOIN source`,
  `[INNER] JOIN source ON cond`, `LEFT [OUTER] JOIN source ON cond`, all
  left-associative; ON may use every source so far. A table with an alias is
  known only by the alias. A subquery in FROM does not see the other sources.
- No FROM means one row without columns (`SELECT 1 + 2`).
- WHERE, HAVING, ON, WHEN: INT conditions; the row passes if the value is
  neither 0 nor NULL.
- With GROUP BY, HAVING or any aggregate in the items, HAVING or ORDER BY, the
  query is grouped. Without GROUP BY there is exactly one group, even for no
  rows. NULLs form one group. Outside aggregates only grouped columns may be
  used (`a + 1` is fine when grouped by `a`).
- Set operations have equal precedence and are left-associative; all but
  UNION ALL remove duplicates from their result. In DISTINCT, set operations
  and GROUP BY two NULLs are equal.
- ORDER BY key: an integer literal is a 1-based output column; a bare name that
  is an output column name means that output column; anything else is an
  expression over the input columns, as in the items. After DISTINCT or a set
  operation only the first two forms occur. NULL sorts below everything, texts
  by character code. Rows with equal keys, and results without ORDER BY, may
  come in any order.

## Expressions

Precedence, highest first; binary operators are left-associative:

1. unary `-`
2. `||`
3. `*` `/` `%`
4. `+` `-`
5. `=` `<>` `!=` `<` `<=` `>` `>=`, `IS [NOT] NULL`, `[NOT] IN`,
   `[NOT] BETWEEN x AND y`, `[NOT] LIKE` (never chained without parentheses)
6. `NOT`
7. `AND`
8. `OR`

- Arithmetic is on INT. `/` truncates toward zero, `%` has the sign of the left
  operand, and both give NULL when the right operand is 0. `||` joins TEXT or
  INT operands (an INT in decimal) to TEXT. NULL in any of these gives NULL.
- Comparison, BETWEEN and IN need operands of one type. Logic is three-valued:
  `0 AND NULL` is 0, `1 OR NULL` is 1. `x IN (...)` is 1 when a member equals
  x, else NULL when x or a member is NULL, else 0; over an empty subquery it is
  0 even for a NULL x. NOT IN is its negation. `x BETWEEN a AND b` is
  `x >= a AND x <= b`.
- LIKE on TEXT: `%` any run of characters, `_` exactly one, ASCII letters match in
  either case. No escape character.
- `CASE WHEN c THEN r ... [ELSE r] END` and `CASE x WHEN v THEN r ... [ELSE r]
  END` (a NULL x matches nothing). No match and no ELSE gives NULL. The results
  have one type.
- `(query)` with one column as a value: NULL when it has no rows. `EXISTS
  (query)`. `x IN (query)`. Subqueries may use the columns of all enclosing
  queries; an inner name hides an outer one.
- Functions: `LENGTH(t)`, `UPPER(t)`, `LOWER(t)`, `SUBSTR(t, start, len)`
  (start counts from 1; start >= 1 and len >= 0 always hold), `ABS(i)`,
  `COALESCE(a, b, ...)` (two or more, one type), `NULLIF(a, b)`. NULL gives
  NULL, except in the last two.
- Aggregates: `COUNT(*)`, `COUNT(x)`, `COUNT(DISTINCT x)`, `SUM(i)`, `AVG(i)`
  (the sum divided by the count with `/`), `MIN(x)`, `MAX(x)`. NULLs are
  skipped; with nothing left COUNT is 0 and the others NULL. An aggregate
  belongs to the query it is written in.

## WITH

    WITH [RECURSIVE] name [(c, ...)] AS (query), ... SELECT ...

- A query may start with `WITH` wherever a query stands: as a statement, in
  parentheses (FROM, value, IN, EXISTS, inside another `WITH`), after
  `INSERT INTO t [(c, ...)]` and in a view. It comes once, before the first SELECT; set
  operations, ORDER BY and LIMIT after it belong to the whole query.
- Each name is a source for FROM in the rest of the list and in the query,
  subqueries included. It hides a table, a view or an outer WITH name of the same
  name. Without RECURSIVE a name inside its own query means what it meant outside.
- The columns are named by the list, otherwise as the query's output columns are
  (a column named `?` cannot be used by name; `*` gives it).
- A query in WITH does not see the columns of enclosing queries, but it does see
  the WITH names of enclosing queries.
- It is checked like any query, also when its name is never used.
- Errors: `table` for a name given twice in one list, `arity` for a column list of
  the wrong length.

With RECURSIVE a query may read its own name. Then it is
`first UNION [ALL] step`: two SELECTs without ORDER BY (LIMIT only as below), `first` does not
read the name, `step` reads it exactly once, in its own FROM (possibly joined, not
in a subquery), and has no aggregate, GROUP BY or DISTINCT. Other forms do not occur.
The columns have the types of `first` (never untyped); the usual `arity` and `type`
rules of set operations hold. The result is built so: the rows of `first` are new;
while there are new rows, `step` runs with the name standing for only the new rows,
and its result is the next new rows. With UNION a row that is already in the result
(NULLs equal) is dropped and is not new. RECURSIVE may also stand before a list
where nothing is recursive.

- **LIMIT inside the recursive query.** A recursive WITH query may end with
  `LIMIT n [OFFSET m]` (n, m integer literals), which belongs to the whole
  `first UNION [ALL] step`. The name then has at most n rows: the first m rows made
  are skipped (they still make new rows), the next n are its rows, and making rows
  stops as soon as it has them. `LIMIT 0` gives no rows.

      WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 3 OFFSET 2)
      SELECT n FROM r                     -- 3, 4, 5

- **LIMIT in the query that reads it.** A SELECT whose FROM is a recursive name
  alone (with or without an alias and WHERE), without GROUP BY, HAVING, aggregates,
  DISTINCT, window functions, set operations or ORDER BY, and with
  `LIMIT n [OFFSET m]`, stops the recursion as soon as m + n rows of the name have
  passed its WHERE. Its rows come in the order they were made.

      WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r)
      SELECT n FROM r WHERE n % 3 = 0 LIMIT 3 OFFSET 1    -- 6, 9, 12

The rows of a recursive name come in the order they are made: the rows of `first`, then what `step` makes from them, and so on, where `step` runs as if for each new row on its own, in order. Other forms of endless recursion do not occur.

## Views

- `CREATE VIEW v [(c, ...)] AS query` and `DROP VIEW v` print `ok`. ROLLBACK undoes
  both.
- A view is a source for FROM: its query runs when it is used and sees the data of
  that moment. It may use other views. It does not see the WITH names or the
  columns of the query that uses it.
- The query is checked when the view is created, with the errors a query has;
  `arity` for a column list of the wrong length.
- Tables and views share their names. `table` for: CREATE of a name that exists as
  either, DROP VIEW of something that is not a view, DROP TABLE of something that is
  not a table, INSERT, UPDATE or DELETE on a view, and a query that uses a view whose
  table or view has been dropped.

## Text

Text literals, and so values, may hold any
UTF-8 text; names and keywords stay ASCII. `input.sql` is UTF-8 and the output is
written as UTF-8, byte for byte as the text was given. A character is one Unicode
code point, whatever the language counts in (bytes, UTF-16 units or code points):

- `LENGTH(t)` counts characters: `LENGTH('äö€😀')` is 4.
- `SUBSTR(t, start, len)` counts characters: `SUBSTR('äö€😀', 2, 2)` is `ö€`.
- `UPPER` and `LOWER` change only the ASCII letters `a`–`z` / `A`–`Z`; every other
  character stays as it is: `UPPER('äa')` is `äA`.
- In LIKE, `_` matches exactly one character and `%` any run of characters;
  only ASCII letters match in either case: `'ä' LIKE 'Ä'` is 0, `'ä' LIKE '_'` is 1.
- Texts sort and compare by code point, which is the order of their UTF-8 bytes:
  `'😀' < '！'` (U+1F600 against U+FF01) is 0, also where the language's own string
  comparison would say otherwise (JavaScript and Java compare UTF-16 units).
- Equal texts are equal as byte strings; DISTINCT, GROUP BY, UNIQUE, joins and
  set operations treat them so.

## Window functions

    function OVER ( [PARTITION BY expr, ...] [ORDER BY expr [ASC|DESC], ...] [frame] )
    frame: ROWS BETWEEN bound AND bound
    bound: UNBOUNDED PRECEDING | n PRECEDING | CURRENT ROW | n FOLLOWING | UNBOUNDED FOLLOWING

- A window function is an expression in the items or the ORDER BY of a SELECT, and may
  be part of a larger expression. It gives each row a value computed from the rows of
  its partition: the rows with equal PARTITION BY values (NULLs are equal), or all rows
  without PARTITION BY.
- It is computed after WHERE, GROUP BY and HAVING, before DISTINCT, set operations,
  ORDER BY and LIMIT. In a grouped query its rows are the groups, and its arguments, PARTITION BY
  and ORDER BY may use aggregates and grouped columns. A window function alone does
  not make a query grouped.
- ORDER BY in OVER takes expressions over the input columns only: an integer is a
  constant, and an output alias is not known. NULL sorts below everything. Rows with
  equal keys are peers; their order among each other is open.
- `ROW_NUMBER()`: 1, 2, 3, … `RANK()`: 1 + the number of rows before the first peer.
  `DENSE_RANK()`: the same without gaps. Without ORDER BY all rows are peers.
- `NTILE(k)`: k is an integer literal >= 1. The partition is cut into k groups, numbered from 1, whose
  sizes differ by at most one, larger ones first; with fewer than k rows each row
  has its own.
- `LAG(x [, n [, d]])`, `LEAD(x [, n [, d]])`: x of the row n places before or after in the
  partition; n is an integer literal >= 0, 1 when left out. No such row: d, computed
  for the current row, or NULL. d has the type of x.
- `FIRST_VALUE(x)`, `LAST_VALUE(x)`, `COUNT(*)`, `COUNT(x)`, `SUM(i)`, `AVG(i)`, `MIN(x)`,
  `MAX(x)`: over the rows of the frame, NULLs as in the aggregates (FIRST_VALUE and
  LAST_VALUE do not skip NULLs). An empty frame gives COUNT 0, the others NULL.
- The frame counts rows from the current one; the part outside the partition is
  ignored, and n is an integer literal >= 0. Without a frame: with ORDER BY, from the
  start of the partition to the last peer of the current row; without, the whole partition. A frame that
  has a start bound of a later kind than its end bound (`CURRENT ROW AND 1 PRECEDING`)
  does not occur, `2 PRECEDING AND 5 PRECEDING` does and is empty. A frame is allowed with every
  window function and changes nothing for the ones not in the last list.
- The name of the output column is `?` without an alias.

Errors:

- `aggregate`: a window function in WHERE, ON, GROUP BY, HAVING, UPDATE SET, VALUES, inside an aggregate or inside another
  window function (arguments or OVER). Columns in a grouped query's window function follow
  the usual rule.
- `arity`: wrong number of arguments. `type`: as for the aggregates, and d of another type than x.
  Any type may stand in PARTITION BY and ORDER BY.
- `syntax`: ROW_NUMBER, RANK, DENSE_RANK, NTILE, LAG, LEAD, FIRST_VALUE or LAST_VALUE without
  OVER, OVER after any other function, `COUNT(DISTINCT x) OVER`, something else than a
  literal for k or n.

## Speed

The answers come first, but the work must not grow with the square of the rows where
it does not have to. With 20,000 rows in each table:

- a join whose ON (or WHERE, for `,` and CROSS JOIN) says `a.x = b.y` finds the matching
  rows by hashing, in LEFT JOIN too;
- `WHERE key = value` on a PRIMARY KEY or UNIQUE column finds the row without reading the
  table, also in a correlated subquery, UPDATE and DELETE;
- GROUP BY, DISTINCT, set operations and `IN (query)` hash;
- a subquery that uses no outer column runs once per statement;
- when a table is read as a source (also in a subquery, view or WITH query), in UPDATE
  or in DELETE, and the WHERE, taken as `term AND term AND ...`, has a term `c = e` for
  every column `c` of one of its indexes, where `e` uses no column of that source, the
  rows are found through the index without reading the others; an `e` that is NULL finds none;
- a subquery run once per outer row, whose WHERE has such a term on a column with no
  index, reads its table once per statement (a temporary hash), not once per outer row;
- keeping indexes up to date costs, per changed row, nothing that grows with the table
  beyond the rows that share its key in an index that is not UNIQUE; CREATE INDEX costs
  one pass over the table;
- inserting a row, and checking its UNIQUE columns, costs the same however large the
  table is;
- a window function costs a sort and one pass, except for frames that start at
  `n PRECEDING` or `n FOLLOWING`, which may cost the size of the frame per row.

With a database file:

- Opening a file costs one pass over it: no record is parsed twice, no SQL of a `+`
  or `-` is run through the parser.
- A commit costs the size of its record (plus the fsync), not the size of the
  database.
- Without a file nothing gets slower.

With users and local copies:

- Reading rows of a table with row-level security costs what reading it without costs,
  plus evaluating the conditions of the user's policies once per row read.
- SYNC costs one pass over the pending records plus one pass over each table of the
  server, and one append to each file (plus their fsyncs). In particular a pending
  transaction must not cost a pass over a table, nor a copy of the database: 2,000
  pending one-row updates against a table of 20,000 rows take about as long as one.
- Opening a local copy costs one pass over the file.

Expressions nested 300 parentheses deep and chains of 1,000 operators work.

## Database file

The program takes one optional argument, the path of a database file:
`taulu db.taulu`. Without it everything is as before (the database is in memory
and starts empty). With it:

- The database starts as the file says, and every change that is committed is in
  the file before the statement that committed it prints its result. If the file
  does not exist it is created, empty.
- Committed means: a CREATE, DROP, INSERT, UPDATE or DELETE outside a transaction
  that succeeds, or `COMMIT` of a transaction. ROLLBACK, a failed statement and a
  transaction still open when the script ends leave nothing in the file.
- Several processes may use the same file at the same time, and the result is as if
  their transactions had run one after the other (see Locking).
- The output is the same as without the file, given the same data.

### The file

The file is text (UTF-8) and the same in every language: a file written by one
version is read by the others. It starts with the line `taulu 1` and then has one
record per committed transaction, appended at its end; nothing before the end is
ever changed, except that a torn last record is cut away (below).

    record:  R <length> <check>\n<payload>
    payload: ops, each ending with \n

`<length>` is the number of bytes of the payload, `<check>` a checksum of those
bytes: start with 0, and for each byte b (0–255) `check = (check * 31 + b) % 65521`.
Both are decimal. An op is one of

    Q <text>                  a CREATE TABLE, DROP TABLE, CREATE VIEW, DROP VIEW, CREATE INDEX or DROP INDEX statement, as written
    + <table> <value> ...     add a row with these values, one per column in column order
    - <table> <value> ...     remove one row whose values equal these (NULL equals NULL)

where `<table>` is the table's name in lower case and a value is `N` (NULL),
`I<decimal>` (INT, with `-` when negative, e.g. `I-5`) or `T<n>:<n bytes>` (TEXT,
n = its length in bytes; the bytes may contain anything, also a newline or a space).
Items on a line are separated by one space; `<text>` in `Q` is a TEXT value.

Reading a record applies its ops in order. `-` and `+` of the same table next to each
other may be applied together in one pass over the table; applying a record must
not cost more than the size of the record plus one pass over each table it changes.
Constraints are not checked again; the key indexes are kept up to date.

A record's ops are what its transaction changed, in order: a DELETE writes a `-`
for each row it removed; an UPDATE writes a `-` with the old values of each row it
changed, and after all of those a `+` with the new values of each; an INSERT a `+` for each row.
A statement that fails writes nothing; a transaction that changed nothing
(only queries, or only failed statements) appends no record.

A record is torn when the file ends inside it, or its length or checksum does not
match. A torn record is the last one (a process stopped while writing it) and it
was never committed: readers ignore it, and the next process that writes cuts it
away before it appends. A file that does not start with `taulu 1` is not a
database: the program prints `error: storage` and stops with exit code 1, without
running the script.

### Compaction

The first line may also be `taulu 1 <generation> <size>` (`taulu 1` alone is generation 0).
`VACUUM` prints `ok` (inside a transaction `transaction`; without a file it does nothing). It
takes the exclusive lock, writes the whole database as one record after the line
`taulu 1 <generation + 1> <size of the new file>` to `<path>.vacuum`, flushes it and renames
it over the file; if that fails it prints `error: storage` and the file is as before. The
record holds, on a server, a `C` op per registered copy and an `O <int copy> <int seq> <text
reason>` op per decided transaction (`''` when accepted), then a `Q` per existing object in the
order they were made, then a `+` per row. A local copy is compacted to its last snapshot record
and the records after it. After taking any lock, a process whose generation differs from the
one at the path opens the path again and reads it from the start. After a commit, a file over
1,048,576 bytes and over twice the size in its header is compacted by itself. Details:
[rounds/9-vacuum.md](rounds/9-vacuum.md).

### Locking

A process reads and writes the file only while it holds the lock of the file:
the operating system's advisory whole-file lock (`flock`), exclusive to change the
file, shared to read it. Waiting for the lock blocks; it does not fail.

- A statement outside a transaction takes the lock for its own run: shared for a
  query, exclusive for anything else.
- `BEGIN` takes the exclusive lock and keeps it until COMMIT or ROLLBACK (or the end
  of the script).
- Right after taking the lock the process reads the records that other processes
  appended since it last read the file, and applies them, before it runs
  anything.
- Before it lets go of the exclusive lock after a commit, it appends the record,
  makes sure the bytes are on the disk (`fsync` or what the language has for it)
  and remembers where the file now ends.

A version whose language or target has no advisory file lock in its standard
library (the Ranger builds to JavaScript and Java) does everything the same way
without locking, and can be used by only one process at a time.

### Errors

- `storage`: the file cannot be read or written, or it is not a database. A failed
  commit changes nothing, in memory either: the transaction is rolled back.

## Users and roles

Every session runs as a user. The user is `admin` unless the program is started with
`--user name` (the argument may stand before or after the database path:
`taulu db.taulu --user alice`, `taulu --user alice`). `admin` always exists and is the
owner: no policy limits it.

- `CREATE ROLE name` prints `ok`.
- `CREATE USER name [ROLE role, ...]` prints `ok`. A user has the roles listed.
- `SET USER name` prints `ok`; the statements after it run as that user.
- `CURRENT_USER` is an expression of type TEXT: the name of the session's user, in
  lower case (`'admin'` by default).

User, role and policy names are names (ASCII, case-insensitive, printed and compared in
lower case); users and roles each have their own names, apart from tables. A user name
given with `--user` or `SET USER` need not have been created: such a user has no roles.

## Row-level security

    CREATE POLICY name ON table [FOR SELECT | FOR ALL] TO role [, role ...] USING (cond)
    DROP POLICY name ON table

Both print `ok`. `FOR ALL` is the default. `cond` is an INT condition over the
columns of `table` (as `c` or `table.c`), `CURRENT_USER`, literals, operators, CASE and
the functions that are not aggregates. A table has row-level security when it has at
least one policy. For a user other than `admin`, on a table with row-level security:

- **Reading.** A row exists for the user only when the `cond` of some policy of the
  table, for one of the user's roles, is true for it (FOR SELECT or FOR ALL). This holds
  wherever the table is read: queries, subqueries, joins, views (a view runs as the
  user who uses it), `INSERT ... SELECT`, and the conditions and subqueries of UPDATE and
  DELETE. A user without such a policy sees no rows of the table.
- **Changing.** UPDATE and DELETE change only rows for which some FOR ALL policy of the
  user's roles holds (and that the user can read); other rows are left alone, as if the
  WHERE were false for them, and are not counted. A row that INSERT adds, or UPDATE
  makes, must make some FOR ALL policy of the user's roles true, otherwise the statement
  fails with `permission` and changes nothing. A statement whose new rows break both a
  policy and a constraint fails with `permission`.
- Constraints still see every row: inserting a key that a row the user cannot see
  already has is a `constraint` error.

Tables without policies are read and changed by everyone as before. `CURRENT_USER` in
`cond` is the user whose access is being decided.

Only `admin` may run `CREATE` and `DROP` of anything (tables, views, indexes, roles,
users, policies) and `SET USER`; for any other user these fail with `permission`. DROP TABLE
drops the policies of the table.

Errors, found before the statement runs, `permission` before every other kind:

- `permission`: as above.
- `table`: CREATE ROLE or USER of a name that exists (neither may be called `admin`), CREATE POLICY of a
  name that the table already has, an unknown table, role or policy name.
- `aggregate`: an aggregate or window function in `cond`. `syntax`: a subquery in `cond`.
  `column` and `type` as in WHERE (cond is INT).
- `transaction`: `SET USER` inside a transaction.

CREATE ROLE, CREATE USER, CREATE POLICY and DROP POLICY are written in the database file
as `Q` ops, as the other CREATE and DROP statements are. SET USER is not written.

## System tables

Every database has two read-only tables that the engine fills (INSERT, UPDATE, DELETE,
CREATE or DROP of them, or of an index or a policy on them, fail with `table`; their names cannot be used for anything else):

- `taulu_pending (n INT, sql TEXT)`: the transactions of a local copy that are not yet
  on the server (below), one row each, n = 1, 2, … in the order they were committed.
- `taulu_rejected (n INT, reason TEXT, sql TEXT)`: the transactions that the last SYNC
  could not put on the server; n is the transaction's n in taulu_pending before that
  SYNC, reason `conflict`, `constraint` or `permission`.

`sql` is the INSERT, UPDATE and DELETE statements of the transaction that printed a
count above 0, each exactly as written from its first word up to (not including) its
`;` (white space and comments before the `;` included), joined by `; `. Outside a local copy both tables are empty.

## Local copies and SYNC

A **server** database is an ordinary database file. A **local copy** is a database file
that holds what one user of a server may read, plus the transactions that user has
committed locally since the copy last synced. The copy works fully without the server:
queries, transactions and statistics run on it as on any database, with the policies
applied locally too. `SYNC 'path'` brings it up to date:

    taulu local.taulu --user alice      -- input.sql:  SYNC 'server.taulu'; ...

- `SYNC 'path'` needs a database file (`storage` otherwise) and no open transaction
  (`transaction`). `path` is the server's database file (relative to the working
  directory). It must exist and be an ordinary database, not a local copy; otherwise
  `storage`, and nothing changes. A `path` written the same as the session's own database
  path is `storage` too (waiting for its own lock would never end).
- If the session's file is new or empty (only the header line), it becomes a local copy
  of the server for the session's user. Any other file that is not a local copy gives
  `storage`, and so does a server that has never registered this copy (its id with its
  user, see File format): a copy belongs to one server.
- SYNC takes the exclusive lock of the local copy and then of the server (always in this
  order), reads what others appended to each, and then:
  1. **Push.** Each pending transaction, in order, is tried on the server as the copy's
     user (below). It is **accepted** (the server appends it as one record) or
     **rejected** with a reason; a rejected transaction changes nothing on the server.
  2. **Pull.** The copy becomes a new snapshot of the server as it is now: the rows that
     the copy's user may read (see Row-level security), and the schema. Nothing is pending any more;
     `taulu_rejected` lists what step 1 rejected.
- It prints `pushed A rejected B`: A accepted and B rejected transactions.
- In a local copy, `CREATE`, `DROP` and `SET USER` fail with `permission` (schema changes
  are made on the server), and the session always runs as the copy's user, also when
  the program is started without `--user`. Started with
  `--user` of another name, the program prints `error: permission` and stops with exit
  code 1 without running the script.

### Trying a transaction on the server

The server applies the transaction's ops (the `+` and `-` of its record) in order, and
the first op that fails rejects the whole transaction:

- `-` table values: `conflict` when the table does not exist, its columns differ in
  number or type from the values, or it has no row equal to the values (someone else
  changed or removed it); `permission` when it has such rows but none that the copy's user
  may change (FOR ALL); otherwise one such row is removed.
- `+` table values: `conflict` when the table does not exist or its columns differ in
  number or type; `permission` when no FOR ALL policy of the user allows the row;
  `constraint` when it breaks NOT NULL, UNIQUE, PRIMARY KEY or a UNIQUE index given the
  rows the table has at that op; otherwise it is added.

So the first change that reaches the server stands, and a later transaction that was made
from rows that no longer exist is rejected and returned to its user, in `taulu_rejected`,
with its statements, to be done again or left. Nothing is lost silently.

### Each transaction once

A process can stop after the server has taken a push and before the copy has written its
new snapshot. So that the next SYNC does not apply the same transactions again, the server
remembers, for each copy, what happened to each of its transactions, and a transaction the
server has decided before is not tried again: it counts as accepted or rejected as it was
then (with the same reason). Running SYNC again with the old copy therefore prints the
same `pushed A rejected B`, lists the same rejected transactions and leaves the server as
it was.

### What the files hold

Besides the ops of [The file](#the-file) there are:

    C <int id> <text user>            server: a new local copy, id = 1 + the copies before it
    W <int copy> <int seq>            first op of a record a copy pushed: its transaction seq
    E <text reason>                   server: after W, instead of other ops, transaction seq was rejected
    B <int copy> <text user> <int seq>   local copy: a new snapshot; seq = the copy's last seq so far
    X <int n> <text reason> <text sql>   local copy: after B, one op per row of taulu_rejected
    L <text sql>                      local copy: after W, the sql of the pending transaction

(`<int>` is an INT value, `I<decimal>`, and `<text>` a TEXT value, as in the other ops.)

- The first SYNC of a copy appends to the server a record with only `C`; the copy's id is
  the number of `C` ops in the server before it, plus one.
- A server record of an accepted transaction is `W` and then its `+`/`-` ops; a rejected
  one is `W` and `E`. A server remembers the last outcome of each (copy, seq).
- A local copy's file holds records of two kinds. A **snapshot** record starts with `B`,
  then the `X` ops, then a `Q` op for each table, index, view, role and policy that exists, and
  for the copy's own user if it exists, in the order they were created (an index or a policy after
  its table), each as written, then a `+` for each row the user may read. Reading a `B`
  first empties the database: everything before it is replaced. A **pending** record
  (every record after the last snapshot) starts with `W` (the copy's id, seq = the last
  seq + 1), then `L`, then its ops.
- SYNC appends the snapshot to the copy's file: nothing before the end changes, and if it
  stops before the snapshot is whole, the copy is as before the SYNC (its pending
  transactions are pushed again, and the server recognizes them).
- Applying the `Q` of a CREATE VIEW checks nothing: on the server the table of a view may
  have been dropped after the view was made.

## Integers

An INT is a signed 64-bit integer, −9223372036854775808 to 9223372036854775807, as SQLite's
INTEGER. Every build keeps, compares, sorts, hashes, prints and stores the exact value.

- A literal larger than 9223372036854775807 fails with `overflow`, except
  `9223372036854775808` directly after a unary `-`. Reading the statement from left to
  right, the parser prints the first problem it meets, `overflow` or `syntax`.
- `+`, `-` (both forms), `*`, `/`, `%`, `ABS`, `SUM` and `AVG` give the exact result; outside the
  range the statement fails with `overflow` and changes nothing (a failed statement does not end
  a transaction). −9223372036854775808 / −1 and `ABS(-9223372036854775808)` overflow;
  −9223372036854775808 % −1 is 0. `AVG` is the exact total divided by the count, truncated.
- An expression overflows only when it is evaluated: VALUES rows, SET and WHERE of UPDATE and
  DELETE for the rows they touch, WHERE, ON, items, ORDER BY keys, aggregate arguments and HAVING
  of a query for the rows and groups they are asked about, a subquery when its value is needed.
  CASE evaluates only the branch it takes and COALESCE stops at its first non-NULL argument.
  Whether `AND` and `OR` evaluate their right side when the left side decides is not specified,
  nor whether rows left out by LIMIT or OFFSET are evaluated.
- Positions never overflow inside the engine: `SUBSTR('abc', 2, 9223372036854775807)` is `bc`,
  and the largest LIMIT, OFFSET and window frame offsets work.

### Nesting depth

A statement nested up to 400 levels deep works in every build; one nested more than 500 levels
deep fails with `syntax` before it runs, never with a crash or stack overflow. Between 401 and 500
a build may do either. One level is a pair of parentheses, an operator with its operands, a
function call, `CASE`, `IN`, `BETWEEN`, `LIKE`, `IS NULL`, a subquery, or a set operation in a
chain. The depth is measured while parsing, so the limit protects binding and evaluation too.

## Parameters and the library interface

`?` is a parameter: it may stand wherever an expression may in SELECT, INSERT, UPDATE, DELETE and
WITH (in ORDER BY a value, never a column position); where a literal or a name is required it is a
`syntax` error. Parameters are numbered from 1 left to right and each stands for its value as that
value's literal would. A `?` in CREATE VIEW, TABLE, INDEX or POLICY, or in a script, and a number of
values other than the number of `?`, are the error `parameter` (after `syntax`, before the others).
`taulu_pending` keeps such a statement with each `?` written as its value's literal.

The module `api` of every version: `open(path, user)`, `Db.run(sql, values)` (one statement; a
result that is ok, a count, a SYNC's numbers, typed rows, or an error kind) and `Db.close()`.
`taulu --api [file] [--user name]` reads requests (`<text sql> <value> ...` per line, values as in
the file) and prints each result (`ok`, `inserted N`, …, `error: KIND`, or `rows C R` then the names
and the rows as value lines). Details: [rounds/10-api.md](rounds/10-api.md).

## Errors

A statement that fails prints `error: KIND` and changes nothing at all. The kinds
from `syntax` to `arity`, and `overflow` of a literal, are found before the statement runs,
also when no row would reach the problem. A statement never has more than one kind of error.

- `syntax`: not in this grammar, or nested too deep ([Nesting depth](#nesting-depth)). Skip to
  after the next `;`.
- `table`: unknown table or `name.*`/`name.c` with an unknown name; CREATE of a
  name that exists; see also Views and Indexes.
- `column`: unknown column, or an unqualified name that fits two sources of the
  same query.
- `type`: an operand, argument, condition, assigned or inserted value of the
  wrong type; set operation columns whose types differ.
- `aggregate`: an aggregate in WHERE, ON, GROUP BY or inside another aggregate;
  a column outside aggregates that is not grouped.
- `arity`: wrong number of values, of columns in a set operation or a subquery
  used as a value or after IN, or of arguments; ORDER BY position out of range.
- `constraint`: NOT NULL, UNIQUE, PRIMARY KEY, a UNIQUE index, CHECK or a foreign key violated;
  DROP TABLE of a table another refers to; DROP INDEX of an index a foreign key uses.
- `cardinality`: a subquery used as a value gave more than one row.
- `overflow`: an integer literal or an evaluated INT result outside 64 bits ([Integers](#integers)).
- `transaction`: BEGIN or VACUUM inside a transaction, COMMIT or ROLLBACK outside one.
- `permission`: a statement the session's user may not run, or a new row that no policy allows
  ([Users and roles](#users-and-roles)).
- `storage`: see [Database file](#database-file) and [SYNC](#local-copies-and-sync).
- `parameter`: see [Parameters](#parameters-and-the-library-interface).

`tests/example.sql` is an input and `tests/example.txt` its output.
