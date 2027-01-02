use ranger::prelude::*;

use crate::catalog::{Catalog, Column};
use crate::journal::*;
use crate::value::{row, show, text, Row, Ty, Value};

fn column(name: &str, ty: Ty, unique: bool) -> Column {
    Column { name: name.to_string(), ty: ty, not_null: false, unique: unique, default: Value::Null }
}

/// k (id INT PRIMARY KEY, s TEXT) and n (a INT, s TEXT) without a key.
fn catalog() -> Catalog {
    let mut c = Catalog::new();
    c.create_table("k", vec![column("id", Ty::Int, true), column("s", Ty::Text, false)]);
    c.create_table("n", vec![column("a", Ty::Int, false), column("s", Ty::Text, false)]);
    c.end_statement(true);
    c
}

fn pair(a: Value, s: Value) -> Row {
    row(vec![a, s])
}

/// The live rows of a table as `a|s` in slot order.
fn table(c: &Catalog, t: usize) -> string {
    let mut out: Vec<string> = Vec::new();
    for i in 0..c.tables[t].rows.len() {
        if c.tables[t].alive[i] {
            let r = &c.tables[t].rows[i];
            out.push(format!("{}|{}", show(&r.v[0]), show(&r.v[1])));
        }
    }
    out.join(" ")
}

/// The ops of the records of a file, as `kind table values` or `Q text`, records by `;`.
fn read_all(data: &str) -> string {
    let mut r = Reader::new(data, 0);
    if !r.header() {
        return "not a database".to_string();
    }
    let mut out: Vec<string> = Vec::new();
    loop {
        match r.next() {
            Some(ops) => {
                let mut rec: Vec<string> = Vec::new();
                for op in ops.iter() {
                    if op.kind == SCHEMA {
                        rec.push(format!("Q {}", op.text));
                    } else {
                        let mut s = format!("{} {}", if op.kind == ADD { "+" } else { "-" }, op.table);
                        for v in op.row.v.iter() {
                            s.push_str(&format!(" {}", show(v)));
                        }
                        rec.push(s);
                    }
                }
                out.push(rec.join(","));
            }
            None => break,
        }
    }
    out.join(";")
}

fn file(payloads: Vec<&str>) -> string {
    let mut out = HEADER.to_string();
    for p in payloads {
        out.push_str(&record(p));
    }
    out
}

// ---- writing

#[test]
fn the_checksum_multiplies_by_31_modulo_65521() {
    assert_eq!(checksum("ab".as_bytes(), 0, 2), (97 * 31 + 98) % 65521);
}

#[test]
fn the_checksum_wraps_at_65521() {
    let b = "\u{ff}\u{ff}\u{ff}\u{ff}".as_bytes();
    let mut check: int = 0;
    for x in b.iter() {
        check = (check * 31 + *x as int) % 65521;
    }
    assert_eq!(checksum(b, 0, b.len()), check);
}

#[test]
fn a_record_has_the_length_in_bytes_and_the_checksum() {
    assert_eq!(record("+ t Iä\n"), format!("R 8 {}\n+ t Iä\n", checksum("+ t Iä\n".as_bytes(), 0, 8)));
}

#[test]
fn a_row_op_writes_every_kind_of_value() {
    assert_eq!(row_op(ADD, "t", &row(vec![Value::Null, Value::Int(-5), Value::Int(7), text("a b\nä")])), "+ t N I-5 I7 T6:a b\nä\n");
}

#[test]
fn a_remove_op_starts_with_minus() {
    assert_eq!(row_op(REMOVE, "t", &row(vec![text("")])), "- t T0:\n");
}

#[test]
fn a_schema_op_is_the_statement_as_a_text_value() {
    assert_eq!(schema_op("CREATE TABLE t (a INT)"), "Q T22:CREATE TABLE t (a INT)\n");
}

#[test]
fn row_ops_write_the_removed_rows_before_the_added_ones() {
    let mut c = catalog();
    c.insert(0, &pair(Value::Int(1), text("a")));
    c.end_statement(true);
    c.begin_statement();
    c.update(0, &vec![0], &vec![pair(Value::Int(2), text("b"))]);
    assert_eq!(row_ops(&c, &c.changes()), "- k I1 T1:a\n+ k I2 T1:b\n");
}

