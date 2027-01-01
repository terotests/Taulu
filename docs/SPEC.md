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
function names and error kinds; no name is the name of a function either. Literals: non-negative integers, `'text'` (`''` inside is one
quote; a text may contain `;` and `--`), `NULL`. Names and keywords are ASCII; texts are UTF-8 ([Text](#text)). Empty
statements are ignored and print nothing.

## Types

`INT` and `TEXT`; any value may be NULL. All integer results stay within
32 bits. Every expression has a static type: INT, TEXT, or untyped (the literal
`NULL`, and expressions all of whose possible results are it), which fits
everywhere. Comparisons and logic give INT: 1 true, 0 false, NULL unknown.
There is no implicit conversion except in `||`.

## Statements and what they print

- `CREATE TABLE t (c TYPE [constraint...], ...)` prints `ok`. Constraints, in
  any order: `PRIMARY KEY` (implies NOT NULL and UNIQUE; at most one column),
  `NOT NULL`, `UNIQUE` (any number of NULLs is allowed), `DEFAULT literal` (the
  literal may have a leading `-`).
- `DROP TABLE t` prints `ok`. It also drops the indexes of `t`.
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

## Errors

A statement that fails prints `error: KIND` and changes nothing at all. All
kinds but the last three are found before the statement runs, also when no row
would reach the problem. A statement never has more than one kind of error.

- `syntax`: not in this grammar. Skip to after the next `;`.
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
- `constraint`: NOT NULL, UNIQUE, PRIMARY KEY or a UNIQUE index violated.
- `cardinality`: a subquery used as a value gave more than one row.
- `transaction`: BEGIN inside a transaction, COMMIT or ROLLBACK outside one.
- `storage`: see [Database file](#database-file).

`tests/example.sql` is an input and `tests/example.txt` its output.
