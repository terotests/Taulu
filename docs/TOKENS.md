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
