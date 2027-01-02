use ranger::prelude::*;

use crate::api::*;
use crate::engine::Outcome;
use crate::value::{text, Value};

fn memory() -> Db {
    open("", "").unwrap()
}

fn scratch(name: &str) -> string {
    crate::vfs_test::scratch(name)
}

/// An outcome as a short text: `ok`, `inserted 2`, `pushed 1 rejected 0`,
/// `error kind`, or `cols: rows` with each value as `Int(n)`, `Text(s)` or `Null`.
fn seen(o: &Outcome) -> string {
    match o {
        Outcome::Done => "ok".to_string(),
        Outcome::Count(c) => format!("{} {}", c.word, c.n),
        Outcome::Synced(x) => format!("pushed {} rejected {}", x.pushed, x.rejected),
        Outcome::Error(kind) => format!("error {}", kind),
        Outcome::Rows(l) => {
            let mut out = l.cols.join(",");
            out.push(':');
            for r in l.rows.iter() {
                out.push(' ');
                let mut items: Vec<string> = Vec::new();
                for v in r.v.iter() {
                    items.push(match v {
                        Value::Null => "Null".to_string(),
                        Value::Int(n) => format!("Int({})", n),
                        Value::Text(s) => format!("Text({})", s),
                    });
                }
                out.push_str(&items.join(","));
            }
            out
        }
    }
}

fn run(db: &mut Db, sql: &str, values: Vec<Value>) -> string {
    seen(&db.run(sql, &values))
}

fn big() -> long {
    crate::value::largest()
}

// ---- opening

#[test]
fn open_without_a_path_gives_an_empty_database_in_memory() {
    let mut db = memory();
    assert_eq!(run(&mut db, "SELECT COUNT(*) AS n FROM taulu_pending", vec![]), "n: Int(0)");
}

#[test]
fn open_of_a_file_that_is_not_a_database_fails_with_storage() {
    let path = scratch("api-not-a-database");
    let _ = std::fs::write(&path, "hello\n");
    assert_eq!(open(&path, "").err(), Some("storage".to_string()));
}

#[test]
fn open_with_a_user_runs_as_that_user() {
    let mut db = open("", "Alice").unwrap();
    assert_eq!(run(&mut db, "SELECT CURRENT_USER AS u", vec![]), "u: Text(alice)");
}

// ---- every kind of result

#[test]
fn a_statement_that_prints_ok_gives_ok() {
    let mut db = memory();
    assert_eq!(run(&mut db, "CREATE TABLE t (a INT)", vec![]), "ok");
}

#[test]
fn a_change_gives_its_word_and_count() {
    let mut db = memory();
    run(&mut db, "CREATE TABLE t (a INT)", vec![]);
    let out = (run(&mut db, "INSERT INTO t VALUES (?), (?)", vec![Value::Int(1), Value::Int(2)]), run(&mut db, "UPDATE t SET a = ? WHERE a = ?", vec![Value::Int(5), Value::Int(1)]), run(&mut db, "DELETE FROM t WHERE a = ?", vec![Value::Int(5)]));
    assert_eq!(out, ("inserted 2".to_string(), "updated 1".to_string(), "deleted 1".to_string()));
}

#[test]
fn a_query_gives_its_names_and_typed_rows() {
    let mut db = memory();
    assert_eq!(run(&mut db, "SELECT ? AS Big, ? AS s, NULL, 'x' || ?", vec![Value::Int(big()), text("ä\nb"), Value::Int(-1)]), "big,s,?,?: Int(9223372036854775807),Text(ä\nb),Null,Text(x-1)");
}

#[test]
fn sync_gives_what_it_pushed_and_rejected() {
    let server = scratch("api-sync-server");
    let copy = scratch("api-sync-copy");
    let mut s = open(&server, "").unwrap();
    run(&mut s, "CREATE TABLE t (a INT PRIMARY KEY)", vec![]);
    s.close();
    let mut c = open(&copy, "").unwrap();
    let first = run(&mut c, "SYNC ?", vec![]);
    let made = run(&mut c, &format!("SYNC '{}'", server), vec![]);
    run(&mut c, "INSERT INTO t VALUES (?)", vec![Value::Int(1)]);
    let pushed = run(&mut c, &format!("SYNC '{}'", server), vec![]);
    assert_eq!((first, made, pushed), ("error syntax".to_string(), "pushed 0 rejected 0".to_string(), "pushed 1 rejected 0".to_string()));
}

