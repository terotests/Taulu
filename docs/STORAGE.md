# Storage: where it is and where it goes

Round 4 ([the task](rounds/4-storage.md)) gave Taulu a database file. This page says
why it is built the way it is, and what the next steps are towards several processes
and the browser.

## The idea: a redo log, behind a small file layer

The engine keeps the whole database in memory, as before. The file is a log of
committed transactions: one record per commit, with the rows each one added and
removed (`+` and `-`) and the schema statements (`Q`). Opening the file reads the log
and applies it; a commit appends one record and flushes it.

    engine ── journal (records: encode, read, apply) ── vfs (bytes + lock) ── OS file / OPFS / memory

- **The same file in every language.** Text with length-prefixed values, so a file
  written by the Rust version is read by the Blood, Ranger and WebAssembly versions.
- **Rows, not SQL.** A record holds what a transaction did, not the statements that
  did it, so applying it never depends on row order, hashing or `LIMIT` without
  `ORDER BY`, and it needs no parser or planner.
- **Appending is the only write.** Nothing before the end of the file changes, so a
  crash can only leave a torn last record, which the length and checksum find.
- **`vfs` is all the operating system there is.** Open, read from an offset,
  append, cut, flush, lock. A new place to store the database (the browser, memory
  for tests) is a new `vfs` and nothing else.

## Several processes

A process holds the lock of the file (`flock`) while it reads or writes it:
exclusive from `BEGIN` to `COMMIT` and for a single changing statement, shared for a
single query. After taking the lock it reads and applies what the others appended
since it last looked. So transactions run one after another (serializable), and
readers run side by side. This is SQLite's rollback-journal model (one writer,
`BEGIN IMMEDIATE`), reached with much less code because the log is append-only.

Next steps, in the order they pay off:

1. **Readers without the lock.** Because records are only appended and each is
   checked, a reader can read up to the last whole record without any lock and
   see a consistent, committed state. Then only writers wait for each other.
2. **Optimistic writers.** A transaction runs without the exclusive lock, remembering
   what it read; at COMMIT it takes the lock, and if the records appended meanwhile
   touch what it read it fails with `busy` and the application repeats it. Writers
   then wait only for each other's commits, not for whole transactions.
3. **A timeout** for the lock (`busy` after n ms), as SQLite's busy timeout.
4. **A library API and a server.** `open(path)`, `prepare`, `step`, `?` parameters,
   typed rows, so that a program keeps the database open, and a small server
   process for clients that cannot share a file.

## Offline copies

Round 6 ([the task](rounds/6-security-sync.md)) uses the same log to move changes between databases. A
local copy is a database file whose log holds a snapshot of what one user may read, and after it the
user's own transactions. SYNC tries those on the server one by one, in order, and appends a new
snapshot. Some choices and their limits:

- **Conflicts are found by row values.** A `-` op names the old row; if the server no longer has it,
  somebody changed it, and the transaction is rejected whole. What a transaction only read is not
  checked: a total computed from rows that have changed since is accepted.
- **The whole snapshot is sent again** at each SYNC. That is right also when a policy changed, but costs
  the size of what the user may read. Sending only the records after the last SYNC, filtered by the
  policies, is the next step; a new snapshot is then needed only after a `Q`.
- **The copy's log grows** by a snapshot per SYNC; compaction (below) keeps only the last snapshot and the pending work.
- **A copy belongs to one place.** The server knows a transaction by copy and number. Two devices that
  work on duplicates of one copy file would use the same numbers, and the server would take the second
  one's transactions for the first one's. Each device must make its own copy with SYNC.
- **Row-level security needs a server.** Who can open the server's file can read all of it, and names
  its own user with `--user`. The policies protect data when a server process holds the file,
  knows who is asking and sends only snapshots. The `sync` module's server side takes and gives
  records as bytes for that; the process and the connection are not there yet.

## Compaction and size

The log grows with every change, also when the same row is updated again and
again. `VACUUM` (round 9, [the rules](rounds/9-vacuum.md)) writes the whole database as
one record (`Q` statements and `+` rows, and on a server the copies it knows and what it
decided for each pushed transaction) to `<file>.vacuum`, flushes it and renames it over
the file. The header line becomes `taulu 1 <generation> <size>`; a process that takes the
lock and finds another generation at the path reads the new file from the start. A commit
that leaves the file over 1 MiB and over twice the size in its header runs VACUUM by itself,
so the file stays within about twice the data. *Tried* with the Rust build: 1,000,000 rows
make a 24 MB file; after five `UPDATE t SET v = v + 1` it is still 24 MB (329 MB before
compaction), and opening it to count the rows takes 1.5 s.

In the browser (`wasm/opfs.mjs`) a file with an open access handle cannot be renamed, so the
host copies the compact file over the database file and empties the `.vacuum` file; unlike
the rename on a disk, a tab closed in the middle of that copy can leave a broken file.

When the database no longer fits in memory the log becomes the write-ahead log of
a page file: tables and indexes as B-trees in fixed-size pages, the log replayed
into pages at checkpoint. That is the large step (it is most of what SQLite is);
`vfs` and the record format stay as they are.

## The browser

SQLite's WebAssembly build does this by swapping its file layer (its VFS), and
Taulu's `vfs` is the same seam:

| SQLite VFS | What it uses | Several tabs | Needs |
| --- | --- | --- | --- |
| `opfs` / `opfs-wl` | OPFS files in a Worker, Web Locks (FIFO) | yes, taking turns (`SQLITE_BUSY`, retried) | a Worker, COOP/COEP headers for SharedArrayBuffer |
| `opfs-sahpool` | a pool of OPFS sync access handles | no | a Worker only; the fastest |
| `kvvfs` | localStorage | yes | ~5 MB limit |

For Taulu the browser `vfs` is: the file in OPFS (Origin Private File System),
opened with `createSyncAccessHandle()` in a Worker (synchronous `read`, `write`,
`truncate`, `flush`, `getSize`, which is what `vfs` needs); and the lock is a Web
Lock (`navigator.locks.request(name, {mode: 'exclusive' | 'shared'})`), which, like
`flock`, goes away when the tab does. A sync access handle is exclusive to one
holder, so the handle is opened after the lock is taken and closed before it is
let go. Because Taulu's file is an append-only log, the tabs need no shared memory
and no COOP/COEP headers: a tab that takes the lock reads what the others
appended, the same way a process does. Where OPFS is missing, IndexedDB can hold
the records (one entry per record) behind the same `vfs`.

This works now for the Rust, `.rs` and `.rgr` versions: the `-wasi` builds are the whole program compiled
for WASI, and [wasm/opfs.mjs](../wasm/opfs.mjs) gives them OPFS files and Web Locks in a Worker.
`tests/browser.mjs` runs an offline copy that way in Chromium, with the tab closed in between and two tabs
syncing at once. Blood's compiler has no WASI target that we have tried; its module has no files.
