# Round 9: VACUUM, a database file that stays small

Everything in SPEC.md still holds, except where this round changes it. The database file
is a log: it grows with every change, also when the same rows change again and again, and
opening it reads the whole history. This round makes the file one record of the database
as it is now, by hand (`VACUUM`) and by itself when the log has grown to twice that size.

No module is added: the statement is parsed in `parser` and run in `engine`; writing the
new file is `journal`'s (the record) and `vfs`'s (a new file, rename); `sync` keeps what a
server and a local copy need. `vfs` needs two new operations, on every target it has
now: rename a file over another, and read the first line of the file at a path (or open
it again). Every new rule gets unit tests in the test file of the module
that carries it out.

New keyword: `VACUUM` (not a name).

## 1. VACUUM

`VACUUM` prints `ok`.

- Without a database file it does nothing.
- Inside a transaction it fails with `transaction`. In a local copy it is allowed, and any
  user may run it (it changes no data).
- With a database file it takes the exclusive lock, reads what other processes appended
  (as every statement does), and replaces the file with a **compact file** (below) that
  holds the same database. The data, the output of every later statement, and what the
  file means to every version stay the same; only the history is gone.
- Replacing is safe against a crash: write the compact file to `<path>.vacuum` (made or
  emptied first), flush it to the disk, then rename it over `<path>`. A process stopped
  before the rename leaves the old file as it was; a stopped rename leaves one or the other.
  A `<path>.vacuum` left behind is never read, and the next VACUUM overwrites it.
- If any step fails, VACUUM prints `error: storage` and the database file is as before.

## 2. The header line

The first line of the file is now `taulu 1` or `taulu 1 <generation> <size>` (decimal
numbers, one space between the items). `taulu 1` alone means generation 0, size 0, and
is what a new file gets, as before. A compact file's header has generation = the old
file's generation + 1, and size = the number of bytes of the whole compact file, header
included. Any other first line is not a database (`storage`, exit 1, as before).

## 3. The compact file

    taulu 1 <generation> <size>\n
    one record (R <length> <check>\n<payload>) holding the whole database, or no record
    when the database is empty

For an ordinary database (not a local copy) the payload's ops are, in this order:

1. `C <int id> <text user>` for every local copy the server has registered, by id.
2. `O <int copy> <int seq> <text reason>` for every transaction of a copy that the server
   has decided (see "Each transaction once" in SPEC.md), by copy and then by seq, with the
   last outcome: reason `''` when it was accepted, else the reason it was rejected with.
   Reading an `O` makes the server remember that outcome, as a `W` record did; it changes no
   rows. A copy that pushes that transaction again gets the same answer as before.
3. `Q <text>` for every table, index, view, role, user and policy that exists, in the
   order they were created (the one made last comes last), each as it was written.
4. `+ <table> <value> ...` for every row of every table, table by table in the order of
   step 3 (the rows of one table in any order).

Applying the record checks no constraint (as for any record); the `Q` of a view and of a
table whose foreign keys name a table made later or no longer there are applied without
checking those names.

For a **local copy** the compact file is the header line followed, byte for byte, by the
copy's last snapshot record (the one that starts with `B`) and every record after it (the
pending transactions). Those are exactly what the copy's database is made of.

## 4. Other processes

A process keeps the generation of the file it has open. After taking a lock (any lock, for
any statement, BEGIN or SYNC), and before reading what others appended, it reads the first
line of the file at the path. If the generation there differs from its own, the file was
replaced: it lets the lock go, opens the path again, takes the lock again (and checks again),
empties its database and reads the new file from its start. The versions without a file lock
(JavaScript and Java) do the same, without the locks.

So a process never reads a replaced file, and a commit never goes into a file that is no
longer at the path. A transaction holds the exclusive lock from BEGIN to its end, so a
VACUUM by another process waits for it.

## 5. VACUUM by itself

After a process has appended a record to its own database file (a commit, or the snapshot
of a SYNC) and while it still holds the exclusive lock, it runs a VACUUM when the file is
larger than 1,048,576 bytes and larger than twice the size in its header line. So the file
is at most about twice the data, or 1 MiB, and the work of writing compact files is at most
about the work of writing the log. Nothing is printed for it, and if it fails the commit
still stands (the file is as it was).

## 6. Errors

- `transaction`: VACUUM inside a transaction.
- `storage`: VACUUM could not write or rename the compact file; the file is as before.
