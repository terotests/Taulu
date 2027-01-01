use super::*;

macro_rules! script {
    ($name:ident, $script:expr, $want:expr) => {
        case!($name, run($script), $want.to_string());
    };
}

const T: &str = "CREATE TABLE t (id INT PRIMARY KEY, a INT DEFAULT -5, s TEXT NOT NULL DEFAULT 'x', u INT UNIQUE);
    INSERT INTO t VALUES (1, 10, 'a', 1), (2, 20, 'b', NULL), (3, NULL, 'c', 3);";

/// What the statements print after `T`.
fn after(script: &str) -> String {
    run(&format!("{}{}", T, script)).replacen("ok\ninserted 3\n", "", 1)
}

macro_rules! after {
    ($name:ident, $script:expr, $want:expr) => {
        case!($name, after($script), $want.to_string());
    };
}

// Printing
script!(a_query_prints_header_rows_and_count, "SELECT 1 AS a, 'x y', NULL AS C;", "a|?|c\n1|x y|NULL\n(1 rows)\n");
script!(no_rows_print_header_and_count, "SELECT 1 AS a WHERE 0;", "a\n(0 rows)\n");
script!(empty_statements_print_nothing, ";;  ; -- only a comment\n;", "");
script!(create_drop_and_transactions_print_ok, "CREATE TABLE t (a INT); CREATE VIEW v AS SELECT * FROM t; DROP VIEW v; DROP TABLE t; BEGIN; COMMIT; BEGIN; ROLLBACK;", "ok\n".repeat(8));
script!(an_error_prints_its_kind_and_the_script_goes_on, "SELECT FROM; SELECT 1 a;", "error: syntax\na\n1\n(1 rows)\n");

// INSERT
after!(columns_not_listed_get_their_default, "INSERT INTO t (id) VALUES (4); SELECT * FROM t WHERE id = 4;", "inserted 1\nid|a|s|u\n4|-5|x|NULL\n(1 rows)\n");
after!(columns_may_be_listed_in_any_order, "INSERT INTO t (s, id) VALUES ('q', 2 + 2); SELECT id, s FROM t WHERE id = 4;", "inserted 1\nid|s\n4|q\n(1 rows)\n");
after!(an_explicit_null_is_not_the_default, "INSERT INTO t (id, a) VALUES (4, NULL); SELECT a FROM t WHERE id = 4;", "inserted 1\na\nNULL\n(1 rows)\n");
after!(insert_select_reads_the_table_as_it_was, "INSERT INTO t (id) SELECT id + 3 FROM t; SELECT COUNT(*) AS n FROM t;", "inserted 3\nn\n6\n(1 rows)\n");
after!(insert_of_no_rows, "INSERT INTO t (id) SELECT id FROM t WHERE 0;", "inserted 0\n");
after!(insert_with_a_with_query, "INSERT INTO t (id) WITH x AS (SELECT 9 AS n) SELECT n FROM x;", "inserted 1\n");
after!(values_may_be_subqueries_on_the_table, "INSERT INTO t (id) VALUES ((SELECT MAX(id) FROM t) + 1), ((SELECT MAX(id) FROM t) + 2); SELECT MAX(id) AS m FROM t;", "inserted 2\nm\n5\n(1 rows)\n");
after!(a_failed_insert_changes_nothing, "INSERT INTO t (id) VALUES (4), (1); SELECT COUNT(*) AS n FROM t;", "error: constraint\nn\n3\n(1 rows)\n");
after!(not_null_is_checked, "INSERT INTO t (id, s) VALUES (4, NULL); INSERT INTO t (s) VALUES ('a');", "error: constraint\nerror: constraint\n");
after!(unique_allows_nulls, "INSERT INTO t (id, u) VALUES (4, NULL); INSERT INTO t (id, u) VALUES (5, 3);", "inserted 1\nerror: constraint\n");

// UPDATE and DELETE
after!(update_counts_matching_rows, "UPDATE t SET a = 20 WHERE id > 1; UPDATE t SET a = 1 WHERE 0;", "updated 2\nupdated 0\n");
after!(update_moves_all_keys, "UPDATE t SET id = id + 1; SELECT id FROM t ORDER BY id;", "updated 3\nid\n2\n3\n4\n(3 rows)\n");
after!(update_sees_the_row_as_it_was, "UPDATE t SET a = id, id = a WHERE id = 1; SELECT id, a FROM t WHERE id = 10;", "updated 1\nid|a\n10|1\n(1 rows)\n");
after!(update_subqueries_see_the_old_data, "UPDATE t SET a = (SELECT SUM(id) FROM t x WHERE x.id >= t.id), id = -id; SELECT id, a FROM t ORDER BY id;", "updated 3\nid|a\n-3|3\n-2|5\n-1|6\n(3 rows)\n");
after!(a_failed_update_changes_nothing, "UPDATE t SET id = 7; UPDATE t SET s = NULL WHERE id = 1; SELECT id, s FROM t ORDER BY 1;", "error: constraint\nerror: constraint\nid|s\n1|a\n2|b\n3|c\n(3 rows)\n");
after!(delete_counts_rows, "DELETE FROM t WHERE id = 2; DELETE FROM t; DELETE FROM t;", "deleted 1\ndeleted 2\ndeleted 0\n");
after!(delete_sees_the_old_data, "DELETE FROM t WHERE id > (SELECT MIN(id) FROM t) AND EXISTS (SELECT 1 FROM t x WHERE x.id = t.id - 1);", "deleted 2\n");
after!(a_deleted_key_can_be_used_again, "DELETE FROM t WHERE id = 1; INSERT INTO t (id, u) VALUES (1, 1);", "deleted 1\ninserted 1\n");

