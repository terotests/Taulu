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

// Indexes of CREATE INDEX
/// A table `n (a, b)` without keys, with the rows.
fn plain(rows: &[[i64; 2]]) -> Catalog {
    let mut c = Catalog::default();
    c.create_table("n", vec![column("a", false, false), column("b", false, false)]).unwrap();
    c.insert("n", rows.iter().map(|r| row(*r)).collect()).unwrap();
    c
}

/// The rows the index finds for the key, and those a scan finds, both sorted.
fn found(c: &Catalog, index: &str, key: &[i64]) -> (Vec<Row>, Vec<Row>) {
    let (table, ix) = c.index(index).unwrap();
    let t = c.table(table).unwrap();
    let place = t.indexes().iter().position(|i| i.name == index).unwrap();
    let key: Vec<Value> = key.iter().map(|k| Value::Int(*k)).collect();
    let mut by_index: Vec<Row> = t.find(place, &key).into_iter().map(|(_, r)| r.clone()).collect();
    let mut by_scan: Vec<Row> =
        t.rows().filter(|(_, r)| ix.columns.iter().zip(&key).all(|(c, k)| r[*c] == *k)).map(|(_, r)| r.clone()).collect();
    by_index.sort();
    by_scan.sort();
    (by_index, by_scan)
}

fn agrees(c: &Catalog, index: &str, keys: &[&[i64]]) -> bool {
    keys.iter().all(|k| {
        let (a, b) = found(c, index, k);
        a == b
    })
}

case!(an_index_finds_the_rows_of_a_key, { let mut c = plain(&[[1, 1], [2, 2], [1, 3]]); c.create_index("i", "n", vec![0], false, true).unwrap(); found(&c, "i", &[1]).0.len() }, 2);
case!(an_index_finds_nothing_for_a_missing_key, { let mut c = plain(&[[1, 1]]); c.create_index("i", "n", vec![0], false, true).unwrap(); found(&c, "i", &[5]).0.len() }, 0);
case!(an_index_has_no_key_with_null, { let mut c = plain(&[[0, 1], [0, 2]]); c.create_index("i", "n", vec![0], false, true).unwrap(); c.table("n").unwrap().find(0, &[Value::Null]).len() }, 0);
case!(a_multi_column_index_needs_every_column, { let mut c = plain(&[[1, 1], [1, 2], [2, 1]]); c.create_index("i", "n", vec![1, 0], false, true).unwrap(); found(&c, "i", &[1, 2]) }, (vec![row([2, 1])], vec![row([2, 1])]));
case!(an_index_finds_rows_through_a_lookup_only, { let mut c = plain(&(1..=100).map(|i| [i % 10 + 1, i]).collect::<Vec<_>>()); c.create_index("i", "n", vec![0], false, true).unwrap(); let t = c.table("n").unwrap(); let before = t.rows_read(); t.find(0, &[Value::Int(3)]); t.rows_read() - before }, 10);

#[test]
fn an_index_follows_inserts_updates_and_deletes() {
    let mut c = plain(&[[1, 1], [2, 2], [1, 3], [0, 4]]);
    c.create_index("i", "n", vec![0], false, true).unwrap();
    c.insert("n", vec![row([2, 5]), row([1, 6])]).unwrap();
    c.update("n", vec![(0, row([2, 1])), (3, row([1, 4]))]).unwrap();
    c.delete("n", &[1, 5]).unwrap();
    assert!(agrees(&c, "i", &[&[1], &[2], &[3]]));
}

#[test]
fn an_index_follows_many_changes_at_once() {
    let mut c = plain(&(0..400).map(|i| [i % 3 + 1, i]).collect::<Vec<_>>());
    c.create_index("i", "n", vec![0, 1], false, true).unwrap();
    c.create_index("j", "n", vec![0], false, true).unwrap();
    c.update("n", (0..300).map(|p| (p, row([p as i64 % 5 + 1, p as i64]))).collect()).unwrap();
    c.delete("n", &(100..350).collect::<Vec<_>>()).unwrap();
    c.insert("n", (0..50).map(|i| row([2, i])).collect()).unwrap();
    assert!(agrees(&c, "j", &[&[1], &[2], &[3], &[4], &[5]]) && agrees(&c, "i", &[&[2, 1], &[2, 10], &[3, 360]]));
}

#[test]
fn rollback_brings_the_index_back_to_its_rows() {
    let mut c = plain(&(0..100).map(|i| [i % 4 + 1, i]).collect::<Vec<_>>());
    c.create_index("i", "n", vec![0], false, true).unwrap();
    c.begin().unwrap();
    c.insert("n", (0..80).map(|i| row([1, i])).collect()).unwrap();
    c.update("n", vec![(0, row([9, 0]))]).unwrap();
    c.delete("n", &(0..60).collect::<Vec<_>>()).unwrap();
    c.rollback().unwrap();
    assert!(agrees(&c, "i", &[&[1], &[2], &[9]]) && found(&c, "i", &[1]).0.len() == 25);
}

#[test]
fn rollback_undoes_create_and_drop_index() {
    let mut c = plain(&[[1, 1]]);
    c.create_index("i", "n", vec![0], false, true).unwrap();
    c.begin().unwrap();
    c.drop_index("i").unwrap();
    c.insert("n", vec![row([1, 2])]).unwrap();
    c.create_index("j", "n", vec![1], false, true).unwrap();
    c.rollback().unwrap();
    assert_eq!((c.index("i").is_some(), c.index("j").is_some(), found(&c, "i", &[1]).0.len()), (true, false, 1));
}

