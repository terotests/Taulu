use super::*;
use crate::exec::tests::{catalog, set_in};
use crate::engine::run_with;
use crate::journal::payload;

const DATA: &str = "
    CREATE ROLE r; CREATE ROLE boss; CREATE USER ann ROLE r; CREATE USER bo ROLE boss;
    CREATE TABLE t (id INT PRIMARY KEY, own TEXT NOT NULL, n INT); CREATE UNIQUE INDEX tn ON t (n);
    CREATE TABLE free (a INT, b TEXT); CREATE VIEW v AS SELECT id FROM t;
    CREATE POLICY mine ON t TO r USING (own = CURRENT_USER);
    CREATE POLICY low ON t FOR SELECT TO r USING (id < 10);
    CREATE POLICY every ON t TO boss USING (1);
    INSERT INTO t VALUES (1, 'bo', 1), (2, 'ann', 2), (20, 'bo', 20), (30, 'ann', 30);
    INSERT INTO free VALUES (1, 'x'), (1, 'x'), (NULL, NULL);";

fn server() -> Server {
    Server { catalog: catalog(DATA), copies: Copies { users: vec!["ann".to_string()], ..Copies::default() } }
}

fn int(i: i64) -> Value {
    Value::Int(i)
}

fn text(s: &str) -> Value {
    Value::text(s)
}

fn t(id: i64, own: &str, n: i64) -> Row {
    vec![int(id), text(own), int(n)].into()
}

fn add(table: &str, row: Row) -> Op {
    Op::Add(table.to_string(), row)
}

fn remove(table: &str, row: Row) -> Op {
    Op::Remove(table.to_string(), row)
}

/// The record of a pending transaction of copy 1.
fn pending(seq: i64, changes: &[Op]) -> Vec<u8> {
    record(&[&[Op::Push(1, seq), Op::Statements("sql".to_string())], changes].concat())
}

/// What becomes of a transaction of `ann` with the changes.
fn tried(changes: &[Op]) -> String {
    let (outcomes, _) = server().push("ann", &pending(1, changes)).unwrap();
    outcomes[0].clone().unwrap_or("accepted".to_string())
}

// Trying a `-`
case!(a_row_that_is_there_is_removed, tried(&[remove("t", t(2, "ann", 2))]), "accepted");
case!(a_row_that_changed_is_a_conflict, tried(&[remove("t", t(2, "ann", 3))]), "conflict");
case!(a_row_that_is_gone_is_a_conflict, tried(&[remove("t", t(7, "ann", 7))]), "conflict");
case!(a_row_of_another_user_is_permission, tried(&[remove("t", t(1, "bo", 1))]), "permission");
case!(a_hidden_row_is_permission, tried(&[remove("t", t(20, "bo", 20))]), "permission");
case!(removing_from_no_table_is_a_conflict, tried(&[remove("nope", t(1, "bo", 1))]), "conflict");
case!(removing_from_a_view_is_a_conflict, tried(&[remove("v", vec![int(1)].into())]), "conflict");
case!(removing_another_shape_is_a_conflict, (tried(&[remove("free", vec![int(1)].into())]), tried(&[remove("free", vec![text("1"), text("x")].into())])), ("conflict".to_string(), "conflict".to_string()));
case!(equal_rows_go_one_by_one, {
    let x = remove("free", vec![int(1), text("x")].into());
    (tried(&[x.clone(), x.clone()]), tried(&[x.clone(), x.clone(), x]))
}, ("accepted".to_string(), "conflict".to_string()));
case!(nulls_equal_nulls, tried(&[remove("free", vec![Value::Null, Value::Null].into())]), "accepted");

// Trying a `+`
case!(a_row_of_the_user_is_added, tried(&[add("t", t(3, "ann", 3))]), "accepted");
case!(adding_to_no_table_is_a_conflict, tried(&[add("nope", t(3, "ann", 3))]), "conflict");
case!(adding_another_shape_is_a_conflict, (tried(&[add("t", vec![int(3)].into())]), tried(&[add("t", vec![text("3"), text("ann"), int(3)].into())])), ("conflict".to_string(), "conflict".to_string()));
case!(adding_a_row_of_another_user_is_permission, tried(&[add("t", t(3, "bo", 3))]), "permission");
case!(permission_comes_before_constraint, tried(&[add("t", t(1, "bo", 3))]), "permission");
case!(a_key_that_exists_is_a_constraint, tried(&[add("t", t(20, "ann", 3))]), "constraint");
case!(a_unique_index_is_a_constraint, tried(&[add("t", t(3, "ann", 20))]), "constraint");
case!(a_null_is_a_constraint, tried(&[add("t", vec![Value::Null, text("ann"), int(3)].into())]), "constraint");
case!(constraints_hold_at_each_op, (tried(&[remove("t", t(2, "ann", 2)), add("t", t(2, "ann", 5))]), tried(&[add("t", t(2, "ann", 5)), remove("t", t(2, "ann", 2))])), ("accepted".to_string(), "constraint".to_string()));

