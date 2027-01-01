use super::*;

fn column(name: &str, not_null: bool, unique: bool) -> Column {
    Column { name: name.to_string(), ty: Type::Int, not_null, unique, default: Value::Null }
}

fn row(values: [i64; 2]) -> Row {
    // 0 stands for NULL.
    values.iter().map(|v| if *v == 0 { Value::Null } else { Value::Int(*v) }).collect()
}

/// A table `t` with a key and a UNIQUE column.
fn catalog(rows: &[[i64; 2]]) -> Catalog {
    let mut c = Catalog::default();
    c.create_table("t", vec![column("id", true, true), column("u", false, true)]).unwrap();
    c.insert("t", rows.iter().map(|r| row(*r)).collect()).unwrap();
    c
}

fn rows(c: &Catalog) -> Vec<Row> {
    c.table("t").unwrap().rows().map(|(_, r)| r.clone()).collect()
}

fn view() -> View {
    let mut parser = crate::parser::Parser::new("SELECT 1");
    let Some(Ok(crate::ast::Statement::Query(q))) = parser.next_statement() else { panic!("no query") };
    View { columns: None, query: Rc::new(q) }
}

fn place(c: &Catalog, column: usize, key: i64) -> Option<u32> {
    c.table("t").unwrap().lookup(column, &Value::Int(key)).map(|(p, _)| p)
}

const BROKEN: Result<usize, Error> = Err(Error::Constraint);

case!(insert_gives_the_number_of_rows, catalog(&[]).insert("t", vec![row([1, 1]), row([2, 2])]), Ok(2));
case!(null_breaks_not_null, catalog(&[]).insert("t", vec![row([0, 1])]), BROKEN);
case!(a_key_that_exists_breaks_unique, catalog(&[[1, 5]]).insert("t", vec![row([1, 6])]), BROKEN);
case!(two_equal_new_keys_break_unique, catalog(&[]).insert("t", vec![row([1, 5]), row([2, 5])]), BROKEN);
case!(unique_allows_any_number_of_nulls, catalog(&[[1, 0]]).insert("t", vec![row([2, 0]), row([3, 0])]), Ok(2));
case!(lookup_finds_the_place_of_a_key, place(&catalog(&[[7, 1], [8, 2]]), 0, 8), Some(1));
case!(lookup_of_a_missing_key, place(&catalog(&[[7, 1]]), 0, 9), None);

#[test]
fn a_failed_insert_adds_no_row() {
    let mut c = catalog(&[[1, 1]]);
    assert_eq!(c.insert("t", vec![row([2, 2]), row([1, 3])]), BROKEN);
    assert_eq!((rows(&c), place(&c, 0, 2)), (vec![row([1, 1])], None));
}

#[test]
fn unique_is_judged_on_the_finished_table() {
    let mut c = catalog(&[[1, 0], [2, 0]]);
    assert_eq!(c.update("t", vec![(0, row([2, 0])), (1, row([3, 0]))]), Ok(2));
    assert_eq!((place(&c, 0, 1), place(&c, 0, 2), place(&c, 0, 3)), (None, Some(0), Some(1)));
}

#[test]
fn two_rows_may_swap_their_keys() {
    let mut c = catalog(&[[1, 0], [2, 0]]);
    assert_eq!(c.update("t", vec![(0, row([2, 0])), (1, row([1, 0]))]), Ok(2));
    assert_eq!((place(&c, 0, 1), place(&c, 0, 2)), (Some(1), Some(0)));
}

#[test]
fn an_update_to_a_key_that_stays_fails_and_changes_nothing() {
    let mut c = catalog(&[[1, 0], [2, 0], [3, 0]]);
    assert_eq!(c.update("t", vec![(0, row([3, 0])), (1, row([5, 0]))]), BROKEN);
    assert_eq!(rows(&c), [row([1, 0]), row([2, 0]), row([3, 0])]);
}

#[test]
fn an_update_to_the_key_of_a_changed_row_that_keeps_it_fails() {
    let mut c = catalog(&[[1, 1], [2, 2]]);
    assert_eq!(c.update("t", vec![(0, row([2, 1])), (1, row([2, 5]))]), BROKEN);
}

#[test]
fn an_update_to_two_equal_keys_fails() {
    let mut c = catalog(&[[1, 0], [2, 0]]);
    assert_eq!(c.update("t", vec![(0, row([9, 0])), (1, row([9, 0]))]), BROKEN);
}

#[test]
fn an_update_to_null_breaks_not_null() {
    assert_eq!(catalog(&[[1, 0]]).update("t", vec![(0, row([0, 0]))]), BROKEN);
}

#[test]
fn delete_removes_rows_and_their_keys() {
    let mut c = catalog(&[[1, 1], [2, 2]]);
    assert_eq!(c.delete("t", &[0]), Ok(1));
    assert_eq!((rows(&c), c.insert("t", vec![row([1, 1])])), (vec![row([2, 2])], Ok(1)));
}

