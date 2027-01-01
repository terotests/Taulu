# Taulu: what the engine does

Every implementation in this repository follows this document. The program
reads the script `input.sql` from the current working directory, runs its
statements in order against an in-memory database that starts empty, and prints
one result per statement to standard output. No implementation uses an SQL
library.

## Script

Statements end with `;`. White space and newlines separate tokens; `--` starts
a comment that runs to the end of the line. Keywords, function, table, column
and alias names are case-insensitive. Names are `[A-Za-z_][A-Za-z0-9_]*` and
never a keyword. Literals: non-negative integers, `'text'` (`''` inside is one
quote; a text may contain `;` and `--`), `NULL`. Everything is ASCII. Empty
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
- `DROP TABLE t` prints `ok`.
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
- LIKE on TEXT: `%` any run of characters, `_` exactly one, letters match in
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
`first UNION [ALL] step`: two SELECTs without ORDER BY and LIMIT, `first` does not
read the name, `step` reads it exactly once, in its own FROM (possibly joined, not
in a subquery), and has no aggregate, GROUP BY or DISTINCT. Other forms do not occur.
The columns have the types of `first` (never untyped); the usual `arity` and `type`
rules of set operations hold. The result is built so: the rows of `first` are new;
while there are new rows, `step` runs with the name standing for only the new rows,
and its result is the next new rows. With UNION a row that is already in the result
(NULLs equal) is dropped and is not new. RECURSIVE may also stand before a list
where nothing is recursive. Endless recursion does not occur.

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

## Errors

A statement that fails prints `error: KIND` and changes nothing at all. All
kinds but the last three are found before the statement runs, also when no row
would reach the problem. A statement never has more than one kind of error.

- `syntax`: not in this grammar. Skip to after the next `;`.
- `table`: unknown table or `name.*`/`name.c` with an unknown name; CREATE of a
  table that exists.
- `column`: unknown column, or an unqualified name that fits two sources of the
  same query.
- `type`: an operand, argument, condition, assigned or inserted value of the
  wrong type; set operation columns whose types differ.
- `aggregate`: an aggregate in WHERE, ON, GROUP BY or inside another aggregate;
  a column outside aggregates that is not grouped.
- `arity`: wrong number of values, of columns in a set operation or a subquery
  used as a value or after IN, or of arguments; ORDER BY position out of range.
- `constraint`: NOT NULL, UNIQUE or PRIMARY KEY violated.
- `cardinality`: a subquery used as a value gave more than one row.
- `transaction`: BEGIN inside a transaction, COMMIT or ROLLBACK outside one.

`tests/example.sql` is an input and `tests/example.txt` its output.