// Transactions
#[test]
fn a_rejected_transaction_changes_nothing() {
    let mut s = server();
    let before = set_in(&s.catalog, "SELECT * FROM t");
    let changes = [remove("t", t(2, "ann", 2)), add("t", t(3, "ann", 3)), add("t", t(3, "ann", 4))];
    let (outcomes, written) = s.push("ann", &pending(1, &changes)).unwrap();
    s.catalog.set_user("admin");
    assert_eq!(outcomes, [Some("constraint".to_string())]);
    assert_eq!(written, record(&[Op::Push(1, 1), Op::Reject("constraint".to_string())]));
    s.catalog.set_user("ann");
    assert_eq!(set_in(&s.catalog, "SELECT COUNT(*) FROM t"), "3");
    s.catalog.set_user("admin");
    assert_eq!(set_in(&s.catalog, "SELECT * FROM t"), before);
}

case!(an_accepted_transaction_is_written_without_its_statements, {
    let change = add("t", t(3, "ann", 3));
    server().push("ann", &pending(1, &[change.clone()])).unwrap().1 == record(&[Op::Push(1, 1), change])
}, true);
case!(transactions_see_the_ones_before, {
    let (a, b) = (t(2, "ann", 2), t(2, "ann", 5));
    let list = [pending(1, &[remove("t", a.clone()), add("t", b.clone())]), pending(2, &[remove("t", b)]), pending(3, &[remove("t", a)])];
    server().push("ann", &list.concat()).unwrap().0
}, vec![None, None, Some("conflict".to_string())]);
case!(a_push_repeated_changes_nothing, {
    let mut s = server();
    let list = [pending(1, &[add("t", t(3, "ann", 3))]), pending(2, &[add("t", t(1, "ann", 9))])].concat();
    let (first, _) = s.push("ann", &list).unwrap();
    let (again, written) = s.push("ann", &list).unwrap();
    (first == again, written, set_in(&s.catalog, "SELECT COUNT(*) FROM t"))
}, (true, Vec::new(), "4".to_string()));
case!(records_that_are_no_transactions_are_storage, server().push("ann", &record(&[add("t", t(3, "ann", 3))])), Err(Error::Storage));
case!(a_copy_gets_the_next_id, { let mut s = server(); let (id, written) = s.register("bo"); (id, written == record(&[Op::Register(2, "bo".to_string())]), s.knows(2, "bo"), s.knows(2, "ann"), s.knows(0, "ann"), s.knows(3, "bo")) }, (2, true, true, false, false, false));

// Snapshots
/// The keys of `t` in the snapshot of a user, and how many users it defines.
fn seen(user: &str) -> (Vec<String>, usize) {
    let ops = server().snapshot(user);
    let keys = ops.iter().filter_map(|op| match op {
        Op::Add(table, row) if table == "t" => Some(row[0].to_string()),
        _ => None,
    });
    (keys.collect(), ops.iter().filter(|op| matches!(op, Op::Sql(_))).count())
}

case!(a_snapshot_has_the_rows_of_any_policy, seen("ann").0, ["1", "2", "30"]);
case!(a_snapshot_of_another_role, seen("bo").0, ["1", "2", "20", "30"]);
case!(a_snapshot_of_admin_has_everything, seen("admin").0.len(), 4);
case!(a_snapshot_without_roles_has_no_guarded_rows, seen("zoe").0.len(), 0);
// All but the users: 2 roles, 2 tables, an index, a view and 3 policies.
case!(a_snapshot_defines_only_its_own_user, (seen("ann").1, seen("zoe").1), (10, 9));
case!(definitions_come_as_written_before_the_rows, {
    let ops = Server { catalog: catalog("CREATE  TABLE b (x INT); CREATE TABLE a (x INT); INSERT INTO a VALUES (1); CREATE INDEX i ON b (x);"), copies: Copies::default() }.snapshot("ann");
    ops == ["CREATE  TABLE b (x INT)", "CREATE TABLE a (x INT)", "CREATE INDEX i ON b (x)"].map(|sql| Op::Sql(sql.to_string())).into_iter().chain([add("a", vec![int(1)].into())]).collect::<Vec<_>>()
}, true);
case!(the_engines_tables_are_in_no_snapshot, server().snapshot("admin").iter().any(|op| matches!(op, Op::Add(t, _) if t.starts_with("taulu"))), false);

