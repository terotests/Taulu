//! Tables with their rows, constraints and key indexes; views; undoing changes.
//!
//! Instead of a copy for ROLLBACK the catalog keeps a log of changes. The same
//! log takes back what a failed statement did, so neither costs more than the
//! changes themselves.
use ranger::prelude::*;
use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::Query;
use crate::value;
use crate::value::{Row, Ty, Value};

pub struct Column {
    pub name: string,
    pub ty: Ty,
    pub not_null: bool,
    pub unique: bool,
    pub default: Value,
}

/// The slots of a table by the value of one column: chains of slots by hash.
/// `hashes` is -1 for a slot that is not in it (NULL or no row).
pub struct KeyIndex {
    pub col: int,
    heads: Vec<int>,
    next: Vec<int>,
    hashes: Vec<int>,
    count: usize,
}

impl KeyIndex {
    fn new(col: int) -> KeyIndex {
        KeyIndex { col: col, heads: vec![-1; 8], next: vec![], hashes: vec![], count: 0 }
    }

    fn link(&mut self, slot: usize, v: &Value) {
        if value::is_null(v) {
            return;
        }
        while self.hashes.len() <= slot {
            self.hashes.push(-1);
            self.next.push(-1);
        }
        self.hashes[slot] = value::hash(v);
        self.count += 1;
        if self.count > self.heads.len() {
            self.heads = vec![-1; self.heads.len() * 4];
            for s in 0..self.hashes.len() {
                if self.hashes[s] >= 0 {
                    self.chain(s);
                }
            }
        } else {
            self.chain(slot);
        }
    }

    fn chain(&mut self, slot: usize) {
        let b = self.hashes[slot] as usize % self.heads.len();
        self.next[slot] = self.heads[b];
        self.heads[b] = slot as int;
    }

    fn unlink(&mut self, slot: usize) {
        if slot >= self.hashes.len() || self.hashes[slot] < 0 {
            return;
        }
        let b = self.hashes[slot] as usize % self.heads.len();
        let after = self.next[slot];
        if self.heads[b] == slot as int {
            self.heads[b] = after;
        } else {
            let mut s = self.heads[b] as usize;
            while self.next[s] != slot as int {
                s = self.next[s] as usize;
            }
            self.next[s] = after;
        }
        self.hashes[slot] = -1;
        self.count -= 1;
    }
}

/// A deleted row leaves its slot empty (`alive` false) until `compact`.
pub struct Table {
    pub cols: Vec<Column>,
    pub rows: Vec<Row>,
    pub alive: Vec<bool>,
    pub keys: Vec<KeyIndex>,
    dead: usize,
}

impl Table {
    pub fn new(cols: Vec<Column>) -> Table {
        let mut keys: Vec<KeyIndex> = Vec::new();
        for i in 0..cols.len() {
            if cols[i].unique {
                keys.push(KeyIndex::new(i as int));
            }
        }
        Table { cols: cols, rows: vec![], alive: vec![], keys: keys, dead: 0 }
    }

    pub fn column(&self, name: &str) -> int {
        for i in 0..self.cols.len() {
            if self.cols[i].name == name {
                return i as int;
            }
        }
        -1
    }

    /// The number of the key index on a column, or -1.
    pub fn key_on(&self, col: int) -> int {
        for i in 0..self.keys.len() {
            if self.keys[i].col == col {
                return i as int;
            }
        }
        -1
    }

    /// The slot whose row has `v` in the column of key index `key`, or -1.
    pub fn find(&self, key: int, v: &Value) -> int {
        if value::is_null(v) {
            return -1;
        }
        let index = &self.keys[key as usize];
        let h = value::hash(v);
        let mut s = index.heads[h as usize % index.heads.len()];
        while s >= 0 {
            let slot = s as usize;
            if index.hashes[slot] == h && value::compare(&self.rows[slot].v[index.col as usize], v) == 0 {
                return s;
            }
            s = index.next[slot];
        }
        -1
    }

    fn nulls_ok(&self, row: &Row) -> bool {
        for i in 0..self.cols.len() {
            if self.cols[i].not_null && value::is_null(&row.v[i]) {
                return false;
            }
        }
        true
    }

    fn keys_free(&self, row: &Row) -> bool {
        for k in 0..self.keys.len() {
            let col = self.keys[k].col as usize;
            if self.find(k as int, &row.v[col]) >= 0 {
                return false;
            }
        }
        true
    }

    fn link(&mut self, slot: usize) {
        let row = Rc::clone(&self.rows[slot]);
        for k in 0..self.keys.len() {
            let col = self.keys[k].col as usize;
            self.keys[k].link(slot, &row.v[col]);
        }
    }

