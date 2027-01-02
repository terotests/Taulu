use ranger::prelude::*;
use std::rc::Rc;

use crate::ast::{Query, Statement};
use crate::ast::Action;
use crate::catalog::*;
use crate::parser::Parser;
use crate::value::{row, show, text, KeyTable, Row, Ty, Value};
use crate::value;

fn column(name: &str, ty: Ty, not_null: bool, unique: bool) -> Column {
    Column { name: name.to_string(), ty: ty, not_null: not_null, unique: unique, default: Value::Null }
}

/// Table 0 is t (id INT PRIMARY KEY, name TEXT UNIQUE, n INT).
fn with_table() -> Catalog {
    let mut c = Catalog::new();
    c.create_table("t", vec![column("id", Ty::Int, true, true), column("name", Ty::Text, false, true), column("n", Ty::Int, false, false)]);
    c.end_statement(true);
    c
}

fn entry(id: int, name: &str) -> Row {
    row(vec![Value::Int(id), if name == "" { Value::Null } else { text(name) }, Value::Int(0)])
}

fn filled(ids: int) -> Catalog {
    let mut c = with_table();
    for i in 0..ids {
        c.insert(0, &entry(i, &format!("n{}", i)));
    }
    c.end_statement(true);
    c
}

/// The ids of the rows of table 0, in the order of their slots.
fn ids(c: &Catalog) -> string {
    let t = &c.tables[0];
    let mut out: Vec<string> = Vec::new();
    for i in 0..t.rows.len() {
        if t.alive[i] {
            out.push(show(&t.rows[i].v[0]));
        }
    }
    out.join(",")
}

fn query() -> Rc<Query> {
    match Parser::new("SELECT 1;").statement() {
        Ok(Statement::Select(q)) => Rc::new(*q),
        _ => panic!("no query"),
    }
}

// ---- names

#[test]
fn an_unknown_name_is_no_table() {
    assert_eq!(Catalog::new().table("t"), -1);
}

#[test]
fn a_table_is_found_by_name_and_is_no_view() {
    let c = with_table();
    assert_eq!((c.table("t"), c.view("t"), c.exists("t")), (0, -1, true));
}

#[test]
fn a_view_is_found_by_name_and_is_no_table() {
    let mut c = Catalog::new();
    c.create_view("v", vec![], query());
    assert_eq!((c.view("v"), c.table("v"), c.exists("v")), (0, -1, true));
}

#[test]
fn a_dropped_name_is_free_again() {
    let mut c = with_table();
    c.drop_name("t");
    assert!(!c.exists("t"));
}

#[test]
fn columns_are_found_by_name() {
    let c = with_table();
    assert_eq!((c.tables[0].column("n"), c.tables[0].column("x")), (2, -1));
}

#[test]
fn only_unique_columns_have_a_key_index() {
    let c = with_table();
    assert_eq!((c.tables[0].key_on(0), c.tables[0].key_on(1), c.tables[0].key_on(2)), (0, 1, -1));
}

// ---- constraints

#[test]
fn a_row_that_fits_is_stored() {
    let mut c = with_table();
    assert_eq!((c.insert(0, &entry(1, "a")), ids(&c)), (true, "1".to_string()));
}

#[test]
fn null_in_a_not_null_column_is_refused() {
    let mut c = with_table();
    assert!(!c.insert(0, &row(vec![Value::Null, Value::Null, Value::Null])));
}

#[test]
fn a_value_twice_in_a_unique_column_is_refused() {
    let mut c = filled(2);
    assert_eq!((c.insert(0, &entry(1, "x")), c.insert(0, &entry(5, "n1"))), (false, false));
}

#[test]
fn a_unique_column_takes_any_number_of_nulls() {
    let mut c = with_table();
    c.insert(0, &entry(1, ""));
    assert!(c.insert(0, &entry(2, "")));
}

#[test]
fn a_deleted_key_can_be_used_again() {
    let mut c = filled(3);
    c.delete(0, 1);
    assert!(c.insert(0, &entry(1, "n1")));
}

