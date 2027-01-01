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

/// The slots of a table by the values of some of its columns: chains of slots
/// by hash, linked both ways so that a slot leaves its chain at once. A slot
/// whose key has NULL is not in it. `hashes` is -1 for a slot that is not in it.
///
/// `id` is the number of the index in the catalog, -1 for the key of a UNIQUE
/// column. A `unique` index allows no two rows with equal keys. An index that
/// is not `live` has been dropped (or its creation taken back) and is empty.
pub struct KeyIndex {
    pub id: int,
    pub cols: Vec<int>,
    pub unique: bool,
    pub live: bool,
    heads: Vec<int>,
    next: Vec<int>,
    prev: Vec<int>,
    hashes: Vec<int>,
    count: usize,
}

/// The hash of the key of a row in these columns; -1 when one of them is NULL.
pub fn key_hash(row: &Row, cols: &Vec<int>) -> int {
    let mut h: int = 0;
    for c in cols.iter() {
        let v = &row.v[*c as usize];
        if value::is_null(v) {
            return -1;
        }
        h = (h * 31 + value::hash(v)) % value::PRIME;
    }
    h
}

/// The hash of a key given as values; -1 when one of them is NULL.
pub fn values_hash(vals: &Vec<Value>) -> int {
    let mut h: int = 0;
    for v in vals.iter() {
        if value::is_null(v) {
            return -1;
        }
        h = (h * 31 + value::hash(v)) % value::PRIME;
    }
    h
}

impl KeyIndex {
    pub fn new(id: int, cols: Vec<int>, unique: bool) -> KeyIndex {
        KeyIndex { id: id, cols: cols, unique: unique, live: true, heads: vec![-1; 8], next: vec![], prev: vec![], hashes: vec![], count: 0 }
    }

    /// Forgets every slot.
    fn clear(&mut self) {
        self.heads = vec![-1; 8];
        self.next = vec![];
        self.prev = vec![];
        self.hashes = vec![];
        self.count = 0;
    }

    fn link(&mut self, slot: usize, row: &Row) {
        let h = key_hash(row, &self.cols);
        if h < 0 {
            return;
        }
        while self.hashes.len() <= slot {
            self.hashes.push(-1);
            self.next.push(-1);
            self.prev.push(-1);
        }
        self.hashes[slot] = h;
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
        let first = self.heads[b];
        self.next[slot] = first;
        self.prev[slot] = -1;
        if first >= 0 {
            self.prev[first as usize] = slot as int;
        }
        self.heads[b] = slot as int;
    }

    fn unlink(&mut self, slot: usize) {
        if slot >= self.hashes.len() || self.hashes[slot] < 0 {
            return;
        }
        let b = self.hashes[slot] as usize % self.heads.len();
        let before = self.prev[slot];
        let after = self.next[slot];
        if before >= 0 {
            self.next[before as usize] = after;
        } else {
            self.heads[b] = after;
        }
        if after >= 0 {
            self.prev[after as usize] = before;
        }
        self.hashes[slot] = -1;
        self.count -= 1;
    }
}

