use ranger::prelude::*;
use std::rc::Rc;

use crate::ast::Statement;
use crate::binder::Binder;
use crate::ast::Action;
use crate::catalog::{Catalog, Column, ForeignKey, Policy};
use crate::journal;
use crate::journal::Reader;
use crate::parser::Parser;
use crate::plan::Access;
use crate::security;
use crate::sync::*;
use crate::value::{row, show, text, Ty, Value};
use crate::vfs;

fn column(name: &str, ty: Ty, not_null: bool, unique: bool) -> Column {
    Column { name: name.to_string(), ty: ty, not_null: not_null, unique: unique, default: Value::Null }
}

fn policy(c: &mut Catalog, src: &str) {
    if let Ok(Statement::CreatePolicy(p)) = Parser::new(src).statement() {
        let table = c.table(&p.table);
        c.create_policy(Policy { name: p.name, on: p.table, table: table, all: p.all, roles: p.roles, cond: p.cond });
        c.define(src);
    }
}

/// A server: t (id INT PRIMARY KEY, o TEXT NOT NULL), whose rows with the
/// user's name role r may change and those of 'pub' it may read, and n (a INT,
/// s TEXT) without key and policies. Users ann and bob have role r.
fn server() -> Catalog {
    let mut c = empty_catalog();
    c.create_role("r");
    c.define("CREATE ROLE r");
    for u in ["ann", "bob"].iter() {
        c.create_user(u, vec!["r".to_string()]);
        c.define(&format!("CREATE USER {} ROLE r", u));
    }
    c.create_table("t", vec![column("id", Ty::Int, true, true), column("o", Ty::Text, true, false)]);
    c.define("CREATE TABLE t");
    c.create_table("n", vec![column("a", Ty::Int, false, false), column("s", Ty::Text, false, false)]);
    c.define("CREATE TABLE n");
    policy(&mut c, "CREATE POLICY own ON t TO r USING (o = CURRENT_USER);");
    policy(&mut c, "CREATE POLICY pub ON t FOR SELECT TO r USING (o = 'pub');");
    let t = c.table("t");
    c.insert(t, &row(vec![Value::Int(1), text("ann")]));
    c.insert(t, &row(vec![Value::Int(2), text("bob")]));
    c.insert(t, &row(vec![Value::Int(3), text("pub")]));
    let n = c.table("n");
    c.insert(n, &row(vec![Value::Int(1), Value::Null]));
    c.insert(n, &row(vec![Value::Int(1), Value::Null]));
    c.end_statement(true);
    c
}

fn access(c: &Catalog, user: &str) -> Access {
    let mine = if user == security::OWNER { vec![] } else { security::mine(c, user) };
    if user == security::OWNER {
        return Access { user: user.to_string(), guards: vec![] };
    }
    Binder::of(Rc::new(Access { user: user.to_string(), guards: vec![] })).access(c, &mine)
}

/// Pending records of copy 1: each of `list` is the ops of a transaction.
fn pending(list: &Vec<&str>) -> string {
    let mut out = String::new();
    for i in 0..list.len() {
        let sql = format!("s{}", i + 1);
        out.push_str(&journal::record(&format!("W I1 I{}\nL T{}:{}\n{}", i + 1, sql.len(), sql, list[i])));
    }
    out
}

fn outcome(p: &Pushed) -> string {
    let mut out = format!("{}", p.accepted);
    for r in p.returned.iter() {
        out.push_str(&format!(" {}:{}:{}", r.n, r.reason, r.sql));
    }
    out
}

fn rows(c: &Catalog, name: &str) -> string {
    let t = &c.tables[c.table(name) as usize];
    let mut out: Vec<string> = Vec::new();
    for i in 0..t.rows.len() {
        if t.alive[i] {
            let mut line: Vec<string> = Vec::new();
            for v in t.rows[i].v.iter() {
                line.push(show(v));
            }
            out.push(line.join("|"));
        }
    }
    out.sort();
    out.join(" ")
}