#[test]
fn keys_may_change_places_in_one_update() {
    let mut c = filled(2);
    let ok = c.update(0, &vec![0, 1], &vec![entry(1, "n1"), entry(0, "n0")]);
    assert_eq!((ok, ids(&c)), (true, "1,0".to_string()));
}

#[test]
fn an_update_that_leaves_a_key_twice_is_refused() {
    let mut c = filled(3);
    assert!(!c.update(0, &vec![0, 1], &vec![entry(1, "a"), entry(2, "b")]));
}

#[test]
fn an_update_to_null_in_a_not_null_column_is_refused() {
    let mut c = filled(1);
    assert!(!c.update(0, &vec![0], &vec![row(vec![Value::Null, Value::Null, Value::Null])]));
}

// ---- finding rows by key

#[test]
fn a_row_is_found_by_its_key() {
    let c = filled(500);
    assert_eq!((c.tables[0].find(0, &Value::Int(321)), c.tables[0].find(1, &text("n77"))), (321, 77));
}

#[test]
fn a_missing_key_and_null_find_nothing() {
    let c = filled(5);
    assert_eq!((c.tables[0].find(0, &Value::Int(5)), c.tables[0].find(1, &Value::Null)), (-1, -1));
}

#[test]
fn a_deleted_row_is_not_found() {
    let mut c = filled(5);
    c.delete(0, 2);
    assert_eq!(c.tables[0].find(0, &Value::Int(2)), -1);
}

#[test]
fn an_updated_row_is_found_by_its_new_key_only() {
    let mut c = filled(3);
    c.update(0, &vec![1], &vec![entry(9, "n1")]);
    assert_eq!((c.tables[0].find(0, &Value::Int(9)), c.tables[0].find(0, &Value::Int(1))), (1, -1));
}

#[test]
fn keys_find_their_rows_after_the_empty_slots_are_gone() {
    let mut c = filled(10);
    for i in 0..8 {
        c.delete(0, i);
    }
    c.end_statement(true);
    let slot = c.tables[0].find(0, &Value::Int(9));
    assert_eq!((c.tables[0].rows.len(), slot), (2, 1));
}

// ---- failed statements

#[test]
fn a_failed_statement_takes_back_its_rows() {
    let mut c = filled(1);
    c.begin_statement();
    c.insert(0, &entry(7, "x"));
    c.delete(0, 0);
    c.end_statement(false);
    assert_eq!((ids(&c), c.tables[0].find(0, &Value::Int(7))), ("0".to_string(), -1));
}

#[test]
fn a_failed_update_gives_every_key_back() {
    let mut c = filled(3);
    c.begin_statement();
    let ok = c.update(0, &vec![0, 1], &vec![entry(1, "a"), entry(2, "b")]);
    c.end_statement(ok);
    let t = &c.tables[0];
    assert_eq!((ids(&c), t.find(0, &Value::Int(0)), t.find(0, &Value::Int(1)), t.find(0, &Value::Int(2))), ("0,1,2".to_string(), 0, 1, 2));
}

#[test]
fn a_failed_statement_keeps_the_transaction_and_what_came_before() {
    let mut c = filled(1);
    c.begin();
    c.begin_statement();
    c.insert(0, &entry(1, "a"));
    c.end_statement(true);
    c.begin_statement();
    c.insert(0, &entry(2, "b"));
    c.end_statement(false);
    assert_eq!((ids(&c), c.begin()), ("0,1".to_string(), false));
}

// ---- transactions

#[test]
fn rollback_takes_back_inserts_updates_and_deletes() {
    let mut c = filled(3);
    c.begin();
    c.insert(0, &entry(8, "x"));
    c.update(0, &vec![0], &vec![entry(5, "y")]);
    c.delete(0, 1);
    c.rollback();
    assert_eq!(ids(&c), "0,1,2");
}