#[test]
fn row_ops_name_the_table_of_each_row() {
    let mut c = catalog();
    c.insert(0, &pair(Value::Int(1), text("a")));
    c.end_statement(true);
    c.begin_statement();
    c.delete(0, 0);
    c.insert(1, &pair(Value::Int(3), Value::Null));
    assert_eq!(row_ops(&c, &c.changes()), "- k I1 T1:a\n+ n I3 N\n");
}

#[test]
fn row_ops_write_a_row_changed_twice_once() {
    let mut c = catalog();
    c.insert(0, &pair(Value::Int(1), text("a")));
    c.end_statement(true);
    c.begin_statement();
    c.update(0, &vec![0], &vec![pair(Value::Int(2), text("b"))]);
    c.update(0, &vec![0], &vec![pair(Value::Int(3), text("c"))]);
    assert_eq!(row_ops(&c, &c.changes()), "- k I1 T1:a\n+ k I3 T1:c\n");
}

// ---- reading

#[test]
fn every_op_and_value_reads_back() {
    let f = file(vec!["Q T22:CREATE TABLE t (a INT)\n+ t N I-5 T3:a\nb\n- t I0 T0:\n"]);
    assert_eq!(read_all(&f), "Q CREATE TABLE t (a INT),+ t NULL -5 a\nb,- t 0 ");
}

#[test]
fn a_text_value_may_hold_spaces_newlines_and_utf8() {
    let f = file(vec![&row_op(ADD, "t", &row(vec![text(" I1 \nR 3 4\n😀"), Value::Int(3)]))]);
    assert_eq!(read_all(&f), "+ t  I1 \nR 3 4\n😀 3");
}

#[test]
fn records_are_read_in_order() {
    assert_eq!(read_all(&file(vec!["+ t I1\n", "+ t I2\n+ t I3\n"])), "+ t 1;+ t 2,+ t 3");
}

#[test]
fn a_file_without_the_first_line_is_not_a_database() {
    assert_eq!((read_all("taulu 2\n"), read_all("")), ("not a database".to_string(), "not a database".to_string()));
}

#[test]
fn a_file_with_only_the_first_line_has_no_records() {
    let mut r = Reader::new(HEADER, 0);
    assert_eq!((r.header(), r.next().is_none(), r.end), (true, true, 8));
}

#[test]
fn a_record_cut_in_its_payload_is_torn() {
    let mut f = file(vec!["+ t I1\n"]);
    f.push_str(&record("+ t I2\n")[..12]);
    assert_eq!(read_all(&f), "+ t 1");
}

#[test]
fn a_record_cut_in_its_first_line_is_torn() {
    let mut f = file(vec!["+ t I1\n"]);
    f.push_str("R 7");
    assert_eq!(read_all(&f), "+ t 1");
}

#[test]
fn a_record_with_a_wrong_checksum_is_torn() {
    let mut f = file(vec!["+ t I1\n"]);
    f.push_str(&format!("R 7 {}\n+ t I2\n", checksum("+ t I2\n".as_bytes(), 0, 7) + 1));
    assert_eq!(read_all(&f), "+ t 1");
}

#[test]
fn a_record_with_a_wrong_length_is_torn() {
    let mut f = file(vec!["+ t I1\n"]);
    f.push_str(&format!("R 6 {}\n+ t I2\n", checksum("+ t I2\n".as_bytes(), 0, 6)));
    assert_eq!(read_all(&f), "+ t 1");
}

#[test]
fn the_end_is_after_the_last_whole_record() {
    let good = file(vec!["+ t I1\n"]);
    let mut r = Reader::new(&format!("{}R 99 1\n+ t", good), 0);
    r.header();
    while r.next().is_some() {}
    assert_eq!(r.end, good.as_bytes().len() as int);
}

#[test]
fn reading_after_an_offset_counts_the_end_from_the_offset() {
    let rec = record("+ t I1\n");
    let mut r = Reader::new(&rec, 100);
    r.next();
    assert_eq!(r.end, 100 + rec.as_bytes().len() as int);
}

