//! The file format: the header, a transaction's changes as a record, reading the
//! records after an offset (a torn last one left out), and applying a record to
//! the catalog.
//!
//!     taulu 1\n
//!     R <length> <check>\n<payload>     one per committed transaction
//!
//! The payload is ops, each ending with `\n`: `Q <text>` (a CREATE or DROP as
//! written), `+ <table> <value> ...` (add a row), `- <table> <value> ...` (remove
//! one equal row), and the marks of local copies, whose meaning `sync` knows. A value is `N`, `I<decimal>` or `T<n>:<n bytes>`.

use crate::catalog::Catalog;
use crate::value::{Error, FastBuild, Row, Value};
use crate::vfs::{Lock, Vfs};
use std::collections::HashMap;
use std::rc::Rc;

pub const HEADER: &[u8] = b"taulu 1\n";

/// One change of a transaction.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// A CREATE or DROP statement.
    Sql(String),
    Add(String, Row),
    Remove(String, Row),
    /// `C`: a new local copy, with its id and user.
    Register(i64, String),
    /// `W`: the record is the transaction of a copy with this number.
    Push(i64, i64),
    /// `E`: the transaction was rejected for the reason.
    Reject(String),
    /// `B`: a new snapshot of a copy and its user, and its last transaction so far.
    Snapshot(i64, String, i64),
    /// `X`: a rejected transaction: its n, the reason and its statements.
    Returned(i64, String, String),
    /// `L`: the statements of a pending transaction.
    Statements(String),
}

/// Carries out an op that is not about a row.
pub type RunOp<'a> = dyn FnMut(&mut Catalog, &Op) + 'a;

/// `check = (check * 31 + b) % 65521` over the bytes, from 0.
pub fn checksum(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0, |check, &b| (check * 31 + b as u32) % 65521)
}

fn encode_value(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Null => out.push(b'N'),
        Value::Int(i) => out.extend_from_slice(format!("I{}", i).as_bytes()),
        Value::Text(t) => {
            out.extend_from_slice(format!("T{}:", t.len()).as_bytes());
            out.extend_from_slice(t.as_bytes());
        }
    }
}

/// The letter and the values of an op that is not about a row.
fn fields(op: &Op) -> (u8, Vec<Value>) {
    let text = |t: &String| Value::text(t);
    match op {
        Op::Sql(sql) => (b'Q', vec![text(sql)]),
        Op::Register(id, user) => (b'C', vec![Value::Int(*id), text(user)]),
        Op::Push(copy, seq) => (b'W', vec![Value::Int(*copy), Value::Int(*seq)]),
        Op::Reject(reason) => (b'E', vec![text(reason)]),
        Op::Snapshot(copy, user, seq) => (b'B', vec![Value::Int(*copy), text(user), Value::Int(*seq)]),
        Op::Returned(n, reason, sql) => (b'X', vec![Value::Int(*n), text(reason), text(sql)]),
        Op::Statements(sql) => (b'L', vec![text(sql)]),
        Op::Add(..) | Op::Remove(..) => (b'?', Vec::new()),
    }
}

/// The op of a letter and its values.
fn from_fields(kind: u8, values: &[Value]) -> Option<Op> {
    use Value::{Int, Text};
    Some(match (kind, values) {
        (b'Q', [Text(sql)]) => Op::Sql(sql.to_string()),
        (b'C', [Int(id), Text(user)]) => Op::Register(*id, user.to_string()),
        (b'W', [Int(copy), Int(seq)]) => Op::Push(*copy, *seq),
        (b'E', [Text(reason)]) => Op::Reject(reason.to_string()),
        (b'B', [Int(copy), Text(user), Int(seq)]) => Op::Snapshot(*copy, user.to_string(), *seq),
        (b'X', [Int(n), Text(reason), Text(sql)]) => Op::Returned(*n, reason.to_string(), sql.to_string()),
        (b'L', [Text(sql)]) => Op::Statements(sql.to_string()),
        _ => return None,
    })
}

/// The payload of the ops.
pub fn payload(ops: &[Op]) -> Vec<u8> {
    let mut out = Vec::new();
    for op in ops {
        match op {
            Op::Add(table, row) | Op::Remove(table, row) => {
                out.push(if matches!(op, Op::Add(..)) { b'+' } else { b'-' });
                out.push(b' ');
                out.extend_from_slice(table.as_bytes());
                for value in row.iter() {
                    out.push(b' ');
                    encode_value(&mut out, value);
                }
            }
            _ => {
                let (kind, values) = fields(op);
                out.push(kind);
                for value in &values {
                    out.push(b' ');
                    encode_value(&mut out, value);
                }
            }
        }
        out.push(b'\n');
    }
    out
}

/// The whole record of the ops.
pub fn record(ops: &[Op]) -> Vec<u8> {
    let payload = payload(ops);
    let mut out = format!("R {} {}\n", payload.len(), checksum(&payload)).into_bytes();
    out.extend_from_slice(&payload);
    out
}