#[test]
fn rollback_takes_back_a_created_table() {
    let mut c = Catalog::new();
    c.begin();
    c.create_table("t", vec![]);
    c.rollback();
    assert!(!c.exists("t"));
}

#[test]
fn rollback_brings_back_a_dropped_table_with_its_rows() {
    let mut c = filled(2);
    c.begin();
    c.drop_name("t");
    c.create_table("t", vec![]);
    c.rollback();
    assert_eq!((c.table("t"), ids(&c)), (0, "0,1".to_string()));
}

#[test]
fn rollback_undoes_creating_and_dropping_views() {
    let mut c = Catalog::new();
    c.create_view("v", vec![], query());
    c.end_statement(true);
    c.begin();
    c.drop_name("v");
    c.create_view("w", vec![], query());
    c.rollback();
    assert_eq!((c.exists("v"), c.exists("w")), (true, false));
}

#[test]
fn commit_keeps_the_changes() {
    let mut c = filled(1);
    c.begin();
    c.insert(0, &entry(4, "x"));
    c.commit();
    assert_eq!((ids(&c), c.rollback()), ("0,4".to_string(), false));
}

#[test]
fn transactions_do_not_nest() {
    let mut c = Catalog::new();
    assert_eq!((c.begin(), c.begin()), (true, false));
}

#[test]
fn commit_and_rollback_need_a_transaction() {
    let mut c = Catalog::new();
    assert_eq!((c.commit(), c.rollback()), (false, false));
}

// ---- rows read from the database file

#[test]
fn a_loaded_row_is_found_by_its_key() {
    let mut c = with_table();
    c.load(0, &entry(7, "x"));
    assert_eq!(c.tables[0].find(0, &Value::Int(7)), 0);
}

#[test]
fn a_loaded_row_is_not_taken_back_by_rollback() {
    let mut c = with_table();
    c.begin();
    c.load(0, &entry(7, "x"));
    c.rollback();
    assert_eq!(ids(&c), "7");
}

#[test]
fn an_unloaded_row_is_gone_and_tidy_drops_its_slot() {
    let mut c = filled(3);
    c.unload(0, 0);
    c.unload(0, 1);
    c.tidy(0);
    assert_eq!((ids(&c), c.tables[0].rows.len(), c.tables[0].find(0, &Value::Int(0))), ("2".to_string(), 1, -1));
}

// ---- what a statement changed

#[test]
fn changes_of_an_insert_are_the_added_rows() {
    let mut c = filled(1);
    c.begin_statement();
    c.insert(0, &entry(5, "e"));
    let ch = c.changes();
    assert_eq!((ch.removed.len(), show(&ch.added[0].v[0])), (0, "5".to_string()));
}

#[test]
fn changes_of_a_delete_are_the_removed_rows() {
    let mut c = filled(2);
    c.begin_statement();
    c.delete(0, 1);
    let ch = c.changes();
    assert_eq!((show(&ch.removed[0].v[0]), ch.added.len()), ("1".to_string(), 0));
}

#[test]
fn changes_of_an_update_are_the_old_and_the_new_rows() {
    let mut c = filled(2);
    c.begin_statement();
    c.update(0, &vec![0, 1], &vec![entry(10, "a"), entry(11, "b")]);
    let ch = c.changes();
    assert_eq!((show(&ch.removed[1].v[0]), show(&ch.added[1].v[0])), ("1".to_string(), "11".to_string()));
}

#[test]
fn changes_are_only_those_of_the_running_statement() {
    let mut c = filled(0);
    c.begin();
    c.begin_statement();
    c.insert(0, &entry(1, "a"));
    c.end_statement(true);
    c.begin_statement();
    c.insert(0, &entry(2, "b"));
    assert_eq!(c.changes().added.len(), 1);
}

#[test]
fn in_transaction_is_true_between_begin_and_commit() {
    let mut c = with_table();
    c.begin();
    let during = c.in_transaction();
    c.commit();
    assert_eq!((during, c.in_transaction()), (true, false));
}