/// A deleted row leaves its slot empty (`alive` false) until `compact`.
/// `keys` are the indexes of the table: first the keys of its UNIQUE columns,
/// then those made by CREATE INDEX.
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
                keys.push(KeyIndex::new(-1, vec![i as int], true));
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

    /// The number of the key index on exactly this one column, or -1.
    pub fn key_on(&self, col: int) -> int {
        for i in 0..self.keys.len() {
            if self.keys[i].live && self.keys[i].cols.len() == 1 && self.keys[i].cols[0] == col {
                return i as int;
            }
        }
        -1
    }

    /// Is the column in some index?
    pub fn indexed(&self, col: int) -> bool {
        for k in self.keys.iter() {
            if k.live && k.cols.contains(&col) {
                return true;
            }
        }
        false
    }

    /// The number of the key index with this id, or -1.
    pub fn key_by_id(&self, id: int) -> int {
        for i in 0..self.keys.len() {
            if self.keys[i].id == id {
                return i as int;
            }
        }
        -1
    }

    /// The number of the first UNIQUE index, or -1.
    pub fn unique_key(&self) -> int {
        for i in 0..self.keys.len() {
            if self.keys[i].live && self.keys[i].unique {
                return i as int;
            }
        }
        -1
    }

    /// The values of the columns of key index `key` in a row.
    pub fn key_values(&self, key: int, row: &Row) -> Vec<Value> {
        let mut vals: Vec<Value> = Vec::new();
        for c in self.keys[key as usize].cols.iter() {
            vals.push(row.v[*c as usize].clone());
        }
        vals
    }

    fn matches(&self, index: &KeyIndex, slot: usize, vals: &Vec<Value>) -> bool {
        let row = &self.rows[slot];
        for i in 0..index.cols.len() {
            if value::compare(&row.v[index.cols[i] as usize], &vals[i]) != 0 {
                return false;
            }
        }
        true
    }

    /// The slots whose rows have `vals` in the columns of key index `key`, at
    /// most `most` of them when that is not -1. NULL finds nothing.
    pub fn lookup(&self, key: int, vals: &Vec<Value>, most: int) -> Vec<int> {
        let mut out: Vec<int> = Vec::new();
        let h = values_hash(vals);
        if h < 0 {
            return out;
        }
        let index = &self.keys[key as usize];
        let mut s = index.heads[h as usize % index.heads.len()];
        while s >= 0 && (most < 0 || (out.len() as int) < most) {
            let slot = s as usize;
            if index.hashes[slot] == h && self.matches(index, slot, vals) {
                out.push(s);
            }
            s = index.next[slot];
        }
        out
    }

    /// A slot whose row has `vals` in the columns of key index `key`, or -1.
    pub fn find_key(&self, key: int, vals: &Vec<Value>) -> int {
        let found = self.lookup(key, vals, 1);
        if found.len() > 0 {
            found[0]
        } else {
            -1
        }
    }

    /// The slot whose row has `v` in the one column of key index `key`, or -1.
    pub fn find(&self, key: int, v: &Value) -> int {
        self.find_key(key, &vec![v.clone()])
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
            if self.keys[k].live && self.keys[k].unique {
                let vals = self.key_values(k as int, row);
                if self.find_key(k as int, &vals) >= 0 {
                    return false;
                }
            }
        }
        true
    }

    fn link(&mut self, slot: usize) {
        let row = Rc::clone(&self.rows[slot]);
        for k in 0..self.keys.len() {
            if self.keys[k].live {
                self.keys[k].link(slot, &row);
            }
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

    /// Fills key index `key` from the live rows, in one pass. With `check`
    /// false when two rows have the same key in a UNIQUE index; then the
    /// index stays empty.
    fn fill(&mut self, key: usize, check: bool) -> bool {
        self.keys[key].clear();
        for s in 0..self.rows.len() {
            if self.alive[s] {
                if check {
                    let vals = self.key_values(key as int, &self.rows[s]);
                    if self.find_key(key as int, &vals) >= 0 {
                        self.keys[key].clear();
                        return false;
                    }
                }
                let row = Rc::clone(&self.rows[s]);
                self.keys[key].link(s, &row);
            }
        }
        true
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
            self.keys[k].clear();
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

/// An index made by CREATE INDEX: its table and name.
pub struct IndexEntry {
    pub table: int,
    pub name: string,
}

/// `names` has 3 * i for table i, 3 * i + 1 for view i and 3 * i + 2 for
/// index i. Dropped ones stay in the lists without a name.
pub struct Catalog {
    pub tables: Vec<Table>,
    pub views: Vec<View>,
    pub indexes: Vec<IndexEntry>,
    names: HashMap<String, int>,
    undo: Vec<Undo>,
    in_transaction: bool,
    mark: usize,
}

impl Catalog {
    pub fn new() -> Catalog {
        Catalog { tables: vec![], views: vec![], indexes: vec![], names: HashMap::new(), undo: vec![], in_transaction: false, mark: 0 }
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
        if e >= 0 && e % 3 == 0 {
            e / 3
        } else {
            -1
        }
    }

    /// The number of the view, or -1.
    pub fn view(&self, name: &str) -> int {
        let e = self.entry(name);
        if e >= 0 && e % 3 == 1 {
            e / 3
        } else {
            -1
        }
    }

    /// The number of the index, or -1.
    pub fn index(&self, name: &str) -> int {
        let e = self.entry(name);
        if e >= 0 && e % 3 == 2 {
            e / 3
        } else {
            -1
        }
    }

    /// The key index of an index in the keys of its table.
    fn index_key(&self, index: int) -> usize {
        let t = &self.tables[self.indexes[index as usize].table as usize];
        t.key_by_id(index) as usize
    }

    // ---- changes; the caller has checked names and types

    fn log(&mut self, change: Change, object: int, slot: int, row: Row, name: &str) {
        self.undo.push(Undo { change: change, object: object, slot: slot, row: row, name: name.to_string() });
    }

    pub fn create_table(&mut self, name: &str, cols: Vec<Column>) {
        let e = self.tables.len() as int * 3;
        self.tables.push(Table::new(cols));
        self.names.insert(name.to_string(), e);
        self.log(Change::Created, e, 0, value::row(vec![]), name);
    }

    pub fn create_view(&mut self, name: &str, cols: Vec<string>, query: Rc<Query>) {
        let e = self.views.len() as int * 3 + 1;
        self.views.push(View { cols: cols, query: query });
        self.names.insert(name.to_string(), e);
        self.log(Change::Created, e, 0, value::row(vec![]), name);
    }

    /// Makes an index of a table on these columns from its rows, in one pass.
    /// With `check`, false when its rows break a UNIQUE index; then nothing
    /// is made.
    pub fn create_index(&mut self, name: &str, table: int, cols: Vec<int>, unique: bool, check: bool) -> bool {
        let id = self.indexes.len() as int;
        let t = &mut self.tables[table as usize];
        t.keys.push(KeyIndex::new(id, cols, unique));
        let key = t.keys.len() - 1;
        if !t.fill(key, check && unique) {
            t.keys.pop();
            return false;
        }
        self.indexes.push(IndexEntry { table: table, name: name.to_string() });
        let e = id * 3 + 2;
        self.names.insert(name.to_string(), e);
        self.log(Change::Created, e, 0, value::row(vec![]), name);
        true
    }

    /// Drops the index of that name; it is empty until a ROLLBACK fills it again.
    pub fn drop_index(&mut self, name: &str) {
        let index = self.index(name);
        let key = self.index_key(index);
        let table = self.indexes[index as usize].table as usize;
        let t = &mut self.tables[table];
        t.keys[key].live = false;
        t.keys[key].clear();
        self.drop_name(name);
    }

    /// Drops the table or view of that name; a table with its indexes.
    pub fn drop_name(&mut self, name: &str) {
        let e = self.entry(name);
        if e % 3 == 0 {
            for i in 0..self.indexes.len() {
                if self.indexes[i].table == e / 3 {
                    let index = self.indexes[i].name.clone();
                    if self.index(&index) == i as int {
                        self.drop_name(&index);
                    }
                }
            }
        }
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
                if object % 3 == 2 {
                    let key = self.index_key(object / 3);
                    let table = self.indexes[object as usize / 3].table as usize;
                    let t = &mut self.tables[table];
                    t.keys[key].live = false;
                    t.keys[key].clear();
                }
            } else if change == Change::Dropped {
                let name = self.undo[last].name.clone();
                self.names.insert(name, object);
                if object % 3 == 2 {
                    let key = self.index_key(object / 3);
                    let table = self.indexes[object as usize / 3].table as usize;
                    let t = &mut self.tables[table];
                    if !t.keys[key].live {
                        t.keys[key].live = true;
                        t.fill(key, false);
                    }
                }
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
            } else if change == Change::Dropped && object % 3 == 0 {
                self.tables[object as usize / 3] = Table::new(vec![]);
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