/// What pushing these transactions as ann gives, and then the rows of t and n.
fn pushed(list: Vec<&str>) -> (string, string, string) {
    let mut c = server();
    let a = access(&c, "ann");
    let p = push(&mut c, &mut Ledger::new(), &a, &vec![], &pending(&list));
    (outcome(&p), rows(&c, "t"), rows(&c, "n"))
}

const T: &str = "1|ann 2|bob 3|pub";
const N: &str = "1|NULL 1|NULL";

fn same(reason: &str) -> (string, string, string) {
    (format!("0 1:{}:s1", reason), T.to_string(), N.to_string())
}

// ---- each outcome of an op

#[test]
fn an_accepted_transaction_changes_the_server() {
    assert_eq!(pushed(vec!["- t I1 T3:ann\n+ t I9 T3:ann\n- n I1 N\n"]), ("1".to_string(), "2|bob 3|pub 9|ann".to_string(), "1|NULL".to_string()));
}

#[test]
fn a_removed_row_that_is_not_there_is_a_conflict() {
    assert_eq!((pushed(vec!["- t I1 T3:bob\n"]), pushed(vec!["- n I5 N\n"])), (same("conflict"), same("conflict")));
}

#[test]
fn a_table_that_is_not_there_is_a_conflict() {
    assert_eq!((pushed(vec!["- x I1\n"]), pushed(vec!["+ x I1\n"]), pushed(vec!["+ taulu_pending I1 T1:x\n"])), (same("conflict"), same("conflict"), same("conflict")));
}

#[test]
fn other_columns_are_a_conflict() {
    assert_eq!((pushed(vec!["+ n I1\n"]), pushed(vec!["+ n T1:a T1:b\n"]), pushed(vec!["- n I1 I1\n"])), (same("conflict"), same("conflict"), same("conflict")));
}

#[test]
fn removing_a_row_that_may_not_be_changed_is_a_permission_error() {
    assert_eq!((pushed(vec!["- t I2 T3:bob\n"]), pushed(vec!["- t I3 T3:pub\n"])), (same("permission"), same("permission")));
}

#[test]
fn adding_a_row_outside_the_policies_is_a_permission_error_even_with_a_taken_key() {
    assert_eq!((pushed(vec!["+ t I9 T3:bob\n"]), pushed(vec!["+ t I1 T3:pub\n"])), (same("permission"), same("permission")));
}

#[test]
fn a_broken_constraint_is_a_constraint_error() {
    let mut c = server();
    let t = c.table("n");
    c.create_index("u", t, vec![1], true, true);
    c.end_statement(true);
    let a = access(&c, "admin");
    let p = push(&mut c, &mut Ledger::new(), &a, &vec![], &pending(&vec!["+ n I5 T1:x\n+ n I6 T1:x\n", "+ t I2 T3:ann\n", "+ t I7 N\n"]));
    assert_eq!(outcome(&p), "0 1:constraint:s1 2:constraint:s2 3:constraint:s3");
}

/// The server with n (a) referring to t's id and the CHECK `a < 100` on n,
/// after these transactions of ann are pushed.
fn pushed_with_keys(list: Vec<&str>) -> string {
    let mut c = server();
    let n = c.table("n");
    c.refer(n, vec![ForeignKey { cols: vec![0], parent: c.table("t"), key: 0, on_delete: Action::NoAction, on_update: Action::NoAction }]);
    if let Ok(Statement::CreatePolicy(p)) = Parser::new("CREATE POLICY x ON t TO r USING (a < 100);").statement() {
        c.tables[n as usize].checks.push(p.cond);
    }
    let checks = Binder::new().all_checks(&c);
    let a = access(&c, "ann");
    let p = push(&mut c, &mut Ledger::new(), &a, &checks, &pending(&list));
    outcome(&p)
}

#[test]
fn a_row_that_breaks_a_check_is_a_constraint_error() {
    assert_eq!(pushed_with_keys(vec!["+ n I1 T1:x\n", "+ n I200 N\n"]), "1 2:constraint:s2");
}