// ---- indexes

/// t as in `filled`, with n = id % 3, and the index `ix` on n (key 2).
fn indexed(ids: int) -> Catalog {
    let mut c = with_table();
    for i in 0..ids {
        c.insert(0, &row(vec![Value::Int(i), text(&format!("n{}", i)), Value::Int(i % 3)]));
    }
    c.create_index("ix", 0, vec![2], false, true);
    c.end_statement(true);
    c
}

/// The ids of the rows that key index `key` finds for `vals`, sorted.
fn found(c: &Catalog, key: int, vals: Vec<Value>) -> string {
    let t = &c.tables[0];
    let mut out: Vec<int> = Vec::new();
    for slot in t.lookup(key, &vals, -1) {
        if let Value::Int(id) = &t.rows[slot as usize].v[0] {
            out.push(*id);
        }
    }
    out.sort();
    let mut s: Vec<string> = Vec::new();
    for id in out.iter() {
        s.push(format!("{}", id));
    }
    s.join(",")
}

/// The ids of the live rows whose n is `n`, sorted, read from every slot.
fn scanned(c: &Catalog, n: int) -> string {
    let t = &c.tables[0];
    let mut out: Vec<int> = Vec::new();
    for i in 0..t.rows.len() {
        if t.alive[i] && value::compare(&t.rows[i].v[2], &Value::Int(n)) == 0 {
            if let Value::Int(id) = &t.rows[i].v[0] {
                out.push(*id);
            }
        }
    }
    out.sort();
    let mut s: Vec<string> = Vec::new();
    for id in out.iter() {
        s.push(format!("{}", id));
    }
    s.join(",")
}

/// For n = 0, 1, 2: what the index finds and what a scan finds.
fn both(c: &Catalog) -> (string, string) {
    let key = c.tables[0].key_by_id(c.index("ix"));
    let mut a: Vec<string> = Vec::new();
    let mut b: Vec<string> = Vec::new();
    for n in 0..3 {
        a.push(found(c, key, vec![Value::Int(n)]));
        b.push(scanned(c, n));
    }
    (a.join(" "), b.join(" "))
}

#[test]
fn an_index_is_found_by_name_and_is_no_table_or_view() {
    let c = indexed(3);
    assert_eq!((c.index("ix"), c.table("ix"), c.view("ix"), c.exists("ix"), c.index("t")), (0, -1, -1, true, -1));
}

#[test]
fn an_index_finds_the_rows_that_existed_when_it_was_made() {
    let c = indexed(9);
    assert_eq!(both(&c).0, "0,3,6 1,4,7 2,5,8");
}

#[test]
fn an_index_finds_the_same_rows_as_a_scan_after_inserts() {
    let mut c = indexed(4);
    c.insert(0, &row(vec![Value::Int(10), text("x"), Value::Int(1)]));
    c.insert(0, &row(vec![Value::Int(11), text("y"), Value::Null]));
    let (a, b) = both(&c);
    assert_eq!(a, b);
}

#[test]
fn an_index_finds_the_same_rows_as_a_scan_after_updates() {
    let mut c = indexed(6);
    c.update(0, &vec![0, 4], &vec![row(vec![Value::Int(0), text("n0"), Value::Int(2)]), row(vec![Value::Int(4), text("n4"), Value::Null])]);
    c.end_statement(true);
    let (a, b) = both(&c);
    assert_eq!((a.clone(), a), (b, "3 1 0,2,5".to_string()));
}

#[test]
fn an_index_finds_the_same_rows_as_a_scan_after_deletes_and_compacting() {
    let mut c = indexed(12);
    for slot in 0..9 {
        c.delete(0, slot);
    }
    c.end_statement(true);
    let (a, b) = both(&c);
    assert_eq!((c.tables[0].rows.len(), a.clone(), a), (3, b, "9 10 11".to_string()));
}

