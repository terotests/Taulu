//! Local copies of a server database, for users who are offline.
//!
//! The server side tries a copy's pending records as its user, remembers what
//! became of each (copy, seq) and makes the snapshot of what the user may
//! read. It works on the catalog and on records as bytes, so it does not
//! matter how they came. The copy side keeps what its file says about itself
//! and its two system tables. `exchange` is one SYNC between them, and
//! `deliver` puts its result on the disks.
use ranger::prelude::*;
use std::collections::HashMap;
use std::rc::Rc;

use crate::catalog::{Catalog, Column, Table};
use crate::evaluate::Ctx;
use crate::journal;
use crate::journal::{Applier, Op, Reader};
use crate::plan::{fail, Access, PExpr};
use crate::security;
use crate::value;
use crate::value::{Row, Ty, Value};
use crate::vfs::Disk;

/// The system tables.
pub const PENDING_TABLE: &str = "taulu_pending";
pub const REJECTED_TABLE: &str = "taulu_rejected";

fn column(name: &str, ty: Ty) -> Column {
    Column { name: name.to_string(), ty: ty, not_null: false, unique: false, default: Value::Null }
}

/// A database with nothing in it but the two system tables, which are empty.
pub fn empty_catalog() -> Catalog {
    let mut cat = Catalog::new();
    cat.create_system_table(PENDING_TABLE, vec![column("n", Ty::Int), column("sql", Ty::Text)]);
    cat.create_system_table(REJECTED_TABLE, vec![column("n", Ty::Int), column("reason", Ty::Text), column("sql", Ty::Text)]);
    cat
}

fn int_at(row: &Row, i: usize) -> int {
    match &row.v[i] {
        Value::Int(n) => *n,
        _ => 0,
    }
}

fn text_at(row: &Row, i: usize) -> string {
    match &row.v[i] {
        Value::Text(s) => s.to_string(),
        _ => String::new(),
    }
}

// ---- what a file says about copies

fn key_of(copy: int, seq: int) -> string {
    format!("{}:{}", copy, seq)
}

/// Of a server: `copies` has the user of copy i + 1, `decided` what became
/// of each transaction by `key_of`, "" when it was accepted or else the
/// reason, and `seqs` the decided transactions of copy i + 1 in order.
///
/// Of a local copy: its id `copy` (0 when the file is no local copy), its
/// user, the last `seq` it has given, the number of `pending` transactions,
/// the offset `at` where its last snapshot record starts and the offset
/// `from` where the records of the pending transactions start.
pub struct Ledger {
    pub copies: Vec<string>,
    decided: HashMap<String, string>,
    seqs: Vec<Vec<int>>,
    last_copy: int,
    last_seq: int,
    pub copy: int,
    pub user: string,
    pub seq: int,
    pub pending: int,
    pub at: int,
    pub from: int,
}

impl Ledger {
    pub fn new() -> Ledger {
        Ledger { copies: vec![], decided: HashMap::new(), seqs: vec![], last_copy: 0, last_seq: 0, copy: 0, user: String::new(), seq: 0, pending: 0, at: 0, from: 0 }
    }

    /// Takes note of an op without a table, from a record that starts at
    /// offset `start` and ends at `end`. At a snapshot the caller has emptied
    /// the catalog.
    pub fn note(&mut self, cat: &mut Catalog, op: &Op, start: int, end: int) {
        if op.kind == journal::COPY {
            self.copies.push(text_at(&op.row, 1));
        } else if op.kind == journal::TRANSACTION {
            if self.copy > 0 {
                self.seq = int_at(&op.row, 1);
            } else {
                self.last_copy = int_at(&op.row, 0);
                self.last_seq = int_at(&op.row, 1);
                self.decide("");
            }
        } else if op.kind == journal::REJECTED {
            self.decide(&text_at(&op.row, 0));
        } else if op.kind == journal::OUTCOME {
            self.last_copy = int_at(&op.row, 0);
            self.last_seq = int_at(&op.row, 1);
            self.decide(&text_at(&op.row, 2));
        } else if op.kind == journal::SNAPSHOT {
            self.copy = int_at(&op.row, 0);
            self.user = text_at(&op.row, 1);
            self.seq = int_at(&op.row, 2);
            self.pending = 0;
            self.at = start;
            self.from = end;
        } else if op.kind == journal::RETURNED {
            cat.load(cat.table(REJECTED_TABLE), &op.row);
        } else if op.kind == journal::SQL {
            self.add_pending(cat, &text_at(&op.row, 0));
        }
    }