#[test]
fn a_broken_foreign_key_is_a_constraint_error() {
    assert_eq!(pushed_with_keys(vec!["+ n I9 T1:x\n", "- t I1 T3:ann\n"]), "0 1:constraint:s1 2:constraint:s2");
}

#[test]
fn a_foreign_key_is_judged_at_the_end_of_the_transaction() {
    assert_eq!(pushed_with_keys(vec!["+ n I9 N\n+ t I9 T3:ann\n", "- n I1 N\n- n I1 N\n- t I1 T3:ann\n"]), "2");
}

#[test]
fn constraints_are_judged_on_the_rows_at_that_op() {
    assert_eq!(pushed(vec!["+ t I1 T3:ann\n- t I1 T3:ann\n", "- t I1 T3:ann\n+ t I1 T3:ann\n"]).0, "1 1:constraint:s1");
}

#[test]
fn a_rejected_transaction_changes_nothing_and_the_next_one_finds_every_row() {
    let got = pushed(vec!["- n I1 N\n+ n I7 N\n- n I1 N\n- n I7 N\n+ n I8 N\n- n I9 N\n", "- n I1 N\n- n I1 N\n+ n I2 N\n", "- n I7 N\n", "- n I2 N\n"]);
    assert_eq!(got, ("2 1:conflict:s1 3:conflict:s3".to_string(), T.to_string(), "".to_string()));
}

#[test]
fn a_later_transaction_sees_what_an_earlier_one_did() {
    assert_eq!(pushed(vec!["+ t I9 T3:ann\n", "- t I9 T3:ann\n+ t I8 T3:ann\n"]).0, "2");
}

#[test]
fn many_transactions_on_a_large_table_without_a_key_are_quick() {
    let mut c = server();
    let n = c.table("n");
    for i in 0..20000 {
        c.insert(n, &row(vec![Value::Int(i), text("x")]));
    }
    c.end_statement(true);
    let mut list: Vec<string> = Vec::new();
    for i in 0..3000 {
        list.push(format!("- n I{} T1:x\n+ n I{} T1:y\n{}", i, i, if i % 2 == 0 { "- n I1 T1:z\n" } else { "" }));
    }
    let a = access(&c, "ann");
    let p = push(&mut c, &mut Ledger::new(), &a, &vec![], &pending(&list.iter().map(|s| s.as_str()).collect()));
    assert_eq!((p.accepted, p.returned.len()), (1500, 1500));
}

// ---- the records of the server

#[test]
fn the_server_writes_one_record_for_each_transaction() {
    let mut c = server();
    let a = access(&c, "ann");
    let p = push(&mut c, &mut Ledger::new(), &a, &vec![], &pending(&vec!["- t I1 T3:ann\n", "+ t I9 T3:bob\n"]));
    assert_eq!(p.records, format!("{}{}", journal::record("W I1 I1\n- t I1 T3:ann\n"), journal::record("W I1 I2\nE T10:permission\n")));
}

fn note_all(l: &mut Ledger, c: &mut Catalog, records: &str) {
    let mut r = Reader::new(records, 0);
    while let Some(ops) = r.next() {
        for op in ops.iter() {
            l.note(c, op, 0, r.end);
        }
    }
}

#[test]
fn a_push_repeated_with_the_old_copy_changes_nothing() {
    let mut c = server();
    let a = access(&c, "ann");
    let list = pending(&vec!["- t I1 T3:ann\n", "- t I1 T3:ann\n", "+ t I1 T3:ann\n"]);
    let first = push(&mut c, &mut Ledger::new(), &a, &vec![], &list);
    // a server that has read its file again
    let mut l = Ledger::new();
    note_all(&mut l, &mut c, &first.records);
    let again = push(&mut c, &mut l, &a, &vec![], &list);
    assert_eq!((outcome(&again), again.records, rows(&c, "t")), (outcome(&first), "".to_string(), T.to_string()));
}

#[test]
fn the_last_outcome_of_a_transaction_counts() {
    let mut l = Ledger::new();
    let mut c = server();
    note_all(&mut l, &mut c, &format!("{}{}", journal::record("W I1 I1\nE T8:conflict\n"), journal::record("W I1 I1\n")));
    assert_eq!((l.outcome(1, 1), l.outcome(1, 2), l.outcome(2, 1)), (Some("".to_string()), None, None));
}