#[test]
fn an_index_finds_the_same_rows_as_a_scan_after_rollback() {
    let mut c = indexed(6);
    c.begin();
    c.insert(0, &row(vec![Value::Int(20), text("z"), Value::Int(0)]));
    c.delete(0, 1);
    c.update(0, &vec![2], &vec![row(vec![Value::Int(2), text("n2"), Value::Int(0)])]);
    c.rollback();
    let (a, b) = both(&c);
    assert_eq!((a.clone(), a), (b, "0,3 1,4 2,5".to_string()));
}

#[test]
fn a_null_in_the_key_finds_nothing() {
    let mut c = indexed(3);
    c.insert(0, &row(vec![Value::Int(7), text("q"), Value::Null]));
    let key = c.tables[0].key_by_id(0);
    assert_eq!(found(&c, key, vec![Value::Null]), "");
}

#[test]
fn an_index_with_many_columns_needs_all_of_them_equal() {
    let mut c = indexed(9);
    c.create_index("two", 0, vec![2, 0], false, true);
    let key = c.tables[0].key_by_id(1);
    assert_eq!((found(&c, key, vec![Value::Int(1), Value::Int(4)]), found(&c, key, vec![Value::Int(1), Value::Int(5)])), ("4".to_string(), "".to_string()));
}

#[test]
fn a_unique_index_refuses_a_second_row_with_the_same_key() {
    let mut c = indexed(3);
    c.create_index("u", 0, vec![2], true, true);
    assert_eq!((c.insert(0, &row(vec![Value::Int(5), text("a"), Value::Int(1)])), c.insert(0, &row(vec![Value::Int(6), text("b"), Value::Int(3)]))), (false, true));
}

#[test]
fn a_unique_index_over_two_columns_judges_them_together() {
    let mut c = indexed(3);
    c.create_index("u", 0, vec![2, 1], true, true);
    assert_eq!((c.insert(0, &row(vec![Value::Int(5), text("a"), Value::Int(1)])), c.insert(0, &row(vec![Value::Int(6), text("n1"), Value::Int(1)]))), (true, false));
}

#[test]
fn a_unique_index_takes_any_number_of_rows_with_null_in_the_key() {
    let mut c = with_table();
    c.create_index("u", 0, vec![2, 0], true, true);
    let a = c.insert(0, &row(vec![Value::Int(1), Value::Null, Value::Null]));
    let b = c.insert(0, &row(vec![Value::Int(2), Value::Null, Value::Null]));
    assert_eq!((a, b, c.insert(0, &row(vec![Value::Int(3), Value::Null, Value::Int(1)]))), (true, true, true));
}

#[test]
fn a_unique_index_judges_an_update_on_the_finished_table() {
    let mut c = indexed(3);
    c.create_index("u", 0, vec![2], true, true);
    let rows = vec![row(vec![Value::Int(0), text("n0"), Value::Int(1)]), row(vec![Value::Int(1), text("n1"), Value::Int(2)]), row(vec![Value::Int(2), text("n2"), Value::Int(0)])];
    assert!(c.update(0, &vec![0, 1, 2], &rows));
}

#[test]
fn a_unique_index_on_rows_that_break_it_is_not_made() {
    let mut c = indexed(6);
    let keys = c.tables[0].keys.len();
    assert_eq!((c.create_index("u", 0, vec![2], true, true), c.exists("u"), c.tables[0].keys.len()), (false, false, keys));
}

#[test]
fn a_unique_index_read_from_a_file_is_not_checked() {
    let mut c = indexed(6);
    assert_eq!((c.create_index("u", 0, vec![2], true, false), c.index("u")), (true, 1));
}

#[test]
fn dropping_a_table_drops_its_indexes_and_frees_their_names() {
    let mut c = indexed(3);
    c.drop_name("t");
    c.end_statement(true);
    assert_eq!((c.exists("ix"), c.index("ix")), (false, -1));
}

