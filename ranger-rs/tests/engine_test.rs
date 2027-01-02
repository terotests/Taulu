use ranger::prelude::*;

use crate::journal;
use crate::value::Value;

const TABLE: &str = "CREATE TABLE t (id INT PRIMARY KEY, a INT DEFAULT 7, s TEXT NOT NULL DEFAULT 'd');";

/// What the script prints for the owner.
fn run(script: &str) -> string {
    crate::engine::run(script, "")
}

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
    let deep = format!("SELECT {}1{} d;", "(".repeat(190), " + 1)".repeat(190));
    let long = format!("SELECT 1{} d;", " + 1".repeat(390));
    assert_eq!(run(&format!("{}{}", deep, long)), "d\n191\n(1 rows)\nd\n391\n(1 rows)\n");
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
    as_user(script, path, "")
}

fn as_user(script: &str, path: &str, user: &str) -> string {
    match crate::engine::run_file(script, path, user) {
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
    let got = crate::engine::run_file("CREATE TABLE t (a INT);", &path, "");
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

// ---- users and policies

/// t2 (id, o, v) is seen by role r where o is the user, and by s, only to read, where v > 50.
const SECURED: &str = "CREATE ROLE r; CREATE ROLE s; CREATE USER ann ROLE r; CREATE USER bob ROLE r, s; CREATE TABLE p (id INT PRIMARY KEY, o TEXT, v INT NOT NULL); CREATE POLICY own ON p TO r USING (o = CURRENT_USER); CREATE POLICY big ON p FOR SELECT TO s USING (v > 50); CREATE VIEW w AS SELECT CURRENT_USER AS u, COUNT(*) AS n FROM p; INSERT INTO p VALUES (1, 'ann', 1), (2, 'bob', 2), (3, 'joe', 99), (4, NULL, 4);";

/// What the script prints for a user on the tables of `SECURED`.
fn secured(script: &str, user: &str) -> string {
    let setup = format!("{}SET USER {};", SECURED, user);
    run(&format!("{}{}", setup, script))[run(&setup).len()..].trim_end().replace("\n", " ")
}

#[test]
fn a_session_runs_as_the_given_user_in_lower_case_names() {
    assert_eq!((run("SELECT CURRENT_USER AS u;"), crate::engine::run("SELECT CURRENT_USER AS u;", "ann"), run("SET USER Bob; SELECT CURRENT_USER AS u;")), ("u\nadmin\n(1 rows)\n".to_string(), "u\nann\n(1 rows)\n".to_string(), "ok\nu\nbob\n(1 rows)\n".to_string()));
}

#[test]
fn a_user_sees_the_rows_of_the_policies_of_the_roles() {
    assert_eq!((secured("SELECT id FROM p ORDER BY id;", "ann"), secured("SELECT id FROM p ORDER BY id;", "bob"), secured("SELECT id FROM p;", "nobody")), ("id 1 (1 rows)".to_string(), "id 2 3 (2 rows)".to_string(), "id (0 rows)".to_string()));
}

#[test]
fn a_view_runs_as_the_user_who_uses_it() {
    assert_eq!((secured("SELECT * FROM w;", "bob"), secured("SELECT * FROM w;", "admin")), ("u|n bob|2 (1 rows)".to_string(), "u|n admin|4 (1 rows)".to_string()));
}

#[test]
fn update_and_delete_leave_rows_that_may_only_be_read() {
    assert_eq!((secured("UPDATE p SET v = 7;", "bob"), secured("DELETE FROM p WHERE id = 3;", "bob"), secured("DELETE FROM p;", "bob")), ("updated 1".to_string(), "deleted 0".to_string(), "deleted 1".to_string()));
}

#[test]
fn a_new_row_outside_the_policies_is_a_permission_error_and_changes_nothing() {
    assert_eq!((secured("INSERT INTO p VALUES (9, 'bob', 1), (8, 'ann', 99); SELECT COUNT(*) AS n FROM p;", "bob"), secured("UPDATE p SET o = 'ann';", "bob")), ("error: permission n 2 (1 rows)".to_string(), "error: permission".to_string()));
}

#[test]
fn permission_goes_before_constraint_and_constraints_see_hidden_rows() {
    assert_eq!((secured("INSERT INTO p VALUES (1, 'joe', NULL);", "bob"), secured("INSERT INTO p VALUES (1, 'bob', 1);", "bob")), ("error: permission".to_string(), "error: constraint".to_string()));
}

#[test]
fn only_the_owner_creates_drops_and_sets_the_user() {
    let got = secured("CREATE TABLE q (a INT); CREATE ROLE ann; DROP VIEW nope; CREATE POLICY x ON p TO r USING ((SELECT 1)); DROP POLICY own ON p; SET USER admin;", "ann");
    assert_eq!(got, ["error: permission"; 6].join(" "));
}

#[test]
fn rollback_brings_back_the_policies_of_a_dropped_table() {
    assert_eq!(secured("BEGIN; DROP TABLE p; ROLLBACK; SET USER ann; SELECT id FROM p;", "admin"), "ok ok ok ok id 1 (1 rows)");
}

#[test]
fn a_table_is_open_again_when_its_last_policy_is_dropped() {
    assert_eq!(secured("DROP POLICY own ON p; DROP POLICY big ON p; SET USER nobody; SELECT COUNT(*) AS n FROM p;", "admin"), "ok ok ok n 4 (1 rows)");
}

#[test]
fn set_user_inside_a_transaction_is_a_transaction_error() {
    assert_eq!(run("BEGIN; SET USER ann;"), "ok\nerror: transaction\n");
}

#[test]
fn users_and_policies_are_in_the_file_and_set_user_is_not() {
    let path = scratch("engine-users");
    on_file(SECURED, &path);
    let before = contents(&path);
    assert_eq!((on_file("SET USER bob; SELECT COUNT(*) AS n FROM p;", &path), as_user("SELECT COUNT(*) AS n FROM p;", &path, "ann"), contents(&path) == before), ("ok\nn\n2\n(1 rows)\n".to_string(), "n\n1\n(1 rows)\n".to_string(), true));
}

#[test]
fn the_system_tables_are_empty_and_their_names_are_taken() {
    assert_eq!(run("SELECT * FROM taulu_pending; SELECT * FROM taulu_rejected; CREATE TABLE taulu_pending (a INT); DROP TABLE taulu_rejected; DELETE FROM taulu_pending;"), "n|sql\n(0 rows)\nn|reason|sql\n(0 rows)\nerror: table\nerror: table\nerror: table\n");
}

// ---- local copies

/// A server with the tables of `SECURED`, and the path of a copy for ann.
fn with_copy(name: &str) -> (string, string) {
    let server = scratch(&format!("{}-server", name));
    let copy = scratch(&format!("{}-copy", name));
    on_file(SECURED, &server);
    as_user(&format!("SYNC '{}';", server), &copy, "ann");
    (server, copy)
}

#[test]
fn a_copy_runs_as_its_user_and_has_the_rows_of_the_user() {
    let (_, copy) = with_copy("engine-own");
    assert_eq!(on_file("SELECT CURRENT_USER AS u, id FROM p;", &copy), "u|id\nann|1\n(1 rows)\n");
}

#[test]
fn a_copy_of_another_user_is_a_permission_error() {
    let (_, copy) = with_copy("engine-other");
    assert_eq!(crate::engine::run_file("SELECT 1;", &copy, "bob"), Err("permission".to_string()));
}

#[test]
fn a_copy_lists_its_pending_transactions_as_written() {
    let (_, copy) = with_copy("engine-pending");
    on_file("UPDATE p  SET v = 2 ; UPDATE p SET v = 3 WHERE 0; BEGIN; INSERT INTO p VALUES (7, 'ann', 1); DELETE FROM p WHERE 0; DELETE FROM p WHERE id = 7; COMMIT; BEGIN; DELETE FROM p; ROLLBACK;", &copy);
    assert_eq!(on_file("SELECT * FROM taulu_pending ORDER BY n;", &copy), "n|sql\n1|UPDATE p  SET v = 2 \n2|INSERT INTO p VALUES (7, 'ann', 1); DELETE FROM p WHERE id = 7\n(2 rows)\n");
}

#[test]
fn a_copy_does_not_change_its_schema_or_user() {
    let (_, copy) = with_copy("engine-schema");
    assert_eq!(on_file("CREATE TABLE q (a INT); DROP TABLE p; SET USER ann;", &copy), "error: permission\nerror: permission\nerror: permission\n");
}

#[test]
fn sync_pushes_what_fits_and_returns_the_rest() {
    let (server, copy) = with_copy("engine-sync");
    on_file("UPDATE p SET v = v + 1; INSERT INTO p VALUES (3, 'ann', 1); INSERT INTO p VALUES (5, 'ann', 5);", &copy);
    let got = on_file(&format!("SYNC '{}'; SELECT * FROM taulu_rejected; SELECT COUNT(*) AS n FROM taulu_pending; SELECT id, v FROM p ORDER BY id;", server), &copy);
    assert_eq!(got, "pushed 2 rejected 1\nn|reason|sql\n2|constraint|INSERT INTO p VALUES (3, 'ann', 1)\n(1 rows)\nn\n0\n(1 rows)\nid|v\n1|2\n5|5\n(2 rows)\n");
}

#[test]
fn sync_with_the_old_copy_prints_the_same_and_leaves_the_server() {
    let (server, copy) = with_copy("engine-again");
    on_file("UPDATE p SET v = v + 1; INSERT INTO p VALUES (3, 'ann', 1);", &copy);
    let old = contents(&copy);
    let sync = format!("SYNC '{}'; SELECT * FROM taulu_rejected;", server);
    let first = on_file(&sync, &copy);
    let after = contents(&server);
    let _ = std::fs::write(&copy, old);
    assert_eq!((on_file(&sync, &copy), contents(&server)), (first, after));
}

#[test]
fn sync_needs_a_file_and_no_transaction() {
    assert_eq!((run("SYNC 'x';"), on_file("BEGIN; SYNC 'x';", &scratch("engine-sync-open"))), ("error: storage\n".to_string(), "ok\nerror: transaction\n".to_string()));
}

#[test]
fn sync_refuses_what_is_no_server_and_changes_nothing() {
    let (_, copy) = with_copy("engine-refuse");
    let path = scratch("engine-refuse-new");
    let none = scratch("engine-refuse-none");
    let text = scratch("engine-refuse-text");
    let _ = std::fs::write(&text, "");
    let got = on_file(&format!("SYNC '{}'; SYNC '{}'; SYNC '{}'; SYNC '{}';", none, text, copy, path), &path);
    assert_eq!((got, contents(&path), contents(&text), std::path::Path::new(&none).exists()), (["error: storage\n"; 4].concat(), "taulu 1\n".to_string(), "".to_string(), false));
}

#[test]
fn sync_refuses_an_ordinary_database_and_a_server_that_does_not_know_the_copy() {
    let (server, copy) = with_copy("engine-unknown");
    let other = scratch("engine-unknown-other");
    on_file(SECURED, &other);
    assert_eq!((on_file(&format!("SYNC '{}';", server), &other), on_file(&format!("SYNC '{}';", other), &copy)), ("error: storage\n".to_string(), "error: storage\n".to_string()));
}

#[test]
fn a_view_whose_table_was_dropped_is_still_in_the_copy() {
    let (server, copy) = with_copy("engine-view");
    on_file("CREATE TABLE gone (a INT); CREATE VIEW g AS SELECT a FROM gone; DROP TABLE gone;", &server);
    assert_eq!(on_file(&format!("SYNC '{}'; SELECT * FROM g; SELECT n FROM w;", server), &copy), "pushed 0 rejected 0\nerror: table\nn\n1\n(1 rows)\n");
}

// ---- 64-bit integers, overflow and nesting depth

#[test]
fn an_overflow_is_printed_as_an_error() {
    assert_eq!(run("SELECT 9223372036854775807 + 1; SELECT 9223372036854775808; SELECT 1 AS a;"), "error: overflow\nerror: overflow\na\n1\n(1 rows)\n");
}

#[test]
fn an_update_that_overflows_changes_nothing() {
    assert_eq!(last("UPDATE t SET a = 9223372036854775807 WHERE id = 1; UPDATE t SET a = a + id; SELECT a FROM t ORDER BY id;"), "a 9223372036854775807 NULL (2 rows)");
}

#[test]
fn an_insert_that_overflows_stores_no_row() {
    assert_eq!(last("INSERT INTO t (id) VALUES (3), (9223372036854775807 * 2); SELECT COUNT(*) FROM t;"), "? 2 (1 rows)");
}

#[test]
fn a_delete_that_overflows_removes_nothing() {
    assert_eq!(last("DELETE FROM t WHERE id * 9223372036854775807 > 0; SELECT COUNT(*) FROM t;"), "? 2 (1 rows)");
}

#[test]
fn an_overflow_does_not_end_the_transaction() {
    assert_eq!(last("BEGIN; UPDATE t SET a = 1 WHERE id = 1; UPDATE t SET a = 9223372036854775807 * id; ROLLBACK; SELECT a FROM t WHERE id = 1;"), "a 10 (1 rows)");
}

#[test]
fn the_smallest_int_may_be_a_default() {
    assert_eq!(run("CREATE TABLE d (k INT, a INT DEFAULT -9223372036854775808); INSERT INTO d (k) VALUES (1); SELECT a FROM d; SELECT a - 1 FROM d;"), "ok\ninserted 1\na\n-9223372036854775808\n(1 rows)\nerror: overflow\n");
}

#[test]
fn the_file_keeps_64_bit_integers_exactly() {
    let path = scratch("ints");
    on_file("CREATE TABLE f (a INT); INSERT INTO f VALUES (9223372036854775807), (-9223372036854775808), (9007199254740993);", &path);
    assert_eq!(on_file("SELECT a FROM f ORDER BY a;", &path), "a\n-9223372036854775808\n9007199254740993\n9223372036854775807\n(3 rows)\n");
}

/// What the script prints, run on a stack as large as the release build's:
/// the frames of a test build are many times larger.
fn run_deep(script: string) -> string {
    std::thread::Builder::new().stack_size(256 << 20).spawn(move || run(&script)).unwrap().join().unwrap()
}

fn deep(n: usize, pre: &str, mid: &str, post: &str) -> string {
    format!("{}{}{}", pre.repeat(n), mid, post.repeat(n))
}

#[test]
fn four_hundred_levels_run_in_every_step() {
    let script = format!(
        "CREATE TABLE n (v INT); INSERT INTO n VALUES ({}); SELECT {} AS a, {} AS b, {} AS c FROM n; UPDATE n SET v = {};",
        deep(400, "ABS(", "-1", ")"),
        deep(400, "(SELECT ", "v", ")"),
        deep(400, "CASE WHEN 1 THEN ", "v", " END"),
        deep(400, "EXISTS (SELECT ", "v", ")"),
        deep(400, "(SELECT ", "v + 1", ")")
    );
    assert_eq!(run_deep(script), "ok\ninserted 1\na|b|c\n1|1|1\n(1 rows)\nupdated 1\n");
}

#[test]
fn a_statement_deeper_than_the_limit_is_a_syntax_error_and_the_next_one_runs() {
    let script = format!("SELECT {}; SELECT 1{}; SELECT 1 AS a;", deep(600, "(SELECT ", "1", ")"), " + 1".repeat(20000));
    assert_eq!(run_deep(script), "error: syntax\nerror: syntax\na\n1\n(1 rows)\n");
}

// ---- CHECK and foreign keys

const KEYS: &str = "CREATE TABLE p (id INT PRIMARY KEY, n TEXT UNIQUE); INSERT INTO p VALUES (1, 'a'), (2, 'b'), (3, 'c');";

/// What the last statement prints, after `KEYS` and the statements before it.
fn keyed(script: &str) -> string {
    let out = run(&format!("{}{}", KEYS, script));
    let before = match script.rfind("; ") {
        Some(i) => run(&format!("{}{};", KEYS, &script[..i])),
        None => run(KEYS),
    };
    out[before.as_bytes().len()..].trim_end().replace("\n", " ")
}

#[test]
fn a_row_that_breaks_a_check_is_a_constraint_error() {
    assert_eq!(keyed("CREATE TABLE k (a INT CHECK (a > 0)); INSERT INTO k VALUES (1), (0);"), "error: constraint");
}

#[test]
fn a_check_that_is_null_lets_the_row_through() {
    assert_eq!(keyed("CREATE TABLE k (a INT, b INT, CHECK (a > b)); INSERT INTO k VALUES (NULL, 1), (2, NULL);"), "inserted 2");
}

#[test]
fn an_update_that_breaks_a_check_changes_nothing() {
    assert_eq!(keyed("CREATE TABLE k (a INT CHECK (a < 3)); INSERT INTO k VALUES (1), (2); UPDATE k SET a = a + 1; SELECT SUM(a) FROM k;"), "? 3 (1 rows)");
}

#[test]
fn an_overflow_in_a_check_is_an_overflow_error() {
    assert_eq!(keyed("CREATE TABLE k (a INT CHECK (a * 2 > 0)); INSERT INTO k VALUES (9223372036854775807);"), "error: overflow");
}

#[test]
fn a_check_applies_to_defaults_too() {
    assert_eq!(keyed("CREATE TABLE k (a INT DEFAULT 0 CHECK (a <> 0), b INT); INSERT INTO k (b) VALUES (1);"), "error: constraint");
}

#[test]
fn a_create_table_with_a_bad_constraint_makes_nothing() {
    assert_eq!(keyed("CREATE TABLE k (a INT REFERENCES p (n)); CREATE TABLE k (a INT);"), "ok");
}

#[test]
fn a_child_row_needs_its_parent() {
    assert_eq!(keyed("CREATE TABLE k (a INT REFERENCES p); INSERT INTO k VALUES (1), (NULL); INSERT INTO k VALUES (4);"), "error: constraint");
}

#[test]
fn an_update_of_a_child_needs_the_new_parent() {
    assert_eq!(keyed("CREATE TABLE k (a TEXT REFERENCES p (n)); INSERT INTO k VALUES ('a'); UPDATE k SET a = 'z';"), "error: constraint");
}

#[test]
fn deleting_a_parent_with_children_is_a_constraint_error_by_default() {
    assert_eq!(keyed("CREATE TABLE k (a INT REFERENCES p); INSERT INTO k VALUES (1); DELETE FROM p WHERE id = 1;"), "error: constraint");
}

#[test]
fn restrict_keeps_a_parent_key_from_changing() {
    assert_eq!(keyed("CREATE TABLE k (a INT REFERENCES p ON UPDATE RESTRICT); INSERT INTO k VALUES (1); UPDATE p SET id = 5 WHERE id = 1;"), "error: constraint");
}

#[test]
fn a_parent_without_children_may_go() {
    assert_eq!(keyed("CREATE TABLE k (a INT REFERENCES p); INSERT INTO k VALUES (1); DELETE FROM p WHERE id > 1;"), "deleted 2");
}

#[test]
fn writing_the_same_key_back_runs_no_action() {
    assert_eq!(keyed("CREATE TABLE k (a INT REFERENCES p ON UPDATE SET NULL); INSERT INTO k VALUES (1); UPDATE p SET id = id, n = 'x' WHERE id = 1; SELECT a FROM k;"), "a 1 (1 rows)");
}

#[test]
fn cascade_deletes_the_children_and_counts_only_the_parents() {
    assert_eq!(keyed("CREATE TABLE k (a INT REFERENCES p ON DELETE CASCADE); INSERT INTO k VALUES (1), (1), (2); DELETE FROM p WHERE id = 1; SELECT a FROM k;"), "a 2 (1 rows)");
}

#[test]
fn cascade_gives_the_children_the_new_key() {
    assert_eq!(keyed("CREATE TABLE k (a INT REFERENCES p ON UPDATE CASCADE); INSERT INTO k VALUES (1), (2); UPDATE p SET id = 3 - id WHERE id < 3; SELECT a FROM k ORDER BY a;"), "a 1 2 (2 rows)");
}

#[test]
fn cascade_follows_the_keys_that_changed_places() {
    assert_eq!(keyed("CREATE TABLE k (a INT, b TEXT REFERENCES p (n) ON UPDATE CASCADE); INSERT INTO k VALUES (1, 'a'), (2, 'b'); UPDATE p SET n = CASE n WHEN 'a' THEN 'b' WHEN 'b' THEN 'a' ELSE n END; SELECT a, b FROM k ORDER BY a;"), "a|b 1|b 2|a (2 rows)");
}

#[test]
fn set_null_empties_the_key_of_the_children() {
    assert_eq!(keyed("CREATE TABLE k (a INT REFERENCES p ON DELETE SET NULL); INSERT INTO k VALUES (1), (2); DELETE FROM p WHERE id = 1; SELECT a FROM k ORDER BY a;"), "a NULL 2 (2 rows)");
}

#[test]
fn an_action_that_breaks_a_constraint_fails_the_statement() {
    assert_eq!(keyed("CREATE TABLE k (a INT NOT NULL REFERENCES p ON DELETE SET NULL); INSERT INTO k VALUES (1); DELETE FROM p WHERE id = 1; SELECT COUNT(*) FROM p;"), "? 3 (1 rows)");
}

#[test]
fn a_row_an_action_changes_keeps_the_checks() {
    assert_eq!(keyed("CREATE TABLE k (a INT REFERENCES p ON UPDATE CASCADE CHECK (a < 5)); INSERT INTO k VALUES (1); UPDATE p SET id = 9 WHERE id = 1;"), "error: constraint");
}

#[test]
fn actions_cascade_through_tables() {
    assert_eq!(keyed("CREATE TABLE k (id INT PRIMARY KEY, a INT REFERENCES p ON DELETE CASCADE); CREATE TABLE g (b INT REFERENCES k ON DELETE SET NULL); INSERT INTO k VALUES (10, 1); INSERT INTO g VALUES (10); DELETE FROM p WHERE id = 1; SELECT b FROM g;"), "b NULL (1 rows)");
}

#[test]
fn a_table_may_refer_to_itself_in_any_order() {
    assert_eq!(keyed("CREATE TABLE k (id INT PRIMARY KEY, up INT REFERENCES k ON DELETE CASCADE); INSERT INTO k VALUES (2, 1), (1, NULL), (3, 3), (4, 2); DELETE FROM k WHERE id = 1; SELECT id FROM k;"), "id 3 (1 rows)");
}

#[test]
fn a_parent_cannot_be_dropped_while_a_child_refers_to_it() {
    assert_eq!(keyed("CREATE TABLE k (a INT REFERENCES p); DROP TABLE p;"), "error: constraint");
}

#[test]
fn a_parent_can_be_dropped_after_its_child() {
    assert_eq!(keyed("CREATE TABLE k (a INT REFERENCES p); DROP TABLE k; DROP TABLE p;"), "ok");
}

#[test]
fn a_table_that_refers_only_to_itself_can_be_dropped() {
    assert_eq!(keyed("CREATE TABLE k (id INT PRIMARY KEY, up INT REFERENCES k); INSERT INTO k VALUES (1, 1); DROP TABLE k;"), "ok");
}

#[test]
fn a_unique_index_in_use_cannot_be_dropped() {
    assert_eq!(keyed("CREATE TABLE q (a INT, b INT); CREATE UNIQUE INDEX qi ON q (b, a); CREATE TABLE k (x INT, y INT, FOREIGN KEY (x, y) REFERENCES q (a, b)); DROP INDEX qi;"), "error: constraint");
}

#[test]
fn actions_ignore_the_policies_of_the_user() {
    let script = "CREATE TABLE k (a INT REFERENCES p ON DELETE CASCADE, o TEXT); CREATE ROLE r; CREATE USER ann ROLE r; CREATE POLICY own ON k TO r USING (o = CURRENT_USER); CREATE POLICY all_rows ON k FOR SELECT TO r USING (1); INSERT INTO k VALUES (1, 'bob'), (1, 'ann'); SET USER ann; DELETE FROM p WHERE id = 1; SELECT COUNT(*) FROM k;";
    assert_eq!(keyed(script), "? 0 (1 rows)");
}

#[test]
fn the_file_holds_what_the_actions_changed() {
    let path = scratch("engine-keys");
    let script = format!("{}CREATE TABLE k (a INT REFERENCES p ON DELETE CASCADE); INSERT INTO k VALUES (1), (2); DELETE FROM p WHERE id = 1;", KEYS);
    on_file(&script, &path);
    assert_eq!(on_file("SELECT a FROM k; SELECT COUNT(*) FROM p;", &path), "a\n2\n(1 rows)\n?\n2\n(1 rows)\n");
}

// ---- VACUUM

#[test]
fn vacuum_without_a_file_prints_ok() {
    assert_eq!(run("VACUUM; SELECT 1 AS a;"), "ok\na\n1\n(1 rows)\n");
}

#[test]
fn vacuum_in_a_transaction_is_a_transaction_error() {
    let path = scratch("engine-vacuum-open");
    assert_eq!((run("BEGIN; VACUUM;"), on_file("BEGIN; VACUUM; ROLLBACK;", &path)), ("ok\nerror: transaction\n".to_string(), "ok\nerror: transaction\nok\n".to_string()));
}

#[test]
fn vacuum_makes_the_file_one_record_of_the_database() {
    let path = scratch("engine-vacuum-one");
    on_file("CREATE TABLE t (a INT, s TEXT); CREATE TABLE x (b INT); INSERT INTO t VALUES (1, 'x'), (2, 'y'); UPDATE t SET a = 3 WHERE a = 1; DROP TABLE x; CREATE INDEX i ON t (s);", &path);
    on_file("VACUUM;", &path);
    let rec = journal::record("Q T30:CREATE TABLE t (a INT, s TEXT)\nQ T23:CREATE INDEX i ON t (s)\n+ t I2 T1:y\n+ t I3 T1:x\n");
    assert_eq!(contents(&path), journal::compact_file(1, &rec));
}

#[test]
fn vacuum_of_an_empty_database_leaves_only_the_first_line() {
    let path = scratch("engine-vacuum-empty");
    on_file("CREATE TABLE t (a INT); DROP TABLE t; VACUUM; VACUUM;", &path);
    assert_eq!(contents(&path), "taulu 1 2 13\n");
}

#[test]
fn a_script_with_vacuums_prints_what_it_prints_without_them() {
    let path = scratch("engine-vacuum-parts");
    let mut parts = String::new();
    let mut whole = String::new();
    for i in 0..PARTS.len() {
        let part = if i == 4 { format!("{} ROLLBACK;", PARTS[i]) } else { PARTS[i].to_string() };
        whole.push_str(&part);
        parts.push_str(&on_file(&format!("{} VACUUM;", part), &path));
        parts = parts.trim_end_matches("ok\n").to_string();
        parts.push_str(if i == 4 { "ok\n" } else { "" });
    }
    assert_eq!(parts.replace("ok\n", ""), run(&whole).replace("ok\n", ""));
}

#[test]
fn vacuum_is_for_every_user_and_in_a_local_copy() {
    let (_server, copy) = with_copy("engine-vacuum-copy");
    let path = scratch("engine-vacuum-user");
    assert_eq!((as_user("VACUUM;", &path, "bob"), on_file("VACUUM;", &copy)), ("ok\n".to_string(), "ok\n".to_string()));
}

#[test]
fn a_vacuumed_local_copy_is_its_snapshot_and_pending_records() {
    let (server, copy) = with_copy("engine-vacuum-pending");
    on_file("INSERT INTO p VALUES (5, 'ann', 5);", &copy);
    let before = contents(&copy);
    let at = before.find("R ").unwrap();
    on_file("VACUUM;", &copy);
    let after = contents(&copy);
    let got = on_file(&format!("SELECT * FROM taulu_pending; SYNC '{}'; SELECT id FROM p ORDER BY id;", server), &copy);
    assert_eq!((after[after.find('\n').unwrap() + 1..].to_string(), after.starts_with("taulu 1 1 "), got), (before[at..].to_string(), true, "n|sql\n1|INSERT INTO p VALUES (5, 'ann', 5)\n(1 rows)\npushed 1 rejected 0\nid\n1\n5\n(2 rows)\n".to_string()));
}

#[test]
fn a_vacuumed_server_answers_an_old_push_as_before() {
    let (server, copy) = with_copy("engine-vacuum-server");
    on_file("INSERT INTO p VALUES (5, 'ann', 5); DELETE FROM p WHERE id = 1; INSERT INTO p VALUES (5, 'ann', 6);", &copy);
    let old = contents(&copy);
    let sync = format!("SYNC '{}'; SELECT * FROM taulu_rejected;", server);
    let first = on_file(&sync, &copy);
    on_file("VACUUM;", &server);
    let kept = contents(&server);
    let _ = std::fs::write(&copy, &old);
    let again = on_file(&sync, &copy);
    assert_eq!((again, contents(&server) == kept), (first, true));
}

#[test]
fn another_session_reads_the_compact_file_and_commits_into_it() {
    let path = scratch("engine-vacuum-other");
    let mut a = crate::engine::open(&path, "").unwrap();
    a.script("CREATE TABLE t (a INT); INSERT INTO t VALUES (1);");
    let mut b = crate::engine::open(&path, "").unwrap();
    b.script("INSERT INTO t VALUES (2); VACUUM; INSERT INTO t VALUES (3);");
    let seen = a.script("INSERT INTO t VALUES (4); SELECT a FROM t ORDER BY a;");
    let fresh = on_file("SELECT a FROM t ORDER BY a;", &path);
    assert_eq!((seen, fresh, contents(&path).starts_with("taulu 1 1 ")), ("inserted 1\na\n1\n2\n3\n4\n(4 rows)\n".to_string(), "a\n1\n2\n3\n4\n(4 rows)\n".to_string(), true));
}

#[test]
fn a_session_that_vacuumed_goes_on_with_the_new_file() {
    let path = scratch("engine-vacuum-self");
    let mut a = crate::engine::open(&path, "").unwrap();
    a.script("CREATE TABLE t (a INT); INSERT INTO t VALUES (1); VACUUM;");
    let mut b = crate::engine::open(&path, "").unwrap();
    b.script("INSERT INTO t VALUES (2);");
    assert_eq!(a.script("INSERT INTO t VALUES (3); VACUUM; SELECT COUNT(*) AS n FROM t;"), "inserted 1\nok\nn\n3\n(1 rows)\n");
}

#[test]
fn a_vacuum_that_cannot_write_is_a_storage_error_and_changes_nothing() {
    let path = scratch("engine-vacuum-fail");
    on_file("CREATE TABLE t (a INT); INSERT INTO t VALUES (1);", &path);
    let before = contents(&path);
    let _ = std::fs::create_dir_all(format!("{}.vacuum", path));
    let got = on_file("VACUUM; SELECT a FROM t;", &path);
    let _ = std::fs::remove_dir(format!("{}.vacuum", path));
    assert_eq!((got, contents(&path)), ("error: storage\na\n1\n(1 rows)\n".to_string(), before));
}

#[test]
fn a_left_vacuum_file_is_never_read_and_is_overwritten() {
    let path = scratch("engine-vacuum-left");
    let _ = std::fs::write(format!("{}.vacuum", path), "taulu 1\nR 9 9\nrubbish and more rubbish");
    on_file("CREATE TABLE t (a INT); VACUUM;", &path);
    assert_eq!(on_file("SELECT COUNT(*) AS n FROM t;", &path), "n\n0\n(1 rows)\n");
}

#[test]
fn a_file_grown_past_1_mib_and_twice_its_compact_size_is_made_compact() {
    let path = scratch("engine-vacuum-auto");
    on_file(&format!("CREATE TABLE t (n INT, s TEXT); INSERT INTO t VALUES (0, '{}');", "x".repeat(4000)), &path);
    let out = on_file(&"UPDATE t SET n = n + 1; ".repeat(200), &path);
    let size = contents(&path).as_bytes().len();
    let got = on_file("SELECT n, LENGTH(s) AS l FROM t;", &path);
    assert_eq!((out, size < 1048576, got, contents(&path).starts_with("taulu 1 1 ")), ("updated 1\n".repeat(200), true, "n|l\n200|4000\n(1 rows)\n".to_string(), true));
}

#[test]
fn a_small_file_is_not_made_compact_by_itself() {
    let path = scratch("engine-vacuum-small");
    on_file("CREATE TABLE t (n INT); INSERT INTO t VALUES (1); UPDATE t SET n = 2; UPDATE t SET n = 3;", &path);
    assert!(contents(&path).starts_with("taulu 1\n"));
}

// ---- parameters and one statement at a time

fn one(e: &mut crate::engine::Engine, sql: &str, values: Vec<crate::value::Value>) -> string {
    crate::engine::show(&e.run(sql, &values))
}

fn memory() -> crate::engine::Engine {
    crate::engine::session("", "").unwrap()
}

#[test]
fn a_parameter_in_a_script_is_a_parameter_error() {
    assert_eq!(run("SELECT ?; SELECT ? FROM; CREATE VIEW v AS SELECT ?;"), "error: parameter\nerror: syntax\nerror: parameter\n");
}

#[test]
fn a_script_without_parameters_prints_what_it_printed_before() {
    assert_eq!(run("CREATE TABLE k (a INT); INSERT INTO k VALUES (1), (2); UPDATE k SET a = 3 WHERE a = 1; DELETE FROM k WHERE a = 2; SELECT a FROM k; SELECT a FROM nope;"), "ok\ninserted 2\nupdated 1\ndeleted 1\na\n3\n(1 rows)\nerror: table\n");
}

#[test]
fn run_gives_the_values_to_the_parameters_in_order() {
    let mut e = memory();
    assert_eq!(one(&mut e, "SELECT ? - ?, ? || 'x'", vec![Value::Int(10), Value::Int(3), Value::Null]), "?|?\n7|NULL\n(1 rows)\n");
}

#[test]
fn run_finds_a_wrong_number_of_values_before_the_statement_runs() {
    let mut e = memory();
    let out = (one(&mut e, "CREATE TABLE k (a INT)", vec![]), one(&mut e, "INSERT INTO nope VALUES (?)", vec![]), one(&mut e, "INSERT INTO k VALUES (1)", vec![Value::Int(1)]), one(&mut e, "SELECT COUNT(*) FROM k", vec![]));
    assert_eq!(out, ("ok\n".to_string(), "error: parameter\n".to_string(), "error: parameter\n".to_string(), "?\n0\n(1 rows)\n".to_string()));
}

#[test]
fn run_refuses_a_parameter_in_a_statement_that_is_kept() {
    let mut e = memory();
    let out = (one(&mut e, "CREATE VIEW v AS SELECT ?", vec![Value::Int(1)]), one(&mut e, "CREATE TABLE k (a INT CHECK (a > ?))", vec![Value::Int(1)]), one(&mut e, "CREATE POLICY p ON k TO r USING (a = ?)", vec![Value::Int(1)]));
    assert_eq!(out, ("error: parameter\n".to_string(), "error: parameter\n".to_string(), "error: parameter\n".to_string()));
}

#[test]
fn a_syntax_error_comes_before_a_parameter_error() {
    let mut e = memory();
    assert_eq!(one(&mut e, "SELECT ? FROM", vec![]), "error: syntax\n");
}

#[test]
fn run_keeps_the_transaction_and_the_user_between_statements() {
    let mut e = memory();
    one(&mut e, "CREATE TABLE k (a INT)", vec![]);
    one(&mut e, "BEGIN", vec![]);
    one(&mut e, "INSERT INTO k VALUES (?)", vec![Value::Int(1)]);
    one(&mut e, "ROLLBACK", vec![]);
    one(&mut e, "SET USER Bob", vec![]);
    assert_eq!(one(&mut e, "SELECT CURRENT_USER, (SELECT COUNT(*) FROM k)", vec![]), "?|?\nbob|0\n(1 rows)\n");
}

#[test]
fn a_session_in_memory_takes_its_user_in_lower_case() {
    let mut e = crate::engine::session("", "Ann").unwrap();
    assert_eq!(one(&mut e, "SELECT CURRENT_USER", vec![]), "?\nann\n(1 rows)\n");
}

#[test]
fn a_pending_transaction_keeps_the_literals_of_its_values() {
    let (_, copy) = with_copy("engine-pending-values");
    let mut e = crate::engine::session(&copy, "").unwrap();
    one(&mut e, "INSERT INTO p SELECT ?, ?, LENGTH(?) WHERE ? IS NULL", vec![Value::Int(-7), crate::value::text("ann"), crate::value::text("o'k"), Value::Null]);
    e.close();
    assert_eq!(on_file("SELECT sql FROM taulu_pending;", &copy), "sql\nINSERT INTO p SELECT -7, 'ann', LENGTH('o''k') WHERE NULL IS NULL\n(1 rows)\n");
}

#[test]
fn close_rolls_back_an_open_transaction_and_lets_the_lock_go() {
    let path = scratch("engine-close");
    let mut e = crate::engine::session(&path, "").unwrap();
    one(&mut e, "CREATE TABLE k (a INT)", vec![]);
    one(&mut e, "BEGIN", vec![]);
    one(&mut e, "INSERT INTO k VALUES (1)", vec![]);
    e.close();
    assert_eq!(on_file("SELECT COUNT(*) AS n FROM k;", &path), "n\n0\n(1 rows)\n");
}
