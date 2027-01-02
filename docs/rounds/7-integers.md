# Round 7: 64-bit integers, overflow and nesting depth

Everything in SPEC.md still holds, except where this round changes it. No module is
added; the rules go where STRUCTURE.md already puts them (`value`, `lexer`, `parser`,
`functions`, `eval`, `exec`, `window`, `journal`). Every new rule gets unit tests in the
test file of the module that carries it out.

New error kind: `overflow`. Nothing else in the language changes.

## 1. INT is 64 bits

An INT is a signed 64-bit integer, from −9223372036854775808 to 9223372036854775807
(SQLite's INTEGER). The old sentence "All integer results stay within 32 bits" is gone.
Every build keeps, compares, sorts, hashes, prints and writes to the database file the
exact value, also past 2^31 and past 2^53.

- **Literals.** A literal is any run of digits. One larger than 9223372036854775807
  fails with `overflow`, with one exception: `9223372036854775808` directly after a
  unary `-` is −9223372036854775808 (so `SELECT -9223372036854775808` works, and so
  does `DEFAULT -9223372036854775808`). Leading zeros are allowed (`007` is 7). The
  parser finds this: reading the statement from left to right, the first problem it
  meets is printed, `overflow` for a literal that is too big or `syntax` for anything
  else, and the statement does nothing.
- **Arithmetic.** `+`, `-` (both forms), `*`, `/`, `%` and `ABS` give the exact
  result. When it is outside the range, the statement fails with `overflow` and
  changes nothing (as a `constraint` error does; a failed statement does not end a
  transaction). `/` still truncates toward zero and `%` takes the sign of the left
  operand; −9223372036854775808 / −1 overflows, and −9223372036854775808 % −1 is 0.
  `ABS(-9223372036854775808)` overflows.
- **Aggregates and window functions.** `SUM` and `AVG` add up exactly and fail with
  `overflow` when the total goes outside the range; `AVG` is still that total divided
  by the count, truncated. (Rows have no order, so a set of values whose running total
  leaves the range in some orders and not in others is never tested.) `COUNT`, `MIN`,
  `MAX`, `ROW_NUMBER`, `RANK` and the rest cannot overflow.
- **No hidden overflow.** The engine itself must not overflow where the language does
  not: `SUBSTR('abc', 2, 9223372036854775807)` is `bc`, `SUBSTR('abc', 9223372036854775807, 1)` is the empty text,
  `LIMIT 9223372036854775807 OFFSET 9223372036854775807` is fine, and so is
  `ROWS BETWEEN 9223372036854775807 PRECEDING AND 9223372036854775807 FOLLOWING`.
  Compute such positions as if integers had no bounds.
- **`||`** writes an INT in decimal, with `-` when negative, as before.

### When an overflow is noticed

An expression overflows only when it is evaluated. These are evaluated, so an overflow
in them always fails the statement:

- the rows of VALUES; the SET expressions and the WHERE condition of UPDATE for every
  row the WHERE matches (the WHERE for every row); the WHERE of DELETE for every row;
- in a query: WHERE and ON for every row they are asked about, the items and ORDER BY
  keys of every row of the result (with LIMIT, rows that LIMIT or OFFSET leave out may
  or may not be evaluated), the arguments of aggregates for every row of their group,
  HAVING for every group;
- a subquery whenever its value is needed.

CASE evaluates only the branch it takes, and COALESCE stops at its first non-NULL
argument, as in SQLite. Whether the right side of `AND` or `OR` is evaluated when the
left side already decides the answer is up to the implementation; nothing tests it.

## 2. Nesting depth

A statement nested up to 400 levels deep works. A statement nested more than 500 levels
deep fails with `syntax` before it runs, in every build: never a crash, a stack
overflow or a printed stack trace. Between 401 and 500 levels a build may do either.

Each of these is one level, inside whatever contains it: a pair of parentheses, an
operator with its operands (so `1 + 1 + ... + 1` with 600 terms is about 600 levels,
and so is `NOT NOT ... NOT 1`), a function call, `CASE`, `IN`, `BETWEEN`, `LIKE`,
`IS NULL`, a subquery, and each set operation in a chain of `UNION`, `EXCEPT` and
`INTERSECT`.

Measure the depth while parsing, before it can grow the stack further, so that the
limit protects every later step (binding, evaluating) too. A build whose language has
a small default stack must still reach 400 levels in every step.

## 3. The database file

Nothing changes: `I<decimal>` holds any INT of the new range, and files written before
this round are read as before.

## Errors

- `overflow`: a literal larger than 9223372036854775807 (outside the exception above),
  or an evaluated result outside the range.
- `syntax`: also a statement nested deeper than the limit.