// What a file says
fn no_sql(_: &mut Catalog, _: &str) {}

/// The catalog and the copies after reading the ops.
fn read(list: &[Op]) -> (Catalog, Copies) {
    let (mut c, mut copies) = (catalog(DATA), Copies::default());
    list.iter().for_each(|op| copies.read(&mut c, op, no_sql));
    (c, copies)
}

case!(a_server_remembers_its_copies_and_outcomes, {
    let (_, copies) = read(&[Op::Register(1, "ann".into()), Op::Push(1, 1), Op::Push(1, 2), Op::Reject("conflict".into())]);
    (copies.users, copies.decided.get(&(1, 1)).cloned(), copies.decided.get(&(1, 2)).cloned(), copies.local)
}, (vec!["ann".to_string()], Some(None), Some(Some("conflict".to_string())), None));
case!(a_snapshot_empties_the_database_and_sets_the_user, {
    let (c, copies) = read(&[Op::Snapshot(4, "ann".into(), 6)]);
    (c.relation("t").is_none(), c.user().to_string(), copies.user().map(str::to_string))
}, (true, "ann".to_string(), Some("ann".to_string())));
case!(the_engines_tables_list_pending_and_rejected, {
    let (c, _) = read(&[Op::Snapshot(4, "ann".into(), 6), Op::Returned(3, "conflict".into(), "a".into()), Op::Push(4, 7), Op::Statements("b".into()), Op::Push(4, 8), Op::Statements("c".into())]);
    (set_in(&c, "SELECT * FROM taulu_pending"), set_in(&c, "SELECT * FROM taulu_rejected"))
}, ("1|b 2|c".to_string(), "3|conflict|a".to_string()));
case!(marks_of_the_next_transaction, {
    let (_, copies) = read(&[Op::Snapshot(4, "ann".into(), 6), Op::Push(4, 7)]);
    copies.marks(&["a".to_string(), "b".to_string()])
}, vec![Op::Push(4, 8), Op::Statements("a; b".into())]);
case!(an_outcome_is_remembered_as_a_push_was, {
    let (c, copies) = read(&[Op::Outcome(1, 1, String::new()), Op::Outcome(1, 2, "conflict".into()), Op::Outcome(1, 2, "permission".into())]);
    (copies.decided.get(&(1, 1)).cloned(), copies.decided.get(&(1, 2)).cloned(), set_in(&c, "SELECT COUNT(*) FROM t"))
}, (Some(None), Some(Some("permission".to_string())), "4".to_string()));
case!(a_push_decided_in_a_compact_file_gets_the_same_answer, {
    let mut s = server();
    s.copies.read(&mut s.catalog, &Op::Outcome(1, 1, "conflict".into()), no_sql);
    let (outcomes, written) = s.push("ann", &pending(1, &[add("t", t(3, "ann", 3))])).unwrap();
    (outcomes, written.len(), s.catalog.table("t").unwrap().rows().count())
}, (vec![Some("conflict".to_string())], 0, 4));
case!(no_marks_outside_a_local_copy, Copies::default().marks(&["a".to_string()]), vec![]);

// The compact record of a server
/// The letters of the ops of the compact record, in order, with the rows as `+ table`.
fn kinds(list: &[Op]) -> Vec<String> {
    let text = |op: &Op| String::from_utf8(payload(std::slice::from_ref(op))).unwrap();
    list.iter().map(|op| match op { Op::Add(table, _) => format!("+ {}", table), _ => text(op)[..1].to_string() }).collect()
}

case!(an_empty_database_has_no_compact_ops, Copies::default().compact(&Catalog::default()), vec![]);
case!(compact_ops_are_copies_outcomes_definitions_and_rows, {
    let (c, copies) = read(&[Op::Register(1, "ann".into()), Op::Register(2, "bo".into()), Op::Push(2, 1), Op::Reject("conflict".into()), Op::Push(1, 3), Op::Push(1, 2)]);
    let list = copies.compact(&c);
    (list[..5].to_vec(), kinds(&list[5..]))
}, (vec![Op::Register(1, "ann".into()), Op::Register(2, "bo".into()), Op::Outcome(1, 2, String::new()), Op::Outcome(1, 3, String::new()), Op::Outcome(2, 1, "conflict".into())],
    ["Q"; 11].map(String::from).into_iter().chain(["+ t"; 4].map(String::from)).chain(["+ free"; 3].map(String::from)).collect::<Vec<_>>()));