#[test]
fn drop_table_drops_its_indexes_and_rollback_brings_them_back() {
    let mut c = plain(&[[1, 1]]);
    c.create_index("i", "n", vec![0], false, true).unwrap();
    c.begin().unwrap();
    c.drop_table("n").unwrap();
    let gone = (c.index("i").is_none(), c.is_taken("i"));
    c.rollback().unwrap();
    assert_eq!((gone, c.index("i").map(|(t, _)| t.to_string())), ((true, false), Some("n".to_string())));
}

case!(a_dropped_table_frees_the_names_of_its_indexes, { let mut c = plain(&[]); c.create_index("i", "n", vec![0], false, true).unwrap(); c.drop_table("n").unwrap(); c.create_table("i", Vec::new()) }, Ok(()));
case!(tables_views_and_indexes_share_names, { let mut c = plain(&[]); c.create_index("i", "n", vec![0], false, true).unwrap(); (c.create_table("i", Vec::new()), c.create_view("i", view()), c.create_index("n", "n", vec![0], false, true), c.create_index("i", "n", vec![1], false, true)) }, (Err(Error::Table), Err(Error::Table), Err(Error::Table), Err(Error::Table)));
case!(drop_index_needs_an_index, { let mut c = plain(&[]); c.create_view("v", view()).unwrap(); (c.drop_index("n"), c.drop_index("v"), c.drop_index("x")) }, (Err(Error::Table), Err(Error::Table), Err(Error::Table)));
case!(an_index_name_is_no_table_or_view, { let mut c = plain(&[]); c.create_index("i", "n", vec![0], false, true).unwrap(); (c.drop_table("i"), c.drop_view("i"), c.insert("i", Vec::new())) }, (Err(Error::Table), Err(Error::Table), Err(Error::Table)));
case!(an_index_of_a_view_is_table, { let mut c = plain(&[]); c.create_view("v", view()).unwrap(); c.create_index("i", "v", vec![0], false, true) }, Err(Error::Table));

// UNIQUE indexes
fn unique(rows: &[[i64; 2]]) -> Catalog {
    let mut c = plain(rows);
    c.create_index("u", "n", vec![0, 1], true, true).unwrap();
    c
}
case!(a_unique_index_on_duplicate_rows_fails, { let mut c = plain(&[[1, 2], [1, 2]]); (c.create_index("u", "n", vec![0, 1], true, true), c.index("u").is_none(), c.is_taken("u")) }, (BROKEN.map(|_| ()), true, false));
case!(a_unique_index_is_made_unchecked_when_told, { let mut c = plain(&[[1, 2], [1, 2]]); c.create_index("u", "n", vec![0, 1], true, false) }, Ok(()));
case!(a_unique_index_allows_rows_that_differ_in_one_column, unique(&[[1, 2]]).insert("n", vec![row([1, 3]), row([2, 2])]), Ok(2));
case!(a_unique_index_refuses_an_existing_key, unique(&[[1, 2]]).insert("n", vec![row([5, 5]), row([1, 2])]), BROKEN);
case!(a_unique_index_refuses_two_equal_new_keys, unique(&[]).insert("n", vec![row([1, 2]), row([1, 2])]), BROKEN);
case!(a_unique_index_allows_nulls_twice, unique(&[[1, 0]]).insert("n", vec![row([1, 0]), row([0, 0]), row([0, 0])]), Ok(3));
case!(a_unique_index_on_rows_with_null_is_made, { let mut c = plain(&[[1, 0], [1, 0]]); c.create_index("u", "n", vec![0, 1], true, true) }, Ok(()));
case!(a_unique_index_judges_an_update_on_the_finished_table, unique(&[[1, 1], [1, 2], [1, 3]]).update("n", vec![(0, row([1, 2])), (1, row([1, 3])), (2, row([1, 4]))]), Ok(3));
case!(a_unique_index_refuses_an_update_to_a_key_that_stays, unique(&[[1, 1], [1, 2]]).update("n", vec![(0, row([1, 2]))]), BROKEN);
case!(a_unique_index_refuses_an_update_to_two_equal_keys, unique(&[[1, 1], [1, 2]]).update("n", vec![(0, row([7, 7])), (1, row([7, 7]))]), BROKEN);
case!(a_unique_index_allows_an_update_that_keeps_the_key, unique(&[[1, 1]]).update("n", vec![(0, row([1, 1]))]), Ok(1));

#[test]
fn a_failed_update_leaves_the_unique_index_as_it_was() {
    let mut c = unique(&[[1, 1], [1, 2]]);
    assert_eq!(c.update("n", vec![(0, row([1, 2]))]), BROKEN);
    assert_eq!((found(&c, "u", &[1, 1]).0.len(), found(&c, "u", &[1, 2]).0.len()), (1, 1));
}

case!(apply_keeps_the_indexes, { let mut c = plain(&[[1, 1], [1, 2]]); c.create_index("i", "n", vec![0], false, true).unwrap(); c.apply("n", vec![row([1, 1])], vec![row([1, 5]), row([2, 6])]); (found(&c, "i", &[1]).0.len(), found(&c, "i", &[2]).0.len()) }, (2, 1));