// ---- applying

fn apply_file(c: &mut Catalog, data: &str) {
    let mut r = Reader::new(data, 0);
    r.header();
    let mut a = Applier::new();
    loop {
        match r.next() {
            Some(ops) => {
                for op in ops.iter() {
                    a.apply(c, op);
                }
            }
            None => break,
        }
    }
    a.finish(c);
}

#[test]
fn an_add_puts_the_row_in_the_table_and_its_key_index() {
    let mut c = catalog();
    apply_file(&mut c, &file(vec!["+ k I4 T1:x\n"]));
    assert_eq!((table(&c, 0), c.tables[0].find(0, &Value::Int(4))), ("4|x".to_string(), 0));
}

#[test]
fn a_remove_takes_one_row_with_equal_values() {
    let mut c = catalog();
    apply_file(&mut c, &file(vec!["+ n I1 N\n+ n I1 N\n+ n I2 N\n", "- n I1 N\n"]));
    assert_eq!(table(&c, 1), "1|NULL 2|NULL");
}

#[test]
fn a_remove_by_key_needs_the_other_values_equal_too() {
    let mut c = catalog();
    apply_file(&mut c, &file(vec!["+ k I1 T1:a\n", "- k I1 T1:b\n"]));
    assert_eq!(table(&c, 0), "1|a");
}

#[test]
fn a_remove_may_take_a_row_added_in_the_same_record() {
    let mut c = catalog();
    apply_file(&mut c, &file(vec!["+ n I1 T1:a\n- n I1 T1:a\n+ n I2 T1:b\n"]));
    assert_eq!(table(&c, 1), "2|b");
}

#[test]
fn an_update_of_a_key_to_a_taken_value_applies() {
    let mut c = catalog();
    apply_file(&mut c, &file(vec!["+ k I1 N\n+ k I2 N\n", "- k I1 N\n- k I2 N\n+ k I2 N\n+ k I3 N\n"]));
    assert_eq!((table(&c, 0), c.tables[0].find(0, &Value::Int(1)), c.tables[0].find(0, &Value::Int(3)) >= 0), ("2|NULL 3|NULL".to_string(), -1, true));
}

#[test]
fn an_op_of_an_unknown_table_is_refused() {
    let mut c = catalog();
    let mut r = Reader::new(&file(vec!["+ x I1\n"]), 0);
    r.header();
    let ops = r.next().unwrap_or_default();
    assert!(!Applier::new().apply(&mut c, &ops[0]));
}

#[test]
fn applying_what_a_transaction_wrote_gives_the_same_tables() {
    let mut a = catalog();
    let mut b = catalog();
    let mut payload = String::new();
    a.begin();
    a.begin_statement();
    for i in 0..6 {
        a.insert(0, &pair(Value::Int(i), text(&format!("v{}", i))));
    }
    payload.push_str(&row_ops(&a, &a.changes()));
    a.end_statement(true);
    a.begin_statement();
    for i in 0..6 {
        a.insert(1, &pair(Value::Int(i % 2), Value::Null));
    }
    payload.push_str(&row_ops(&a, &a.changes()));
    a.end_statement(true);
    a.begin_statement();
    a.delete(0, 2);
    payload.push_str(&row_ops(&a, &a.changes()));
    a.end_statement(true);
    a.begin_statement();
    a.delete(1, 0);
    a.delete(1, 3);
    payload.push_str(&row_ops(&a, &a.changes()));
    a.end_statement(true);
    a.begin_statement();
    a.update(0, &vec![0, 1], &vec![pair(Value::Int(1), text("one")), pair(Value::Int(10), text("ä"))]);
    payload.push_str(&row_ops(&a, &a.changes()));
    a.end_statement(true);
    a.commit();
    apply_file(&mut b, &file(vec![&payload]));
    let mut want: Vec<string> = Vec::new();
    let mut got: Vec<string> = Vec::new();
    for t in 0..2 {
        let mut w = table(&a, t).split(' ').map(|s| s.to_string()).collect::<Vec<string>>();
        let mut g = table(&b, t).split(' ').map(|s| s.to_string()).collect::<Vec<string>>();
        w.sort();
        g.sort();
        want.push(w.join(" "));
        got.push(g.join(" "));
    }
    assert_eq!(got, want);
}

