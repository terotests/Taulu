//! The file format: encoding a transaction's changes as a record, reading the
//! records after an offset (a torn last one left out), applying a record to
//! the catalog.
//!
//! The file is `taulu 1` (or `taulu 1 <generation> <size>` when it was made
//! compact) and a line break, then one record per committed
//! transaction: `R <length> <check>`, a line break and `length` bytes of ops,
//! each ending with a line break. An op is `Q <text>` (a CREATE or DROP as
//! written), `+ <table> <value> ...` (a row added) or `- <table> <value> ...`
//! (a row with these values removed). The other ops are about local copies,
//! whose meaning is in `sync`: a letter and values. A value is `N`, `I<decimal>` or
//! `T<bytes>:<text>`.
use ranger::prelude::*;

use crate::catalog;
use crate::catalog::{Catalog, Changes, Table};
use crate::value;
use crate::value::{KeyTable, Row, Value};
use crate::vfs;
use crate::vfs::Disk;

pub const HEADER: &str = "taulu 1\n";

/// The kinds of ops.
pub const SCHEMA: int = 81;
pub const ADD: int = 43;
pub const REMOVE: int = 45;
/// Of a server: a new local copy (id, user); a rejected transaction (reason).
pub const COPY: int = 67;
pub const REJECTED: int = 69;
/// Of a compact server file: the last outcome of a transaction (copy, seq,
/// reason), "" when it was accepted.
pub const OUTCOME: int = 79;
/// First in a record that a copy made: the transaction (copy, seq).
pub const TRANSACTION: int = 87;
/// Of a local copy: a new snapshot (copy, user, seq), a row of taulu_rejected
/// (n, reason, sql), the sql of a pending transaction.
pub const SNAPSHOT: int = 66;
pub const RETURNED: int = 88;
pub const SQL: int = 76;

/// The values of an op that has no table: `I` and `T` for each; empty for other kinds.
fn shape(kind: int) -> string {
    let s = if kind == COPY {
        "IT"
    } else if kind == REJECTED || kind == SQL {
        "T"
    } else if kind == TRANSACTION {
        "II"
    } else if kind == SNAPSHOT {
        "ITI"
    } else if kind == OUTCOME {
        "IIT"
    } else if kind == RETURNED {
        "ITT"
    } else {
        ""
    };
    s.to_string()
}

/// The checksum of bytes: `check * 31 + b` for each byte, modulo 65521.
pub fn checksum(b: &[u8], from: usize, to: usize) -> int {
    let mut check: int = 0;
    for i in from..to {
        check = (check * 31 + b[i] as int) % 65521;
    }
    check
}

// ---- writing

fn put_value(out: &mut String, v: &Value) {
    match v {
        Value::Null => out.push('N'),
        Value::Int(n) => out.push_str(&format!("I{}", n)),
        Value::Text(s) => {
            out.push_str(&format!("T{}:", s.as_bytes().len()));
            out.push_str(s);
        }
    }
}

/// `Q <text>`: a CREATE or DROP statement as written.
pub fn schema_op(text: &str) -> string {
    let mut out = String::new();
    out.push_str("Q ");
    put_value(&mut out, &value::text(text));
    out.push('\n');
    out
}

/// An op without a table: its letter and values.
pub fn value_op(kind: int, values: &Row) -> string {
    let mut out = String::new();
    out.push(kind as u8 as char);
    for v in values.v.iter() {
        out.push(' ');
        put_value(&mut out, v);
    }
    out.push('\n');
    out
}

/// `+ <table> <value> ...` or `- <table> <value> ...`.
pub fn row_op(kind: int, table: &str, row: &Row) -> string {
    let mut out = String::new();
    out.push(if kind == ADD { '+' } else { '-' });
    out.push(' ');
    out.push_str(table);
    for v in row.v.iter() {
        out.push(' ');
        put_value(&mut out, v);
    }
    out.push('\n');
    out
}

