use ranger::prelude::*;
use std::rc::Rc;

use crate::ast::{Query, Statement};
use crate::catalog::*;
use crate::parser::Parser;
use crate::value::{row, show, text, Row, Ty, Value};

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