// ---- indexes

#[test]
fn create_and_drop_index_are_written_as_schema_ops_and_read_back() {
    let payload = format!("{}{}", schema_op("CREATE UNIQUE INDEX i ON n (a, s)"), schema_op("DROP INDEX i"));
    assert_eq!(read_all(&file(vec![&payload])), "Q CREATE UNIQUE INDEX i ON n (a, s),Q DROP INDEX i");
}

/// For each live index of table `t`: its columns and the slots of every key, sorted.
fn index_contents(c: &Catalog, t: usize) -> string {
    let table = &c.tables[t];
    let mut out: Vec<string> = Vec::new();
    for k in 0..table.keys.len() {
        if !table.keys[k].live {
            continue;
        }
        let mut found: Vec<string> = Vec::new();
        for s in 0..table.rows.len() {
            if table.alive[s] {
                let vals = table.key_values(k as int, &table.rows[s]);
                let mut slots: Vec<string> = Vec::new();
                for x in table.lookup(k as int, &vals, -1) {
                    slots.push(format!("{}", show(&table.rows[x as usize].v[0])));
                }
                slots.sort();
                found.push(slots.join(","));
            }
        }
        found.sort();
        out.push(format!("{:?}:{}", table.keys[k].cols, found.join(" ")));
    }
    out.join(" ")
}

#[test]
fn applying_rows_keeps_the_indexes_of_a_table_up_to_date() {
    let mut a = catalog();
    a.create_index("na", 1, vec![0], false, true);
    a.create_index("nas", 1, vec![0, 1], true, true);
    a.end_statement(true);
    apply_file(&mut a, &file(vec!["+ n I1 T1:a\n+ n I1 T1:b\n+ n I2 N\n+ n I1 N\n", "- n I1 T1:a\n+ n I3 T1:a\n- n I2 N\n"]));
    let mut b = catalog();
    apply_file(&mut b, &file(vec!["+ n I1 T1:b\n+ n I1 N\n+ n I3 T1:a\n"]));
    b.create_index("na", 1, vec![0], false, true);
    b.create_index("nas", 1, vec![0, 1], true, true);
    assert_eq!(index_contents(&a, 1), index_contents(&b, 1));
}

#[test]
fn a_remove_finds_its_row_through_a_unique_index() {
    let mut c = catalog();
    c.create_index("nas", 1, vec![1, 0], true, true);
    c.end_statement(true);
    apply_file(&mut c, &file(vec!["+ n I1 T1:a\n+ n I2 T1:a\n+ n I1 T1:b\n", "- n I2 T1:a\n"]));
    assert_eq!((table(&c, 1), index_contents(&c, 1)), ("1|a 1|b".to_string(), "[1, 0]:1 1".to_string()));
}

// ---- the ops of copies

/// The kinds and values of the ops of one record, or `torn`.
fn ops_of(payload: &str) -> string {
    match Reader::new(&record(payload), 0).next() {
        Some(ops) => {
            let mut out: Vec<string> = Vec::new();
            for op in ops.iter() {
                let mut s = format!("{}", op.kind as u8 as char);
                for v in op.row.v.iter() {
                    s.push_str(&format!(" {}", show(v)));
                }
                out.push(s);
            }
            out.join(",")
        }
        None => "torn".to_string(),
    }
}

#[test]
fn a_value_op_writes_its_letter_and_values() {
    assert_eq!((value_op(COPY, &row(vec![Value::Int(2), text("ann")])), value_op(REJECTED, &row(vec![text("conflict")]))), ("C I2 T3:ann\n".to_string(), "E T8:conflict\n".to_string()));
}

#[test]
fn every_op_of_copies_reads_back() {
    let all = "C I1 T3:ann\nW I1 I5\nE T8:conflict\nB I1 T3:ann I7\nX I2 T8:conflict T3:a\nb\nL T2:x;\n";
    assert_eq!(ops_of(all), "C 1 ann,W 1 5,E conflict,B 1 ann 7,X 2 conflict a\nb,L x;");
}