#[test]
fn an_error_gives_its_kind_and_the_session_goes_on() {
    let mut db = memory();
    assert_eq!((run(&mut db, "SELECT nope", vec![]), run(&mut db, "SELECT 1 AS a", vec![])), ("error column".to_string(), "a: Int(1)".to_string()));
}

// ---- one statement

#[test]
fn a_statement_may_end_with_a_semicolon_and_have_comments_around_it() {
    let mut db = memory();
    assert_eq!(run(&mut db, " -- first\n SELECT 1 AS a ; -- last", vec![]), "a: Int(1)");
}

#[test]
fn no_statement_or_two_are_a_syntax_error() {
    let mut db = memory();
    assert_eq!((run(&mut db, "", vec![]), run(&mut db, "  -- c", vec![]), run(&mut db, "SELECT 1; SELECT 2", vec![])), ("error syntax".to_string(), "error syntax".to_string(), "error syntax".to_string()));
}

// ---- parameters

#[test]
fn a_value_never_becomes_sql() {
    let mut db = memory();
    run(&mut db, "CREATE TABLE t (a TEXT)", vec![]);
    let evil = "x'); DROP TABLE t; --";
    run(&mut db, "INSERT INTO t VALUES (?)", vec![text(evil)]);
    assert_eq!(run(&mut db, "SELECT a FROM t WHERE a = ?", vec![text(evil)]), "a: Text(x'); DROP TABLE t; --)");
}

#[test]
fn a_parameter_has_the_checks_of_the_literal_of_its_value() {
    let mut db = memory();
    assert_eq!((run(&mut db, "SELECT ? + 1", vec![text("a")]), run(&mut db, "SELECT ? + 1", vec![Value::Int(big())]), run(&mut db, "SELECT ? + 1", vec![Value::Null])), ("error type".to_string(), "error overflow".to_string(), "?: Null".to_string()));
}

#[test]
fn a_parameter_stands_in_a_subquery_case_in_and_order_by() {
    let mut db = memory();
    run(&mut db, "CREATE TABLE t (a INT)", vec![]);
    run(&mut db, "INSERT INTO t VALUES (1), (2), (3)", vec![]);
    let sql = "SELECT a, CASE WHEN a = ? THEN ? END AS c FROM t WHERE a IN (?, ?) AND EXISTS (SELECT 1 FROM t WHERE a = ?) ORDER BY ?, a DESC";
    let values = vec![Value::Int(2), text("two"), Value::Int(1), Value::Int(2), Value::Int(3), Value::Int(9)];
    assert_eq!(run(&mut db, sql, values), "a,c: Int(2),Text(two) Int(1),Null");
}

#[test]
fn another_number_of_values_than_of_parameters_is_a_parameter_error() {
    let mut db = memory();
    assert_eq!((run(&mut db, "SELECT ?", vec![]), run(&mut db, "SELECT ?", vec![Value::Int(1), Value::Int(2)]), run(&mut db, "SELECT 1", vec![Value::Int(1)])), ("error parameter".to_string(), "error parameter".to_string(), "error parameter".to_string()));
}

#[test]
fn a_parameter_in_a_kept_statement_is_a_parameter_error() {
    let mut db = memory();
    run(&mut db, "CREATE TABLE t (a INT)", vec![]);
    assert_eq!((run(&mut db, "CREATE VIEW v AS SELECT a FROM t WHERE a = ?", vec![Value::Int(1)]), run(&mut db, "CREATE TABLE k (a INT CHECK (a <> ?))", vec![Value::Int(1)])), ("error parameter".to_string(), "error parameter".to_string()));
}

#[test]
fn a_parameter_error_comes_after_syntax_and_before_the_others() {
    let mut db = open("", "bob").unwrap();
    assert_eq!((run(&mut db, "SELECT ? FROM", vec![]), run(&mut db, "SELECT ? FROM nope", vec![]), run(&mut db, "CREATE VIEW v AS SELECT ?", vec![Value::Int(1)])), ("error syntax".to_string(), "error parameter".to_string(), "error parameter".to_string()));
}

#[test]
fn a_parameter_where_a_literal_is_needed_is_a_syntax_error() {
    let mut db = memory();
    assert_eq!(run(&mut db, "SELECT 1 LIMIT ?", vec![Value::Int(1)]), "error syntax");
}

// ---- the session

