use super::*;
use crate::ast::Type;
use crate::catalog::Column;

fn int(i: i64) -> Value {
    Value::Int(i)
}

fn text(s: &str) -> Value {
    Value::text(s)
}

fn row(values: &[Value]) -> Row {
    values.iter().cloned().collect()
}

fn add(values: &[Value]) -> Op {
    Op::Add("t".to_string(), row(values))
}

fn remove(values: &[Value]) -> Op {
    Op::Remove("t".to_string(), row(values))
}

fn payload_text(ops: &[Op]) -> String {
    String::from_utf8(payload(ops)).unwrap()
}

/// `ops` of the payload of `ops`.
fn round_trip(list: Vec<Op>) -> bool {
    ops(&payload(&list)) == Ok(list)
}

/// A catalog with `t (id INT PRIMARY KEY, s TEXT)` and the rows.
fn catalog(rows: &[Row]) -> Catalog {
    let column = |name: &str, ty, unique| Column { name: name.to_string(), ty, not_null: unique, unique, default: Value::Null };
    let mut c = Catalog::default();
    c.create_table("t", vec![column("id", Type::Int, true), column("s", Type::Text, false)]).unwrap();
    c.insert("t", rows.to_vec()).unwrap();
    c
}

fn sorted(c: &Catalog, name: &str) -> Vec<Row> {
    let mut rows: Vec<Row> = c.table(name).unwrap().rows().map(|(_, r)| r.clone()).collect();
    rows.sort();
    rows
}

fn no_sql(_: &mut Catalog, _: &Op) {}

fn apply_all(c: &mut Catalog, list: Vec<Op>) {
    apply(c, list, &mut no_sql);
}

