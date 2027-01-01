# Round 6: users, row-level security, and offline copies that sync

Everything in SPEC.md still holds, except where this round changes it. STRUCTURE.md
has two new modules, `security` and `sync`; follow it. Every new rule gets unit tests
in the test file of the module that carries it out.

New keywords: `ROLE`, `USER`, `POLICY`, `FOR`, `TO`, `USING`, `SYNC`, `CURRENT_USER`.
New error kind: `permission`. New result line: `pushed A rejected B`.

SQLite has none of this; the tests of this round are `tests/security.py` (one process)
and `tests/sync.py` (a simulation of a server database and offline users).

## 1. Users and roles

Every session runs as a user. The user is `admin` unless the program is started with
`--user name` (the argument may stand before or after the database path:
`taulu db.taulu --user alice`, `taulu --user alice`). `admin` always exists and is the
owner: no rule of this round limits it.

- `CREATE ROLE name` prints `ok`.
- `CREATE USER name [ROLE role, ...]` prints `ok`. A user has the roles listed.
- `SET USER name` prints `ok`; the statements after it run as that user.
- `CURRENT_USER` is an expression of type TEXT: the name of the session's user, in
  lower case (`'admin'` by default).

User, role and policy names are names (ASCII, case-insensitive, printed and compared in
lower case); users and roles each have their own names, apart from tables. A user name
given with `--user` or `SET USER` need not have been created: such a user has no roles.

## 2. Policies: which rows a user sees and changes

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

## 3. Two system tables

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

## 4. Local copies and SYNC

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
     the copy's user may read (section 2), and the schema. Nothing is pending any more;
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

### File format

These ops are added to SPEC.md's record format; old files stay valid.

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

A new `sync` module carries this out (STRUCTURE.md). The server side — trying a
copy's records as a user and making a snapshot for a user — works on the catalog and on
records as bytes, so that the same code can run in a server process that receives them
over a network, and the local copy is a database file behind `vfs`, so that in a browser
it can live in a Worker on OPFS.

## Speed

- Reading rows of a table with row-level security costs what reading it without costs,
  plus evaluating the conditions of the user's policies once per row read.
- SYNC costs one pass over the pending records plus one pass over each table of the
  server, and one append to each file (plus their fsyncs). In particular a pending
  transaction must not cost a pass over a table, nor a copy of the database: 2,000
  pending one-row updates against a table of 20,000 rows take about as long as one.
- Opening a local copy costs one pass over the file.
- Without users, policies or copies nothing gets slower.