/// What a statement did to the tables: the rows it removed, then the rows it added.
pub fn row_ops(cat: &Catalog, changes: &Changes) -> string {
    let mut out = String::new();
    for i in 0..changes.removed.len() {
        out.push_str(&row_op(REMOVE, &cat.tables[changes.removed_from[i] as usize].name, &changes.removed[i]));
    }
    for i in 0..changes.added.len() {
        out.push_str(&row_op(ADD, &cat.tables[changes.added_to[i] as usize].name, &changes.added[i]));
    }
    out
}

/// The record of a transaction whose ops are `payload`.
pub fn record(payload: &str) -> string {
    let b = payload.as_bytes();
    let mut out = format!("R {} {}\n", b.len(), checksum(b, 0, b.len()));
    out.push_str(payload);
    out
}

/// Appends the record of `payload`, see `append_records`.
pub fn append_record(d: &Disk, end: int, payload: &str) -> int {
    append_records(d, end, &record(payload))
}

/// Appends whole records to a file whose records end at `end`, after cutting
/// away a torn record behind them, and flushes them to the disk together.
/// The new end, or -1 when it failed (and then nothing is left of them).
pub fn append_records(d: &Disk, end: int, rec: &str) -> int {
    if vfs::size(d) != end && !vfs::cut(d, end) {
        return -1;
    }
    if !vfs::append(d, rec) || !vfs::flush(d) {
        vfs::cut(d, end);
        return -1;
    }
    end + rec.as_bytes().len() as int
}

// ---- the first line

/// What the first line of a file says: the generation of the file (how many
/// times it was made compact) and its size when it was made. `generation`
/// is -1 when the line is not the first line of a database.
pub struct Header {
    pub generation: int,
    pub size: int,
}

/// The digits of `b` from `from` up to `to`, or -1 when there are none or
/// other bytes.
fn digits(b: &[u8], from: usize, to: usize) -> int {
    if to <= from || to - from > 15 {
        return -1;
    }
    let mut n: int = 0;
    for i in from..to {
        if b[i] < 48 || b[i] > 57 {
            return -1;
        }
        n = n * 10 + (b[i] as int - 48);
    }
    n
}

/// Reads a first line without its line break: `taulu 1` (generation 0,
/// size 0) or `taulu 1 <generation> <size>`.
pub fn read_header(line: &str) -> Header {
    let b = line.as_bytes();
    let start = "taulu 1".as_bytes();
    let mut out = Header { generation: -1, size: -1 };
    if b.len() < start.len() {
        return out;
    }
    for i in 0..start.len() {
        if b[i] != start[i] {
            return out;
        }
    }
    if b.len() == start.len() {
        out.generation = 0;
        out.size = 0;
        return out;
    }
    if b[start.len()] != 32 {
        return out;
    }
    let from = start.len() + 1;
    let mut space = from;
    while space < b.len() && b[space] != 32 {
        space += 1;
    }
    if space >= b.len() {
        return out;
    }
    let generation = digits(b, from, space);
    let size = digits(b, space + 1, b.len());
    if generation >= 0 && size >= 0 {
        out.generation = generation;
        out.size = size;
    }
    out
}

/// The generation of the file at `path` as its first line says, or -1 when
/// it has none.
pub fn generation_at(path: &str) -> int {
    read_header(&vfs::first_line(path)).generation
}

// ---- a compact file

/// A whole compact file: the first line with `generation` and the size of
/// the file, then `records`.
pub fn compact_file(generation: int, records: &str) -> string {
    let rest = records.as_bytes().len() as int;
    let mut size = rest;
    // the size counts its own digits: two rounds settle it, a third is sure
    for _ in 0..3 {
        size = format!("taulu 1 {} {}\n", generation, size).as_bytes().len() as int + rest;
    }
    let mut out = format!("taulu 1 {} {}\n", generation, size);
    out.push_str(records);
    out
}

/// The record that holds a whole database, whose ops are `payload`: none
/// when the database is empty.
pub fn compact_records(payload: &str) -> string {
    if payload == "" {
        return String::new();
    }
    record(payload)
}

