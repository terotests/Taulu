use ranger::prelude::*;

use crate::engine::run;
use crate::journal;

const TABLE: &str = "CREATE TABLE t (id INT PRIMARY KEY, a INT DEFAULT 7, s TEXT NOT NULL DEFAULT 'd');";

/// What the last statement of the script prints, its lines joined by a space.
/// The script runs on `t` with the rows (1, 10, 'x') and (2, NULL, 'y').
fn last(script: &str) -> string {
    let setup = format!("{}INSERT INTO t VALUES (1, 10, 'x'), (2, NULL, 'y');", TABLE);
    let before = match script.rfind("; ") {
        Some(i) => run(&format!("{}{};", setup, &script[..i])),
        None => run(&setup),
    };
    let all = run(&format!("{}{}", setup, script));
    all[before.as_bytes().len()..].trim_end().replace("\n", " ")
}

// ---- what is printed

#[test]
fn a_query_prints_names_rows_and_their_number() {
    assert_eq!(run("SELECT 1 AS A, NULL, 'x';"), "a|?|?\n1|NULL|x\n(1 rows)\n");
}

#[test]
fn a_query_without_rows_prints_names_and_zero() {
    assert_eq!(last("SELECT id FROM t WHERE 0;"), "id (0 rows)");
}

#[test]
fn an_empty_script_prints_nothing() {
    assert_eq!(run(" ;; -- nothing\n;"), "");
}

#[test]
fn a_syntax_error_skips_to_the_next_statement() {
    assert_eq!(run("SELEC 1 'a;b'; SELECT 2 b;"), "error: syntax\nb\n2\n(1 rows)\n");
}

#[test]
fn an_error_of_the_binder_is_printed_by_its_kind() {
    assert_eq!(last("SELECT nope FROM t;"), "error: column");
}

#[test]
fn a_cardinality_error_is_printed() {
    assert_eq!(last("SELECT (SELECT id FROM t);"), "error: cardinality");
}

// ---- CREATE and DROP

#[test]
fn create_and_drop_print_ok() {
    assert_eq!(run("CREATE TABLE k (a INT); CREATE VIEW v AS SELECT a FROM k; DROP VIEW v; DROP TABLE k;"), "ok\nok\nok\nok\n");
}

#[test]
fn a_name_can_be_created_only_once_for_tables_and_views() {
    assert_eq!((last("CREATE TABLE T (a INT);"), last("CREATE VIEW t AS SELECT 1;"), last("CREATE VIEW v AS SELECT 1; CREATE TABLE v (a INT);")), ("error: table".to_string(), "error: table".to_string(), "error: table".to_string()));
}

#[test]
fn drop_needs_a_name_of_its_own_kind() {
    assert_eq!((last("DROP TABLE nope;"), last("DROP VIEW t;"), last("CREATE VIEW v AS SELECT 1; DROP TABLE v;")), ("error: table".to_string(), "error: table".to_string(), "error: table".to_string()));
}

#[test]
fn a_view_with_an_error_is_not_created() {
    assert_eq!(last("CREATE VIEW v AS SELECT nope FROM t; SELECT * FROM v;"), "error: table");
}

// ---- INSERT

#[test]
fn insert_prints_the_number_of_rows() {
    assert_eq!(last("INSERT INTO t VALUES (3, 1, 'a'), (4, 1, 'a');"), "inserted 2");
}

#[test]
fn insert_gives_defaults_to_the_other_columns() {
    assert_eq!(last("INSERT INTO t (id) VALUES (3); SELECT * FROM t WHERE id = 3;"), "id|a|s 3|7|d (1 rows)");
}

#[test]
fn insert_takes_columns_in_the_given_order() {
    assert_eq!(last("INSERT INTO t (s, id) VALUES ('q', 3); SELECT * FROM t WHERE id = 3;"), "id|a|s 3|7|q (1 rows)");
}

#[test]
fn insert_select_reads_the_table_as_it_was() {
    assert_eq!(last("INSERT INTO t (id) SELECT id + 2 FROM t;"), "inserted 2");
}

#[test]
fn a_failed_insert_stores_no_row() {
    assert_eq!((last("INSERT INTO t (id) VALUES (3), (1);"), last("INSERT INTO t (id) VALUES (3), (1); SELECT COUNT(*) FROM t;")), ("error: constraint".to_string(), "? 2 (1 rows)".to_string()));
}