    fn unlink(&mut self, slot: usize) {
        for k in 0..self.keys.len() {
            self.keys[k].unlink(slot);
        }
    }

    fn set_alive(&mut self, slot: usize, alive: bool) {
        self.alive[slot] = alive;
        if alive {
            self.dead -= 1;
            self.link(slot);
        } else {
            self.dead += 1;
            self.unlink(slot);
        }
    }

    /// Drops the empty slots when they are more than half.
    fn compact(&mut self) {
        if self.dead * 2 <= self.rows.len() {
            return;
        }
        let mut rows: Vec<Row> = Vec::new();
        let mut alive: Vec<bool> = Vec::new();
        for s in 0..self.rows.len() {
            if self.alive[s] {
                rows.push(Rc::clone(&self.rows[s]));
                alive.push(true);
            }
        }
        self.rows = rows;
        self.alive = alive;
        self.dead = 0;
        for k in 0..self.keys.len() {
            let col = self.keys[k].col;
            self.keys[k] = KeyIndex::new(col);
        }
        for s in 0..self.rows.len() {
            self.link(s);
        }
    }
}

/// What the running statement did to the rows of a table, in order: the rows
/// it took away and the rows it put in (an UPDATE does both for each row).
pub struct Changes {
    pub removed: Vec<Row>,
    pub added: Vec<Row>,
}

pub struct View {
    pub cols: Vec<string>,
    pub query: Rc<Query>,
}

#[derive(Clone, Copy, PartialEq)]
enum Change {
    Inserted,
    Deleted,
    Updated,
    Created,
    Dropped,
}

/// `object` is a table, or for `Created` and `Dropped` an entry of `names`.
struct Undo {
    change: Change,
    object: int,
    slot: int,
    row: Row,
    name: string,
}

/// `names` has 2 * i for table i and 2 * i + 1 for view i. Dropped ones stay
/// in the lists without a name.
pub struct Catalog {
    pub tables: Vec<Table>,
    pub views: Vec<View>,
    names: HashMap<String, int>,
    undo: Vec<Undo>,
    in_transaction: bool,
    mark: usize,
}

impl Catalog {
    pub fn new() -> Catalog {
        Catalog { tables: vec![], views: vec![], names: HashMap::new(), undo: vec![], in_transaction: false, mark: 0 }
    }

    fn entry(&self, name: &str) -> int {
        match self.names.get(name) {
            Some(e) => *e,
            None => -1,
        }
    }

    pub fn exists(&self, name: &str) -> bool {
        self.entry(name) >= 0
    }

    /// The number of the table, or -1.
    pub fn table(&self, name: &str) -> int {
        let e = self.entry(name);
        if e >= 0 && e % 2 == 0 {
            e / 2
        } else {
            -1
        }
    }

    /// The number of the view, or -1.
    pub fn view(&self, name: &str) -> int {
        let e = self.entry(name);
        if e >= 0 && e % 2 == 1 {
            e / 2
        } else {
            -1
        }
    }

    // ---- changes; the caller has checked names and types

    fn log(&mut self, change: Change, object: int, slot: int, row: Row, name: &str) {
        self.undo.push(Undo { change: change, object: object, slot: slot, row: row, name: name.to_string() });
    }

    pub fn create_table(&mut self, name: &str, cols: Vec<Column>) {
        let e = self.tables.len() as int * 2;
        self.tables.push(Table::new(cols));
        self.names.insert(name.to_string(), e);
        self.log(Change::Created, e, 0, value::row(vec![]), name);
    }

    pub fn create_view(&mut self, name: &str, cols: Vec<string>, query: Rc<Query>) {
        let e = self.views.len() as int * 2 + 1;
        self.views.push(View { cols: cols, query: query });
        self.names.insert(name.to_string(), e);
        self.log(Change::Created, e, 0, value::row(vec![]), name);
    }

    /// Drops the table or view of that name.
    pub fn drop_name(&mut self, name: &str) {
        let e = self.entry(name);
        self.names.remove(name);
        self.log(Change::Dropped, e, 0, value::row(vec![]), name);
    }

    /// False when a constraint does not allow the row.
    pub fn insert(&mut self, table: int, row: &Row) -> bool {
        let t = &mut self.tables[table as usize];
        if !t.nulls_ok(row) || !t.keys_free(row) {
            return false;
        }
        let slot = t.rows.len();
        t.rows.push(Rc::clone(row));
        t.alive.push(true);
        t.link(slot);
        self.log(Change::Inserted, table, slot as int, Rc::clone(row), "");
        true
    }

