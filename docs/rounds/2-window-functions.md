# Round 2: window functions

Everything in SPEC.md still holds. New keywords: `OVER`, `PARTITION`, `ROWS`,
`UNBOUNDED`, `PRECEDING`, `FOLLOWING`, `CURRENT`, `ROW`. The function names below are
not used as table, column or alias names.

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
