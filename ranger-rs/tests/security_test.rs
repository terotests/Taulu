use ranger::prelude::*;
use std::rc::Rc;

use crate::ast::Statement;
use crate::binder::Binder;
use crate::catalog::{Catalog, Column, Policy};
use crate::evaluate::Ctx;
use crate::parser::Parser;
use crate::plan::Access;
use crate::security::*;
use crate::value::{row, text, Row, Ty, Value};

fn statement(src: &str) -> Statement {
    match Parser::new(src).statement() {
        Ok(s) => s,
        Err(e) => panic!("{}", e),
    }
}

fn column(name: &str, ty: Ty) -> Column {
    Column { name: name.to_string(), ty: ty, not_null: false, unique: false, default: Value::Null }
}

/// t (o TEXT, v INT) with the policies of `policies`, and u (a INT) without;
/// roles r and s; user ann with role r, bob with both, joe with none.
fn catalog(policies: &str) -> Catalog {
    let mut c = Catalog::new();
    c.create_table("t", vec![column("o", Ty::Text), column("v", Ty::Int)]);
    c.create_table("u", vec![column("a", Ty::Int)]);
    c.create_system_table("sys", vec![column("a", Ty::Int)]);
    c.create_role("r");
    c.create_role("s");
    c.create_user("ann", vec!["r".to_string()]);
    c.create_user("bob", vec!["r".to_string(), "s".to_string()]);
    c.create_user("joe", vec![]);
    let mut parser = Parser::new(policies);
    while !parser.at_end() {
        if let Ok(Statement::CreatePolicy(p)) = parser.statement() {
            c.create_policy(Policy { name: p.name, on: p.table, table: 0, all: p.all, roles: p.roles, cond: p.cond });
        }
    }
    c
}

const OWN: &str = "CREATE POLICY own ON t TO r USING (o = CURRENT_USER);";
const BIG: &str = "CREATE POLICY big ON t FOR SELECT TO s USING (v > 50);";

fn access(c: &Catalog, user: &str) -> Access {
    let of = Rc::new(Access { user: user.to_string(), guards: vec![] });
    Binder::of(of).access(c, &mine(c, user))
}

fn tuple(o: &str, v: int) -> Row {
    row(vec![text(o), Value::Int(v)])
}

/// May the user read, and change, a row of `t`?
fn may(policies: &str, user: &str, r: &Row) -> (bool, bool) {
    let c = catalog(policies);
    let a = access(&c, user);
    let mut ctx = Ctx::new(0, 0, 0);
    (may_read(&mut ctx, &c, &a, 0, r), may_change(&mut ctx, &c, &a, 0, r))
}

/// `ok` or the error.
fn kind(r: Result<bool, string>) -> string {
    match r {
        Ok(_) => "ok".to_string(),
        Err(e) => e,
    }
}

// ---- statements

const OWNERS: [&str; 11] = [
    "CREATE TABLE x (a INT);",
    "DROP TABLE x;",
    "CREATE VIEW x AS SELECT 1;",
    "DROP VIEW x;",
    "CREATE INDEX x ON t (v);",
    "DROP INDEX x;",
    "CREATE ROLE x;",
    "CREATE USER x;",
    "CREATE POLICY x ON t TO r USING (1);",
    "DROP POLICY x ON t;",
    "SET USER x;",
];

#[test]
fn the_owner_may_run_every_statement() {
    for s in OWNERS.iter() {
        assert_eq!(kind(permit(&statement(s), OWNER, false)), "ok", "{}", s);
    }
}

#[test]
fn another_user_may_not_create_drop_or_set_the_user() {
    for s in OWNERS.iter() {
        assert_eq!(kind(permit(&statement(s), "ann", false)), "permission", "{}", s);
    }
}

#[test]
fn in_a_local_copy_not_even_the_owner_may() {
    for s in OWNERS.iter() {
        assert_eq!(kind(permit(&statement(s), OWNER, true)), "permission", "{}", s);
    }
}

#[test]
fn everybody_may_query_change_rows_use_transactions_and_sync() {
    for s in ["SELECT 1;", "INSERT INTO t VALUES (1);", "UPDATE t SET v = 1;", "DELETE FROM t;", "BEGIN;", "COMMIT;", "ROLLBACK;", "SYNC 'x';"].iter() {
        assert_eq!(kind(permit(&statement(s), "ann", true)), "ok", "{}", s);
    }
}

// ---- CREATE and DROP

#[test]
fn a_role_that_exists_or_admin_cannot_be_created() {
    let c = catalog("");
    assert_eq!((kind(check_role(&c, "r")), kind(check_role(&c, "admin")), kind(check_role(&c, "ann"))), ("table".to_string(), "table".to_string(), "ok".to_string()));
}