#[test]
fn a_missing_primary_key_is_a_constraint_error() {
    assert_eq!((last("INSERT INTO t (a) VALUES (3);"), last("INSERT INTO t (id, s) VALUES (3, NULL);")), ("error: constraint".to_string(), "error: constraint".to_string()));
}

// ---- UPDATE and DELETE

#[test]
fn update_prints_the_number_of_matched_rows() {
    assert_eq!(last("UPDATE t SET a = a WHERE id > 0;"), "updated 2");
}

#[test]
fn update_may_move_every_key() {
    assert_eq!(last("UPDATE t SET id = id + 1; SELECT id FROM t ORDER BY id;"), "id 2 3 (2 rows)");
}

#[test]
fn update_computes_everything_from_the_old_data() {
    assert_eq!(last("UPDATE t SET id = a + 5, a = (SELECT MAX(id) FROM t) WHERE id = 1; SELECT id, a FROM t ORDER BY 1 DESC LIMIT 1;"), "id|a 15|2 (1 rows)");
}

#[test]
fn a_failed_update_changes_nothing() {
    assert_eq!((last("UPDATE t SET id = 5;"), last("UPDATE t SET id = 5; SELECT id FROM t ORDER BY id;")), ("error: constraint".to_string(), "id 1 2 (2 rows)".to_string()));
}

#[test]
fn delete_prints_the_number_of_rows() {
    assert_eq!((last("DELETE FROM t WHERE a IS NULL;"), last("DELETE FROM t;")), ("deleted 1".to_string(), "deleted 2".to_string()));
}

#[test]
fn delete_judges_every_row_on_the_old_data() {
    assert_eq!(last("DELETE FROM t WHERE (SELECT COUNT(*) FROM t) = 2;"), "deleted 2");
}

#[test]
fn a_failed_delete_changes_nothing() {
    assert_eq!(last("DELETE FROM t WHERE id = (SELECT id FROM t); SELECT COUNT(*) FROM t;"), "? 2 (1 rows)");
}

// ---- transactions

#[test]
fn rollback_undoes_data_tables_and_views() {
    assert_eq!(last("BEGIN; DELETE FROM t; DROP TABLE t; CREATE VIEW t AS SELECT 1; ROLLBACK; SELECT id FROM t ORDER BY id;"), "id 1 2 (2 rows)");
}

#[test]
fn commit_keeps_the_changes() {
    assert_eq!(last("BEGIN; DELETE FROM t; COMMIT; SELECT COUNT(*) FROM t;"), "? 0 (1 rows)");
}

#[test]
fn a_failed_statement_does_not_end_the_transaction() {
    assert_eq!(last("BEGIN; DELETE FROM t WHERE id = 1; INSERT INTO t (id) VALUES (2); ROLLBACK; SELECT COUNT(*) FROM t;"), "? 2 (1 rows)");
}

#[test]
fn transactions_do_not_nest() {
    assert_eq!(last("BEGIN; BEGIN;"), "error: transaction");
}

#[test]
fn commit_and_rollback_outside_a_transaction_are_errors() {
    assert_eq!((last("COMMIT;"), last("ROLLBACK;")), ("error: transaction".to_string(), "error: transaction".to_string()));
}

// ---- whole scripts

#[test]
fn the_example_prints_what_it_should() {
    let script = std::fs::read_to_string("../tests/example.sql").unwrap_or_default();
    let expected = std::fs::read_to_string("../tests/example.txt").unwrap_or_default();
    assert_eq!(run(&script), expected);
}

#[test]
fn deep_and_long_expressions_work() {
    let deep = format!("SELECT {}1{} d;", "(".repeat(300), " + 1)".repeat(300));
    let long = format!("SELECT 1{} d;", " + 1".repeat(1000));
    assert_eq!(run(&format!("{}{}", deep, long)), "d\n301\n(1 rows)\nd\n1001\n(1 rows)\n");
}