#[test]
fn an_op_of_copies_with_other_values_is_refused() {
    assert_eq!((ops_of("C T1:a I1\n"), ops_of("W I1\n"), ops_of("W I1 I2 I3\n"), ops_of("E N\n"), ops_of("Z\n")), ("torn".to_string(), "torn".to_string(), "torn".to_string(), "torn".to_string(), "torn".to_string()));
}

#[test]
fn several_records_are_appended_at_once_after_a_torn_one_is_cut() {
    let d = crate::vfs::open(&crate::vfs_test::scratch("journal-records"));
    crate::vfs::append(&d, "taulu 1\nR 9");
    let two = format!("{}{}", record("+ t I1\n"), record("+ t I2\n"));
    let end = append_records(&d, 8, &two);
    assert_eq!((crate::vfs::read(&d, 0), end), (format!("taulu 1\n{}", two), 8 + two.len() as int));
}

#[test]
fn a_row_taken_and_given_back_is_found_again() {
    let mut c = catalog();
    apply_file(&mut c, &file(vec!["+ n I1 N\n"]));
    let r = pair(Value::Int(1), Value::Null);
    let mut a = Applier::new();
    let first = a.take(&c, 1, &r);
    let second = a.take(&c, 1, &r);
    a.give(&c, 1, first, &r);
    assert_eq!((first, second, a.take(&c, 1, &r)), (0, -1, 0));
}

// ---- 64-bit integers

#[test]
fn a_row_op_writes_64_bit_integers_exactly() {
    let r = row(vec![Value::Int(crate::value::largest()), Value::Int(crate::value::smallest()), Value::Int(9007199254740993)]);
    assert_eq!(row_op(ADD, "t", &r), "+ t I9223372036854775807 I-9223372036854775808 I9007199254740993\n");
}

#[test]
fn integers_of_64_bits_read_back_exactly() {
    let f = file(vec!["+ t I9223372036854775807 I-9223372036854775808 I9007199254740993 I-2147483649\n"]);
    assert_eq!(read_all(&f), "+ t 9223372036854775807 -9223372036854775808 9007199254740993 -2147483649");
}

// ---- the first line and compact files

fn header_of(line: &str) -> (int, int) {
    let h = read_header(line);
    (h.generation, h.size)
}

#[test]
fn the_first_line_alone_is_generation_0_and_size_0() {
    assert_eq!(header_of("taulu 1"), (0, 0));
}

#[test]
fn the_first_line_may_have_a_generation_and_a_size() {
    assert_eq!(header_of("taulu 1 3 1234"), (3, 1234));
}

#[test]
fn any_other_first_line_is_no_database() {
    let bad = ["taulu 2", "taulu 1 ", "taulu 1 3", "taulu 1 3 ", "taulu 1  3 4", "taulu 1 3  4", "taulu 1 -3 4", "taulu 1 3 4 5", "taulu 1 x 4", "taulu 10", "", "taulu"];
    let mut out: Vec<int> = Vec::new();
    for b in bad.iter() {
        out.push(read_header(b).generation);
    }
    assert_eq!(out, vec![-1; 12]);
}

#[test]
fn the_reader_takes_the_generation_and_size_of_the_first_line() {
    let data = format!("taulu 1 2 40\n{}", record("+ k I1 N\n"));
    let mut r = Reader::new(&data, 0);
    assert_eq!((r.header(), r.generation, r.size, r.end, r.next().is_some()), (true, 2, 40, 13, true));
}

#[test]
fn a_file_with_another_first_line_is_not_read() {
    assert_eq!((read_all("taulu 1 1\n"), read_all("taulu 1 1 5"), read_all("taulu 11\n")), ("not a database".to_string(), "not a database".to_string(), "not a database".to_string()));
}

#[test]
fn a_compact_file_has_the_generation_and_its_own_size_in_the_first_line() {
    let rec = record("+ k I1 N\n");
    let f = compact_file(4, &rec);
    let h = read_header(&f[0..f.find('\n').unwrap()]);
    assert_eq!((h.generation, h.size, f.as_bytes().len() as int, f.ends_with(&rec)), (4, f.as_bytes().len() as int, f.as_bytes().len() as int, true));
}