/// The ops that make the catalog again: a `Q` for every table, index, view,
/// role, user and policy that exists, in the order they were made, then a
/// `+` for every row of every table, table by table in that order.
pub fn contents(cat: &Catalog) -> string {
    let mut out = String::new();
    for text in cat.every_definition().iter() {
        out.push_str(&schema_op(text));
    }
    for name in cat.table_names().iter() {
        let t = &cat.tables[cat.table(name) as usize];
        for i in 0..t.rows.len() {
            if t.alive[i] {
                out.push_str(&row_op(ADD, name, &t.rows[i]));
            }
        }
    }
    out
}

/// Puts `text` in the place of the file at `path` safely: it is written to
/// `<path>.vacuum` (made or emptied first) and on the disk before that file
/// is renamed to `path`. When it fails, the file at `path` is as it was.
pub fn replace(path: &str, text: &str) -> bool {
    let temp = format!("{}.vacuum", path);
    let d = vfs::open(&temp);
    if d.fd < 0 {
        return false;
    }
    let written = vfs::cut(&d, 0) && vfs::append(&d, text) && vfs::flush(&d);
    vfs::close(&d);
    written && vfs::rename(&temp, path)
}

// ---- reading

/// NULL, also where a value is broken.
fn nothing() -> Value {
    Value::Null
}

// (a value made inside a method of `Reader` comes out broken in JavaScript)
fn integer(n: long) -> Value {
    Value::Int(n)
}

/// A reader of what the file has after `offset`.
pub fn read_after(d: &Disk, offset: int) -> Reader {
    Reader::new(&vfs::read(d, offset), offset)
}

/// An op read from a record: `text` for `Q`, else `row` has the values.
pub struct Op {
    pub kind: int,
    pub table: string,
    pub text: string,
    pub row: Row,
}

/// Reads the records of the bytes of a file from offset `base` on. `end` is
/// the offset after the last whole record read so far; reading stops at the
/// end or at a torn record.
pub struct Reader {
    b: Vec<u8>,
    pos: usize,
    base: int,
    pub end: int,
    pub generation: int,
    pub size: int,
}

impl Reader {
    pub fn new(data: &str, base: int) -> Reader {
        Reader { b: data.as_bytes().to_vec(), pos: 0, base: base, end: base, generation: 0, size: 0 }
    }

    /// Reads the first line of the file, with its generation and size;
    /// false when it is not a database.
    pub fn header(&mut self) -> bool {
        let mut n: usize = 0;
        while n < self.b.len() && self.b[n] != 10 && n < 255 {
            n += 1;
        }
        if n >= self.b.len() || self.b[n] != 10 {
            return false;
        }
        let h = read_header(&crate::lexer::utf8(&self.b, 0, n));
        if h.generation < 0 {
            return false;
        }
        self.generation = h.generation;
        self.size = h.size;
        self.pos = n + 1;
        self.end = self.base + self.pos as int;
        true
    }

    /// A decimal number ending at `stop`, or -1.
    fn number(&mut self, stop: u8) -> int {
        let mut n: int = 0;
        let mut digits = 0;
        while self.pos < self.b.len() && self.b[self.pos] >= 48 && self.b[self.pos] <= 57 && digits < 12 {
            n = n * 10 + (self.b[self.pos] as int - 48);
            self.pos += 1;
            digits += 1;
        }
        if digits == 0 || self.pos >= self.b.len() || self.b[self.pos] != stop {
            return -1;
        }
        self.pos += 1;
        n
    }

    /// The ops of the next record, or None at the end or at a torn record.
    pub fn next(&mut self) -> Option<Vec<Op>> {
        if self.pos + 2 > self.b.len() || self.b[self.pos] != 82 || self.b[self.pos + 1] != 32 {
            return None;
        }
        self.pos += 2;
        let length = self.number(32);
        let check = if length < 0 { -1 } else { self.number(10) };
        if check < 0 || self.pos as int + length > self.b.len() as int {
            return None;
        }
        let from = self.pos;
        let to = from + length as usize;
        if checksum(&self.b, from, to) != check {
            return None;
        }
        let mut ops: Vec<Op> = Vec::new();
        while self.pos < to {
            match self.op(to) {
                Some(op) => ops.push(op),
                None => return None,
            }
        }
        self.end = self.base + to as int;
        Some(ops)
    }

