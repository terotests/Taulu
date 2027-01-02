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

/// The example of the repository, where this folder has it.
fn example(name: &str) -> Option<String> {
    let here = env!("CARGO_MANIFEST_DIR");
    let places = [format!("{}/../tests/{}", here, name), format!("{}/.check/tests/{}", here, name)];
    places.iter().find_map(|p| std::fs::read_to_string(p).ok())
}

#[test]
fn the_example_prints_what_it_should() {
    let (Some(want), Some(script)) = (example("example.txt"), example("example.sql")) else { return };
    let got = run(&script);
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

// UTF-8 and recursion
script!(texts_print_byte_for_byte, "SELECT 'äö€😀' AS t, LENGTH('äö€😀') AS n, SUBSTR('äö€😀', 2, 2) AS s, UPPER('äa') AS u;", "t|n|s|u\näö€😀|4|ö€|äA\n(1 rows)\n");
script!(texts_sort_by_code_point, "CREATE TABLE w (s TEXT); INSERT INTO w VALUES ('！'), ('😀'), ('z'), ('ä'); SELECT s FROM w ORDER BY s;", "ok\ninserted 4\ns\nz\nä\n！\n😀\n(4 rows)\n");
script!(equal_texts_group_together, "CREATE TABLE w (s TEXT UNIQUE); INSERT INTO w VALUES ('ä'), ('Ä'); INSERT INTO w VALUES ('ä'); SELECT COUNT(DISTINCT s) AS n FROM w;", "ok\ninserted 2\nerror: constraint\nn\n2\n(1 rows)\n");
script!(a_limit_stops_endless_recursion, "WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT n FROM r WHERE n % 3 = 0 LIMIT 3 OFFSET 1;", "n\n6\n9\n12\n(3 rows)\n");

// The database file

/// A new path in a temporary folder of its own.
fn path(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("taulu-engine-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("db.taulu").to_string_lossy().into_owned()
}

/// What a script prints when run against the file.
fn run_file(script: &str, path: &str) -> String {
    let mut out = String::new();
    if let Err(kind) = run_with(script, Some(path), None, &mut |text| out.push_str(text)) {
        out.push_str(&format!("error: {}\n", kind));
    }
    out
}

fn file_size(path: &str) -> u64 {
    std::fs::metadata(path).unwrap().len()
}

const PARTS: [&str; 6] = [
    "CREATE TABLE t (id INT PRIMARY KEY, s TEXT UNIQUE, n INT DEFAULT 7); INSERT INTO t (id, s) VALUES (1, 'a b'), (2, 'ä\n;x'), (3, NULL);",
    "UPDATE t SET n = n + id WHERE id > 1; DELETE FROM t WHERE id = 1; INSERT INTO t VALUES (1, 'a b', -4);",
    "BEGIN; UPDATE t SET id = id + 10; CREATE VIEW v AS SELECT id, s FROM t WHERE n > 0; COMMIT; BEGIN; DELETE FROM t; ROLLBACK;",
    "INSERT INTO t VALUES (12, 'dup', 1); CREATE TABLE u (a INT); DROP TABLE u; CREATE TABLE u (b TEXT); INSERT INTO u VALUES ('x');",
    "SELECT * FROM t ORDER BY id; SELECT * FROM v ORDER BY id; SELECT * FROM u;",
    "SELECT * FROM u; SELECT COUNT(*) AS c FROM t WHERE s = 'ä\n;x'; DROP VIEW v; SELECT * FROM v;",
];

#[test]
fn a_script_run_in_parts_against_one_file_gives_what_it_gives_in_one_run() {
    let file = path("parts");
    let parts: String = PARTS.iter().map(|part| run_file(part, &file)).collect();
    let whole = run(&PARTS.join(""));
    assert!(parts == whole, "\na_script_run_in_parts_against_one_file_gives_what_it_gives_in_one_run\n  expected: {:?}\n  came:     {:?}", whole, parts);
}

case!(a_new_file_starts_empty, run_file("SELECT * FROM t;", &path("new")), "error: table\n");
case!(a_file_that_is_no_database_runs_nothing, { let p = path("nodb"); std::fs::write(&p, "taulu 2\n").unwrap(); run_file("CREATE TABLE t (a INT);", &p) }, "error: storage\n");
case!(a_file_that_cannot_be_opened_is_storage, run_file("SELECT 1;", "/nonexistent-taulu/dir/db"), "error: storage\n");
case!(rollback_leaves_nothing_in_the_file, { let p = path("rollback"); run_file("CREATE TABLE t (a INT);", &p); let size = file_size(&p); run_file("BEGIN; INSERT INTO t VALUES (1); ROLLBACK;", &p); file_size(&p) == size }, true);
case!(an_open_transaction_leaves_nothing_in_the_file, { let p = path("open"); run_file("CREATE TABLE t (a INT); BEGIN; INSERT INTO t VALUES (1);", &p); run_file("SELECT COUNT(*) AS c FROM t;", &p) }, "c\n0\n(1 rows)\n");
case!(a_transaction_that_changed_nothing_appends_no_record, { let p = path("empty"); run_file("CREATE TABLE t (a INT NOT NULL);", &p); let size = file_size(&p); run_file("SELECT * FROM t; INSERT INTO t VALUES (NULL); BEGIN; SELECT 1; INSERT INTO t VALUES (NULL); COMMIT;", &p); file_size(&p) == size }, true);
case!(one_record_per_transaction, { let p = path("records"); run_file("CREATE TABLE t (a INT); BEGIN; INSERT INTO t VALUES (1); INSERT INTO t VALUES (2); UPDATE t SET a = 3; COMMIT; INSERT INTO t VALUES (4);", &p); std::fs::read_to_string(&p).unwrap().lines().filter(|l| l.starts_with("R ")).count() }, 3);
case!(a_torn_last_record_is_ignored_and_cut_away, {
    let p = path("torn");
    run_file("CREATE TABLE t (a INT); INSERT INTO t VALUES (1);", &p);
    let mut bytes = std::fs::read(&p).unwrap();
    bytes.extend_from_slice(b"R 40 3\n+ t I2\n");
    std::fs::write(&p, &bytes).unwrap();
    let got = run_file("SELECT a FROM t; INSERT INTO t VALUES (3);", &p) + &run_file("SELECT a FROM t ORDER BY a;", &p);
    (got, String::from_utf8_lossy(&std::fs::read(&p).unwrap()).contains("I2"))
}, ("a\n1\n(1 rows)\ninserted 1\na\n1\n3\n(2 rows)\n".to_string(), false));
case!(a_change_of_another_process_is_seen, {
    let p = path("others");
    let mut first = String::new();
    let mut second = String::new();
    run_with("CREATE TABLE t (a INT);", Some(&p), None, &mut |t| first.push_str(t)).unwrap();
    run_with("INSERT INTO t VALUES (5);", Some(&p), None, &mut |t| second.push_str(t)).unwrap();
    run_file("SELECT a FROM t;", &p)
}, "a\n5\n(1 rows)\n");

// Indexes
script!(create_and_drop_index_print_ok, "CREATE TABLE n (a INT, b TEXT); CREATE INDEX i ON n (a); CREATE UNIQUE INDEX u ON n (b, a); DROP INDEX i; DROP INDEX U;", "ok\n".repeat(5));
after!(index_errors_in_their_order, "CREATE INDEX t ON nope (zz); CREATE INDEX i ON nope (zz); CREATE INDEX i ON t (zz); CREATE INDEX i ON t (a, A); CREATE UNIQUE INDEX i ON t (zz); CREATE UNIQUE INDEX i ON t (s);",
    "error: table\nerror: table\nerror: column\nerror: column\nerror: column\nok\n");
after!(index_names_are_shared_with_tables_and_views, "CREATE INDEX i ON t (a); CREATE TABLE i (x INT); CREATE VIEW i AS SELECT 1; CREATE INDEX I ON t (s); DROP TABLE i; DROP VIEW i; SELECT * FROM i; DROP INDEX t;",
    "ok\nerror: table\nerror: table\nerror: table\nerror: table\nerror: table\nerror: table\nerror: table\n");
after!(an_index_does_not_change_what_a_query_prints, "CREATE INDEX i ON t (a, s); SELECT id FROM t WHERE s = 'b' AND a = 20; SELECT id FROM t WHERE a = NULL AND s = 'c';", "ok\nid\n2\n(1 rows)\nid\n(0 rows)\n");
after!(a_unique_index_on_broken_rows_is_not_made, "UPDATE t SET a = 1; CREATE UNIQUE INDEX i ON t (a); CREATE INDEX i ON t (a);", "updated 3\nerror: constraint\nok\n");
after!(a_unique_index_is_a_constraint, "CREATE UNIQUE INDEX i ON t (a, s); INSERT INTO t (id, a, s) VALUES (4, 10, 'a'); INSERT INTO t (id, a, s) VALUES (4, 10, 'b'), (5, NULL, 'a'), (6, NULL, 'a'); UPDATE t SET s = 'a' WHERE id = 4; SELECT COUNT(*) AS n FROM t;",
    "ok\nerror: constraint\ninserted 3\nerror: constraint\nn\n6\n(1 rows)\n");
after!(a_unique_index_judges_an_update_on_the_finished_table, "UPDATE t SET a = 30 WHERE id = 3; CREATE UNIQUE INDEX i ON t (a); UPDATE t SET a = a + 10; SELECT a FROM t ORDER BY a;", "updated 1\nok\nupdated 3\na\n20\n30\n40\n(3 rows)\n");
after!(drop_table_frees_the_index_names, "CREATE INDEX i ON t (a); DROP TABLE t; CREATE TABLE i (x INT); DROP INDEX i;", "ok\nok\nok\nerror: table\n");
after!(rollback_undoes_index_statements, "CREATE INDEX i ON t (a); BEGIN; DROP INDEX i; CREATE INDEX j ON t (s); CREATE UNIQUE INDEX k ON t (a); DROP TABLE t; ROLLBACK; DROP INDEX j; DROP INDEX k; DROP INDEX i; SELECT id FROM t WHERE a = 10;",
    "ok\nok\nok\nok\nok\nok\nok\nerror: table\nerror: table\nok\nid\n1\n(1 rows)\n");
after!(an_index_follows_update_and_delete, "CREATE INDEX i ON t (a); UPDATE t SET a = 20 WHERE a = 10; DELETE FROM t WHERE a = 20 AND id = 2; INSERT INTO t (id, a) VALUES (7, 20); SELECT id FROM t WHERE a = 20 ORDER BY id;",
    "ok\nupdated 1\ndeleted 1\ninserted 1\nid\n1\n7\n(2 rows)\n");

const INDEX_PARTS: [&str; 5] = [
    "CREATE TABLE t (id INT PRIMARY KEY, g INT, s TEXT); INSERT INTO t VALUES (1, 1, 'a'), (2, 1, 'b'), (3, 2, NULL); CREATE INDEX tg ON t (g);",
    "CREATE UNIQUE INDEX ts ON t (g, s); INSERT INTO t VALUES (4, 1, 'a'); INSERT INTO t VALUES (4, 1, NULL), (5, 1, NULL); UPDATE t SET g = 3 WHERE g = 2;",
    "BEGIN; DROP INDEX tg; CREATE INDEX tg2 ON t (s); COMMIT; BEGIN; DROP TABLE t; ROLLBACK; DELETE FROM t WHERE s = 'b';",
    "SELECT id FROM t WHERE g = 1 ORDER BY id; SELECT id FROM t WHERE s = 'a'; DROP INDEX tg; INSERT INTO t VALUES (6, 1, 'a'); CREATE INDEX tg ON t (g);",
    "DROP INDEX tg2; SELECT COUNT(*) AS n FROM t WHERE g = 1; DROP TABLE t; CREATE TABLE tg (x INT); CREATE TABLE ts (x INT);",
];

#[test]
fn a_script_with_indexes_run_in_parts_against_one_file_gives_what_it_gives_in_one_run() {
    let file = path("index-parts");
    let parts: String = INDEX_PARTS.iter().map(|part| run_file(part, &file)).collect();
    let whole = run(&INDEX_PARTS.join(""));
    assert!(parts == whole, "\n  expected: {:?}\n  came:     {:?}", whole, parts);
}

#[test]
fn a_unique_index_read_from_the_file_is_not_checked_again() {
    let p = path("index-unchecked");
    let ops = [
        crate::journal::Op::Sql("CREATE TABLE t (a INT)".to_string()),
        crate::journal::Op::Add("t".to_string(), vec![crate::value::Value::Int(1)].into()),
        crate::journal::Op::Add("t".to_string(), vec![crate::value::Value::Int(1)].into()),
        crate::journal::Op::Sql("CREATE UNIQUE INDEX u ON t (a)".to_string()),
    ];
    std::fs::write(&p, [crate::journal::HEADER.to_vec(), crate::journal::record(&ops)].concat()).unwrap();
    assert_eq!(run_file("DROP INDEX u; SELECT COUNT(*) AS n FROM t;", &p), "ok\nn\n2\n(1 rows)\n");
}

// Users and policies
const USERS: &str = "CREATE ROLE r; CREATE USER ann ROLE r; CREATE TABLE p (id INT PRIMARY KEY, own TEXT NOT NULL, n INT);
    INSERT INTO p VALUES (1, 'ann', 1), (2, 'bo', 2), (3, 'bo', 30); CREATE POLICY mine ON p TO r USING (own = CURRENT_USER); CREATE POLICY high ON p FOR SELECT TO r USING (n > 20); SET USER ann;";

/// What the statements print as `ann` after `USERS`.
fn as_ann(script: &str) -> String {
    run(&format!("{}{}", USERS, script)).replacen("ok\nok\nok\ninserted 3\nok\nok\nok\n", "", 1)
}

macro_rules! as_ann {
    ($name:ident, $script:expr, $want:expr) => {
        case!($name, as_ann($script), $want.to_string());
    };
}

as_ann!(a_user_reads_the_rows_of_the_policies, "SELECT id FROM p ORDER BY id; SELECT CURRENT_USER AS u;", "id\n1\n3\n(2 rows)\nu\nann\n(1 rows)\n");
as_ann!(update_and_delete_leave_other_rows_alone, "UPDATE p SET n = 50; DELETE FROM p WHERE id > 1; SELECT id, n FROM p ORDER BY id;", "updated 1\ndeleted 0\nid|n\n1|50\n3|30\n(2 rows)\n");
as_ann!(a_row_that_would_leave_the_user_is_permission, "UPDATE p SET own = 'bo'; INSERT INTO p VALUES (4, 'ann', 1), (5, 'bo', 1); SELECT id, own FROM p ORDER BY id;", "error: permission\nerror: permission\nid|own\n1|ann\n3|bo\n(2 rows)\n");
as_ann!(permission_comes_before_constraint, "INSERT INTO p VALUES (1, 'bo', 1); INSERT INTO p VALUES (1, NULL, 1); UPDATE p SET id = 2, own = 'x';", "error: permission\n".repeat(3));
as_ann!(constraints_see_hidden_rows, "INSERT INTO p VALUES (2, 'ann', 1); UPDATE p SET id = 2;", "error: constraint\n".repeat(2));
as_ann!(insert_select_reads_as_the_user, "INSERT INTO p SELECT id + 10, CURRENT_USER, n FROM p;", "inserted 2\n");
as_ann!(only_admin_defines, "CREATE TABLE p (a INT); DROP TABLE nope; CREATE POLICY x ON p TO r USING (EXISTS (SELECT 1)); DROP POLICY mine ON p; SET USER admin; BEGIN; SET USER bo; ROLLBACK;",
    "error: permission\n".repeat(5) + "ok\nerror: permission\nok\n");
script!(set_user_in_a_transaction, "BEGIN; SET USER ann; ROLLBACK; SET USER ann; SELECT CURRENT_USER AS u;", "ok\nerror: transaction\nok\nok\nu\nann\n(1 rows)\n");
script!(sync_without_a_file_is_storage, "SYNC 'x'; BEGIN; SYNC 'x';", "error: storage\nok\nerror: storage\n");
script!(rollback_undoes_roles_users_and_policies, "CREATE TABLE t (a INT); CREATE ROLE r; BEGIN; CREATE ROLE s; CREATE USER u ROLE s; CREATE POLICY p ON t TO r USING (1); ROLLBACK; CREATE USER u ROLE s; CREATE ROLE s; CREATE USER u ROLE s; DROP POLICY p ON t;",
    "ok\n".repeat(7) + "error: table\nok\nok\nerror: table\n");

const USER_PARTS: [&str; 3] = [
    "CREATE ROLE r; CREATE USER ann ROLE r; CREATE TABLE p (id INT, own TEXT); CREATE POLICY a ON p TO r USING (own = CURRENT_USER); INSERT INTO p VALUES (1, 'ann'), (2, 'bo');",
    "CREATE POLICY b ON p FOR SELECT TO r USING (id = 2); DROP POLICY b ON p; CREATE ROLE r; CREATE USER ann; CREATE POLICY a ON p TO r USING (1);",
    "SET USER ann; SELECT id FROM p; INSERT INTO p VALUES (3, 'bo');",
];

#[test]
fn a_script_with_users_run_in_parts_against_one_file_gives_what_it_gives_in_one_run() {
    let file = path("user-parts");
    let parts: String = USER_PARTS.iter().map(|part| run_file(part, &file)).collect();
    assert_eq!(parts, run(&USER_PARTS.join("")));
}

// Local copies
/// Runs the script on the file as the user.
fn run_as(script: &str, path: &str, user: &str) -> String {
    let mut out = String::new();
    if let Err(kind) = run_with(script, Some(path), Some(user), &mut |text| out.push_str(text)) {
        out.push_str(&format!("error: {}\n", kind));
    }
    out
}

/// The path of a local copy of `ann`, of a server with `USERS`.
fn copy(name: &str) -> (String, String) {
    let server = path(name);
    run_file(USERS, &server);
    let local = server.replace("db.taulu", "ann.taulu");
    assert_eq!(run_as(&format!("SYNC '{}';", server), &local, "ann"), "pushed 0 rejected 0\n");
    (server, local)
}

case!(pending_lists_the_statements_that_changed_rows, {
    let (_, local) = copy("pending");
    run_file("BEGIN; INSERT INTO p VALUES (7, 'ann', 1) ; DELETE FROM p WHERE id = 99; UPDATE p SET n = 2 WHERE id = 7; COMMIT; BEGIN; DELETE FROM p; ROLLBACK; DELETE FROM p WHERE id = 99; DELETE FROM p; SELECT * FROM taulu_pending;", &local).split_once("n|sql\n").unwrap().1.to_string()
}, "1|INSERT INTO p VALUES (7, 'ann', 1) ; UPDATE p SET n = 2 WHERE id = 7\n2|DELETE FROM p\n(2 rows)\n".to_string());
case!(a_local_copy_keeps_its_schema_and_user, { let (_, local) = copy("fixed"); run_file("CREATE TABLE x (a INT); DROP TABLE p; SET USER admin; SELECT CURRENT_USER AS u;", &local) }, "error: permission\n".repeat(3) + "u\nann\n(1 rows)\n");
case!(a_local_copy_of_another_user_runs_nothing, { let (_, local) = copy("another"); (run_as("SELECT 1;", &local, "bo"), run_as("SELECT 1 AS a;", &local, "ANN")) }, ("error: permission\n".to_string(), "a\n1\n(1 rows)\n".to_string()));
case!(sync_in_a_transaction, { let (server, local) = copy("open-sync"); run_file(&format!("BEGIN; SYNC '{}'; COMMIT;", server), &local) }, "ok\nerror: transaction\nok\n");
case!(sync_brings_the_changes_of_others, {
    let (server, local) = copy("others-sync");
    run_file("UPDATE p SET n = 99 WHERE id = 3; DROP POLICY high ON p; CREATE TABLE late (a INT); INSERT INTO late VALUES (5);", &server);
    run_file(&format!("SYNC '{}'; SELECT id FROM p; SELECT a FROM late;", server), &local)
}, "pushed 0 rejected 0\nid\n1\n(1 rows)\na\n5\n(1 rows)\n");
case!(the_first_change_that_reaches_the_server_stands, {
    let (server, local) = copy("first");
    run_file("UPDATE p SET n = 5 WHERE id = 1;", &local);
    run_file("UPDATE p SET n = 6 WHERE id = 1;", &server);
    run_file(&format!("SYNC '{}'; SELECT * FROM taulu_rejected; SELECT n FROM p WHERE id = 1;", server), &local)
}, "pushed 0 rejected 1\nn|reason|sql\n1|conflict|UPDATE p SET n = 5 WHERE id = 1\n(1 rows)\nn\n6\n(1 rows)\n");
case!(a_view_whose_table_is_gone_comes_along, {
    let (server, local) = copy("view");
    run_file("CREATE TABLE gone (a INT); CREATE VIEW v AS SELECT a FROM gone; DROP TABLE gone;", &server);
    let script = format!("SYNC '{}'; SELECT * FROM v; DROP VIEW v;", server);
    (run_file(&script, &local), run_file("SELECT * FROM v; DROP VIEW v;", &server))
}, ("pushed 0 rejected 0\nerror: table\nerror: permission\n".to_string(), "error: table\nok\n".to_string()));

// Round 7: 64-bit integers and nesting depth
script!(ints_past_32_bits_are_kept_and_printed, "CREATE TABLE b (v INT); INSERT INTO b VALUES (9223372036854775807), (-9223372036854775808); SELECT v FROM b ORDER BY v;", "ok\ninserted 2\nv\n-9223372036854775808\n9223372036854775807\n(2 rows)\n");
script!(a_literal_too_big_prints_overflow, "SELECT 9223372036854775808; SELECT -9223372036854775808;", "error: overflow\n?\n-9223372036854775808\n(1 rows)\n");
script!(a_default_may_be_the_smallest_int, "CREATE TABLE b (k INT, v INT DEFAULT -9223372036854775808); INSERT INTO b (k) VALUES (1); SELECT v FROM b;", "ok\ninserted 1\nv\n-9223372036854775808\n(1 rows)\n");
after!(an_overflowing_insert_changes_nothing, "INSERT INTO t (id) VALUES (4), (9223372036854775807 + 1); SELECT COUNT(*) FROM t;", "error: overflow\n?\n3\n(1 rows)\n");
after!(an_overflowing_update_changes_nothing, "UPDATE t SET a = 9223372036854775800 WHERE id = 2; UPDATE t SET a = a + 10; SELECT a FROM t ORDER BY id;", "updated 1\nerror: overflow\na\n10\n9223372036854775800\nNULL\n(3 rows)\n");
after!(an_overflowing_delete_changes_nothing, "DELETE FROM t WHERE a * 922337203685477581 > 0; SELECT COUNT(*) FROM t;", "error: overflow\n?\n3\n(1 rows)\n");
after!(an_overflow_does_not_end_a_transaction, "BEGIN; DELETE FROM t WHERE id = 1; SELECT 9223372036854775807 + 1; ROLLBACK; SELECT COUNT(*) FROM t;", "ok\ndeleted 1\nerror: overflow\nok\n?\n3\n(1 rows)\n");
script!(a_statement_400_levels_deep_works, &format!("SELECT {}1{};", "(".repeat(200), " + 1)".repeat(200)), "?\n201\n(1 rows)\n");
script!(a_statement_600_levels_deep_is_syntax, &format!("SELECT {}1{}; SELECT 2 a;", "(".repeat(300), " + 1)".repeat(300)), "error: syntax\na\n2\n(1 rows)\n");
script!(a_very_deep_statement_is_syntax_and_no_crash, &format!("SELECT {}1{};", "(SELECT ".repeat(50000), ")".repeat(50000)), "error: syntax\n");
#[test]
fn big_ints_survive_the_database_file() {
    let path = path("big");
    run_file("CREATE TABLE b (k INT, v INT DEFAULT -9223372036854775808); INSERT INTO b VALUES (1, 9223372036854775807), (2, 9007199254740993);", &path);
    assert_eq!(run_file("INSERT INTO b (k) VALUES (3); SELECT v FROM b ORDER BY v;", &path).lines().skip(1).collect::<Vec<_>>().join(" "), "v -9223372036854775808 9007199254740993 9223372036854775807 (3 rows)");
}

// CHECK
script!(a_row_that_breaks_a_check_is_a_constraint_error, "CREATE TABLE k (a INT CHECK (a > 0), b INT, CHECK (b IS NULL OR b > a)); INSERT INTO k VALUES (1, 2), (2, NULL); INSERT INTO k VALUES (3, 4), (0, 1); INSERT INTO k (b) VALUES (5); UPDATE k SET b = 1; SELECT * FROM k;",
    "ok\ninserted 2\nerror: constraint\ninserted 1\nerror: constraint\na|b\n1|2\n2|NULL\nNULL|5\n(3 rows)\n");
script!(an_overflow_in_a_check_is_overflow, "CREATE TABLE k (a INT CHECK (a * 2 > 0)); INSERT INTO k VALUES (9223372036854775807);", "ok\nerror: overflow\n");
script!(a_check_error_is_found_before_the_table_is_made, "CREATE TABLE k (a INT CHECK (b > 0)); CREATE TABLE k (a INT CHECK (a)); SELECT * FROM k;", "error: column\nok\na\n(0 rows)\n");

// Foreign keys
const FAMILY: &str = "CREATE TABLE p (id INT PRIMARY KEY, name TEXT UNIQUE);
    CREATE TABLE c (id INT PRIMARY KEY, pid INT REFERENCES p ON DELETE CASCADE ON UPDATE CASCADE, pname TEXT REFERENCES p (name) ON DELETE SET NULL);
    CREATE TABLE g (id INT, cid INT REFERENCES c (id));
    INSERT INTO p VALUES (1, 'a'), (2, 'b'), (3, 'c'); INSERT INTO c VALUES (10, 1, 'a'), (20, 2, 'c'), (30, NULL, 'b'); INSERT INTO g VALUES (100, 30);";

/// What the statements print after `FAMILY`, then the rows of every table.
fn in_family(script: &str) -> String {
    let all = "SELECT * FROM p ORDER BY id; SELECT * FROM c ORDER BY id; SELECT * FROM g ORDER BY id;";
    run(&format!("{}{}{}", FAMILY, script, all)).replacen("ok\nok\nok\ninserted 3\ninserted 3\ninserted 1\n", "", 1)
}

macro_rules! in_family {
    ($name:ident, $script:expr, $want:expr) => {
        case!($name, in_family($script), $want.to_string());
    };
}

const P: &str = "id|name\n1|a\n2|b\n3|c\n(3 rows)\n";
const C: &str = "id|pid|pname\n10|1|a\n20|2|c\n30|NULL|b\n(3 rows)\n";
const G: &str = "id|cid\n100|30\n(1 rows)\n";

in_family!(a_child_needs_its_parent, "INSERT INTO c VALUES (40, 9, NULL); INSERT INTO c VALUES (40, 1, 'z'); INSERT INTO g VALUES (1, 11); UPDATE c SET pid = 7 WHERE id = 10;",
    format!("{}{}{}{}", "error: constraint\n".repeat(4), P, C, G));
in_family!(a_null_in_the_key_is_not_checked, "INSERT INTO c VALUES (40, NULL, NULL); INSERT INTO g VALUES (1, NULL); DELETE FROM c WHERE id = 40; DELETE FROM g WHERE id = 1;",
    format!("inserted 1\ninserted 1\ndeleted 1\ndeleted 1\n{}{}{}", P, C, G));
in_family!(delete_cascades_and_sets_null_and_counts_its_own_rows, "DELETE FROM p WHERE id = 2;",
    format!("deleted 1\nid|name\n1|a\n3|c\n(2 rows)\nid|pid|pname\n10|1|a\n30|NULL|NULL\n(2 rows)\n{}", G));
in_family!(no_action_keeps_the_parent, "DELETE FROM c WHERE id = 30; UPDATE c SET id = 31 WHERE id = 30; DELETE FROM g; DELETE FROM c WHERE id = 30;",
    format!("error: constraint\nerror: constraint\ndeleted 1\ndeleted 1\n{}id|pid|pname\n10|1|a\n20|2|c\n(2 rows)\nid|cid\n(0 rows)\n", P));
in_family!(an_update_cascades_to_the_new_key, "UPDATE p SET id = id * 10; UPDATE p SET name = 'x' WHERE id = 30;",
    "updated 3\nerror: constraint\nid|name\n10|a\n20|b\n30|c\n(3 rows)\nid|pid|pname\n10|10|a\n20|20|c\n30|NULL|b\n(3 rows)\nid|cid\n100|30\n(1 rows)\n");
in_family!(an_update_of_a_key_without_an_action_keeps_the_children, "UPDATE p SET name = 'bb' WHERE id = 2; UPDATE p SET name = name; UPDATE p SET name = 'bb' WHERE id = 1;",
    format!("error: constraint\nupdated 3\nerror: constraint\n{}{}{}", P, C, G));
in_family!(keys_that_swap_keep_no_action_children, "UPDATE c SET id = 40 - id WHERE id <> 20; UPDATE c SET id = 40 - id WHERE id <> 20;",
    format!("updated 2\nupdated 2\n{}{}{}", P, C, G));
in_family!(a_cascade_that_breaks_a_constraint_changes_nothing, "INSERT INTO g VALUES (200, 20); DELETE FROM p WHERE id = 2;",
    format!("inserted 1\nerror: constraint\n{}{}id|cid\n100|30\n200|20\n(2 rows)\n", P, C));
in_family!(drop_table_of_a_parent_is_a_constraint, "DROP TABLE p; DROP TABLE g; DROP TABLE c; DROP TABLE p; SELECT 1 AS x;",
    "error: constraint\nok\nok\nok\nx\n1\n(1 rows)\nerror: table\nerror: table\nerror: table\n");
in_family!(a_failed_cascade_in_a_transaction_changes_nothing, "BEGIN; INSERT INTO p VALUES (4, 'd'); INSERT INTO g VALUES (200, 20); DELETE FROM p WHERE id = 3; DELETE FROM p; COMMIT;",
    "ok\ninserted 1\ninserted 1\ndeleted 1\nerror: constraint\nok\nid|name\n1|a\n2|b\n4|d\n(3 rows)\nid|pid|pname\n10|1|a\n20|2|NULL\n30|NULL|b\n(3 rows)\nid|cid\n100|30\n200|20\n(2 rows)\n");
in_family!(rollback_undoes_the_cascades, "BEGIN; DELETE FROM p WHERE id < 3; ROLLBACK;", format!("ok\ndeleted 2\nok\n{}{}{}", P, C, G));

script!(a_table_may_refer_to_itself, "CREATE TABLE s (id INT PRIMARY KEY, up INT REFERENCES s ON DELETE CASCADE); INSERT INTO s VALUES (2, 1), (1, 1), (3, 2), (4, 3); INSERT INTO s VALUES (5, 6); UPDATE s SET id = 10, up = 10 WHERE id = 1; DELETE FROM s WHERE id = 2; SELECT * FROM s; DROP TABLE s;",
    "ok\ninserted 4\nerror: constraint\nerror: constraint\ndeleted 1\nid|up\n1|1\n(1 rows)\nok\n");
script!(a_cascade_through_a_cycle_ends, "CREATE TABLE s (id INT PRIMARY KEY, up INT REFERENCES s ON UPDATE CASCADE ON DELETE CASCADE); INSERT INTO s VALUES (1, 3), (2, 1), (3, 2); UPDATE s SET id = id + 10; SELECT * FROM s ORDER BY id; DELETE FROM s WHERE id = 11; SELECT COUNT(*) AS n FROM s;",
    "ok\ninserted 3\nupdated 3\nid|up\n11|13\n12|11\n13|12\n(3 rows)\ndeleted 1\nn\n0\n(1 rows)\n");
script!(set_null_on_a_not_null_column_fails, "CREATE TABLE p (id INT PRIMARY KEY); CREATE TABLE c (pid INT NOT NULL REFERENCES p ON DELETE SET NULL); INSERT INTO p VALUES (1); INSERT INTO c VALUES (1); DELETE FROM p;",
    "ok\nok\ninserted 1\ninserted 1\nerror: constraint\n");
script!(a_unique_index_key_refers_in_any_order_and_cannot_be_dropped, "CREATE TABLE p (a INT, b TEXT); CREATE UNIQUE INDEX pab ON p (b, a); INSERT INTO p VALUES (1, 'x'); CREATE TABLE c (x TEXT, y INT, FOREIGN KEY (y, x) REFERENCES p (a, b) ON UPDATE CASCADE); INSERT INTO c VALUES ('x', 1); INSERT INTO c VALUES ('y', 1); UPDATE p SET b = 'z'; SELECT * FROM c; DROP INDEX pab; DROP TABLE c; DROP INDEX pab;",
    "ok\nok\ninserted 1\nok\ninserted 1\nerror: constraint\nupdated 1\nx|y\nz|1\n(1 rows)\nerror: constraint\nok\nok\n");
script!(foreign_key_errors_of_create_table, "CREATE TABLE p (id INT PRIMARY KEY, n INT); CREATE VIEW v AS SELECT 1 AS k; CREATE TABLE c (a INT REFERENCES v); CREATE TABLE c (a INT REFERENCES p (zz)); CREATE TABLE c (a TEXT REFERENCES p); CREATE TABLE c (a INT REFERENCES p (n)); SELECT * FROM c;",
    "ok\nok\nerror: table\nerror: column\nerror: type\nerror: constraint\nerror: table\n");
script!(actions_change_rows_whatever_the_policies, "CREATE ROLE r; CREATE USER ann ROLE r; CREATE TABLE p (id INT PRIMARY KEY); CREATE TABLE k (pid INT REFERENCES p ON DELETE CASCADE);
    CREATE POLICY look ON k FOR SELECT TO r USING (1); INSERT INTO p VALUES (1), (3); INSERT INTO k VALUES (1), (3); SET USER ann; DELETE FROM k; DELETE FROM p WHERE id = 1; SELECT * FROM k;",
    "ok\nok\nok\nok\nok\ninserted 2\ninserted 2\nok\ndeleted 0\ndeleted 1\npid\n3\n(1 rows)\n");

const FOREIGN_PARTS: [&str; 4] = [
    "CREATE TABLE p (id INT PRIMARY KEY, n INT CHECK (n >= 0)); CREATE TABLE c (id INT, pid INT REFERENCES p ON DELETE CASCADE ON UPDATE SET NULL); INSERT INTO p VALUES (1, 1), (2, 2); INSERT INTO c VALUES (10, 1), (20, 2);",
    "DELETE FROM p WHERE id = 1; INSERT INTO p VALUES (3, -1); BEGIN; UPDATE p SET id = 5; INSERT INTO c VALUES (30, 5); COMMIT;",
    "SELECT * FROM c ORDER BY id; INSERT INTO c VALUES (40, 9); DROP TABLE p;",
    "DROP TABLE c; DROP TABLE p; SELECT * FROM p;",
];

#[test]
fn a_script_with_constraints_run_in_parts_against_one_file_gives_what_it_gives_in_one_run() {
    let file = path("foreign-parts");
    let parts: String = FOREIGN_PARTS.iter().map(|part| run_file(part, &file)).collect();
    let whole = run(&FOREIGN_PARTS.join(""));
    assert!(parts == whole, "\n  expected: {:?}\n  came:     {:?}", whole, parts);
}

// Round 9: VACUUM
/// The first line of the file.
fn header_of(path: &str) -> String {
    let bytes = std::fs::read(path).unwrap();
    String::from_utf8_lossy(&bytes[..bytes.iter().position(|&b| b == b'\n').unwrap() + 1]).into_owned()
}

const KEPT: &str = "CREATE TABLE p (id INT PRIMARY KEY, s TEXT); CREATE TABLE c (id INT, pid INT REFERENCES p ON DELETE CASCADE); CREATE UNIQUE INDEX ps ON p (s);
    CREATE VIEW v AS SELECT id FROM p; CREATE ROLE r; CREATE USER ann ROLE r; CREATE POLICY mine ON p TO r USING (id > 1);
    INSERT INTO p VALUES (1, 'a'), (2, 'b'), (3, NULL); UPDATE p SET s = 'z' WHERE id = 1; INSERT INTO c VALUES (1, 1), (2, 3); DELETE FROM p WHERE id = 3;";
const AFTER: &str = "SELECT * FROM p ORDER BY id; SELECT * FROM c ORDER BY id; SELECT * FROM v ORDER BY id; INSERT INTO p VALUES (4, 'z'); INSERT INTO c VALUES (3, 9);
    DELETE FROM p WHERE id = 1; SELECT COUNT(*) AS n FROM c; SET USER ann; SELECT id FROM p ORDER BY id;";

script!(vacuum_without_a_file_prints_ok, "VACUUM; CREATE TABLE t (a INT); vacuum;", "ok\nok\nok\n");
script!(vacuum_in_a_transaction_is_transaction, "BEGIN; VACUUM; COMMIT;", "ok\nerror: transaction\nok\n");
case!(vacuum_in_a_transaction_with_a_file_is_transaction, run_file("CREATE TABLE t (a INT); BEGIN; INSERT INTO t VALUES (1); VACUUM; COMMIT; SELECT * FROM t;", &path("vacuum-open")),
    "ok\nok\ninserted 1\nerror: transaction\nok\na\n1\n(1 rows)\n");
case!(vacuum_keeps_the_database_as_it_was, {
    let file = path("vacuum-same");
    run_file(KEPT, &file);
    (run_file("VACUUM;", &file), run_file(AFTER, &file))
}, ("ok\n".to_string(), run(&format!("{}{}", KEPT, AFTER)).split_at(run(KEPT).len()).1.to_string()));
case!(vacuum_writes_the_header_and_one_record, {
    let file = path("vacuum-one");
    run_file(&format!("{} VACUUM;", KEPT), &file);
    let bytes = std::fs::read(&file).unwrap();
    let body = &bytes[header_of(&file).len()..];
    (header_of(&file) == format!("taulu 1 1 {}\n", bytes.len()), crate::journal::records(body).0.len(), crate::journal::records(body).1 == body.len())
}, (true, 1, true));
case!(each_vacuum_is_the_next_generation, { let file = path("vacuum-next"); run_file("VACUUM; VACUUM; VACUUM;", &file); header_of(&file) }, "taulu 1 3 13\n".to_string());
case!(an_empty_database_is_only_the_header_line, { let file = path("vacuum-empty"); run_file("CREATE TABLE t (a INT); DROP TABLE t; VACUUM;", &file); std::fs::read(&file).unwrap() }, b"taulu 1 1 13\n".to_vec());
case!(a_failed_vacuum_is_storage_and_keeps_the_file, {
    let file = path("vacuum-fails");
    run_file("CREATE TABLE t (a INT); INSERT INTO t VALUES (1);", &file);
    let before = std::fs::read(&file).unwrap();
    std::fs::create_dir(format!("{}.vacuum", file)).unwrap();
    (run_file("VACUUM; INSERT INTO t VALUES (2); SELECT COUNT(*) AS n FROM t;", &file), std::fs::read(&file).unwrap().starts_with(&before))
}, ("error: storage\ninserted 1\nn\n2\n(1 rows)\n".to_string(), true));
#[test]
fn a_script_with_vacuum_run_in_parts_against_one_file_gives_what_it_gives_in_one_run() {
    let file = path("vacuum-parts");
    let parts = [KEPT, "VACUUM;", AFTER, "VACUUM; SELECT * FROM p ORDER BY id;"];
    let in_parts: String = parts.iter().map(|part| run_file(part, &file)).collect();
    assert_eq!(in_parts, run(&parts.concat()));
}
case!(a_file_that_grows_is_made_compact_by_itself, {
    let file = path("vacuum-auto");
    let pad = "x".repeat(1000);
    let script = format!("CREATE TABLE t (id INT PRIMARY KEY, n INT, s TEXT); INSERT INTO t VALUES (1, 0, ''); {}", format!("UPDATE t SET n = n + 1, s = '{}' WHERE id = 1;", pad).repeat(2500));
    let printed = run_file(&script, &file);
    let size = std::fs::metadata(&file).unwrap().len();
    (printed.matches("updated 1").count(), size < 2 * 1048576 + 4096, header_of(&file) != "taulu 1\n", run_file("SELECT n FROM t;", &file))
}, (2500, true, true, "n\n2500\n(1 rows)\n".to_string()));
case!(a_small_file_is_not_made_compact_by_itself, { let file = path("vacuum-small"); run_file("CREATE TABLE t (a INT); INSERT INTO t VALUES (1);", &file); header_of(&file) }, "taulu 1\n".to_string());
case!(a_local_copy_keeps_its_snapshot_and_pending_transactions, {
    let (server, local) = copy("vacuum-local");
    run_file("INSERT INTO p VALUES (7, 'ann', 1);", &local);
    let bytes = std::fs::read(&local).unwrap();
    // The snapshot of the first SYNC and the pending transaction.
    let records = crate::journal::records(&bytes[8..]).0.len();
    let out = run_as("VACUUM; SELECT * FROM taulu_pending;", &local, "ann");
    let after = std::fs::read(&local).unwrap();
    let body = &after[header_of(&local).len()..];
    (records, out, body == &bytes[8..], run_file(&format!("SYNC '{}'; SELECT id FROM p ORDER BY id;", server), &local))
}, (2, "ok\nn|sql\n1|INSERT INTO p VALUES (7, 'ann', 1)\n(1 rows)\n".to_string(), true, "pushed 1 rejected 0\nid\n1\n3\n7\n(3 rows)\n".to_string()));

#[test]
fn a_process_reads_a_file_that_another_made_compact() {
    let file = path("vacuum-others");
    run_file("CREATE TABLE t (a INT);", &file);
    let writer = {
        let file = file.clone();
        std::thread::spawn(move || run_file(&"INSERT INTO t VALUES (1); SELECT COUNT(*) AS n FROM t;".repeat(150), &file))
    };
    let vacuums = run_file(&"VACUUM;".repeat(100), &file);
    let written = writer.join().unwrap();
    let counts: Vec<&str> = written.lines().filter(|l| l.chars().all(|c| c.is_ascii_digit())).collect();
    let expected: Vec<String> = (1..=150).map(|n| n.to_string()).collect();
    assert_eq!((vacuums, counts), ("ok\n".repeat(100), expected.iter().map(String::as_str).collect()));
    assert_eq!(run_file("SELECT COUNT(*) AS n FROM t;", &file), "n\n150\n(1 rows)\n");
}

// Round 10: one statement at a time, with `?` values
script!(a_parameter_in_a_script_prints_parameter, "SELECT ?; SELECT 1 AS a;", "error: parameter\na\n1\n(1 rows)\n");
script!(a_syntax_error_in_a_script_comes_before_a_parameter_error, "SELECT ? FROM;", "error: syntax\n");

/// What one statement with its values gives in a session in memory with `T`.
fn one(sql: &str, values: Vec<Value>) -> Result<Outcome, Error> {
    let mut engine = Engine::open(None, None).unwrap();
    let mut parser = Parser::new(T);
    while let Some(Ok(statement)) = parser.next_statement() {
        engine.statement(statement, &parser).unwrap();
    }
    engine.run_one(sql, values)
}

case!(a_statement_gives_its_outcome, one("DELETE FROM t WHERE id > ?", vec![Value::Int(1)]), Ok(Outcome::Count("deleted", 2)));
case!(a_query_gives_its_names_and_rows, one("SELECT id, s FROM t WHERE id = ?", vec![Value::Int(2)]), Ok(Outcome::Rows(vec!["id".into(), "s".into()], vec![Rc::from(vec![Value::Int(2), Value::text("b")])])));
case!(a_final_semicolon_and_comments_are_allowed, one("  -- c\n SELECT 1 AS a ; -- d\n", vec![]).map(|o| o.text()), Ok("a\n1\n(1 rows)\n".to_string()));
case!(no_statement_is_a_syntax_error, (one("", vec![]), one(" ; -- x", vec![])), (Err(Error::Syntax), Err(Error::Syntax)));
case!(two_statements_are_a_syntax_error, one("SELECT ?; SELECT ?", vec![Value::Int(1), Value::Int(2)]), Err(Error::Syntax));
case!(a_parameter_is_checked_as_its_literal_would_be, (one("SELECT ? + 1", vec![Value::text("a")]), one("SELECT ? + 1", vec![Value::Int(i64::MAX)])), (Err(Error::Type), Err(Error::Overflow)));
case!(a_parameter_error_comes_before_a_table_error, one("SELECT ? FROM nothing", vec![]), Err(Error::Parameter));
case!(a_value_never_becomes_sql, one("SELECT COUNT(*) AS n FROM t WHERE s = ?", vec![Value::text("x' OR 1 = 1 --")]).map(|o| o.text()), Ok("n\n0\n(1 rows)\n".to_string()));
case!(outcomes_print_as_in_a_script, [Outcome::Ok.text(), Outcome::Count("updated", 3).text(), Outcome::Synced(1, 2).text()], ["ok\n", "updated 3\n", "pushed 1 rejected 2\n"]);
case!(pending_keeps_the_literals_of_the_values, {
    let (_, local) = copy("params");
    let mut engine = Engine::open(Some(&local), None).unwrap();
    engine.run_one("UPDATE p SET n = ? WHERE own = ? OR own = ? OR n = ?", vec![Value::Int(-8), Value::text("ann"), Value::text("it's"), Value::Null]).unwrap();
    engine.run_one("SELECT sql FROM taulu_pending", vec![]).map(|o| o.text())
}, Ok("sql\nUPDATE p SET n = -8 WHERE own = 'ann' OR own = 'it''s' OR n = NULL\n(1 rows)\n".to_string()));
case!(closing_a_session_lets_go_of_its_lock_and_leaves_its_transaction_out, {
    let p = path("close");
    let mut engine = Engine::open(Some(&p), None).unwrap();
    engine.run_one("CREATE TABLE t (a INT)", vec![]).unwrap();
    engine.run_one("BEGIN", vec![]).unwrap();
    engine.run_one("INSERT INTO t VALUES (?)", vec![Value::Int(1)]).unwrap();
    engine.close();
    run_file("SELECT COUNT(*) AS n FROM t;", &p)
}, "n\n0\n(1 rows)\n");