case!(compact_definitions_are_as_written_in_the_order_they_were_made, {
    let mut c = catalog("CREATE TABLE gone (x INT); CREATE TABLE b (y INT); CREATE TABLE a (z TEXT); CREATE INDEX i ON b (y); INSERT INTO a VALUES ('q');");
    c.drop_table("gone").unwrap();
    Copies::default().compact(&c)
}, vec![Op::Sql("CREATE TABLE b (y INT)".into()), Op::Sql("CREATE TABLE a (z TEXT)".into()), Op::Sql("CREATE INDEX i ON b (y)".into()), Op::Add("a".into(), vec![text("q")].into())]);
case!(compact_rows_are_all_rows_whatever_the_user, { let mut c = catalog(DATA); c.set_user("zoe"); Copies::default().compact(&c).iter().filter(|op| matches!(op, Op::Add(..))).count() }, 7);

// SYNC with files
/// A new folder with a server database, and the paths in it.
fn folder(name: &str) -> impl Fn(&str) -> String {
    let dir = std::env::temp_dir().join(format!("taulu-sync-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let at = move |file: &str| dir.join(file).to_string_lossy().into_owned();
    run_at(&at("server"), None, DATA);
    at
}

fn run_at(path: &str, user: Option<&str>, script: &str) -> String {
    let mut out = String::new();
    if let Err(kind) = run_with(script, Some(path), user, &mut |text| out.push_str(text)) {
        out.push_str(&format!("error: {}\n", kind));
    }
    out
}

/// What one SYNC of the file with the server prints.
fn sync_at(at: &impl Fn(&str) -> String, file: &str, user: &str, with: &str) -> String {
    run_at(&at(file), Some(user), &format!("SYNC '{}';", at(with)))
}

#[test]
fn a_sync_with_the_old_copy_repeats_the_first() {
    let at = folder("old");
    assert_eq!(sync_at(&at, "ann", "ann", "server"), "pushed 0 rejected 0\n");
    run_at(&at("ann"), None, "INSERT INTO t VALUES (3, 'ann', 3); INSERT INTO t VALUES (20, 'ann', 21); DELETE FROM t WHERE id = 30;");
    std::fs::copy(at("ann"), at("old")).unwrap();
    let list = "SELECT * FROM taulu_rejected; SELECT * FROM t ORDER BY id; SELECT * FROM taulu_pending;";
    let first = sync_at(&at, "ann", "ann", "server") + &run_at(&at("ann"), None, list);
    let written = std::fs::read(at("server")).unwrap();
    let again = sync_at(&at, "old", "ann", "server") + &run_at(&at("old"), None, list);
    assert_eq!(first, "pushed 2 rejected 1\nn|reason|sql\n2|constraint|INSERT INTO t VALUES (20, 'ann', 21)\n(1 rows)\nid|own|n\n1|bo|1\n2|ann|2\n3|ann|3\n(3 rows)\nn|sql\n(0 rows)\n");
    assert_eq!(again, first);
    assert!(std::fs::read(at("server")).unwrap() == written, "the server changed");
}

#[test]
fn a_sync_with_the_old_copy_after_a_vacuum_of_the_server_repeats_the_first() {
    let at = folder("old-vacuum");
    sync_at(&at, "ann", "ann", "server");
    run_at(&at("ann"), None, "INSERT INTO t VALUES (3, 'ann', 3); INSERT INTO t VALUES (20, 'ann', 21);");
    std::fs::copy(at("ann"), at("old")).unwrap();
    let list = "SELECT * FROM taulu_rejected; SELECT * FROM t ORDER BY id;";
    let first = sync_at(&at, "ann", "ann", "server") + &run_at(&at("ann"), None, list);
    assert_eq!(run_at(&at("server"), None, "VACUUM;"), "ok\n");
    let written = std::fs::read(at("server")).unwrap();
    assert!(written.windows(4).any(|w| w == b"\nO I"), "no outcomes in the compact file");
    let again = sync_at(&at, "old", "ann", "server") + &run_at(&at("old"), None, list);
    assert_eq!(again, first);
    assert!(std::fs::read(at("server")).unwrap() == written, "the server changed");
    assert_eq!(sync_at(&at, "new", "bo", "server"), "pushed 0 rejected 0\n");
    assert!(run_at(&at("server"), None, "VACUUM;").contains("ok") && String::from_utf8_lossy(&std::fs::read(at("server")).unwrap()).contains("C I2 T2:bo\n"));
}

#[test]
fn a_snapshot_is_appended_and_a_torn_one_leaves_the_copy_as_it_was() {
    let at = folder("torn");
    sync_at(&at, "ann", "ann", "server");
    run_at(&at("ann"), None, "INSERT INTO t VALUES (3, 'ann', 3);");
    let before = std::fs::read(at("ann")).unwrap();
    sync_at(&at, "ann", "ann", "server");
    let after = std::fs::read(at("ann")).unwrap();
    assert!(after.starts_with(&before) && after.len() > before.len());
    std::fs::write(at("ann"), &after[..after.len() - 1]).unwrap();
    assert_eq!(run_at(&at("ann"), None, "SELECT n FROM taulu_pending;"), "n\n1\n(1 rows)\n");
    assert_eq!(sync_at(&at, "ann", "ann", "server"), "pushed 1 rejected 0\n");
}

#[test]
fn files_that_cannot_be_synced_are_storage() {
    let at = folder("storage");
    sync_at(&at, "ann", "ann", "server");
    run_at(&at("other"), None, "CREATE TABLE x (a INT);");
    let results = [("other", "server"), ("new", "ann"), ("new", "missing"), ("ann", "other"), ("ann", "ann")]
        .map(|(file, with)| sync_at(&at, file, if file == "ann" { "ann" } else { "admin" }, with));
    assert_eq!(results, ["error: storage\n"; 5]);
    assert!(!std::path::Path::new(&at("missing")).exists());
}

#[test]
fn many_pending_transactions_cost_about_as_much_as_one() {
    let rows: Vec<String> = (0..20000).map(|i| format!("({}, 'x{}')", i, i)).collect();
    let mut s = Server { catalog: catalog(&format!("CREATE TABLE b (a INT, s TEXT); INSERT INTO b VALUES {};", rows.join(", "))), copies: Copies::default() };
    let row = |i: i64, s: &str| Row::from(vec![int(i), text(s)]);
    let list = (0..2000).map(|i| pending(i, &[remove("b", row(i, &format!("x{}", i))), add("b", row(i, "y"))]));
    let (outcomes, _) = s.push("ann", &list.collect::<Vec<_>>().concat()).unwrap();
    assert!(outcomes.iter().all(Option::is_none));
    // One pass for the first, and no more.
    assert_eq!(s.catalog.table("b").unwrap().rows_read(), 20000);
}

// CHECK and foreign keys on the server
const FAMILY: &str = "CREATE TABLE p (id INT PRIMARY KEY, n INT CHECK (n >= 0));
    CREATE TABLE c (id INT, pid INT REFERENCES p ON DELETE CASCADE);
    INSERT INTO p VALUES (1, 1), (2, 2); INSERT INTO c VALUES (10, 1);";

fn pair(a: i64, b: i64) -> Row {
    vec![int(a), int(b)].into()
}

/// What becomes of a transaction of `ann` with the changes on the server of FAMILY.
fn tried_in_family(changes: &[Op]) -> String {
    let mut server = Server { catalog: catalog(FAMILY), copies: Copies { users: vec!["ann".to_string()], ..Copies::default() } };
    let (outcomes, _) = server.push("ann", &pending(1, changes)).unwrap();
    outcomes[0].clone().unwrap_or("accepted".to_string())
}

case!(a_row_that_breaks_a_check_is_constraint, tried_in_family(&[add("p", pair(3, -1))]), "constraint");
case!(a_child_without_its_parent_is_constraint, tried_in_family(&[add("c", pair(11, 9))]), "constraint");
case!(a_parent_added_later_in_the_transaction_is_enough, tried_in_family(&[add("c", pair(11, 3)), add("p", pair(3, 0))]), "accepted");
case!(removing_a_parent_that_a_child_refers_to_is_constraint, tried_in_family(&[remove("p", pair(1, 1))]), "constraint");
case!(removing_a_parent_with_its_children_is_accepted, tried_in_family(&[remove("p", pair(1, 1)), remove("c", pair(10, 1))]), "accepted");
case!(a_parent_that_comes_back_with_its_key_is_accepted, tried_in_family(&[remove("p", pair(1, 1)), add("p", pair(1, 5))]), "accepted");
case!(a_rejected_transaction_with_a_broken_key_changes_nothing, {
    let mut server = Server { catalog: catalog(FAMILY), copies: Copies { users: vec!["ann".to_string()], ..Copies::default() } };
    server.push("ann", &pending(1, &[add("p", pair(3, 3)), add("c", pair(11, 9))])).unwrap();
    set_in(&server.catalog, "SELECT id FROM p")
}, set_in(&catalog(FAMILY), "SELECT id FROM p"));
