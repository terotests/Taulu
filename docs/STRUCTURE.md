# How every version is built

The four versions have the same files, the same unit tests and the same way to run
them, so that they can be compared and a change can be made in all of them alike.

## Files

Code is in `src/`, one module per file, with these names in every language
(`.blood`, `.rs`, `.rgr`):

| Module | What is in it | May use |
| --- | --- | --- |
| `value` | a value (NULL, INT, TEXT), comparing, three-valued logic, hash keys, text form | – |
| `lexer` | the script to tokens | – |
| `ast` | the types of parsed statements, queries and expressions | `value` |
| `parser` | tokens to `ast`; `syntax` errors | `lexer`, `ast` |
| `catalog` | tables with their rows, constraints and key indexes; views; snapshot for ROLLBACK | `value`, `ast` |
| `plan` | the types of a checked query, ready to run | `value`, `ast`, `catalog` |
| `binder` | `ast` to `plan`: names, types, grouping; every error found before running | the above |
| `functions` | LENGTH, UPPER, LOWER, SUBSTR, ABS, LIKE and the arithmetic operators on values | `value` |
| `eval` | the value of a bound expression for a row, subqueries included | the above, `exec` |
| `exec` | running a query: sources, joins, filter, groups and aggregates, set operations, WITH, order and limit | the above, `eval`, `window` |
| `window` | window functions over the rows of a query | the above, `eval` |
| `vfs` | the database file as the operating system gives it: open or create, read from an offset, append, cut at a length, flush to disk, take and let go of the shared or exclusive lock. Nothing else in the program touches files | – |
| `journal` | the file format: encoding a transaction's changes as a record, reading the records after an offset (a torn last one left out), applying a record to the catalog | `value`, `catalog`, `vfs` |
| `security` | users, roles and policies: who the session is, the rows of a table a user may read, whether a user may change a row or add one, and who may run which statement | `value`, `ast`, `catalog`, `plan`, `eval` |
| `sync` | local copies: the server side (trying a copy's pending records as a user, remembering each (copy, seq), making a user's snapshot), the copy side (pending records, snapshot records, `taulu_pending` and `taulu_rejected`) and SYNC itself | `value`, `catalog`, `security`, `journal`, `vfs` |
| `engine` | each statement, transactions, locking and committing to the journal, and the printed result; `run(script) -> output`, and the same with a database file | the above |
| `api` | the library interface: open a session on a database, run one statement with its `?` values, typed results, close | `value`, `engine` |
| `main` | reads `input.sql`, the optional database path, `--user` and `--api`, calls `engine` (or `api` for `--api` requests), prints | `engine`, `api` |

Where a language does not allow the cycle `eval`–`exec`–`window`, solve it within these
files. A module that would be empty in a language still exists if it has something to say;
no other files are added. No file is longer than about 700 lines.

## Unit tests

Tests are in `tests/`, one file per module, named `<module>_test.<ext>` (Blood:
`<module>_tests.blood`, as its tool expects; Rust: included from the module tree with
`#[cfg(test)] #[path = "../tests/…"]`). `ast`, `plan` and `main` have none.

- A test calls the functions of its module directly, not the whole program. Only
  `engine_test` runs scripts and compares the printed result; `vfs_test`, `sync_test` and `engine_test` may use files in a temporary folder.
- Each test has a name that says what must hold, and checks one thing.
- Every rule of SPEC.md is checked in the test of the module that carries it out, and every error
  kind in the test of the module that finds it.
- `parser_test` checks precedence and every statement form; `binder_test` all its error
  kinds and the output names; `eval_test` NULL in every operator; `exec_test` each join
  kind, grouping, set operations and WITH; `window_test` every function and frame form;
  `journal_test` every op and value form, a torn record of each kind, and that applying
  what a transaction wrote gives the same tables; `security_test` each reading and
  changing rule and every error kind of it; `sync_test` each outcome of trying an op on
  the server, a snapshot for users with different policies, and that a push repeated with the
  old copy changes nothing; `engine_test` that a script run in
  parts against one file gives what it gives in one run; `api_test` every kind of result, the
  `?` rules and errors, and that a session keeps its state between statements, through the
  interface as a program calls it.
- A failing test makes the command exit with an error and prints its name, what was
  expected and what came.

The command is `./unit.sh` in the folder of each version. Its last line is
`N tests passed`, or `M of N tests failed`.