    /// One op that ends before `to`.
    fn op(&mut self, to: usize) -> Option<Op> {
        if self.pos + 2 > to || self.b[self.pos + 1] != 32 {
            return None;
        }
        let kind = self.b[self.pos] as int;
        self.pos += 2;
        let mut op = Op { kind: kind, table: String::new(), text: String::new(), row: value::row(vec![]) };
        if kind == SCHEMA {
            match self.field(to) {
                Value::Text(s) => op.text = s.to_string(),
                _ => return None,
            }
        } else if kind == ADD || kind == REMOVE {
            let start = self.pos;
            while self.pos < to && self.b[self.pos] != 32 && self.b[self.pos] != 10 {
                self.pos += 1;
            }
            op.table = crate::lexer::utf8(&self.b, start, self.pos);
            let mut v: Vec<Value> = Vec::new();
            while self.pos < to && self.b[self.pos] == 32 {
                self.pos += 1;
                v.push(self.field(to));
            }
            op.row = value::row(v);
        } else {
            let shape = shape(kind);
            let mut v: Vec<Value> = Vec::new();
            for c in shape.bytes() {
                let x = self.field(to);
                let fits = match &x {
                    Value::Int(_) => c == 73,
                    Value::Text(_) => c == 84,
                    Value::Null => false,
                };
                if !fits {
                    return None;
                }
                v.push(x);
                if v.len() < shape.as_bytes().len() {
                    if self.pos >= to || self.b[self.pos] != 32 {
                        return None;
                    }
                    self.pos += 1;
                }
            }
            if v.len() == 0 {
                return None;
            }
            op.row = value::row(v);
        }
        if self.pos >= to || self.b[self.pos] != 10 {
            return None;
        }
        self.pos += 1;
        Some(op)
    }

    /// A value; a broken one leaves `pos` where the line break is looked for.
    fn field(&mut self, to: usize) -> Value {
        if to <= self.pos {
            return nothing();
        }
        let c = self.b[self.pos];
        self.pos += 1;
        if c == 73 {
            let negative = self.pos < to && self.b[self.pos] == 45;
            if negative {
                self.pos += 1;
            }
            // counted down, so that the smallest INT fits; at most 19 digits,
            // and below 10^15 in size a digit more cannot leave the range
            let mut n: long = 0;
            let mut digits: int = 0;
            while self.pos < to && self.b[self.pos] >= 48 && self.b[self.pos] <= 57 && digits < 19 {
                let d: long = (self.b[self.pos] as int - 48) as long;
                if n < -1000000000000000 && n < (value::smallest() + d) / 10 {
                    break;
                }
                n = n * 10 - d;
                digits += 1;
                self.pos += 1;
            }
            if !negative && !(n < -1000000000000000 && n == value::smallest()) {
                n = 0 - n;
            }
            return integer(n);
        }
        if c == 84 {
            let n = self.number(58);
            if n < 0 || self.pos as int + n > to as int {
                self.pos = to;
                return nothing();
            }
            let start = self.pos;
            self.pos += n as usize;
            return value::text(&crate::lexer::utf8(&self.b, start, self.pos));
        }
        nothing()
    }
}

// ---- applying

/// The live slots of a table by their whole row, built the first time a row
/// without a key value is removed. Only loads and unloads change the table
/// while it is in use, so its slots stay where they are.
struct RowIndex {
    built: bool,
    keys: KeyTable,
    /// the last slot added for each distinct row, and the slot added before each slot
    last: Vec<int>,
    before: Vec<int>,
}

impl RowIndex {
    fn new() -> RowIndex {
        RowIndex { built: false, keys: KeyTable::new(), last: vec![], before: vec![] }
    }