#[test]
fn the_session_keeps_an_open_transaction_between_statements() {
    let mut db = memory();
    run(&mut db, "CREATE TABLE t (a INT)", vec![]);
    run(&mut db, "BEGIN", vec![]);
    run(&mut db, "INSERT INTO t VALUES (?)", vec![Value::Int(1)]);
    let inside = run(&mut db, "SELECT COUNT(*) AS n FROM t", vec![]);
    run(&mut db, "ROLLBACK", vec![]);
    assert_eq!((inside, run(&mut db, "SELECT COUNT(*) AS n FROM t", vec![])), ("n: Int(1)".to_string(), "n: Int(0)".to_string()));
}

#[test]
fn the_session_keeps_its_user_between_statements() {
    let mut db = memory();
    run(&mut db, "SET USER bob", vec![]);
    assert_eq!(run(&mut db, "CREATE TABLE t (a INT)", vec![]), "error permission");
}

#[test]
fn close_rolls_back_an_open_transaction_in_the_file() {
    let path = scratch("api-close");
    let mut db = open(&path, "").unwrap();
    run(&mut db, "CREATE TABLE t (a INT)", vec![]);
    run(&mut db, "BEGIN", vec![]);
    run(&mut db, "INSERT INTO t VALUES (1)", vec![]);
    db.close();
    let mut again = open(&path, "").unwrap();
    assert_eq!(run(&mut again, "SELECT COUNT(*) AS n FROM t", vec![]), "n: Int(0)");
}

#[test]
fn a_closed_session_runs_nothing() {
    let mut db = memory();
    db.close();
    assert_eq!(run(&mut db, "SELECT 1", vec![]), "error storage");
}

#[test]
fn two_sessions_on_one_file_read_what_the_other_committed() {
    let path = scratch("api-two");
    let mut a = open(&path, "").unwrap();
    let mut b = open(&path, "").unwrap();
    run(&mut a, "CREATE TABLE t (a INT)", vec![]);
    run(&mut b, "INSERT INTO t VALUES (?)", vec![Value::Int(7)]);
    assert_eq!(run(&mut a, "SELECT a FROM t", vec![]), "a: Int(7)");
}

// ---- requests and answers

#[test]
fn answer_prints_rows_in_the_value_form() {
    let mut db = memory();
    let o = db.run("SELECT ? AS a, ?, ?", &vec![Value::Int(-1), text("x\ny"), Value::Null]);
    assert_eq!(answer(&o), "rows 3 1\nT1:a T1:? T1:?\nI-1 T3:x\ny N\n");
}

#[test]
fn answer_prints_the_other_outcomes_as_a_script_does() {
    let mut db = memory();
    let o = (db.run("CREATE TABLE t (a INT)", &vec![]), db.run("INSERT INTO t VALUES (1)", &vec![]), db.run("SELECT nope", &vec![]));
    assert_eq!((answer(&o.0), answer(&o.1), answer(&o.2)), ("ok\n".to_string(), "inserted 1\n".to_string(), "error: column\n".to_string()));
}

fn read(line: &str) -> string {
    let b = line.as_bytes().to_vec();
    let r = request(&b, 0);
    if !r.ok {
        return format!("broken {}", r.next);
    }
    let mut out = format!("{} {}", r.sql, r.next);
    for v in r.values.iter() {
        out.push_str(&format!(" {}", crate::value::show(v)));
    }
    out
}

#[test]
fn a_request_is_a_text_and_values_on_one_line() {
    assert_eq!((read("T8:SELECT ? I-1 N T2:a\n\nx"), read("T1:x")), ("SELECT ? 24 -1 NULL a\n".to_string(), "x 4".to_string()));
}

#[test]
fn a_request_not_in_the_form_is_broken_up_to_the_next_line() {
    assert_eq!((read("I1 T1:x\nT1:y\n"), read("T1:x  I1\nT1:y\n"), read("T1:x I1 \n"), read("\nT1:y\n"), read("T9:x\nT1:y\n")), ("broken 8".to_string(), "broken 9".to_string(), "broken 9".to_string(), "broken 1".to_string(), "broken 5".to_string()));
}

#[test]
fn serve_answers_each_request_and_a_broken_line_with_a_syntax_error() {
    let mut db = memory();
    let input = "T42:CREATE TABLE t (a INT PRIMARY KEY, b TEXT)\nT27:INSERT INTO t VALUES (?, ?) I1 T4:it's\nbroken\nT27:SELECT a, b, ? AS c FROM t; N\nT15:SELECT ? FROM t I1 I2\n";
    assert_eq!(serve(&mut db, input), "ok\ninserted 1\nerror: syntax\nrows 3 1\nT1:a T1:b T1:c\nI1 T4:it's N\nerror: parameter\n");
}