/// A decimal number at `at`; moves `at` behind it.
fn number(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let start = *at;
    let mut n: u64 = 0;
    while let Some(d) = bytes.get(*at).filter(|b| b.is_ascii_digit()) {
        n = n.checked_mul(10)?.checked_add((d - b'0') as u64)?;
        *at += 1;
    }
    (*at > start).then_some(n)
}

fn expect(bytes: &[u8], at: &mut usize, byte: u8) -> Option<()> {
    (bytes.get(*at) == Some(&byte)).then(|| *at += 1)
}

/// The payloads of the whole records at the start of `bytes`, and the number of
/// bytes they take. What follows them is a torn record, or nothing.
pub fn records(bytes: &[u8]) -> (Vec<&[u8]>, usize) {
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let Some((payload, end)) = one_record(bytes, &mut at.clone()) else { break };
        found.push(payload);
        at = end;
    }
    (found, at)
}

/// The record at `at`: its payload and where it ends.
fn one_record<'b>(bytes: &'b [u8], at: &mut usize) -> Option<(&'b [u8], usize)> {
    expect(bytes, at, b'R')?;
    expect(bytes, at, b' ')?;
    let length = number(bytes, at)? as usize;
    expect(bytes, at, b' ')?;
    let check = number(bytes, at)?;
    expect(bytes, at, b'\n')?;
    let payload = bytes.get(*at..at.checked_add(length)?)?;
    (checksum(payload) as u64 == check).then_some((payload, *at + length))
}

fn value(bytes: &[u8], at: &mut usize) -> Option<Value> {
    let kind = *bytes.get(*at)?;
    *at += 1;
    match kind {
        b'N' => Some(Value::Null),
        b'I' => {
            let negative = expect(bytes, at, b'-').is_some();
            let n = number(bytes, at)? as i128;
            Some(Value::Int(i64::try_from(if negative { -n } else { n }).ok()?))
        }
        b'T' => {
            let length = number(bytes, at)? as usize;
            expect(bytes, at, b':')?;
            let text = bytes.get(*at..at.checked_add(length)?)?;
            *at += length;
            Some(Value::Text(Rc::from(String::from_utf8_lossy(text).as_ref())))
        }
        _ => None,
    }
}

/// The ops of a payload; `storage` when it is not made of ops.
pub fn ops(payload: &[u8]) -> Result<Vec<Op>, Error> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < payload.len() {
        out.push(op(payload, &mut at).ok_or(Error::Storage)?);
    }
    Ok(out)
}

fn op(bytes: &[u8], at: &mut usize) -> Option<Op> {
    let kind = *bytes.get(*at)?;
    *at += 1;
    let of_row = kind == b'+' || kind == b'-';
    let mut table = String::new();
    if of_row {
        expect(bytes, at, b' ')?;
        let start = *at;
        while !matches!(bytes.get(*at), Some(b' ' | b'\n') | None) {
            *at += 1;
        }
        table = String::from_utf8_lossy(&bytes[start..*at]).into_owned();
    }
    let mut row = Vec::new();
    while expect(bytes, at, b' ').is_some() {
        row.push(value(bytes, at)?);
    }
    expect(bytes, at, b'\n')?;
    match kind {
        b'+' => Some(Op::Add(table, row.into())),
        b'-' => Some(Op::Remove(table, row.into())),
        _ => from_fields(kind, &row),
    }
}

/// The rows a record removes from and adds to one table.
#[derive(Default)]
struct TableChanges {
    removed: Vec<Row>,
    added: Vec<Option<Row>>,
    /// Where each added row that is still there is in `added`.
    places: HashMap<Row, Vec<usize>, FastBuild>,
}

/// Applies the ops in order. The rows of each table between two `Q` ops are
/// changed in one pass over the table.
pub fn apply(catalog: &mut Catalog, ops: Vec<Op>, run_op: &mut RunOp) {
    let mut tables: Vec<(String, TableChanges)> = Vec::new();
    let mut find: HashMap<String, usize> = HashMap::new();
    for op in ops {
        let (table, row, add) = match op {
            Op::Add(table, row) => (table, row, true),
            Op::Remove(table, row) => (table, row, false),
            other => {
                flush(catalog, &mut tables, &mut find);
                run_op(catalog, &other);
                continue;
            }
        };
        let at = *find.entry(table.clone()).or_insert_with(|| {
            tables.push((table, TableChanges::default()));
            tables.len() - 1
        });
        let changes = &mut tables[at].1;
        if add {
            changes.places.entry(row.clone()).or_default().push(changes.added.len());
            changes.added.push(Some(row));
        } else if let Some(place) = changes.places.get_mut(&row).and_then(Vec::pop) {
            // The row was added by this record: it is as if it never was.
            changes.added[place] = None;
        } else {
            changes.removed.push(row);
        }
    }
    flush(catalog, &mut tables, &mut find);
}