// ---- snapshots

#[test]
fn a_snapshot_has_the_schema_the_own_user_and_the_rows_to_be_read() {
    let c = server();
    let got = snapshot(&c, &access(&c, "ann"), 1, 4, &vec![Returned { n: 2, reason: "conflict".to_string(), sql: "x".to_string() }]);
    let schema = ["CREATE ROLE r", "CREATE USER ann ROLE r", "CREATE TABLE t", "CREATE TABLE n", "CREATE POLICY own ON t TO r USING (o = CURRENT_USER);", "CREATE POLICY pub ON t FOR SELECT TO r USING (o = 'pub');"];
    let mut want = "B I1 T3:ann I4\nX I2 T8:conflict T1:x\n".to_string();
    for s in schema.iter() {
        want.push_str(&journal::schema_op(s));
    }
    want.push_str("+ t I1 T3:ann\n+ t I3 T3:pub\n+ n I1 N\n+ n I1 N\n");
    assert_eq!(got, want);
}

fn snapshot_rows(user: &str) -> string {
    let c = server();
    let all = snapshot(&c, &access(&c, user), 1, 0, &vec![]);
    all.split('\n').filter(|l| l.starts_with("+ t")).map(|l| l.to_string()).collect::<Vec<string>>().join(",")
}

#[test]
fn snapshots_differ_by_the_policies_of_their_users() {
    assert_eq!((snapshot_rows("bob"), snapshot_rows("nobody"), snapshot_rows("admin")), ("+ t I2 T3:bob,+ t I3 T3:pub".to_string(), "".to_string(), "+ t I1 T3:ann,+ t I2 T3:bob,+ t I3 T3:pub".to_string()));
}

// ---- the copy

#[test]
fn an_empty_catalog_has_the_two_system_tables() {
    let c = empty_catalog();
    assert_eq!((rows(&c, "taulu_pending"), rows(&c, "taulu_rejected"), c.own_table("taulu_pending")), ("".to_string(), "".to_string(), -1));
}

#[test]
fn a_ledger_reads_a_copy_and_fills_its_tables() {
    let mut c = empty_catalog();
    let mut l = Ledger::new();
    let first = journal::record("B I3 T3:ann I7\nX I2 T8:conflict T1:x\n");
    note_all(&mut l, &mut c, &format!("{}{}", first, journal::record("W I3 I8\nL T1:y\n")));
    assert_eq!((l.copy, l.user.as_str(), l.seq, l.from), (3, "ann", 8, first.len() as int));
    assert_eq!((rows(&c, "taulu_pending"), rows(&c, "taulu_rejected")), ("1|y".to_string(), "2|conflict|x".to_string()));
}

#[test]
fn a_pending_record_has_the_copy_the_next_seq_and_the_sql() {
    let mut c = empty_catalog();
    let mut l = Ledger::new();
    note_all(&mut l, &mut c, &journal::record("B I3 T3:ann I7\n"));
    let rec = l.pending_record("DELETE", "- t I1\n");
    l.committed(&mut c, "DELETE");
    assert_eq!((rec, l.seq, rows(&c, "taulu_pending")), ("W I3 I8\nL T6:DELETE\n- t I1\n".to_string(), 8, "1|DELETE".to_string()));
}

// ---- SYNC

#[test]
fn the_first_sync_registers_a_copy_and_gives_a_snapshot() {
    let mut c = server();
    let mut l = Ledger::new();
    l.copies.push("bob".to_string());
    let a = access(&c, "ann");
    match exchange(&Ledger::new(), "", &mut c, &mut l, &a, &vec![]) {
        Ok(x) => assert_eq!((x.records, x.snapshot.contains("\nB I2 T3:ann I0\n"), x.accepted, x.rejected), (journal::record("C I2 T3:ann\n"), true, 0, 0)),
        Err(e) => panic!("{}", e),
    }
}