    /// The last transaction noted was decided so; a new one takes its place
    /// among the decided ones of its copy, by seq.
    fn decide(&mut self, reason: &str) {
        let key = key_of(self.last_copy, self.last_seq);
        if !self.decided.contains_key(&key) && self.last_copy > 0 {
            while self.seqs.len() < self.last_copy as usize {
                self.seqs.push(vec![]);
            }
            let c = self.last_copy as usize - 1;
            self.seqs[c].push(self.last_seq);
            let mut i = self.seqs[c].len() - 1;
            while i > 0 && self.seqs[c][i - 1] > self.last_seq {
                self.seqs[c][i] = self.seqs[c][i - 1];
                i -= 1;
            }
            self.seqs[c][i] = self.last_seq;
        }
        self.decided.insert(key, reason.to_string());
    }

    /// What a compact file of the server says about copies: a `C` for every
    /// copy by id, then an `O` with the last outcome of every transaction
    /// decided, by copy and then by seq.
    pub fn compact_ops(&self) -> string {
        let mut out = String::new();
        for i in 0..self.copies.len() {
            out.push_str(&journal::value_op(journal::COPY, &value::row(vec![Value::Int(i as int + 1), value::text(&self.copies[i])])));
        }
        for i in 0..self.seqs.len() {
            let copy = i as int + 1;
            for seq in self.seqs[i].iter() {
                let reason = match self.decided.get(&key_of(copy, *seq)) {
                    Some(r) => r.clone(),
                    None => String::new(),
                };
                out.push_str(&journal::value_op(journal::OUTCOME, &value::row(vec![Value::Int(copy), Value::Int(*seq), value::text(&reason)])));
            }
        }
        out
    }

    /// What became of a transaction: "" or the reason; None when it is new.
    pub fn outcome(&self, copy: int, seq: int) -> Option<string> {
        match self.decided.get(&key_of(copy, seq)) {
            Some(reason) => Some(reason.clone()),
            None => None,
        }
    }

    fn add_pending(&mut self, cat: &mut Catalog, sql: &str) {
        self.pending += 1;
        cat.load(cat.table(PENDING_TABLE), &value::row(vec![Value::Int(self.pending), value::text(sql)]));
    }

    /// The payload of the next transaction of a local copy.
    pub fn pending_record(&self, sql: &str, ops: &str) -> string {
        let mut out = transaction_op(self.copy, self.seq + 1);
        out.push_str(&journal::value_op(journal::SQL, &value::row(vec![value::text(sql)])));
        out.push_str(ops);
        out
    }

    /// The transaction of `pending_record` is in the file.
    pub fn committed(&mut self, cat: &mut Catalog, sql: &str) {
        self.seq += 1;
        self.add_pending(cat, sql);
    }
}

fn transaction_op(copy: int, seq: int) -> string {
    journal::value_op(journal::TRANSACTION, &value::row(vec![Value::Int(copy), Value::Int(seq)]))
}

// ---- the server: trying a transaction

/// A change made by the transaction being tried.
struct Done {
    added: bool,
    table: int,
    slot: int,
    row: Row,
}

/// Tries transactions one after the other on a catalog inside one of its
/// transactions, so that no slot moves and the index of whole rows, made in
/// one pass, serves them all.
struct Trial {
    applier: Applier,
    ctx: Ctx,
    done: Vec<Done>,
}

/// Does the table have columns for these values?
fn fits(t: &Table, row: &Row) -> bool {
    if t.cols.len() != row.v.len() {
        return false;
    }
    for i in 0..t.cols.len() {
        let ok = match &row.v[i] {
            Value::Null => true,
            Value::Int(_) => t.cols[i].ty == Ty::Int,
            Value::Text(_) => t.cols[i].ty == Ty::Text,
        };
        if !ok {
            return false;
        }
    }
    true
}

