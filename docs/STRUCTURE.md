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
| `engine` | each statement, transactions, and the printed result; `run(script) -> output` | the above |
| `main` | reads `input.sql`, calls `engine`, prints | `engine` |

Where a language does not allow the cycle `eval`–`exec`–`window`, solve it within these
files. A module that would be empty in a language still exists if it has something to say;
no other files are added. No file is longer than about 700 lines.

## Unit tests

Tests are in `tests/`, one file per module, named `<module>_test.<ext>` (Blood:
`<module>_tests.blood`, as its tool expects; Rust: included from the module tree with
`#[cfg(test)] #[path = "../tests/…"]`). `ast`, `plan` and `main` have none.

- A test calls the functions of its module directly, not the whole program. Only
  `engine_test` runs scripts and compares the printed result.
- Each test has a name that says what must hold, and checks one thing.
- Every rule of SPEC.md is checked in the test of the module that carries it out, and every error
  kind in the test of the module that finds it.
- `parser_test` checks precedence and every statement form; `binder_test` all its error
  kinds and the output names; `eval_test` NULL in every operator; `exec_test` each join
  kind, grouping, set operations and WITH; `window_test` every function and frame form.
- A failing test makes the command exit with an error and prints its name, what was
  expected and what came.

The command is `./unit.sh` in the folder of each version. Its last line is
`N tests passed`, or `M of N tests failed`.