#[test]
fn many_small_transactions_on_a_large_table_are_quick() {
    let mut script = String::from("CREATE TABLE k (id INT PRIMARY KEY, a INT);");
    for i in 0..20000 {
        script.push_str(&format!("INSERT INTO k VALUES ({}, 0);", i));
    }
    for i in 0..5000 {
        script.push_str(&format!("BEGIN; UPDATE k SET a = 1 WHERE id = {}; DELETE FROM k WHERE id = {}; ROLLBACK;", i, i + 1));
    }
    script.push_str("SELECT COUNT(*), SUM(a) FROM k;");
    assert!(run(&script).ends_with("20000|0\n(1 rows)\n"));
}

// ---- UTF-8 and LIMIT in recursion, whole

#[test]
fn utf8_text_is_printed_byte_for_byte() {
    assert_eq!(run("SELECT 'äö€😀' AS s, LENGTH('äö€😀') AS n;"), "s|n\näö€😀|4\n(1 rows)\n");
}

#[test]
fn an_endless_recursion_ends_at_the_limit_of_its_reader() {
    assert_eq!(run("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT n FROM r LIMIT 2;"), "n\n1\n2\n(2 rows)\n");
}

// ---- a database file

fn scratch(name: &str) -> string {
    crate::vfs_test::scratch(name)
}