#[test]
fn a_copy_that_the_server_did_not_register_is_a_storage_error() {
    let mut own = Ledger::new();
    own.copy = 1;
    own.user = "ann".to_string();
    let mut c = server();
    let a = access(&c, "ann");
    let mut other = Ledger::new();
    other.copies.push("bob".to_string());
    assert_eq!((exchange(&own, "", &mut c, &mut Ledger::new(), &a, &vec![]).err(), exchange(&own, "", &mut c, &mut other, &a, &vec![]).err()), (Some("storage".to_string()), Some("storage".to_string())));
}

#[test]
fn a_sync_is_written_to_the_server_and_to_the_copy() {
    let s = vfs::open(&crate::vfs_test::scratch("sync-server"));
    let c = vfs::open(&crate::vfs_test::scratch("sync-copy"));
    vfs::append(&s, "ab");
    let x = Exchange { records: "cd".to_string(), snapshot: "xyz".to_string(), accepted: 0, rejected: 0 };
    assert_eq!((deliver(&x, &s, 2, &c, 0), vfs::read(&s, 0), vfs::read(&c, 0)), (3, "abcd".to_string(), "xyz".to_string()));
}

// ---- compact files

#[test]
fn a_compact_server_file_has_the_copies_and_then_the_outcomes_by_copy_and_seq() {
    let mut l = Ledger::new();
    let mut c = server();
    note_all(&mut l, &mut c, &format!("{}{}{}{}{}{}", journal::record("C I1 T3:ann\n"), journal::record("C I2 T3:bob\n"), journal::record("W I2 I1\n"), journal::record("W I1 I2\nE T8:conflict\n"), journal::record("W I1 I1\n"), journal::record("W I1 I2\nE T10:permission\n")));
    assert_eq!(l.compact_ops(), "C I1 T3:ann\nC I2 T3:bob\nO I1 I1 T0:\nO I1 I2 T10:permission\nO I2 I1 T0:\n");
}

#[test]
fn an_outcome_read_from_a_compact_file_is_remembered() {
    let mut l = Ledger::new();
    let mut c = server();
    note_all(&mut l, &mut c, &journal::record("C I1 T3:ann\nO I1 I1 T0:\nO I1 I2 T8:conflict\n"));
    assert_eq!((l.outcome(1, 1), l.outcome(1, 2), l.outcome(1, 3), l.compact_ops()), (Some("".to_string()), Some("conflict".to_string()), None, "C I1 T3:ann\nO I1 I1 T0:\nO I1 I2 T8:conflict\n".to_string()));
}

#[test]
fn an_outcome_changes_no_rows() {
    let mut l = Ledger::new();
    let mut c = server();
    let before = rows(&c, "t");
    note_all(&mut l, &mut c, &journal::record("O I1 I1 T0:\n"));
    assert_eq!(rows(&c, "t"), before);
}

#[test]
fn a_push_after_a_compact_file_gives_the_same_answer_and_changes_nothing() {
    let mut c = server();
    let a = access(&c, "ann");
    let list = pending(&vec!["- t I1 T3:ann\n", "- t I1 T3:ann\n", "+ t I1 T3:ann\n"]);
    let mut first_ledger = Ledger::new();
    let first = push(&mut c, &mut first_ledger, &a, &vec![], &list);
    // a server that has read its compact file
    let mut l = Ledger::new();
    let mut other = server();
    note_all(&mut l, &mut other, &journal::record(&first_ledger.compact_ops()));
    let again = push(&mut c, &mut l, &a, &vec![], &list);
    assert_eq!((outcome(&again), again.records, rows(&c, "t")), (outcome(&first), "".to_string(), T.to_string()));
}

#[test]
fn a_snapshot_notes_where_its_record_starts_and_ends() {
    let mut l = Ledger::new();
    let mut c = empty_catalog();
    let op = &Reader::new(&journal::record("B I1 T3:ann I4\n"), 0).next().unwrap()[0];
    l.note(&mut c, op, 30, 60);
    assert_eq!((l.copy, l.seq, l.at, l.from), (1, 4, 30, 60));
}