#[test]
fn keys_are_found_after_most_rows_are_deleted() {
    let mut c = catalog(&(1..=200).map(|i| [i, i]).collect::<Vec<_>>());
    c.delete("t", &(0..150).collect::<Vec<_>>()).unwrap();
    assert_eq!((rows(&c).len(), place(&c, 0, 151).is_some(), place(&c, 0, 1)), (50, true, None));
}

#[test]
fn rollback_undoes_insert_update_and_delete() {
    let before = [[1, 1], [2, 2], [3, 3]];
    let mut c = catalog(&before);
    c.begin().unwrap();
    c.insert("t", vec![row([4, 4])]).unwrap();
    c.update("t", vec![(0, row([2, 2])), (1, row([1, 1])), (3, row([5, 5]))]).unwrap();
    c.delete("t", &[1, 2]).unwrap();
    c.insert("t", vec![row([1, 3])]).unwrap();
    c.rollback().unwrap();
    assert_eq!(rows(&c), before.map(row));
    assert_eq!([1, 2, 3, 4, 5].map(|k| place(&c, 0, k)), [Some(0), Some(1), Some(2), None, None]);
}

#[test]
fn rollback_undoes_create_and_drop() {
    let mut c = catalog(&[[1, 1]]);
    c.create_view("v", view()).unwrap();
    c.begin().unwrap();
    c.drop_table("t").unwrap();
    c.drop_view("v").unwrap();
    c.create_view("t", view()).unwrap();
    c.create_table("n", Vec::new()).unwrap();
    c.rollback().unwrap();
    assert_eq!((rows(&c).len(), c.relation("v").is_some(), c.relation("n").is_some()), (1, true, false));
}

#[test]
fn commit_keeps_the_changes() {
    let mut c = catalog(&[[1, 1]]);
    c.begin().unwrap();
    c.delete("t", &[0]).unwrap();
    c.commit().unwrap();
    assert_eq!((rows(&c).len(), c.rollback()), (0, Err(Error::Transaction)));
}

#[test]
fn transactions_do_not_nest() {
    let mut c = Catalog::default();
    assert_eq!((c.begin(), c.begin(), c.commit()), (Ok(()), Err(Error::Transaction), Ok(())));
}

case!(commit_needs_a_transaction, Catalog::default().commit(), Err(Error::Transaction));
case!(rollback_needs_a_transaction, Catalog::default().rollback(), Err(Error::Transaction));
case!(a_table_name_can_be_used_once, catalog(&[]).create_table("t", Vec::new()), Err(Error::Table));
case!(a_view_cannot_have_the_name_of_a_table, catalog(&[]).create_view("t", view()), Err(Error::Table));
case!(dropping_an_unknown_table_fails, catalog(&[]).drop_table("x"), Err(Error::Table));
case!(drop_view_needs_a_view, catalog(&[]).drop_view("t"), Err(Error::Table));

#[test]
fn a_view_is_no_table() {
    let mut c = Catalog::default();
    c.create_view("v", view()).unwrap();
    assert_eq!((c.drop_table("v"), c.insert("v", Vec::new())), (Err(Error::Table), Err(Error::Table)));
}

// Applying what another process committed
case!(apply_removes_one_equal_row_for_each, { let mut c = catalog(&[[1, 0], [2, 5], [3, 0]]); c.apply("t", vec![row([2, 5]), row([3, 0])], vec![]); rows(&c) }, vec![row([1, 0])]);
case!(apply_adds_rows_without_checking_constraints, { let mut c = catalog(&[[1, 1]]); c.apply("t", vec![], vec![row([1, 1])]); rows(&c).len() }, 2);
case!(apply_keeps_the_key_indexes, { let mut c = catalog(&[[1, 5]]); c.apply("t", vec![row([1, 5])], vec![row([1, 6])]); (place(&c, 0, 1).is_some(), place(&c, 1, 5), place(&c, 1, 6).is_some()) }, (true, None, true));
case!(apply_finds_rows_without_a_key, {
    let mut c = Catalog::default();
    c.create_table("n", vec![column("a", false, false), column("b", false, false)]).unwrap();
    c.insert("n", vec![row([1, 0]), row([1, 0]), row([2, 0])]).unwrap();
    c.apply("n", vec![row([1, 0])], vec![]);
    c.table("n").unwrap().rows().count()
}, 2);
case!(apply_to_an_unknown_table_does_nothing, { let mut c = catalog(&[]); c.apply("x", vec![row([1, 1])], vec![]); rows(&c).len() }, 0);
case!(in_transaction_between_begin_and_commit, { let mut c = catalog(&[]); let before = c.in_transaction(); c.begin().unwrap(); let inside = c.in_transaction(); c.commit().unwrap(); (before, inside, c.in_transaction()) }, (false, true, false));
