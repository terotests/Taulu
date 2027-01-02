use super::*;

fn int(i: i64) -> Value {
    Value::Int(i)
}

fn text(t: &str) -> Value {
    Value::text(t)
}

/// A new path in a temporary folder of its own.
fn path(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("taulu-api-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("db.taulu").to_string_lossy().into_owned()
}

/// A session in memory with `t (a INT PRIMARY KEY, b TEXT)` holding (1, 'x').
fn db() -> Db {
    let mut db = open("", "").unwrap();
    db.run("CREATE TABLE t (a INT PRIMARY KEY, b TEXT)", &[]);
    db.run("INSERT INTO t VALUES (1, 'x')", &[]);
    db
}

fn rows(columns: &[&str], rows: Vec<Vec<Value>>) -> Outcome {
    Outcome::Rows { columns: columns.iter().map(|c| c.to_string()).collect(), rows }
}

/// What `--api` prints for the requests.
fn serve_text(input: &str, path: &str, user: &str) -> String {
    let mut out = Vec::new();
    if let Err(kind) = serve(input.as_bytes(), path, user, &mut |bytes| out.extend_from_slice(bytes)) {
        out.extend_from_slice(format!("error: {}\n", kind).as_bytes());
    }
    String::from_utf8(out).unwrap()
}

// Every kind of result
case!(a_definition_gives_ok, open("", "").unwrap().run("CREATE TABLE t (a INT)", &[]), Outcome::Ok);
case!(an_insert_gives_its_count, db().run("INSERT INTO t VALUES (?, ?), (?, ?)", &[int(2), text("y"), int(3), Value::Null]), Outcome::Count("inserted", 2));
case!(an_update_gives_its_count, db().run("UPDATE t SET b = ? WHERE a = ?", &[text("z"), int(1)]), Outcome::Count("updated", 1));
case!(a_delete_gives_its_count, db().run("DELETE FROM t WHERE a = ?", &[int(5)]), Outcome::Count("deleted", 0));
case!(a_query_gives_typed_rows, db().run("SELECT a, b, ? AS c FROM t", &[Value::Null]), rows(&["a", "b", "c"], vec![vec![int(1), text("x"), Value::Null]]));
case!(an_int_stays_a_64_bit_integer, db().run("SELECT ? - 1 AS m", &[int(i64::MIN + 1)]), rows(&["m"], vec![vec![int(i64::MIN)]]));
case!(an_error_gives_its_kind, db().run("SELECT * FROM nothing", &[]), Outcome::Error(Error::Table));
case!(a_sync_gives_pushed_and_rejected, {
    let server = path("sync-server");
    open(&server, "").unwrap().run("CREATE TABLE s (a INT)", &[]);
    let local = server.replace("db.taulu", "local.taulu");
    let mut db = open(&local, "").unwrap();
    db.run("SYNC ?", &[text(&server)]);
    db.run(&format!("SYNC '{}'", server), &[])
}, Outcome::Synced { pushed: 0, rejected: 0 });

// The `?` rules
case!(a_value_is_never_sql, db().run("SELECT a FROM t WHERE b = ?", &[text("x' OR '1' = '1")]), rows(&["a"], vec![]));
case!(a_text_value_needs_no_quoting, db().run("SELECT ? || b AS s FROM t", &[text("it's ")]), rows(&["s"], vec![vec![text("it's x")]]));
case!(a_value_of_the_wrong_type_is_a_type_error, db().run("SELECT ? + 1", &[text("a")]), Outcome::Error(Error::Type));
case!(a_value_that_overflows_is_an_overflow_error, db().run("SELECT ? + 1", &[int(i64::MAX)]), Outcome::Error(Error::Overflow));
case!(too_few_values_is_a_parameter_error, db().run("SELECT ?, ?", &[int(1)]), Outcome::Error(Error::Parameter));
case!(too_many_values_is_a_parameter_error, db().run("SELECT ? FROM t", &[int(1), int(2)]), Outcome::Error(Error::Parameter));
case!(a_parameter_in_a_view_is_a_parameter_error, db().run("CREATE VIEW v AS SELECT a FROM t WHERE a = ?", &[int(1)]), Outcome::Error(Error::Parameter));
case!(a_parameter_for_limit_is_a_syntax_error, db().run("SELECT a FROM t LIMIT ?", &[int(1)]), Outcome::Error(Error::Syntax));
case!(a_parameter_in_order_by_is_a_value, db().run("SELECT a FROM t ORDER BY ?", &[int(9)]), rows(&["a"], vec![vec![int(1)]]));
case!(a_parameter_is_named_question_mark, db().run("SELECT ?", &[int(1)]), rows(&["?"], vec![vec![int(1)]]));
case!(a_statement_may_end_with_a_semicolon_and_comments, db().run(" SELECT 2 AS n ; -- end", &[]), rows(&["n"], vec![vec![int(2)]]));
case!(two_statements_are_a_syntax_error, db().run("SELECT 1; SELECT 2", &[]), Outcome::Error(Error::Syntax));
case!(no_statement_is_a_syntax_error, db().run(" -- nothing\n;", &[]), Outcome::Error(Error::Syntax));

// A session keeps its state
case!(an_error_does_not_end_the_session, {
    let mut db = db();
    db.run("INSERT INTO t VALUES (?, 'y')", &[int(1)]);
    db.run("SELECT COUNT(*) AS n FROM t", &[])
}, rows(&["n"], vec![vec![int(1)]]));
case!(a_session_keeps_its_transaction, {
    let mut db = db();
    db.run("BEGIN", &[]);
    db.run("DELETE FROM t", &[]);
    db.run("ROLLBACK", &[]);
    db.run("SELECT a FROM t", &[])
}, rows(&["a"], vec![vec![int(1)]]));
case!(a_session_keeps_its_user, {
    let mut db = db();
    db.run("SET USER ?", &[text("bo")]);
    db.run("SET USER bo", &[]);
    db.run("SELECT CURRENT_USER AS u", &[])
}, rows(&["u"], vec![vec![text("bo")]]));
case!(an_empty_user_is_admin, open("", "").unwrap().run("SELECT CURRENT_USER AS u", &[]), rows(&["u"], vec![vec![text("admin")]]));
case!(a_user_is_as_given, open("", "Ann").unwrap().run("CREATE ROLE r", &[]), Outcome::Error(Error::Permission));
case!(a_file_that_is_no_database_fails_to_open, {
    let p = path("bad");
    std::fs::write(&p, "nonsense\n").unwrap();
    open(&p, "").err()
}, Some(Error::Storage));
case!(a_closed_session_leaves_an_open_transaction_out, {
    let p = path("close");
    let mut db = open(&p, "").unwrap();
    db.run("CREATE TABLE t (a INT)", &[]);
    db.run("BEGIN", &[]);
    db.run("INSERT INTO t VALUES (?)", &[int(1)]);
    db.close();
    open(&p, "").unwrap().run("SELECT COUNT(*) AS n FROM t", &[])
}, rows(&["n"], vec![vec![int(0)]]));
case!(a_dropped_session_lets_go_of_its_lock, {
    let p = path("drop");
    {
        let mut db = open(&p, "").unwrap();
        db.run("CREATE TABLE t (a INT)", &[]);
        db.run("BEGIN", &[]);
    }
    open(&p, "").unwrap().run("INSERT INTO t VALUES (1)", &[])
}, Outcome::Count("inserted", 1));
case!(two_sessions_on_one_file_read_what_the_other_wrote, {
    let p = path("two");
    let (mut one, mut two) = (open(&p, "").unwrap(), open(&p, "").unwrap());
    one.run("CREATE TABLE t (a INT)", &[]);
    two.run("INSERT INTO t VALUES (?)", &[int(4)]);
    one.run("SELECT a FROM t", &[])
}, rows(&["a"], vec![vec![int(4)]]));

// `--api` requests
fn requests(input: &str) -> Vec<Option<(String, Vec<Value>)>> {
    let mut at = 0;
    let mut out = Vec::new();
    while at < input.len() {
        out.push(request(input.as_bytes(), &mut at));
    }
    out
}

case!(a_request_is_a_text_and_values, requests("T8:SELECT ? I-1 N T3:a\nb\n"), vec![Some(("SELECT ?".to_string(), vec![int(-1), Value::Null, text("a\nb")]))]);
case!(a_broken_request_is_skipped_to_the_end_of_its_line, requests("junk\nI1\n\nT1:x  I1\nT1:y\n"), vec![None, None, None, None, Some(("y".to_string(), vec![]))]);
case!(
    results_print_in_the_value_form,
    [Outcome::Ok, Outcome::Count("deleted", 2), Outcome::Synced { pushed: 1, rejected: 0 }, Outcome::Error(Error::Parameter), rows(&["a", "b"], vec![vec![int(1), text("x\ny")]])]
        .iter()
        .map(|o| String::from_utf8(outcome_text(o)).unwrap())
        .collect::<String>(),
    "ok\ndeleted 2\npushed 1 rejected 0\nerror: parameter\nrows 2 1\nT1:a T1:b\nI1 T3:x\ny\n"
);
case!(
    the_requests_of_the_example_print_what_they_should,
    serve_text("T42:CREATE TABLE t (a INT PRIMARY KEY, b TEXT)\nT27:INSERT INTO t VALUES (?, ?) I1 T4:it's\nT27:SELECT a, b, ? AS c FROM t; N\nT15:SELECT ? FROM t I1 I2\nbroken\n", "", ""),
    "ok\ninserted 1\nrows 3 1\nT1:a T1:b T1:c\nI1 T4:it's N\nerror: parameter\nerror: syntax\n"
);
case!(serving_a_file_that_is_no_database_prints_nothing_and_fails, {
    let p = path("serve-bad");
    std::fs::write(&p, "nonsense\n").unwrap();
    serve_text("T8:SELECT 1\n", &p, "")
}, "error: storage\n");