#[test]
fn rollback_brings_back_the_indexes_of_a_dropped_table() {
    let mut c = indexed(6);
    c.begin();
    c.drop_name("t");
    c.create_table("ix", vec![]);
    c.rollback();
    let (a, b) = both(&c);
    assert_eq!((c.index("ix"), a), (0, b));
}

#[test]
fn rollback_takes_back_a_created_index() {
    let mut c = indexed(3);
    c.begin();
    c.create_index("j", 0, vec![2], false, true);
    c.rollback();
    let key = c.tables[0].key_by_id(1);
    assert_eq!((c.exists("j"), c.tables[0].keys[key as usize].live), (false, false));
}

#[test]
fn rollback_brings_back_a_dropped_index_with_the_rows_of_that_time() {
    let mut c = indexed(6);
    c.begin();
    c.drop_index("ix");
    c.insert(0, &row(vec![Value::Int(30), text("z"), Value::Int(0)]));
    c.delete(0, 0);
    c.rollback();
    let (a, b) = both(&c);
    assert_eq!((a.clone(), a), (b, "0,3 1,4 2,5".to_string()));
}

#[test]
fn a_dropped_index_is_not_kept_up_to_date() {
    let mut c = indexed(3);
    c.drop_index("ix");
    c.end_statement(true);
    c.insert(0, &row(vec![Value::Int(9), text("z"), Value::Int(0)]));
    assert_eq!((c.exists("ix"), found(&c, 2, vec![Value::Int(0)])), (false, "".to_string()));
}

#[test]
fn a_dropped_index_name_may_be_made_again_and_rollback_gives_the_old_one() {
    let mut c = indexed(6);
    c.begin();
    c.drop_index("ix");
    c.create_index("ix", 0, vec![1], false, true);
    c.rollback();
    let (a, b) = both(&c);
    assert_eq!((c.index("ix"), a), (0, b));
}

// ---- system tables, roles, users, policies and definitions

fn policy(name: &str, on: &str, table: int) -> Policy {
    Policy { name: name.to_string(), on: on.to_string(), table: table, all: true, roles: vec!["r".to_string()], cond: Rc::new(crate::ast::lit(Value::Int(1))) }
}

#[test]
fn a_system_table_is_read_but_is_not_ones_own() {
    let mut c = with_table();
    c.create_system_table("sys", vec![column("n", Ty::Int, false, false)]);
    assert_eq!((c.table("sys"), c.own_table("sys"), c.own_table("t"), c.exists("sys")), (1, -1, 0, true));
}

#[test]
fn roles_and_users_have_names_apart_from_tables_and_each_other() {
    let mut c = with_table();
    c.create_role("t");
    c.create_user("t", vec!["t".to_string()]);
    assert_eq!((c.table("t"), c.role("t"), c.user("t"), c.role("u"), c.user("u")), (0, 0, 0, -1, -1));
}

#[test]
fn a_policy_is_known_by_its_table_and_name() {
    let mut c = with_table();
    c.create_policy(policy("p", "t", 0));
    assert_eq!((c.policy("t", "p"), c.policy("u", "p"), c.is_policy(0)), (0, -1, true));
}

#[test]
fn a_dropped_policy_is_gone_and_its_name_is_free() {
    let mut c = with_table();
    c.create_policy(policy("p", "t", 0));
    c.drop_policy("t", "p");
    let gone = c.policy("t", "p");
    c.create_policy(policy("p", "t", 0));
    assert_eq!((gone, c.is_policy(0), c.is_policy(1)), (-1, false, true));
}

#[test]
fn dropping_a_table_drops_its_policies_and_rollback_brings_them_back() {
    let mut c = with_table();
    c.create_policy(policy("p", "t", 0));
    c.end_statement(true);
    c.begin();
    c.drop_name("t");
    let gone = c.policy("t", "p");
    c.rollback();
    assert_eq!((gone, c.policy("t", "p"), c.table("t")), (-1, 0, 0));
}