fn user(src: &str) -> string {
    match statement(src) {
        Statement::CreateUser(u) => kind(check_user(&catalog(""), &u)),
        _ => "other".to_string(),
    }
}

#[test]
fn a_user_that_exists_or_admin_cannot_be_created() {
    assert_eq!((user("CREATE USER ann;"), user("CREATE USER admin;"), user("CREATE USER r;")), ("table".to_string(), "table".to_string(), "ok".to_string()));
}

#[test]
fn a_user_needs_roles_that_exist() {
    assert_eq!((user("CREATE USER x ROLE r, s;"), user("CREATE USER x ROLE r, nope;")), ("ok".to_string(), "table".to_string()));
}

fn policy(src: &str) -> string {
    match statement(src) {
        Statement::CreatePolicy(p) => kind(check_policy(&catalog(OWN), &p)),
        Statement::DropPolicy(p) => kind(check_drop_policy(&catalog(OWN), &p)),
        _ => "other".to_string(),
    }
}

#[test]
fn a_policy_name_is_free_once_per_table() {
    assert_eq!((policy("CREATE POLICY own ON t TO r USING (1);"), policy("CREATE POLICY own ON u TO r USING (1);")), ("table".to_string(), "ok".to_string()));
}

#[test]
fn a_policy_needs_a_table_and_roles_that_exist() {
    assert_eq!((policy("CREATE POLICY p ON nope TO r USING (1);"), policy("CREATE POLICY p ON sys TO r USING (1);"), policy("CREATE POLICY p ON t TO r, nope USING (1);")), ("table".to_string(), "table".to_string(), "table".to_string()));
}

#[test]
fn only_a_policy_that_exists_can_be_dropped() {
    assert_eq!((policy("DROP POLICY own ON t;"), policy("DROP POLICY own ON u;"), policy("DROP POLICY p ON t;")), ("ok".to_string(), "table".to_string(), "table".to_string()));
}

// ---- rows

#[test]
fn a_user_has_the_policies_of_its_roles() {
    let c = catalog(&format!("{}{}", OWN, BIG));
    assert_eq!((mine(&c, "ann"), mine(&c, "bob"), mine(&c, "joe"), mine(&c, "nobody")), (vec![0], vec![0, 1], vec![], vec![]));
}

#[test]
fn a_dropped_policy_is_nobodys() {
    let mut c = catalog(OWN);
    c.drop_policy("t", "own");
    assert_eq!(mine(&c, "ann").len(), 0);
}

#[test]
fn a_table_without_policies_is_open_to_everybody() {
    assert_eq!(may("", "nobody", &tuple("x", 1)), (true, true));
}

#[test]
fn a_for_all_policy_allows_reading_and_changing_its_rows() {
    assert_eq!((may(OWN, "ann", &tuple("ann", 1)), may(OWN, "ann", &tuple("bob", 1))), ((true, true), (false, false)));
}

#[test]
fn a_for_select_policy_allows_only_reading() {
    assert_eq!(may(BIG, "bob", &tuple("x", 99)), (true, false));
}

#[test]
fn one_policy_that_holds_is_enough() {
    let both = format!("{}{}", OWN, BIG);
    assert_eq!((may(&both, "bob", &tuple("bob", 1)), may(&both, "bob", &tuple("x", 99)), may(&both, "bob", &tuple("x", 1))), ((true, true), (true, false), (false, false)));
}

#[test]
fn a_user_without_a_policy_sees_no_row() {
    assert_eq!((may(OWN, "joe", &tuple("joe", 1)), may(OWN, "nobody", &tuple("nobody", 1))), ((false, false), (false, false)));
}

#[test]
fn a_condition_that_is_null_does_not_hold() {
    assert_eq!(may(OWN, "ann", &row(vec![Value::Null, Value::Int(1)])), (false, false));
}

#[test]
fn a_new_row_outside_the_checks_is_a_permission_error() {
    let c = catalog(OWN);
    let check = crate::plan::guard_conditions(&access(&c, "ann"), 0, true);
    let mut ctx = Ctx::new(0, 0, 0);
    let good = kind(check_new(&mut ctx, &c, &check, &vec![tuple("ann", 1)]));
    let bad = kind(check_new(&mut ctx, &c, &check, &vec![tuple("ann", 1), tuple("bob", 1)]));
    assert_eq!((good, bad), ("ok".to_string(), "permission".to_string()));
}

#[test]
fn a_new_row_whose_check_overflows_is_an_overflow() {
    let c = catalog("CREATE POLICY wide ON t TO r USING (v * 4611686018427387904 > 0);");
    let check = crate::plan::guard_conditions(&access(&c, "ann"), 0, true);
    let mut ctx = Ctx::new(0, 0, 0);
    assert_eq!(kind(check_new(&mut ctx, &c, &check, &vec![tuple("ann", 2)])), "overflow");
}