impl Trial {
    fn new() -> Trial {
        Trial { applier: Applier::new(), ctx: Ctx::new(0, 0, 0), done: vec![] }
    }

    /// Applies the `+` and `-` ops of a record, all or none; "" or why not.
    /// The foreign keys are judged on all of them together.
    fn transaction(&mut self, cat: &mut Catalog, access: &Access, checks: &Vec<Vec<PExpr>>, ops: &Vec<Op>) -> string {
        cat.begin_statement();
        self.done = vec![];
        let mut reason = String::new();
        for op in ops.iter() {
            if reason == "" && (op.kind == journal::ADD || op.kind == journal::REMOVE) {
                reason = self.change(cat, access, checks, op);
            }
        }
        if reason == "" && !cat.keys_hold(cat.statement_start()) {
            reason = "constraint".to_string();
        }
        if reason != "" {
            let mut i = self.done.len();
            while i > 0 {
                i -= 1;
                let d = &self.done[i];
                if d.added {
                    self.applier.take_last(cat, d.table, &d.row);
                } else {
                    self.applier.give(cat, d.table, d.slot, &d.row);
                }
            }
        }
        cat.end_statement(reason == "");
        reason
    }

    /// Applies one op; "" or why not.
    fn change(&mut self, cat: &mut Catalog, access: &Access, checks: &Vec<Vec<PExpr>>, op: &Op) -> string {
        let table = cat.own_table(&op.table);
        if table < 0 || !fits(&cat.tables[table as usize], &op.row) {
            return "conflict".to_string();
        }
        let add = op.kind == journal::ADD;
        let mut slot = cat.tables[table as usize].rows.len() as int;
        if !add {
            slot = self.applier.take(cat, table, &op.row);
            if slot < 0 {
                return "conflict".to_string();
            }
        }
        // rows with equal values are all the same to a policy
        if !security::may_change(&mut self.ctx, cat, access, table, &op.row) {
            if !add {
                self.applier.give(cat, table, slot, &op.row);
            }
            return "permission".to_string();
        }
        if add {
            // an overflow in a CHECK breaks it too
            self.ctx.error = String::new();
            let kept = (table as usize) >= checks.len() || self.ctx.keeps(cat, &checks[table as usize], &op.row);
            if !kept || self.ctx.failed() || !cat.insert(table, &op.row) {
                return "constraint".to_string();
            }
            self.applier.give(cat, table, slot, &op.row);
        } else {
            cat.delete(table, slot);
        }
        self.done.push(Done { added: add, table: table, slot: slot, row: Rc::clone(&op.row) });
        String::new()
    }
}

/// A transaction that the server did not take, number `n` of those pushed.
pub struct Returned {
    pub n: int,
    pub reason: string,
    pub sql: string,
}

/// `records` are the new records of the server.
pub struct Pushed {
    pub accepted: int,
    pub returned: Vec<Returned>,
    pub records: string,
}

/// Tries the pending records of a copy in order as the user of `access`;
/// `checks` are the CHECK conditions of the tables by their number. A
/// transaction that was decided before is not tried again.
pub fn push(cat: &mut Catalog, ledger: &mut Ledger, access: &Access, checks: &Vec<Vec<PExpr>>, pending: &str) -> Pushed {
    let mut out = Pushed { accepted: 0, returned: vec![], records: String::new() };
    let mut reader = Reader::new(pending, 0);
    let mut trial = Trial::new();
    let mut n: int = 0;
    cat.begin();
    loop {
        let ops = match reader.next() {
            Some(list) => list,
            None => break,
        };
        if ops.len() < 2 || ops[0].kind != journal::TRANSACTION || ops[1].kind != journal::SQL {
            break;
        }
        n += 1;
        let copy = int_at(&ops[0].row, 0);
        let seq = int_at(&ops[0].row, 1);
        let reason = match ledger.outcome(copy, seq) {
            Some(before) => before,
            None => {
                let now = trial.transaction(cat, access, checks, &ops);
                ledger.note(cat, &ops[0], 0, 0);
                let mut payload = transaction_op(copy, seq);
                if now == "" {
                    for op in ops.iter() {
                        if op.kind == journal::ADD || op.kind == journal::REMOVE {
                            payload.push_str(&journal::row_op(op.kind, &op.table, &op.row));
                        }
                    }
                } else {
                    ledger.decide(&now);
                    payload.push_str(&journal::value_op(journal::REJECTED, &value::row(vec![value::text(&now)])));
                }
                out.records.push_str(&journal::record(&payload));
                now
            }
        };
        if reason == "" {
            out.accepted += 1;
        } else {
            out.returned.push(Returned { n: n, reason: reason, sql: text_at(&ops[1].row, 0) });
        }
    }
    cat.commit();
    out
}