    fn add(&mut self, slot: usize, row: &Row) {
        let e = self.keys.add(row) as usize;
        if e == self.last.len() {
            self.last.push(-1);
        }
        while self.before.len() <= slot {
            self.before.push(-1);
        }
        self.before[slot] = self.last[e];
        self.last[e] = slot as int;
    }

    /// Takes a slot whose row equals `row` out of the index; -1 when there is none.
    fn take(&mut self, row: &Row) -> int {
        let e = self.keys.find(row);
        if e < 0 || self.last[e as usize] < 0 {
            return -1;
        }
        let slot = self.last[e as usize];
        self.last[e as usize] = self.before[slot as usize];
        slot
    }
}

/// The key index that finds the row itself: a UNIQUE one of its table in which
/// the row has no NULL. -1 when there is none.
fn own_key(t: &Table, row: &Row) -> int {
    let key = t.unique_key();
    if key < 0 || row.v.len() != t.cols.len() || catalog::values_hash(&t.key_values(key, row)) < 0 {
        return -1;
    }
    key
}

/// Applies the `+` and `-` ops of the records read in one go. A `-` finds
/// its row by the table's key index, or else by an index of whole rows that
/// costs one pass over the table the first time; so applying costs the size
/// of the records plus at most one pass over each table they change. Empty
/// slots are dropped at the end, by `finish`.
pub struct Applier {
    indexes: Vec<RowIndex>,
    touched: Vec<int>,
}

impl Applier {
    pub fn new() -> Applier {
        Applier { indexes: vec![], touched: vec![] }
    }

    /// Applies a `+` or `-` op; false when its table does not exist.
    pub fn apply(&mut self, cat: &mut Catalog, op: &Op) -> bool {
        let table = cat.table(&op.table);
        if table < 0 {
            return false;
        }
        if op.kind == ADD {
            let slot = cat.tables[table as usize].rows.len();
            cat.load(table, &op.row);
            self.give(cat, table, slot as int, &op.row);
            return true;
        }
        let slot = self.take(cat, table, &op.row);
        if slot >= 0 {
            cat.unload(table, slot);
            self.touched.push(table);
        }
        true
    }

    /// The live slot of a row with these values, or -1. The row is no longer
    /// in the index of whole rows; `give` puts it back.
    pub fn take(&mut self, cat: &Catalog, table: int, row: &Row) -> int {
        let t = &cat.tables[table as usize];
        let key = own_key(t, row);
        if key >= 0 {
            let slot = t.find_key(key, &t.key_values(key, row));
            if slot >= 0 && value::same_row(&t.rows[slot as usize], row) {
                return slot;
            }
            return -1;
        }
        while self.indexes.len() <= table as usize {
            self.indexes.push(RowIndex::new());
        }
        let index = &mut self.indexes[table as usize];
        if !index.built {
            index.built = true;
            for slot in 0..t.rows.len() {
                if t.alive[slot] {
                    index.add(slot, &t.rows[slot]);
                }
            }
        }
        // a slot whose row was removed through the key index may still be here
        let mut slot = index.take(row);
        while slot >= 0 && !t.alive[slot as usize] {
            slot = index.take(row);
        }
        slot
    }

    /// The row of a slot has come to the table: a new one, or one taken before.
    pub fn give(&mut self, cat: &Catalog, table: int, slot: int, row: &Row) {
        let t = table as usize;
        if t < self.indexes.len() && self.indexes[t].built && own_key(&cat.tables[t], row) < 0 {
            self.indexes[t].add(slot as usize, row);
        }
    }

    /// The row that came last is gone again, its slot too.
    pub fn take_last(&mut self, cat: &Catalog, table: int, row: &Row) {
        let t = table as usize;
        if t < self.indexes.len() && self.indexes[t].built && own_key(&cat.tables[t], row) < 0 {
            self.indexes[t].take(row);
        }
    }

    /// Drops the empty slots of the tables that lost rows.
    pub fn finish(&mut self, cat: &mut Catalog) {
        for i in 0..self.touched.len() {
            cat.tidy(self.touched[i]);
        }
        self.touched = vec![];
        self.indexes = vec![];
    }
}
