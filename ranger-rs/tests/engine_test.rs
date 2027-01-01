use ranger::prelude::*;

use crate::engine::run;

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