// ---- the server: a snapshot

/// The payload of a snapshot for a copy of the user of `access`: the schema
/// and the rows that the user may read. `seq` is the last one of the copy.
pub fn snapshot(cat: &Catalog, access: &Access, copy: int, seq: int, returned: &Vec<Returned>) -> string {
    let mut out = journal::value_op(journal::SNAPSHOT, &value::row(vec![Value::Int(copy), value::text(&access.user), Value::Int(seq)]));
    for r in returned.iter() {
        out.push_str(&journal::value_op(journal::RETURNED, &value::row(vec![Value::Int(r.n), value::text(&r.reason), value::text(&r.sql)])));
    }
    for text in cat.definitions(&access.user).iter() {
        out.push_str(&journal::schema_op(text));
    }
    let mut ctx = Ctx::new(0, 0, 0);
    for name in cat.table_names().iter() {
        let table = cat.table(name);
        let t = &cat.tables[table as usize];
        for i in 0..t.rows.len() {
            if t.alive[i] && security::may_read(&mut ctx, cat, access, table, &t.rows[i]) {
                out.push_str(&journal::row_op(journal::ADD, name, &t.rows[i]));
            }
        }
    }
    out
}

// ---- SYNC

/// What a SYNC writes: `records` to the server, `snapshot` (a record) to the
/// copy; and the numbers of transactions accepted and rejected.
pub struct Exchange {
    pub records: string,
    pub snapshot: string,
    pub accepted: int,
    pub rejected: int,
}

/// One SYNC of the copy `own`, whose pending records are `pending`, with a
/// server. A file that is no copy yet is registered as one for the user of
/// `access`. `storage` when the server does not know the copy.
pub fn exchange(own: &Ledger, pending: &str, cat: &mut Catalog, server: &mut Ledger, access: &Access, checks: &Vec<Vec<PExpr>>) -> Result<Exchange, string> {
    let mut copy = own.copy;
    let mut records = String::new();
    if copy == 0 {
        copy = server.copies.len() as int + 1;
        server.copies.push(access.user.clone());
        records = journal::record(&journal::value_op(journal::COPY, &value::row(vec![Value::Int(copy), value::text(&access.user)])));
    } else if copy > server.copies.len() as int || server.copies[copy as usize - 1] != access.user {
        return Err(fail("storage"));
    }
    let pushed = push(cat, server, access, checks, pending);
    records.push_str(&pushed.records);
    let copied = journal::record(&snapshot(cat, access, copy, own.seq, &pushed.returned));
    Ok(Exchange { records: records, snapshot: copied, accepted: pushed.accepted, rejected: pushed.returned.len() as int })
}

/// Writes a SYNC to the file of the server and then to that of the copy, whose
/// records end at these offsets. When it stops in between, the copy still has
/// its pending transactions, and the server knows them. The new end of the
/// copy, or -1 when one of the two failed.
pub fn deliver(x: &Exchange, server: &Disk, server_end: int, copy: &Disk, copy_end: int) -> int {
    if x.records != "" && journal::append_records(server, server_end, &x.records) < 0 {
        return -1;
    }
    journal::append_records(copy, copy_end, &x.snapshot)
}