#[test]
fn the_size_counts_a_digit_that_the_size_itself_adds() {
    // 986 bytes of records and 14 of the first line make 1000, with one digit more
    let rest = "x".repeat(986);
    let f = compact_file(1, &rest);
    assert_eq!(f[0..f.find('\n').unwrap() + 1].to_string(), format!("taulu 1 1 {}\n", f.as_bytes().len()));
}

#[test]
fn an_empty_database_is_a_compact_file_without_a_record() {
    assert_eq!(compact_file(1, &compact_records("")), "taulu 1 1 13\n");
}

#[test]
fn the_contents_are_the_definitions_and_then_the_rows_of_each_table() {
    let mut c = Catalog::new();
    c.create_table("k", vec![column("id", Ty::Int, true), column("s", Ty::Text, false)]);
    c.define("CREATE TABLE k");
    c.end_statement(true);
    let k = c.table("k");
    c.load(k, &pair(Value::Int(1), text("a")));
    c.load(k, &pair(Value::Int(2), Value::Null));
    c.unload(k, 0);
    assert_eq!(contents(&c), "Q T14:CREATE TABLE k\n+ k I2 N\n");
}

#[test]
fn applying_the_contents_gives_the_same_tables() {
    let mut c = Catalog::new();
    c.create_table("k", vec![column("id", Ty::Int, true), column("s", Ty::Text, false)]);
    c.define("CREATE TABLE k (id INT PRIMARY KEY, s TEXT)");
    c.end_statement(true);
    let k = c.table("k");
    c.load(k, &pair(Value::Int(1), text("a b")));
    c.load(k, &pair(Value::Int(2), Value::Null));
    let mut r = Reader::new(&compact_records(&contents(&c)), 0);
    let ops = r.next().unwrap();
    let mut other = catalog();
    let mut a = Applier::new();
    for op in ops.iter() {
        if op.kind == ADD {
            a.apply(&mut other, op);
        }
    }
    a.finish(&mut other);
    assert_eq!(table(&other, 0), table(&c, 0));
}

#[test]
fn an_outcome_op_has_a_copy_a_seq_and_a_reason() {
    let op = value_op(OUTCOME, &row(vec![Value::Int(2), Value::Int(7), text("")]));
    let mut r = Reader::new(&record(&op), 0);
    let ops = r.next().unwrap();
    assert_eq!((op, ops[0].kind, show(&ops[0].row.v[1])), ("O I2 I7 T0:\n".to_string(), OUTCOME, "7".to_string()));
}

#[test]
fn an_outcome_op_without_its_reason_is_torn() {
    assert!(Reader::new(&record("O I2 I7\n"), 0).next().is_none());
}

#[test]
fn replace_puts_the_text_at_the_path_and_leaves_the_vacuum_file() {
    let path = crate::vfs_test::scratch("journal-replace");
    let _ = std::fs::write(&path, "old");
    let _ = std::fs::write(format!("{}.vacuum", path), "left from before, and longer");
    let ok = replace(&path, "new");
    assert_eq!((ok, std::fs::read_to_string(&path).unwrap_or_default(), std::path::Path::new(&format!("{}.vacuum", path)).exists()), (true, "new".to_string(), false));
}

#[test]
fn replace_that_cannot_write_leaves_the_file_as_it_was() {
    let path = crate::vfs_test::scratch("journal-replace-fail");
    let _ = std::fs::write(&path, "old");
    // the place of the vacuum file is a folder
    let _ = std::fs::create_dir_all(format!("{}.vacuum", path));
    let ok = replace(&path, "new");
    let _ = std::fs::remove_dir(format!("{}.vacuum", path));
    assert_eq!((ok, std::fs::read_to_string(&path).unwrap_or_default()), (false, "old".to_string()));
}

#[test]
fn generation_at_reads_the_first_line_of_the_path() {
    let path = crate::vfs_test::scratch("journal-generation");
    let _ = std::fs::write(&path, "taulu 1 5 99\nR");
    assert_eq!((generation_at(&path), generation_at(&crate::vfs_test::scratch("journal-generation-none"))), (5, -1));
}