#[test]
fn rollback_undoes_roles_users_and_policies() {
    let mut c = with_table();
    c.begin();
    c.create_role("r");
    c.create_user("u", vec![]);
    c.create_policy(policy("p", "t", 0));
    c.rollback();
    assert_eq!((c.role("r"), c.user("u"), c.policy("t", "p")), (-1, -1, -1));
}

#[test]
fn every_change_of_names_counts_in_schema() {
    let mut c = with_table();
    let a = c.schema;
    c.begin();
    c.create_role("r");
    let b = c.schema;
    c.rollback();
    assert!(a < b && b < c.schema);
}

#[test]
fn definitions_are_what_exists_in_the_order_of_creation_with_one_user() {
    let mut c = Catalog::new();
    c.create_role("r");
    c.define("ROLE r");
    c.create_table("t", vec![column("a", Ty::Int, false, false)]);
    c.define("TABLE t");
    c.create_user("u", vec![]);
    c.define("USER u");
    c.create_user("w", vec![]);
    c.define("USER w");
    c.create_table("x", vec![]);
    c.define("TABLE x");
    c.create_policy(policy("p", "t", 0));
    c.define("POLICY p");
    c.drop_name("x");
    assert_eq!((c.definitions("u").join(","), c.table_names().join(",")), ("ROLE r,TABLE t,USER u,POLICY p".to_string(), "t".to_string()));
}

#[test]
fn every_definition_has_every_user_in_the_order_of_creation() {
    let mut c = Catalog::new();
    c.create_user("u", vec![]);
    c.define("USER u");
    c.create_table("x", vec![]);
    c.define("TABLE x");
    c.create_user("w", vec![]);
    c.define("USER w");
    c.drop_name("x");
    assert_eq!(c.every_definition().join(","), "USER u,USER w");
}

#[test]
fn a_table_made_again_has_only_its_new_definition() {
    let mut c = Catalog::new();
    c.create_table("t", vec![]);
    c.define("old");
    c.drop_name("t");
    c.create_table("t", vec![]);
    c.define("new");
    assert_eq!(c.definitions("u").join(","), "new");
}

// ---- foreign keys

/// Table 0 is t as in `with_table` with the ids 0, 1 and 2; table 1 is
/// k (id INT, up INT), whose up refers to t's id, with the rows (10, 0), (11, 0)
/// and (12, NULL).
fn parent_and_child() -> Catalog {
    let mut c = filled(3);
    c.create_table("k", vec![column("id", Ty::Int, false, false), column("up", Ty::Int, false, false)]);
    c.refer(1, vec![ForeignKey { cols: vec![1], parent: 0, key: 0, on_delete: Action::NoAction, on_update: Action::NoAction }]);
    c.insert(1, &row(vec![Value::Int(10), Value::Int(0)]));
    c.insert(1, &row(vec![Value::Int(11), Value::Int(0)]));
    c.insert(1, &row(vec![Value::Int(12), Value::Null]));
    c.end_statement(true);
    c.begin_statement();
    c
}

fn keys(list: Vec<int>) -> KeyTable {
    let mut out = KeyTable::new();
    for n in list.iter() {
        out.add(&row(vec![Value::Int(*n)]));
    }
    out
}

#[test]
fn a_unique_key_is_found_by_its_columns_in_any_order() {
    let mut c = with_table();
    c.create_index("i", 0, vec![2, 0], true, true);
    let t = &c.tables[0];
    assert_eq!((t.unique_on(&vec![0]), t.unique_on(&vec![0, 2]), t.unique_on(&vec![2])), (0, 2, -1));
}

#[test]
fn a_foreign_key_without_an_index_gets_one() {
    let c = parent_and_child();
    let t = &c.tables[1];
    assert_eq!((t.index_on(&vec![1]), t.keys[0].unique), (0, false));
}

#[test]
fn a_parent_is_referenced_while_its_child_exists() {
    let mut c = parent_and_child();
    let before = (c.referenced(0), c.referenced(1));
    c.drop_name("k");
    assert_eq!((before, c.referenced(0)), ((true, false), false));
}