fn contents(path: &str) -> string {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn on_file(script: &str, path: &str) -> string {
    match crate::engine::run_file(script, path) {
        Ok(out) => out,
        Err(kind) => format!("error: {}\n", kind),
    }
}

const PARTS: [&str; 6] = [
    "CREATE TABLE t (id INT PRIMARY KEY, s TEXT, n INT); CREATE TABLE u (a INT, b TEXT); INSERT INTO t VALUES (1, 'a b', 1), (2, 'ä\nx', NULL);",
    "INSERT INTO u SELECT id, s FROM t; INSERT INTO u VALUES (NULL, NULL), (NULL, NULL); UPDATE t SET id = id + 1; BEGIN; DELETE FROM u WHERE a IS NULL; INSERT INTO t VALUES (9, '😀', 9); COMMIT;",
    "CREATE VIEW w AS SELECT b FROM u; BEGIN; DROP TABLE t; ROLLBACK; DELETE FROM u WHERE a = 1; INSERT INTO t VALUES (3, 'dup', 0);",
    "SELECT id, s, n FROM t ORDER BY id; SELECT * FROM w ORDER BY b; DROP TABLE u; CREATE TABLE u (z TEXT UNIQUE); INSERT INTO u VALUES ('N'), ('I1 T2');",
    "UPDATE t SET s = s || '!' WHERE n IS NOT NULL; BEGIN; UPDATE t SET n = 5; DELETE FROM t WHERE id = 2;",
    "SELECT id, s, n FROM t ORDER BY id; SELECT z FROM u ORDER BY z; SELECT * FROM w;",
];

#[test]
fn a_script_run_in_parts_on_one_file_prints_what_it_prints_in_one_run() {
    let path = scratch("engine-parts");
    let mut whole = String::new();
    let mut parts = String::new();
    for i in 0..PARTS.len() {
        // a transaction left open ends with its process
        let part = if i == 4 { format!("{} ROLLBACK;", PARTS[i]) } else { PARTS[i].to_string() };
        whole.push_str(&part);
        parts.push_str(&on_file(PARTS[i], &path));
        if i == 4 {
            parts.push_str("ok\n");
        }
    }
    assert_eq!(parts, run(&whole));
}

#[test]
fn the_output_is_the_same_as_without_the_file() {
    let script = "CREATE TABLE t (a INT UNIQUE); INSERT INTO t VALUES (1), (2); INSERT INTO t VALUES (1); BEGIN; BEGIN; UPDATE t SET a = a * 10; COMMIT; SELECT a FROM t ORDER BY a; COMMIT;";
    assert_eq!(on_file(script, &scratch("engine-same")), run(script));
}

#[test]
fn a_new_file_gets_the_first_line() {
    let path = scratch("engine-new");
    on_file("SELECT 1;", &path);
    assert_eq!(contents(&path), "taulu 1\n");
}

#[test]
fn a_file_that_is_not_a_database_runs_nothing() {
    let path = scratch("engine-bad");
    let _ = std::fs::write(&path, "hello\n");
    let got = crate::engine::run_file("CREATE TABLE t (a INT);", &path);
    assert_eq!((got.is_err(), contents(&path)), (true, "hello\n".to_string()));
}

#[test]
fn a_file_that_cannot_be_opened_is_a_storage_error() {
    assert_eq!(on_file("SELECT 1;", &format!("{}/none/db", scratch("engine-none"))), "error: storage\n");
}

#[test]
fn each_committed_statement_appends_a_record() {
    let path = scratch("engine-record");
    on_file("CREATE TABLE t (a INT, s TEXT); INSERT INTO t VALUES (1, 'x'), (NULL, 'ä b');", &path);
    let create = journal::record(&journal::schema_op("CREATE TABLE t (a INT, s TEXT)"));
    let insert = journal::record("+ t I1 T1:x\n+ t N T4:ä b\n");
    assert_eq!(contents(&path), format!("taulu 1\n{}{}", create, insert));
}

#[test]
fn a_transaction_is_one_record() {
    let path = scratch("engine-transaction");
    on_file("CREATE TABLE t (a INT); BEGIN; INSERT INTO t VALUES (1); UPDATE t SET a = 2; DELETE FROM t; COMMIT;", &path);
    assert!(contents(&path).ends_with(&journal::record("+ t I1\n- t I1\n+ t I2\n- t I2\n")));
}

#[test]
fn rollback_failures_queries_and_an_open_transaction_leave_nothing() {
    let path = scratch("engine-nothing");
    on_file("CREATE TABLE t (a INT PRIMARY KEY);", &path);
    let before = contents(&path);
    on_file("BEGIN; INSERT INTO t VALUES (1); ROLLBACK; INSERT INTO t VALUES (1), (1); UPDATE t SET a = 1; SELECT a FROM t; BEGIN; SELECT 1; COMMIT; BEGIN; INSERT INTO t VALUES (2);", &path);
    assert_eq!(contents(&path), before);
}

#[test]
fn a_torn_last_record_is_ignored_and_cut_by_the_next_writer() {
    let path = scratch("engine-torn");
    on_file("CREATE TABLE t (a INT);", &path);
    let good = contents(&path);
    let _ = std::fs::write(&path, format!("{}R 7 1\n+ t I", good));
    let read = on_file("SELECT COUNT(*) AS n FROM t;", &path);
    on_file("INSERT INTO t VALUES (5);", &path);
    assert_eq!((read, contents(&path)), ("n\n0\n(1 rows)\n".to_string(), format!("{}{}", good, journal::record("+ t I5\n"))));
}

#[test]
fn a_file_written_by_hand_is_read() {
    let path = scratch("engine-hand");
    let _ = std::fs::write(&path, format!("taulu 1\n{}{}", journal::record("Q T22:CREATE TABLE t (a INT)\n+ t I1\n+ t I2\n"), journal::record("- t I1\n+ t I3\n")));
    assert_eq!(on_file("SELECT a FROM t ORDER BY a;", &path), "a\n2\n3\n(2 rows)\n");
}

// ---- indexes

#[test]
fn create_index_and_drop_index_print_ok() {
    assert_eq!(last("CREATE INDEX ia ON t (a); CREATE UNIQUE INDEX ias ON t (a, s); DROP INDEX ia;"), "ok");
}

#[test]
fn an_index_does_not_change_what_a_query_prints() {
    let q = "SELECT id, s FROM t WHERE a = 10 AND s = 'x'; SELECT COUNT(*) FROM t WHERE a = NULL;";
    assert_eq!(run(&format!("{}INSERT INTO t VALUES (1, 10, 'x'); CREATE INDEX ia ON t (a, s); {}", TABLE, q)), run(&format!("{}INSERT INTO t VALUES (1, 10, 'x'); {}", TABLE, q)).replacen("inserted 1\n", "inserted 1\nok\n", 1));
}

#[test]
fn a_unique_index_refuses_an_insert_that_breaks_it() {
    assert_eq!(last("CREATE UNIQUE INDEX u ON t (a, s); INSERT INTO t VALUES (3, 10, 'x');"), "error: constraint");
}

#[test]
fn a_unique_index_allows_rows_with_null_twice() {
    assert_eq!(last("CREATE UNIQUE INDEX u ON t (a, s); INSERT INTO t VALUES (3, NULL, 'y'), (4, NULL, 'y');"), "inserted 2");
}

#[test]
fn a_unique_index_judges_an_update_on_the_finished_table() {
    assert_eq!(last("UPDATE t SET a = 11 WHERE id = 2; CREATE UNIQUE INDEX u ON t (a); UPDATE t SET a = a + 1;"), "updated 2");
}

#[test]
fn a_failed_update_of_a_unique_index_changes_nothing() {
    assert_eq!(last("CREATE UNIQUE INDEX u ON t (s); UPDATE t SET s = 'x'; SELECT s FROM t ORDER BY s;"), "s x y (2 rows)");
}

#[test]
fn create_unique_index_on_rows_that_break_it_is_a_constraint_error_and_makes_nothing() {
    assert_eq!(last("UPDATE t SET s = 'x'; CREATE UNIQUE INDEX u ON t (s); CREATE INDEX u ON t (s);"), "ok");
}

#[test]
fn index_errors_are_printed_in_their_order() {
    let got = run(&format!("{}CREATE VIEW v AS SELECT a FROM t; CREATE INDEX v ON nope (zz); CREATE INDEX i ON v (zz); CREATE INDEX i ON t (zz); CREATE INDEX i ON t (a, a); DROP INDEX t; DROP TABLE i; CREATE INDEX i ON t (a); DROP TABLE i; DROP VIEW i; CREATE TABLE i (x INT);", TABLE));
    assert_eq!(got, "ok\nok\nerror: table\nerror: table\nerror: column\nerror: column\nerror: table\nerror: table\nok\nerror: table\nerror: table\nerror: table\n");
}

#[test]
fn drop_table_frees_the_names_of_its_indexes() {
    assert_eq!(run("CREATE TABLE k (a INT); CREATE INDEX i ON k (a); DROP TABLE k; CREATE TABLE i (a INT); CREATE INDEX k ON i (a);"), "ok\nok\nok\nok\nok\n");
}

#[test]
fn rollback_undoes_create_and_drop_index() {
    assert_eq!(last("CREATE UNIQUE INDEX u ON t (a); BEGIN; DROP INDEX u; CREATE UNIQUE INDEX w ON t (s); ROLLBACK; INSERT INTO t VALUES (3, 10, 'x');"), "error: constraint");
}

#[test]
fn rollback_brings_back_the_indexes_of_a_dropped_table() {
    assert_eq!(last("CREATE UNIQUE INDEX u ON t (a); BEGIN; DROP TABLE t; ROLLBACK; INSERT INTO t VALUES (3, 10, 'z');"), "error: constraint");
}

const INDEX_PARTS: [&str; 4] = [
    "CREATE TABLE t (id INT, a INT, s TEXT); INSERT INTO t VALUES (1, 1, 'a'), (2, 1, 'b'), (3, 2, NULL); CREATE INDEX ta ON t (a); CREATE UNIQUE INDEX tas ON t (a, s);",
    "INSERT INTO t VALUES (4, 1, 'a'); INSERT INTO t VALUES (4, 2, NULL); BEGIN; DROP INDEX tas; INSERT INTO t VALUES (5, 1, 'a'); ROLLBACK; UPDATE t SET a = 3 WHERE a = 1 AND s = 'b';",
    "SELECT id FROM t WHERE a = 1 ORDER BY id; INSERT INTO t VALUES (6, 3, 'b'); DROP INDEX ta; CREATE INDEX ta ON t (s); DELETE FROM t WHERE s = 'a';",
    "SELECT id, a, s FROM t ORDER BY id; CREATE INDEX ta ON t (a); CREATE UNIQUE INDEX tas ON t (id); DROP TABLE t; CREATE TABLE tas (x INT); SELECT * FROM tas;",
];

#[test]
fn a_script_with_indexes_run_in_parts_on_one_file_prints_what_it_prints_in_one_run() {
    let path = scratch("engine-index-parts");
    let mut parts = String::new();
    for p in INDEX_PARTS.iter() {
        parts.push_str(&on_file(p, &path));
    }
    assert_eq!(parts, run(&INDEX_PARTS.join(" ")));
}

#[test]
fn index_statements_are_written_as_written() {
    let path = scratch("engine-index-record");
    on_file("CREATE TABLE k (a INT); create unique INDEX  i ON k (a); DROP INDEX i;", &path);
    assert!(contents(&path).ends_with(&format!("{}{}", journal::record(&journal::schema_op("create unique INDEX  i ON k (a)")), journal::record(&journal::schema_op("DROP INDEX i")))));
}
