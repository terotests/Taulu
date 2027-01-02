//! The file format: the header, a transaction's changes as a record, reading the
//! records after an offset (a torn last one left out), and applying a record to
//! the catalog.
//!
//!     taulu 1\n  or  taulu 1 <generation> <size>\n
//!     R <length> <check>\n<payload>     one per committed transaction
//!
//! A compact file (VACUUM) has the next generation, its own size in bytes, and one
//! record of the whole database (none when it is empty).
//!
//! The payload is ops, each ending with `\n`: `Q <text>` (a CREATE or DROP as
//! written), `+ <table> <value> ...` (add a row), `- <table> <value> ...` (remove
//! one equal row), and the marks of local copies, whose meaning `sync` knows. A value is `N`, `I<decimal>` or `T<n>:<n bytes>`.

use crate::catalog::Catalog;
use crate::value::{Error, FastBuild, Row, Value};
use crate::vfs::{first_line, rename, Lock, Vfs, LINE};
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
    /// `O`: what the server decided for the transaction of a copy with a number: an
    /// empty reason when it was accepted.
    Outcome(i64, i64, String),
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
        Op::Outcome(copy, seq, reason) => (b'O', vec![Value::Int(*copy), Value::Int(*seq), text(reason)]),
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
        (b'O', [Int(copy), Int(seq), Text(reason)]) => Op::Outcome(*copy, *seq, reason.to_string()),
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

/// The first line of the file, read: its generation, the size of the file when it
/// was written compact, and the length of the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub generation: u64,
    pub size: u64,
    pub length: usize,
}

/// The header at the start of `bytes`: `taulu 1\n` (generation 0, size 0) or
/// `taulu 1 <generation> <size>\n`; None when they do not start with one.
pub fn header(bytes: &[u8]) -> Option<Header> {
    let rest = bytes.strip_prefix(b"taulu 1")?;
    let mut at = 0;
    let (mut generation, mut size) = (0, 0);
    if expect(rest, &mut at, b' ').is_some() {
        generation = number(rest, &mut at)?;
        expect(rest, &mut at, b' ')?;
        size = number(rest, &mut at)?;
    }
    expect(rest, &mut at, b'\n')?;
    Some(Header { generation, size, length: b"taulu 1".len() + at })
}

/// The header line of a compact file of the generation whose records are `body`:
/// its size counts the line itself.
pub fn compact_header(generation: u64, body: usize) -> Vec<u8> {
    let mut size = body as u64;
    loop {
        let line = format!("taulu 1 {} {}\n", generation, size);
        let total = (line.len() + body) as u64;
        if total == size {
            return line.into_bytes();
        }
        size = total;
    }
}

/// A file larger than this, and than twice its size when it was written compact, is
/// made compact after a commit.
pub const LARGE: u64 = 1 << 20;

