# Round 4: UTF-8 text, LIMIT that stops recursion, and a database file

Everything in SPEC.md still holds, except where this round changes it. STRUCTURE.md
has two new modules, `vfs` and `journal`; follow it. Every new rule gets unit
tests in the test file of the module that carries it out. New keyword: none.

## 1. Text is UTF-8

SPEC.md said everything is ASCII. Now text literals, and so values, may hold any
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

## 2. LIMIT stops a recursive query

SPEC.md said endless recursion does not occur. Now it may, in two forms, and both
must end. The rows of a recursive name come in the order they are made: the rows
of `first`, then what `step` makes from them, and so on, where `step` runs as if for
each new row on its own, in order (so a row's children come before the children of
the next row).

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

Other forms of endless recursion still do not occur. Results that are not endless
do not change.

## 3. A database file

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

    Q <text>                  a CREATE TABLE, DROP TABLE, CREATE VIEW or DROP VIEW statement, as written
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
changed and then a `+` with the new values of each; an INSERT a `+` for each row.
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

## Speed

- Opening a file costs one pass over it: no record is parsed twice, no SQL of a `+`
  or `-` is run through the parser.
- A commit costs the size of its record (plus the fsync), not the size of the
  database.
- Without a file nothing gets slower.
