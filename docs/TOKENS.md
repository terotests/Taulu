# Tokens per language

The model is Claude Opus 5.6. Each round, one agent per language gets the same
description of a feature, the current code of its language and the language's
documentation, and works until it is done. The number is the agent's context at the
end minus about 48,000 tokens that every agent starts with. It says how much the
agent read and wrote; it is not the billed amount. Raw numbers: [bench/tokens.csv](../bench/tokens.csv).

## Round 0: the engine from nothing

Five agents per language; mean net tokens. All 20 programs passed every test.

| | Blood | Ranger .rgr | Ranger .rs | Rust |
| --- | --- | --- | --- | --- |
| Net tokens | 125,000 | 90,000 | 131,000 | 64,000 |
| Time | 7.1 min | 7.3 min | 9.1 min | 6.7 min |

The repository starts from the fourth program of each language, because all four of
those keep the parser, the name and type analysis and the execution apart.
`bench/tokens.csv` lists those four.

## Round 1: WITH, recursive queries and views

One agent per language, starting from the code in this repository
([the task](rounds/1-with-views.md)). All four were right the first time:
13,582 statements against SQLite, no wrong answer.

| | Blood | Ranger .rgr | Ranger .rs | Rust |
| --- | --- | --- | --- | --- |
| Net tokens | 72,000 | 57,000 | 83,000 | 59,000 |
| Time | 3.0 min | 2.8 min | 3.3 min | 2.9 min |
| Lines added | 217 | 352 | 329 | 213 |

The Ranger agents only had to make the JavaScript build (and cargo for `.rs`) work.
Afterwards one line of the `.rgr` source needed a change for the Rust target; the
other targets worked as they were.

## Round 2: window functions

One agent per language ([the task](rounds/2-window-functions.md)). Again all four were
right the first time: 7,346 statements, no wrong answer. All Ranger targets worked
without changes.

| | Blood | Ranger .rgr | Ranger .rs | Rust |
| --- | --- | --- | --- | --- |
| Net tokens | 86,000 | 65,000 | 96,000 | 69,000 |
| Time | 3.2 min | 3.3 min | 4.1 min | 3.6 min |
| Lines added | 344 | 454 | 500 | 345 |

## Round 3: everything again, with one structure and unit tests

One agent per language wrote the whole engine from nothing: rounds 0–2 and the speed rules in one
[specification](SPEC.md), with [the same files and unit tests](STRUCTURE.md) in every
language. The code in this repository is from this round. All four were right the first time:
9,476 statements, no wrong answer, and the other Ranger targets worked without changes. One loop of the `.rgr`
source was changed afterwards, because it was slow on the Rust target.

| | Blood | Ranger .rgr | Ranger .rs | Rust |
| --- | --- | --- | --- | --- |
| Net tokens | 248,000 | 214,000 | 276,000 | 167,000 |
| Time | 20 min | 26 min | 28 min | 21 min |
| Tool calls | 35 | 34 | 44 | 16 |
| Lines of the engine | 3,157 | 4,315 | 4,935 | 4,207 |
| Lines of unit tests | 1,111 | 1,423 | 2,924 | 1,313 |
| Unit tests | 458 | 650 | 409 | 491 |

What counts as one test differs between the languages, so the last row does not compare them.

## Round 4: UTF-8 text, LIMIT that stops recursion, a database file

One agent per language, starting from the code of round 3 ([the task](rounds/4-storage.md)):
text as UTF-8 characters, LIMIT that ends an endless recursive query, and a database file
that several processes share (an append-only log of committed rows, `flock`, the same file
format in every language). The Ranger agents also had to give the file layer a form for every
target (Go, C++, Rust, Python, PHP, Java), because Ranger's standard library only reads and
writes whole files; Blood and Rust have appending, `fsync` and `flock` in their standard libraries.

All four passed the old tests, the 19 new cases and `tests/storage.py` (a script in parts on one
file, files written by one build and read by the others, torn records, 12 processes of different
builds writing to one file at once) the first time, on all 16 builds. One fault was found
afterwards: on the `.rgr` PHP target `'0' = '00'` was true, because Ranger writes `==` of two
strings as PHP's loose `==` ([RANGER.md](RANGER.md)); it predates this round, and the new texts
in the random test found it.

| | Blood | Ranger .rgr | Ranger .rs | Rust |
| --- | --- | --- | --- | --- |
| Net tokens | 203,000 | 198,000 | 234,000 | 133,000 |
| Time | 14 min | 17 min | 22 min | 10 min |
| Tool calls | 84 | 84 | 116 | 41 |
| Lines added, engine | 857 | 1,635 | 1,126 | 827 |
| Lines added, with unit tests | 1,349 | 2,075 | 1,881 | 1,175 |
| Unit tests | 561 | 791 | 491 | 583 |