/// The database file: where the records this process has read end, and the lock.
pub struct Journal {
    vfs: Vfs,
    end: u64,
    /// The header of the file that is open.
    header: Header,
    /// Where the last snapshot record of a local copy starts and ends; its pending
    /// records follow.
    snapshot_start: u64,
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
        Ok(Journal::at_start(vfs, path, checked?))
    }

    /// Opens the file of another database, which must exist, with its exclusive lock.
    pub fn open_existing(path: &str) -> Result<Journal, Error> {
        let vfs = Vfs::open_existing(path)?;
        let unread = Header { generation: 0, size: 0, length: 0 };
        let mut journal = Journal::at_start(vfs, path, unread);
        journal.lock(Lock::Exclusive, true)?;
        Ok(journal)
    }

    fn at_start(vfs: Vfs, path: &str, header: Header) -> Journal {
        let end = header.length as u64;
        Journal { vfs, end, header, snapshot_start: end, snapshot: end, path: path.to_string() }
    }

    /// Nothing of the open file, whose header this is, has been read.
    fn start_at(&mut self, header: Header) {
        self.header = header;
        self.end = header.length as u64;
        (self.snapshot_start, self.snapshot) = (self.end, self.end);
    }

    /// The header of the file that is open, read again.
    fn read_header(vfs: &mut Vfs) -> Result<Header, Error> {
        header(&vfs.read(0, LINE)?).ok_or(Error::Storage)
    }

    /// Whether nothing was ever committed to the file, or it was made compact when the
    /// database was empty.
    pub fn is_empty(&self) -> bool {
        self.end == self.header.length as u64
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn generation(&self) -> u64 {
        self.header.generation
    }

    /// The records after the last snapshot, as they are in the file.
    pub fn after_snapshot(&mut self) -> Result<Vec<u8>, Error> {
        self.vfs.read(self.snapshot, (self.end - self.snapshot) as usize)
    }

    /// The last snapshot record and the records after it, as they are in the file.
    pub fn from_snapshot(&mut self) -> Result<Vec<u8>, Error> {
        self.vfs.read(self.snapshot_start, (self.end - self.snapshot_start) as usize)
    }

    fn check(vfs: &mut Vfs) -> Result<Header, Error> {
        if vfs.len()? == 0 {
            vfs.append(HEADER)?;
            vfs.flush()?;
        }
        Journal::read_header(vfs)
    }

    /// Takes the lock of the file at the path, and gives whether that is another file
    /// than the one that was open (its generation differs): then the file at the path
    /// is open instead, nothing of it has been read, and the lock is held on it. With
    /// `reread` the header of the open file is read first. On failure no lock is held.
    pub fn lock(&mut self, lock: Lock, reread: bool) -> Result<bool, Error> {
        let mut replaced = false;
        loop {
            self.vfs.take(lock)?;
            match self.same_generation(reread || replaced) {
                Ok(true) => return Ok(replaced),
                Ok(false) => {}
                Err(kind) => {
                    let _ = self.vfs.release();
                    return Err(kind);
                }
            }
            self.vfs.release()?;
            self.vfs = Vfs::open_existing(&self.path)?;
            replaced = true;
        }
    }

    /// Whether the file at the path has the generation of the open one.
    fn same_generation(&mut self, reread: bool) -> Result<bool, Error> {
        if reread {
            let header = Journal::read_header(&mut self.vfs)?;
            self.start_at(header);
        }
        let at_path = header(&first_line(&self.path)?).ok_or(Error::Storage)?;
        Ok(at_path.generation == self.header.generation)
    }

    /// Takes the lock and applies what other processes committed since the last
    /// read; when the file was replaced, the catalog is emptied (its user stays) and
    /// the new file read from its start. On failure no lock is held.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn take(&mut self, lock: Lock, catalog: &mut Catalog, run_op: &mut RunOp) -> Result<(), Error> {
        if self.lock(lock, false)? {
            let user = catalog.user().to_string();
            catalog.clear();
            catalog.set_user(&user);
        }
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
        let (mut snapshot_start, mut snapshot) = (self.snapshot_start, self.snapshot);
        let end_of = |payload: &[u8]| (payload.as_ptr() as usize + payload.len() - bytes.as_ptr() as usize) as u64;
        if let Some(last) = found.iter().rposition(|payload| payload.starts_with(b"B ")) {
            snapshot_start = self.end + if last == 0 { 0 } else { end_of(found[last - 1]) };
            found.drain(..last);
            snapshot = self.end + end_of(found[0]);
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
        (self.snapshot_start, self.snapshot) = (snapshot_start, snapshot);
        self.end += length as u64;
        Ok(())
    }

    /// Appends the record of the ops (cutting away a torn one first) and makes
    /// sure it is on the disk. Needs the exclusive lock.
    pub fn commit(&mut self, ops: &[Op]) -> Result<(), Error> {
        if ops.is_empty() {
            return Ok(());
        }
        let start = self.end;
        self.append(&record(ops))?;
        if matches!(ops[0], Op::Snapshot(..)) {
            (self.snapshot_start, self.snapshot) = (start, self.end);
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

    /// Whether the file has grown large enough to be made compact: past `LARGE` and
    /// past twice its size when it was.
    pub fn is_large(&self) -> bool {
        self.end > LARGE && self.end > self.header.size.saturating_mul(2)
    }

    /// Replaces the file, whose exclusive lock is held and all of it read, with a
    /// compact file of the next generation made of `body` (whole records): written to
    /// `<path>.vacuum`, flushed, and renamed over the path. On failure the file is as
    /// it was. A local copy's `body` is its last snapshot and the records after it.
    pub fn replace(&mut self, body: &[u8]) -> Result<(), Error> {
        let line = compact_header(self.header.generation + 1, body.len());
        let temporary = format!("{}.vacuum", self.path);
        let mut vfs = Vfs::open(&temporary)?;
        // Who opens the path after the rename waits until this process is done.
        vfs.take(Lock::Exclusive)?;
        vfs.cut(0)?;
        vfs.append(&line)?;
        vfs.append(body)?;
        vfs.flush()?;
        let header = Journal::read_header(&mut vfs)?;
        rename(&temporary, &self.path)?;
        // The lock that was held on the old file is held on the new one.
        vfs.take(self.vfs.lock())?;
        let snapshot = self.snapshot - self.snapshot_start;
        // The old file and its lock are let go.
        self.vfs = vfs;
        self.start_at(header);
        if snapshot > 0 {
            self.snapshot = self.end + snapshot;
        } else {
            self.snapshot_start = header.size;
            self.snapshot = header.size;
        }
        self.end = header.size;
        Ok(())
    }

    pub fn release(&mut self) -> Result<(), Error> {
        self.vfs.release()
    }
}

#[cfg(test)]
#[path = "../tests/journal_test.rs"]
mod tests;