#[test]
fn a_table_that_refers_only_to_itself_is_not_referenced() {
    let mut c = with_table();
    c.refer(0, vec![ForeignKey { cols: vec![2], parent: 0, key: 0, on_delete: Action::NoAction, on_update: Action::NoAction }]);
    assert_eq!((c.children(0).len(), c.referenced(0)), (1, false));
}

#[test]
fn a_unique_index_that_a_foreign_key_uses_is_in_use() {
    let mut c = with_table();
    c.create_index("i", 0, vec![2], true, true);
    c.create_index("j", 0, vec![1, 2], true, true);
    c.create_table("k", vec![column("x", Ty::Int, false, false)]);
    c.refer(1, vec![ForeignKey { cols: vec![0], parent: 0, key: 2, on_delete: Action::NoAction, on_update: Action::NoAction }]);
    assert_eq!((c.index_in_use(0), c.index_in_use(1)), (true, false));
}

#[test]
fn a_child_key_with_null_needs_no_parent() {
    let c = parent_and_child();
    assert_eq!((c.parent_has(1, 0, &row(vec![Value::Int(2)])), c.parent_has(1, 0, &row(vec![Value::Int(7)])), c.parent_has(1, 0, &row(vec![Value::Null]))), (true, false, true));
}

#[test]
fn the_rows_that_refer_to_keys_are_found() {
    let c = parent_and_child();
    let mut both = c.referring(1, 0, &keys(vec![0, 1]));
    both.sort();
    assert_eq!((both, c.referring(1, 0, &keys(vec![2]))), (vec![0, 1], vec![]));
}

#[test]
fn the_rows_that_refer_to_keys_are_found_without_an_index_too() {
    let mut c = parent_and_child();
    c.tables[1].keys[0].live = false;
    assert_eq!(c.referring(1, 0, &keys(vec![0])), vec![0, 1]);
}

#[test]
fn keys_hold_when_every_child_has_its_parent() {
    let mut c = parent_and_child();
    c.insert(1, &row(vec![Value::Int(13), Value::Int(2)]));
    c.delete(0, 1);
    assert_eq!(c.keys_hold(c.statement_start()), true);
}

#[test]
fn a_child_without_its_parent_breaks_the_key() {
    let mut c = parent_and_child();
    c.insert(1, &row(vec![Value::Int(13), Value::Int(9)]));
    assert_eq!(c.keys_hold(c.statement_start()), false);
}

#[test]
fn a_removed_parent_with_a_child_left_breaks_the_key() {
    let mut c = parent_and_child();
    c.delete(0, 0);
    assert_eq!(c.keys_hold(c.statement_start()), false);
}

#[test]
fn a_parent_key_that_another_row_takes_over_keeps_its_children() {
    let mut c = parent_and_child();
    c.update(0, &vec![0, 1], &vec![entry(1, "n0"), entry(0, "n1")]);
    assert_eq!(c.keys_hold(c.statement_start()), true);
}

#[test]
fn touched_has_each_changed_slot_once_with_its_first_and_last_row() {
    let mut c = parent_and_child();
    c.update(0, &vec![0], &vec![entry(5, "a")]);
    c.update(0, &vec![0], &vec![entry(6, "b")]);
    c.delete(1, 2);
    let t = c.touched(c.statement_start());
    let got: Vec<string> = vec![format!("{} {} {} {} {}", t.len(), show(&t[0].old.v[0]), show(&t[0].new.v[0]), t[0].alive, t[1].alive)];
    assert_eq!(got[0], "2 0 6 true false");
}

#[test]
fn changes_name_the_table_of_each_row() {
    let mut c = parent_and_child();
    c.delete(1, 0);
    c.insert(0, &entry(7, "x"));
    let ch = c.changes();
    assert_eq!((ch.removed_from.clone(), ch.added_to.clone()), (vec![1], vec![0]));
}