## Round 5: indexes

One agent per language, starting from the code of round 4 ([the task](rounds/5-indexes.md)):
`CREATE [UNIQUE] INDEX` on one or more columns and `DROP INDEX`, lookups through them in
queries, correlated subqueries, UPDATE and DELETE, a temporary hash for a correlated lookup
on a column without an index, indexes in the database file, and a counter of rows read so that
the unit tests can show a lookup reads only the rows it finds.

All four passed the old tests, the 7 new cases, the random test (now also creating, dropping
and breaking indexes, 7,533 statements) and `tests/storage.py` the first time, on all 20 builds.
One change was made afterwards: on the C++ and Rust targets the `.rgr` version took 3.4 s for a
correlated lookup without an index, because the join took the table's row list before it looked
at the hash it had kept, and those targets copy the list (50,000 rows for each of 20,000 outer
rows). Now a kept hash needs no rows: 47 ms.

The Blood agent was by mistake started with a placeholder instead of its prompt; it found the
prompt file itself, reading two scripts of this repository on the way, so its number is a little
high.

| | Blood | Ranger .rgr | Ranger .rs | Rust |
| --- | --- | --- | --- | --- |
| Net tokens | 183,000 | 176,000 | 178,000 | 145,000 |
| Time | 10 min | 10 min | 12 min | 8 min |
| Tool calls | 52 | 65 | 67 | 40 |
| Lines added, engine | 238 | 334 | 480 | 394 |
| Lines added, with unit tests | 631 | 776 | 1,196 | 785 |
| Unit tests | 650 | 927 | 567 | 654 |

## Round 6: users, row-level security, offline copies

One agent per language (Opus 5.6), starting from the code of round 5 ([the task](rounds/6-security-sync.md)): roles,
users and policies, local copies, SYNC with conflicts and retries, and two new modules. SQLite has none
of it, so the expected answers come from a model in `tests/sync.py`, and for reading through policies
from SQLite over tables that hold only the visible rows.

Faults found after the agents said they were done:

| | Blood | Ranger .rgr | Ranger .rs | Rust |
| --- | --- | --- | --- | --- |
| Hand-made cases wrong, first run | 0 of 49 | 0 of 49 | 0 of 49 | 0 of 49 |
| Simulations wrong, first run | 0 of 6 | 0 of 6 | 0 of 6 | 0 of 6 |
| Random databases wrong | 0 of 250 | 0 of 250 | 0 of 250 | 0 of 250 |
| Found by comparing the versions | 0 | 1 | 0 | 0 |

The one difference was `CREATE ROLE admin`, which the task did not say clearly; `.rgr` allowed it. It now
fails in all four. The `.rs` and `.rgr` sources gave the same answers on all their other targets
without changes. To see that the tests can fail, five faults were planted in the Rust version (a repeated
push not recognized, the server not checking policies, a rejected transaction half applied, hidden rows in a
copy, a read-only policy that lets change): all five were noticed. How often the agents' own builds and
tests failed on the way is not known; only tokens, time and tool calls are reported.

| | Blood | Ranger .rgr | Ranger .rs | Rust |
| --- | --- | --- | --- | --- |
| Net tokens | 236,000 | 245,000 | 262,000 | 210,000 |
| Time | 13 min | 15 min | 21 min | 12 min |
| Tool calls | 31 | 33 | 40 | 22 |
| Lines added, engine | 875 | 1,345 | 1,488 | 1,143 |
| Lines added, with unit tests | 1,509 | 1,943 | 2,623 | 1,805 |
| Unit tests | 767 | 1,130 | 674 | 810 |

## All rounds

Net tokens with Rust as 1. Round 0 is the mean of five agents, the others one agent each, so
small differences can be chance.

| | Blood | Ranger .rgr | Ranger .rs | Rust |
| --- | --- | --- | --- | --- |
| 0: from nothing | 2.0 | 1.4 | 2.0 | 1 |
| 1: added to existing code | 1.2 | 1.0 | 1.4 | 1 |
| 2: added to existing code | 1.2 | 0.9 | 1.4 | 1 |
| 3: from nothing, with unit tests | 1.5 | 1.3 | 1.7 | 1 |
| 4: added, with a file layer per target | 1.5 | 1.5 | 1.8 | 1 |
| 5: indexes | 1.3 | 1.2 | 1.2 | 1 |
| 6: row-level security, offline copies | 1.1 | 1.2 | 1.2 | 1 |