/// A new path in a temporary folder of its own.
fn path(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("taulu-journal-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("db").to_string_lossy().into_owned()
}

// Encoding
case!(checksum_of_nothing_is_zero, checksum(b""), 0);
case!(checksum_multiplies_by_31_and_adds_each_byte, checksum(b"ab"), (97 * 31 + 98) % 65521);
case!(checksum_stays_below_65521, checksum(&[255; 1000]) < 65521, true);
case!(a_null_is_n, payload_text(&[add(&[Value::Null])]), "+ t N\n");
case!(an_int_is_i_and_decimal, payload_text(&[add(&[int(42), int(-5), int(0)])]), "+ t I42 I-5 I0\n");
case!(a_text_is_t_its_byte_length_and_bytes, payload_text(&[add(&[text("a b"), text("ä\n"), text("")])]), "+ t T3:a b T3:ä\n T0:\n");
case!(a_removed_row_is_a_minus, payload_text(&[remove(&[int(1), text("x")])]), "- t I1 T1:x\n");
case!(sql_is_a_q_and_a_text, payload_text(&[Op::Sql("DROP TABLE t".to_string())]), "Q T12:DROP TABLE t\n");
case!(a_record_has_its_length_and_checksum, String::from_utf8(record(&[add(&[int(1)])])).unwrap(), format!("R 7 {}\n+ t I1\n", checksum(b"+ t I1\n")));

// Decoding
case!(every_op_reads_back, round_trip(vec![Op::Sql("CREATE TABLE t (a INT)".to_string()), add(&[int(1), Value::Null]), remove(&[int(-7), text("x y\nz")])]), true);
case!(every_value_reads_back, round_trip(vec![add(&[Value::Null, int(i32::MIN as i64), int(i32::MAX as i64), text(""), text("äö€😀 N I1"), text("T3:abc")])]), true);
case!(a_payload_that_is_no_ops_is_storage, (ops(b"x t I1\n"), ops(b"+ t I1"), ops(b"+ t X1\n"), ops(b"+ t T9:ab\n")), (Err(Error::Storage), Err(Error::Storage), Err(Error::Storage), Err(Error::Storage)));
case!(an_empty_payload_has_no_ops, ops(b""), Ok(vec![]));

// Records and torn records
fn two_records() -> Vec<u8> {
    let mut bytes = record(&[add(&[int(1)])]);
    bytes.extend(record(&[add(&[int(2)]), remove(&[int(1)])]));
    bytes
}
case!(records_are_read_in_order, { let b = two_records(); let (found, length) = records(&b); (found.len(), length == b.len(), ops(found[1]).unwrap().len()) }, (2, true, 2));
case!(a_record_cut_in_its_header_is_torn, { let mut b = two_records(); let whole = b.len(); b.extend_from_slice(b"R 12"); records(&b).1 == whole }, true);
case!(a_record_cut_in_its_payload_is_torn, { let mut b = two_records(); let whole = b.len(); b.extend_from_slice(b"R 12 99\n+ t I"); (records(&b).0.len(), records(&b).1 == whole) }, (2, true));
case!(a_record_whose_checksum_does_not_match_is_torn, { let mut b = two_records(); let whole = b.len(); let mut bad = record(&[add(&[int(3)])]); let last = bad.len() - 2; bad[last] = b'4'; b.extend(bad); (records(&b).0.len(), records(&b).1 == whole) }, (2, true));
case!(a_record_whose_length_does_not_match_is_torn, { let (found, length) = records(b"R 3 0\n+ t I1\n"); (found.len(), length) }, (0, 0));
case!(a_record_header_that_is_not_one_is_torn, records(b"X 7 1\n+ t I1\n"), (vec![], 0));

// Applying
case!(applying_adds_and_removes_rows, { let mut c = catalog(&[row(&[int(1), text("a")])]); apply_all(&mut c, vec![add(&[int(2), Value::Null]), remove(&[int(1), text("a")])]); sorted(&c, "t") }, vec![row(&[int(2), Value::Null])]);
case!(a_row_added_and_removed_in_one_record_is_gone, { let mut c = catalog(&[]); apply_all(&mut c, vec![add(&[int(1), text("a")]), remove(&[int(1), text("a")])]); sorted(&c, "t") }, vec![]);
case!(a_row_removed_and_added_again_stays, { let mut c = catalog(&[row(&[int(1), text("a")])]); apply_all(&mut c, vec![remove(&[int(1), text("a")]), add(&[int(1), text("a")])]); sorted(&c, "t") }, vec![row(&[int(1), text("a")])]);
case!(removing_matches_null_with_null, { let mut c = catalog(&[row(&[int(1), Value::Null])]); apply_all(&mut c, vec![remove(&[int(1), Value::Null])]); sorted(&c, "t").len() }, 0);
case!(applying_keeps_the_key_index, { let mut c = catalog(&[row(&[int(1), text("a")])]); apply_all(&mut c, vec![remove(&[int(1), text("a")]), add(&[int(9), text("a")])]); c.table("t").unwrap().lookup(0, &int(9)).is_some() }, true);
case!(q_ops_run_in_their_place, {
    let mut c = catalog(&[]);
    let mut seen = Vec::new();
    let list = vec![add(&[int(1), Value::Null]), Op::Sql("DROP TABLE t".to_string())];
    apply(&mut c, list, &mut |c: &mut Catalog, op: &Op| { seen.push((op.clone(), sorted(c, "t").len())); });
    seen
}, vec![(Op::Sql("DROP TABLE t".to_string()), 1)]);

#[test]
fn applying_what_a_transaction_wrote_gives_the_same_tables() {
    let start: Vec<Row> = (0..50).map(|i| row(&[int(i), text(&format!("s{}", i % 7))])).collect();
    let mut done = catalog(&start);
    let mut written = Vec::new();
    // An UPDATE of the even keys, a DELETE of every fifth row, an INSERT.
    let changes: Vec<(u32, Row)> = done.table("t").unwrap().rows()
        .filter(|(_, r)| matches!(r[0], Value::Int(i) if i % 2 == 0))
        .map(|(p, r)| (p, row(&[int(match r[0] { Value::Int(i) => i + 1000, _ => 0 }), r[1].clone()])))
        .collect();
    for (place, _) in &changes {
        let old = done.table("t").unwrap().rows().find(|(p, _)| p == place).unwrap().1.clone();
        written.push(Op::Remove("t".to_string(), old));
    }
    written.extend(changes.iter().map(|(_, r)| Op::Add("t".to_string(), r.clone())));
    done.update("t", changes).unwrap();
    let gone: Vec<(u32, Row)> = done.table("t").unwrap().rows().filter(|(p, _)| p % 5 == 0).map(|(p, r)| (p, r.clone())).collect();
    done.delete("t", &gone.iter().map(|(p, _)| *p).collect::<Vec<_>>()).unwrap();
    written.extend(gone.into_iter().map(|(_, r)| Op::Remove("t".to_string(), r)));
    let new = vec![row(&[int(-1), text("ä")])];
    done.insert("t", new.clone()).unwrap();
    written.extend(new.into_iter().map(|r| Op::Add("t".to_string(), r)));

    let mut replayed = catalog(&start);
    apply_all(&mut replayed, ops(&payload(&written)).unwrap());
    let (want, got) = (sorted(&done, "t"), sorted(&replayed, "t"));
    assert!(got == want, "\napplying_what_a_transaction_wrote_gives_the_same_tables\n  expected: {:?}\n  came:     {:?}", want, got);
}

// The file
case!(a_new_file_gets_the_header, { let p = path("header"); Journal::open(&p).unwrap(); std::fs::read(&p).unwrap() }, HEADER.to_vec());
case!(a_file_without_the_header_is_no_database, { let p = path("nodb"); std::fs::write(&p, b"hello\n").unwrap(); Journal::open(&p).err() }, Some(Error::Storage));
case!(a_commit_appends_one_record, {
    let p = path("commit");
    let mut j = Journal::open(&p).unwrap();
    j.commit(&[add(&[int(1)])]).unwrap();
    j.commit(&[]).unwrap();
    std::fs::read(&p).unwrap()
}, [HEADER.to_vec(), record(&[add(&[int(1)])])].concat());
case!(a_commit_cuts_a_torn_record_away, {
    let p = path("torn");
    let mut j = Journal::open(&p).unwrap();
    let mut file = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
    std::io::Write::write_all(&mut file, b"R 99 1\n+ t").unwrap();
    j.take(Lock::Exclusive, &mut catalog(&[]), &mut no_sql).unwrap();
    j.commit(&[add(&[int(1)])]).unwrap();
    std::fs::read(&p).unwrap()
}, [HEADER.to_vec(), record(&[add(&[int(1)])])].concat());
case!(taking_the_lock_applies_what_others_committed, {
    let p = path("others");
    let (mut mine, mut other) = (Journal::open(&p).unwrap(), Journal::open(&p).unwrap());
    other.commit(&[add(&[int(5), Value::Null])]).unwrap();
    let mut c = catalog(&[]);
    mine.take(Lock::Shared, &mut c, &mut no_sql).unwrap();
    mine.release().unwrap();
    sorted(&c, "t")
}, vec![row(&[int(5), Value::Null])]);

// Indexes in the file
/// Runs the CREATE INDEX and DROP INDEX of a `Q` op, without checking UNIQUE, as
/// the engine does.
fn index_sql(c: &mut Catalog, op: &Op) {
    let Op::Sql(sql) = op else { panic!("not a Q op: {:?}", op) };
    match crate::parser::Parser::new(sql).next_statement() {
        Some(Ok(crate::ast::Statement::CreateIndex { name, table, columns, unique })) => {
            let places = crate::binder::bind_index(c, &name, &table, &columns).unwrap();
            c.create_index(&name, &table, places, unique, false).unwrap();
        }
        Some(Ok(crate::ast::Statement::DropIndex(name))) => c.drop_index(&name).unwrap(),
        other => panic!("not an index statement: {:?}", other),
    }
}

/// The indexes of `t`: name, columns and UNIQUE, with the rows each finds for `s = 'a'`.
fn indexes_of(c: &Catalog) -> Vec<(String, Vec<usize>, bool, usize)> {
    let t = c.table("t").unwrap();
    let mut out: Vec<_> = t.indexes().iter().enumerate()
        .map(|(n, i)| (i.name.clone(), i.columns.clone(), i.unique, if i.columns == [1] { t.find(n, &[text("a")]).len() } else { 0 }))
        .collect();
    out.sort();
    out
}

case!(create_index_is_a_q_op, payload_text(&[Op::Sql("CREATE UNIQUE INDEX u ON t (s, id)".to_string())]), "Q T34:CREATE UNIQUE INDEX u ON t (s, id)\n");

#[test]
fn a_file_with_create_and_drop_index_read_back_gives_the_same_indexes() {
    let p = path("indexes");
    let mut j = Journal::open(&p).unwrap();
    let records = [
        vec![add(&[int(1), text("a")]), add(&[int(2), text("a")]), Op::Sql("CREATE INDEX i ON t (s)".to_string())],
        vec![Op::Sql("CREATE UNIQUE INDEX u ON t (s, id)".to_string()), Op::Sql("CREATE INDEX gone ON t (id)".to_string())],
        vec![Op::Sql("DROP INDEX gone".to_string()), add(&[int(3), text("a")])],
    ];
    let mut written = catalog(&[]);
    for ops in &records {
        j.commit(ops).unwrap();
        apply(&mut written, ops.clone(), &mut index_sql);
    }
    let mut read = catalog(&[]);
    let mut other = Journal::open(&p).unwrap();
    other.take(Lock::Shared, &mut read, &mut index_sql).unwrap();
    other.release().unwrap();
    let want = vec![("i".to_string(), vec![1], false, 3), ("u".to_string(), vec![1, 0], true, 0)];
    assert_eq!((indexes_of(&read), indexes_of(&written)), (want.clone(), want));
}

case!(an_index_is_made_from_the_rows_before_its_q_op, {
    let mut c = catalog(&[]);
    apply(&mut c, vec![add(&[int(1), text("a")]), Op::Sql("CREATE INDEX i ON t (s)".to_string()), add(&[int(2), text("a")]), remove(&[int(1), text("a")])], &mut index_sql);
    let t = c.table("t").unwrap();
    t.find(0, &[text("a")]).into_iter().map(|(_, r)| r.clone()).collect::<Vec<_>>()
}, vec![row(&[int(2), text("a")])]);

// The marks of local copies
case!(marks_as_they_are_in_the_file, payload_text(&[Op::Register(2, "ann".into()), Op::Push(2, 7), Op::Reject("conflict".into()), Op::Snapshot(2, "ann".into(), 7), Op::Returned(1, "conflict".into(), "DELETE FROM t".into()), Op::Statements("a; b".into())]),
    "C I2 T3:ann\nW I2 I7\nE T8:conflict\nB I2 T3:ann I7\nX I1 T8:conflict T13:DELETE FROM t\nL T4:a; b\n");
case!(marks_read_back, round_trip(vec![Op::Register(2, "ann".into()), Op::Push(2, 7), Op::Reject("x\ny".into()), Op::Snapshot(2, "ann".into(), 0), Op::Returned(1, "a".into(), "b;c".into()), Op::Statements("ä".into())]), true);
case!(marks_with_other_values_are_storage, (ops(b"W I1\n"), ops(b"C T1:a I1\n"), ops(b"L\n"), ops(b"E N\n"), ops(b"Z I1\n")), (Err(Error::Storage), Err(Error::Storage), Err(Error::Storage), Err(Error::Storage), Err(Error::Storage)));
case!(torn_marks_are_ignored, [Op::Register(1, "a".into()), Op::Push(1, 1), Op::Snapshot(1, "a".into(), 0)].map(|op| { let mut b = two_records(); let whole = b.len(); let r = record(&[op]); b.extend_from_slice(&r[..r.len() - 1]); records(&b).1 == whole }), [true; 3]);

/// The ops other than rows that reading the file gives, and the records after its
/// last snapshot.
fn read_file(p: &str) -> (Vec<Op>, usize) {
    let mut seen = Vec::new();
    let mut j = Journal::open(p).unwrap();
    j.take(Lock::Shared, &mut catalog(&[]), &mut |_: &mut Catalog, op: &Op| seen.push(op.clone())).unwrap();
    let after = j.after_snapshot().unwrap();
    (seen, records(&after).0.len())
}

case!(records_before_the_last_snapshot_are_not_applied, {
    let p = path("snapshot");
    let mut j = Journal::open(&p).unwrap();
    for op in [Op::Snapshot(1, "a".into(), 0), Op::Push(1, 1), Op::Snapshot(1, "a".into(), 1), Op::Push(1, 2), Op::Push(1, 3)] {
        j.commit(&[op]).unwrap();
    }
    (records(&j.after_snapshot().unwrap()).0.len(), read_file(&p))
}, (2, (vec![Op::Snapshot(1, "a".into(), 1), Op::Push(1, 2), Op::Push(1, 3)], 2)));
case!(open_existing_needs_a_database, {
    let (none, other) = (path("none"), path("other"));
    std::fs::write(&other, "").unwrap();
    (Journal::open_existing(&none).err(), Journal::open_existing(&other).err(), std::fs::read(&other).unwrap().len())
}, (Some(Error::Storage), Some(Error::Storage), 0));
case!(a_file_with_only_the_header_is_empty, { let mut j = Journal::open(&path("empty")).unwrap(); let before = j.is_empty(); j.commit(&[Op::Push(1, 1)]).unwrap(); (before, j.is_empty()) }, (true, false));

// 64-bit integers
case!(the_ends_of_the_int_range_are_written_exactly, payload_text(&[add(&[int(i64::MIN), int(i64::MAX)])]), "+ t I-9223372036854775808 I9223372036854775807\n");
case!(the_ends_of_the_int_range_read_back, round_trip(vec![add(&[int(i64::MIN), int(i64::MAX), int(9007199254740993), int(-2147483649)])]), true);
case!(an_int_outside_the_range_is_storage, (ops(b"+ t I9223372036854775808\n"), ops(b"+ t I-9223372036854775809\n")), (Err(Error::Storage), Err(Error::Storage)));