// Transactions
after!(rollback_undoes_everything, "BEGIN; INSERT INTO t (id) VALUES (9); UPDATE t SET id = id + 1; DELETE FROM t WHERE id = 2; CREATE TABLE n (a INT); CREATE VIEW v AS SELECT 1 AS o; DROP TABLE t; ROLLBACK; SELECT id FROM t ORDER BY id; SELECT * FROM n; SELECT * FROM v;",
    "ok\ninserted 1\nupdated 4\ndeleted 1\nok\nok\nok\nok\nid\n1\n2\n3\n(3 rows)\nerror: table\nerror: table\n");
after!(commit_keeps_everything, "BEGIN; DELETE FROM t; COMMIT; SELECT COUNT(*) AS n FROM t;", "ok\ndeleted 3\nok\nn\n0\n(1 rows)\n");
after!(a_failed_statement_does_not_end_the_transaction, "BEGIN; DELETE FROM t WHERE id = 1; INSERT INTO t (id) VALUES (2); SELECT x; ROLLBACK; SELECT COUNT(*) AS n FROM t;", "ok\ndeleted 1\nerror: constraint\nerror: column\nok\nn\n3\n(1 rows)\n");
script!(transaction_errors, "COMMIT; ROLLBACK; BEGIN; BEGIN; COMMIT; COMMIT;", "error: transaction\nerror: transaction\nok\nerror: transaction\nok\nerror: transaction\n");

// Errors
after!(errors_are_found_without_rows, "DELETE FROM t; SELECT s + 1 FROM t; SELECT LENGTH(s, s) FROM t; SELECT nope FROM t;", "deleted 3\nerror: type\nerror: arity\nerror: column\n");
after!(table_errors, "CREATE TABLE t (a INT); DROP TABLE x; DROP VIEW t; SELECT * FROM x; CREATE VIEW t AS SELECT 1;", "error: table\n".repeat(5));
after!(view_errors, "CREATE VIEW v AS SELECT id FROM t; CREATE TABLE v (a INT); DROP TABLE v; INSERT INTO v VALUES (1); CREATE VIEW w AS SELECT x FROM t; SELECT * FROM w;", "ok\nerror: table\nerror: table\nerror: table\nerror: column\nerror: table\n");
after!(cardinality_error, "SELECT (SELECT id FROM t); UPDATE t SET a = (SELECT id FROM t); SELECT a FROM t WHERE id = 1;", "error: cardinality\nerror: cardinality\na\n10\n(1 rows)\n");
after!(aggregate_error, "SELECT id FROM t WHERE COUNT(*) > 1;", "error: aggregate\n");

// Views
after!(a_view_works_again_with_a_new_table, "CREATE VIEW v AS SELECT id FROM t; DROP TABLE t; SELECT * FROM v; CREATE TABLE t (id INT); SELECT * FROM v;", "ok\nok\nerror: table\nok\nid\n(0 rows)\n");

#[test]
fn the_example_prints_what_it_should() {
    let want = include_str!("../../tests/example.txt");
    let got = run(include_str!("../../tests/example.sql"));
    let different = want.lines().zip(got.lines()).find(|(w, g)| w != g);
    assert!(got == want, "expected and came first differ in {:?}", different);
}

#[test]
fn many_small_changes_to_a_large_table_are_fast() {
    let mut script = String::from("CREATE TABLE b (id INT PRIMARY KEY, n INT);");
    (0..20000).for_each(|i| script += &format!("INSERT INTO b VALUES ({}, 0);", i));
    (0..20000).for_each(|i| script += &format!("UPDATE b SET n = n + 1 WHERE id = {};", i));
    (0..10000).for_each(|i| script += &format!("BEGIN; DELETE FROM b WHERE id = {}; COMMIT;", i));
    script += "SELECT COUNT(*) AS c, SUM(n) AS s FROM b;";
    let start = std::time::Instant::now();
    assert!(run(&script).ends_with("c|s\n10000|10000\n(1 rows)\n"));
    assert!(start.elapsed().as_secs() < 20, "expected a few seconds, came {:?}", start.elapsed());
}