fn flush(catalog: &mut Catalog, tables: &mut Vec<(String, TableChanges)>, find: &mut HashMap<String, usize>) {
    for (table, changes) in tables.drain(..) {
        let added = changes.added.into_iter().flatten().collect();
        catalog.apply(&table, changes.removed, added);
    }
    find.clear();
}

/// The database file: where the records this process has read end, and the lock.
pub struct Journal {
    vfs: Vfs,
    end: u64,
    /// Where the last snapshot of a local copy ends; its pending records follow.
    snapshot: u64,
    path: String,
}

impl Journal {
    /// Opens the file, or creates it with its header; `storage` when it is not a
    /// database.
    pub fn open(path: &str) -> Result<Journal, Error> {
        let mut vfs = Vfs::open(path)?;
        vfs.take(Lock::Exclusive)?;
        let checked = Journal::check(&mut vfs);
        vfs.release()?;
        checked?;
        Ok(Journal::at_start(vfs, path))
    }

    /// Opens the file of another database, which must exist, with its exclusive lock.
    pub fn open_existing(path: &str) -> Result<Journal, Error> {
        let mut vfs = Vfs::open_existing(path)?;
        vfs.take(Lock::Exclusive)?;
        if vfs.read(0, HEADER.len())? != HEADER {
            return Err(Error::Storage);
        }
        Ok(Journal::at_start(vfs, path))
    }

    fn at_start(vfs: Vfs, path: &str) -> Journal {
        let end = HEADER.len() as u64;
        Journal { vfs, end, snapshot: end, path: path.to_string() }
    }

    /// Whether nothing was ever committed to the file.
    pub fn is_empty(&self) -> bool {
        self.end == HEADER.len() as u64
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// The records after the last snapshot, as they are in the file.
    pub fn after_snapshot(&mut self) -> Result<Vec<u8>, Error> {
        self.vfs.read(self.snapshot, (self.end - self.snapshot) as usize)
    }

    fn check(vfs: &mut Vfs) -> Result<(), Error> {
        if vfs.len()? == 0 {
            vfs.append(HEADER)?;
            vfs.flush()?;
        }
        if vfs.read(0, HEADER.len())? == HEADER { Ok(()) } else { Err(Error::Storage) }
    }

    /// Takes the lock and applies what other processes committed since the last
    /// read. On failure no lock is held.
    pub fn take(&mut self, lock: Lock, catalog: &mut Catalog, run_op: &mut RunOp) -> Result<(), Error> {
        self.vfs.take(lock)?;
        let caught = self.catch_up(catalog, run_op);
        if caught.is_err() {
            let _ = self.vfs.release();
        }
        caught
    }

    /// Reads and applies the records after the last one read. A snapshot replaces
    /// everything, so the records before the last one need not be applied.
    pub fn catch_up(&mut self, catalog: &mut Catalog, run_op: &mut RunOp) -> Result<(), Error> {
        let bytes = self.vfs.read_from(self.end)?;
        let (mut found, length) = records(&bytes);
        let mut snapshot = self.snapshot;
        if let Some(last) = found.iter().rposition(|payload| payload.starts_with(b"B ")) {
            found.drain(..last);
            let end = found[0].as_ptr() as usize + found[0].len() - bytes.as_ptr() as usize;
            snapshot = self.end + end as u64;
        }
        let mut all = Vec::with_capacity(found.len());
        for payload in &found {
            all.push(ops(payload)?);
        }
        if !all.is_empty() {
            for ops in all {
                apply(catalog, ops, run_op);
            }
            catalog.end_apply();
        }
        self.snapshot = snapshot;
        self.end += length as u64;
        Ok(())
    }

    /// Appends the record of the ops (cutting away a torn one first) and makes
    /// sure it is on the disk. Needs the exclusive lock.
    pub fn commit(&mut self, ops: &[Op]) -> Result<(), Error> {
        if ops.is_empty() {
            return Ok(());
        }
        self.append(&record(ops))?;
        if matches!(ops[0], Op::Snapshot(..)) {
            self.snapshot = self.end;
        }
        Ok(())
    }

    /// Appends whole records, as `commit` does.
    pub fn append(&mut self, records: &[u8]) -> Result<(), Error> {
        if records.is_empty() {
            return Ok(());
        }
        if self.vfs.len()? != self.end {
            self.vfs.cut(self.end)?;
        }
        let written = self.vfs.append(records).and_then(|_| self.vfs.flush());
        if written.is_err() {
            // Nothing of it may stay; the next writer cuts it otherwise.
            let _ = self.vfs.cut(self.end);
            return written;
        }
        self.end += records.len() as u64;
        Ok(())
    }

    pub fn release(&mut self) -> Result<(), Error> {
        self.vfs.release()
    }
}

#[cfg(test)]
#[path = "../tests/journal_test.rs"]
mod tests;