    pub fn delete(&mut self, table: int, slot: int) {
        let t = &mut self.tables[table as usize];
        let row = Rc::clone(&t.rows[slot as usize]);
        t.set_alive(slot as usize, false);
        self.log(Change::Deleted, table, slot, row, "");
    }

    /// Puts `rows` into `slots`; keys are judged when all are in place.
    pub fn update(&mut self, table: int, slots: &Vec<int>, rows: &Vec<Row>) -> bool {
        for i in 0..slots.len() {
            let slot = slots[i] as usize;
            let t = &mut self.tables[table as usize];
            let old = Rc::clone(&t.rows[slot]);
            t.unlink(slot);
            t.rows[slot] = Rc::clone(&rows[i]);
            self.log(Change::Updated, table, slots[i], old, "");
        }
        let t = &mut self.tables[table as usize];
        for i in 0..slots.len() {
            if !t.nulls_ok(&rows[i]) || !t.keys_free(&rows[i]) {
                return false;
            }
            t.link(slots[i] as usize);
        }
        true
    }

    // ---- rows read from the database file: checked when they were first
    // stored, and never taken back

    /// Adds a row without checking it.
    pub fn load(&mut self, table: int, row: &Row) {
        let t = &mut self.tables[table as usize];
        let slot = t.rows.len();
        t.rows.push(Rc::clone(row));
        t.alive.push(true);
        t.link(slot);
    }

    /// Takes the row of a slot away; `tidy` drops the empty slots.
    pub fn unload(&mut self, table: int, slot: int) {
        self.tables[table as usize].set_alive(slot as usize, false);
    }

    pub fn tidy(&mut self, table: int) {
        self.tables[table as usize].compact();
    }

    /// The changes of the running statement to rows.
    pub fn changes(&self) -> Changes {
        let mut out = Changes { removed: vec![], added: vec![] };
        for i in self.mark..self.undo.len() {
            let u = &self.undo[i];
            if u.change == Change::Inserted {
                out.added.push(Rc::clone(&u.row));
            } else if u.change == Change::Deleted {
                out.removed.push(Rc::clone(&u.row));
            } else if u.change == Change::Updated {
                out.removed.push(Rc::clone(&u.row));
                out.added.push(Rc::clone(&self.tables[u.object as usize].rows[u.slot as usize]));
            }
        }
        out
    }

    // ---- statements and transactions

    pub fn in_transaction(&self) -> bool {
        self.in_transaction
    }

    fn undo_to(&mut self, mark: usize) {
        while self.undo.len() > mark {
            let last = self.undo.len() - 1;
            let change = self.undo[last].change;
            let object = self.undo[last].object;
            if change == Change::Created {
                let name = self.undo[last].name.clone();
                self.names.remove(&name);
            } else if change == Change::Dropped {
                let name = self.undo[last].name.clone();
                self.names.insert(name, object);
            } else {
                let slot = self.undo[last].slot as usize;
                let row = Rc::clone(&self.undo[last].row);
                let t = &mut self.tables[object as usize];
                if change == Change::Updated {
                    t.unlink(slot);
                    t.rows[slot] = row;
                    t.link(slot);
                } else if change == Change::Deleted {
                    t.set_alive(slot, true);
                } else {
                    t.unlink(slot);
                    t.rows.pop();
                    t.alive.pop();
                }
            }
            self.undo.pop();
        }
    }

    /// Forgets the log, and with it what was dropped.
    fn settle(&mut self) {
        for i in 0..self.undo.len() {
            let change = self.undo[i].change;
            let object = self.undo[i].object;
            if change == Change::Deleted {
                self.tables[object as usize].compact();
            } else if change == Change::Dropped && object % 2 == 0 {
                self.tables[object as usize / 2] = Table::new(vec![]);
            }
        }
        self.undo.clear();
    }

    pub fn begin_statement(&mut self) {
        self.mark = self.undo.len();
    }

    /// Keeps what the statement changed, or takes it back.
    pub fn end_statement(&mut self, ok: bool) {
        if !ok {
            self.undo_to(self.mark);
        }
        if !self.in_transaction {
            self.settle();
        }
    }

    /// False inside a transaction.
    pub fn begin(&mut self) -> bool {
        if self.in_transaction {
            return false;
        }
        self.in_transaction = true;
        true
    }

    /// Ends the transaction; false when there is none.
    pub fn commit(&mut self) -> bool {
        if !self.in_transaction {
            return false;
        }
        self.in_transaction = false;
        self.settle();
        true
    }

    pub fn rollback(&mut self) -> bool {
        if !self.in_transaction {
            return false;
        }
        self.undo_to(0);
        self.in_transaction = false;
        true
    }
}
