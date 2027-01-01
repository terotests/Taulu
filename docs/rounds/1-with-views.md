# Round 1: WITH and views

Everything in SPEC.md still holds. New keywords: `WITH`, `RECURSIVE`, `VIEW`.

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
