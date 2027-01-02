//! Tables with their rows, constraints and key indexes; views; roles, users and
//! policies as they were made; undoing changes.
//!
//! Instead of a copy for ROLLBACK the catalog keeps a log of changes. The same
//! log takes back what a failed statement did, so neither costs more than the
//! changes themselves.
use ranger::prelude::*;
use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::{Action, Expr, Query};
use crate::value;
use crate::value::{KeyTable, Row, Ty, Value};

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
/// column and -2 for the key of a foreign key. A `unique` index allows no two rows with equal keys. An index that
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

/// A foreign key of a child table: its columns `cols` refer to the columns of
/// key index `key` of table `parent`, in the order of that index.
pub struct ForeignKey {
    pub cols: Vec<int>,
    pub parent: int,
    pub key: int,
    pub on_delete: Action,
    pub on_update: Action,
}

/// A deleted row leaves its slot empty (`alive` false) until `compact`.
/// `keys` are the indexes of the table: first the keys of its UNIQUE columns,
/// then those made by CREATE INDEX. `primary` is the column of the PRIMARY
/// KEY or -1; `checks` are the CHECK conditions and `foreign` the foreign keys.
pub struct Table {
    pub name: string,
    pub cols: Vec<Column>,
    pub primary: int,
    pub checks: Vec<Rc<Expr>>,
    pub foreign: Vec<ForeignKey>,
    pub rows: Vec<Row>,
    pub alive: Vec<bool>,
    pub keys: Vec<KeyIndex>,
    /// filled by the engine, never by a statement
    pub system: bool,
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
        Table { name: String::new(), cols: cols, primary: -1, checks: vec![], foreign: vec![], rows: vec![], alive: vec![], keys: keys, system: false, dead: 0 }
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

    /// The number of the live UNIQUE key index on exactly these columns, in
    /// any order, or -1.
    pub fn unique_on(&self, cols: &Vec<int>) -> int {
        for i in 0..self.keys.len() {
            let k = &self.keys[i];
            if k.live && k.unique && k.cols.len() == cols.len() {
                let mut all = true;
                for c in cols.iter() {
                    all = all && k.cols.contains(c);
                }
                if all {
                    return i as int;
                }
            }
        }
        -1
    }

    /// The number of a live key index on exactly these columns, in any order, or -1.
    pub fn index_on(&self, cols: &Vec<int>) -> int {
        for i in 0..self.keys.len() {
            let k = &self.keys[i];
            if k.live && k.cols.len() == cols.len() {
                let mut all = true;
                for c in cols.iter() {
                    all = all && k.cols.contains(c);
                }
                if all {
                    return i as int;
                }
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

/// What the running statement did to the rows of the tables, in order: the
/// rows it took away and the rows it put in (an UPDATE does both for each
/// row), with the numbers of their tables.
pub struct Changes {
    pub removed: Vec<Row>,
    pub removed_from: Vec<int>,
    pub added: Vec<Row>,
    pub added_to: Vec<int>,
}

/// A row of table `table` that changed: `old` is its row before when it
/// `had` one, `new` its row now when it is `alive`.
pub struct Touch {
    pub table: int,
    pub had: bool,
    pub old: Row,
    pub alive: bool,
    pub new: Row,
}

pub struct View {
    pub cols: Vec<string>,
    pub query: Rc<Query>,
}

/// The roles of a user made by CREATE USER.
pub struct User {
    pub roles: Vec<string>,
}

/// A policy of table number `table`, which is named `on`. `all`: also for
/// changing rows.
pub struct Policy {
    pub name: string,
    pub on: string,
    pub table: int,
    pub all: bool,
    pub roles: Vec<string>,
    pub cond: Rc<Expr>,
}

/// The CREATE statement that made an object, as written.
struct Definition {
    key: string,
    object: int,
    text: string,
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

/// An object is a number: `KINDS` times its place in the list of its kind,
/// plus the kind.
const KINDS: int = 6;
const TABLE: int = 0;
const VIEW: int = 1;
const INDEX: int = 2;
const ROLE: int = 3;
const USER: int = 4;
const POLICY: int = 5;

/// Roles, users and the policies of each table have names of their own, so
/// their keys in `names` hold a character that no name has.
fn role_key(name: &str) -> string {
    format!("role:{}", name)
}

fn user_key(name: &str) -> string {
    format!("user:{}", name)
}

fn policy_key(table: &str, name: &str) -> string {
    format!("policy:{}:{}", table, name)
}

/// `names` has the object of every key that exists: the name of a table, view
/// or index, or the key of a role, user or policy. Dropped ones stay in the
/// lists without a name. `definitions` are in the order of the CREATEs, and
/// `schema` counts the changes of names.
pub struct Catalog {
    pub tables: Vec<Table>,
    pub views: Vec<View>,
    pub indexes: Vec<IndexEntry>,
    pub roles: Vec<string>,
    pub users: Vec<User>,
    pub policies: Vec<Policy>,
    pub schema: int,
    definitions: Vec<Definition>,
    names: HashMap<String, int>,
    undo: Vec<Undo>,
    in_transaction: bool,
    mark: usize,
}

impl Catalog {
    pub fn new() -> Catalog {
        Catalog { tables: vec![], views: vec![], indexes: vec![], roles: vec![], users: vec![], policies: vec![], schema: 0, definitions: vec![], names: HashMap::new(), undo: vec![], in_transaction: false, mark: 0 }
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

    /// The place of the object with that key in the list of its kind, or -1.
    fn place(&self, key: &str, kind: int) -> int {
        let e = self.entry(key);
        if e >= 0 && e % KINDS == kind {
            e / KINDS
        } else {
            -1
        }
    }

    /// The number of the table, or -1.
    pub fn table(&self, name: &str) -> int {
        self.place(name, TABLE)
    }

    /// The number of a table that statements may change, or -1.
    pub fn own_table(&self, name: &str) -> int {
        let t = self.table(name);
        if t >= 0 && self.tables[t as usize].system {
            return -1;
        }
        t
    }

    /// The number of the view, or -1.
    pub fn view(&self, name: &str) -> int {
        self.place(name, VIEW)
    }

    /// The number of the index, or -1.
    pub fn index(&self, name: &str) -> int {
        self.place(name, INDEX)
    }

    /// The number of the role, or -1.
    pub fn role(&self, name: &str) -> int {
        self.place(&role_key(name), ROLE)
    }

    /// The number of the user, or -1.
    pub fn user(&self, name: &str) -> int {
        self.place(&user_key(name), USER)
    }

    /// The number of the policy of that name on a table, or -1.
    pub fn policy(&self, table: &str, name: &str) -> int {
        self.place(&policy_key(table, name), POLICY)
    }

    /// Does the policy with this number still exist?
    pub fn is_policy(&self, policy: int) -> bool {
        let p = &self.policies[policy as usize];
        self.policy(&p.on, &p.name) == policy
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

    /// The names of the tables made by CREATE TABLE, in the order they were made.
    pub fn table_names(&self) -> Vec<string> {
        let mut out: Vec<string> = Vec::new();
        for d in self.definitions.iter() {
            if d.object % KINDS == TABLE && self.entry(&d.key) == d.object {
                out.push(d.key.clone());
            }
        }
        out
    }

    /// Gives a new object its key.
    fn created(&mut self, key: &str, object: int) {
        self.names.insert(key.to_string(), object);
        self.schema += 1;
        self.log(Change::Created, object, 0, value::row(vec![]), key);
    }

    /// Takes the key of an object away.
    fn dropped(&mut self, key: &str) {
        let e = self.entry(key);
        self.names.remove(key);
        self.schema += 1;
        self.log(Change::Dropped, e, 0, value::row(vec![]), key);
    }

    /// Keeps the text of the CREATE statement that has just made an object.
    pub fn define(&mut self, text: &str) {
        let last = self.undo.len() - 1;
        let key = self.undo[last].name.clone();
        let object = self.undo[last].object;
        self.definitions.push(Definition { key: key, object: object, text: text.to_string() });
    }

    /// The CREATE statements of what exists, in the order it was made: all
    /// tables, views, indexes, roles and policies, and of the users only `user`.
    pub fn definitions(&self, user: &str) -> Vec<string> {
        let own = user_key(user);
        let mut out: Vec<string> = Vec::new();
        for d in self.definitions.iter() {
            if self.entry(&d.key) == d.object && (d.object % KINDS != USER || d.key == own) {
                out.push(d.text.clone());
            }
        }
        out
    }

    /// The CREATE statements of everything that exists, in the order it was made.
    pub fn every_definition(&self) -> Vec<string> {
        let mut out: Vec<string> = Vec::new();
        for d in self.definitions.iter() {
            if self.entry(&d.key) == d.object {
                out.push(d.text.clone());
            }
        }
        out
    }

    pub fn create_table(&mut self, name: &str, cols: Vec<Column>) {
        let e = self.tables.len() as int * KINDS + TABLE;
        let mut t = Table::new(cols);
        t.name = name.to_string();
        self.tables.push(t);
        self.created(name, e);
    }

    /// Does table number `table` exist (not dropped, nor its creation taken back)?
    pub fn is_table(&self, table: int) -> bool {
        self.table(&self.tables[table as usize].name) == table
    }

    /// The foreign keys that refer to a table, as (child table, number of the
    /// key in the child); the tables that do not exist left out.
    pub fn children(&self, parent: int) -> Vec<Vec<int>> {
        let mut out: Vec<Vec<int>> = Vec::new();
        for t in 0..self.tables.len() {
            for f in 0..self.tables[t].foreign.len() {
                if self.tables[t].foreign[f].parent == parent && self.is_table(t as int) {
                    out.push(vec![t as int, f as int]);
                }
            }
        }
        out
    }

    /// Gives table number `table` its foreign keys and, for each one without
    /// an index on exactly its columns, a key index that finds the rows that
    /// refer to a parent key.
    pub fn refer(&mut self, table: int, foreign: Vec<ForeignKey>) {
        let t = &mut self.tables[table as usize];
        for f in foreign.iter() {
            if t.index_on(&f.cols) < 0 {
                t.keys.push(KeyIndex::new(-2, f.cols.clone(), false));
                let key = t.keys.len() - 1;
                t.fill(key, false);
            }
        }
        t.foreign = foreign;
    }

    /// Does another table refer to this one?
    pub fn referenced(&self, table: int) -> bool {
        for c in self.children(table).iter() {
            if c[0] != table {
                return true;
            }
        }
        false
    }

    /// Does a foreign key refer to the columns of this index?
    pub fn index_in_use(&self, index: int) -> bool {
        let table = self.indexes[index as usize].table;
        let key = self.index_key(index) as int;
        for c in self.children(table).iter() {
            if self.tables[c[0] as usize].foreign[c[1] as usize].key == key {
                return true;
            }
        }
        false
    }

    /// The key of foreign key `f` of table `child` in a row of the child, in
    /// the order of the parent's key index.
    pub fn child_key(&self, child: int, f: int, row: &Row) -> Row {
        let mut vals: Vec<Value> = Vec::new();
        for c in self.tables[child as usize].foreign[f as usize].cols.iter() {
            vals.push(row.v[*c as usize].clone());
        }
        value::row(vals)
    }

    /// The key that foreign key `f` of table `child` refers to in a row of the parent.
    pub fn parent_key(&self, child: int, f: int, row: &Row) -> Row {
        let fk = &self.tables[child as usize].foreign[f as usize];
        value::row(self.tables[fk.parent as usize].key_values(fk.key, row))
    }

    /// Does the parent table have a row with this key of foreign key `f` of
    /// table `child`? A key with NULL needs none.
    pub fn parent_has(&self, child: int, f: int, key: &Row) -> bool {
        if value::has_null(key) {
            return true;
        }
        let fk = &self.tables[child as usize].foreign[f as usize];
        self.tables[fk.parent as usize].find_key(fk.key, &key.v) >= 0
    }

    /// The live slots of table `child` whose key of foreign key `f` is one of
    /// `keys`: through an index of the child on exactly the key's columns, or
    /// else in one pass over the table.
    pub fn referring(&self, child: int, f: int, keys: &KeyTable) -> Vec<int> {
        let mut out: Vec<int> = Vec::new();
        let t = &self.tables[child as usize];
        let cols = &t.foreign[f as usize].cols;
        let index = t.index_on(cols);
        if index >= 0 {
            for key in keys.keys.iter() {
                // the key in the order of the index
                let mut vals: Vec<Value> = Vec::new();
                for c in t.keys[index as usize].cols.iter() {
                    for j in 0..cols.len() {
                        if cols[j] == *c {
                            vals.push(key.v[j].clone());
                        }
                    }
                }
                for s in t.lookup(index, &vals, -1).iter() {
                    out.push(*s);
                }
            }
            return out;
        }
        for s in 0..t.rows.len() {
            if t.alive[s] {
                let key = self.child_key(child, f, &t.rows[s]);
                if !value::has_null(&key) && keys.find(&key) >= 0 {
                    out.push(s as int);
                }
            }
        }
        out
    }

    /// Does any table that exists have a foreign key?
    pub fn has_foreign(&self) -> bool {
        for t in 0..self.tables.len() {
            if self.tables[t].foreign.len() > 0 && self.is_table(t as int) {
                return true;
            }
        }
        false
    }

    /// Does every foreign key hold after the changes made since the log had
    /// `from` entries? Each row added or changed has its parent rows, and no
    /// row refers to a key that a removed or changed row had and no row has now.
    pub fn keys_hold(&self, from: usize) -> bool {
        if !self.has_foreign() {
            return true;
        }
        let touched = self.touched(from);
        let mut parents: Vec<int> = Vec::new();
        for t in touched.iter() {
            if t.alive {
                for f in 0..self.tables[t.table as usize].foreign.len() {
                    let key = self.child_key(t.table, f as int, &t.new);
                    if !self.parent_has(t.table, f as int, &key) {
                        return false;
                    }
                }
            }
            if t.had && !parents.contains(&t.table) {
                parents.push(t.table);
            }
        }
        for p in parents.iter() {
            for c in self.children(*p).iter() {
                let mut gone = KeyTable::new();
                for t in touched.iter() {
                    if t.had && t.table == *p {
                        let key = self.parent_key(c[0], c[1], &t.old);
                        if !value::has_null(&key) && !self.parent_has(c[0], c[1], &key) {
                            gone.add(&key);
                        }
                    }
                }
                if gone.len() > 0 && self.referring(c[0], c[1], &gone).len() > 0 {
                    return false;
                }
            }
        }
        true
    }

    pub fn create_view(&mut self, name: &str, cols: Vec<string>, query: Rc<Query>) {
        let e = self.views.len() as int * KINDS + VIEW;
        self.views.push(View { cols: cols, query: query });
        self.created(name, e);
    }

    /// Makes a table that only the engine fills, outside every transaction.
    pub fn create_system_table(&mut self, name: &str, cols: Vec<Column>) {
        self.create_table(name, cols);
        let t = self.tables.len() - 1;
        self.tables[t].system = true;
        self.undo.pop();
    }

    pub fn create_role(&mut self, name: &str) {
        let e = self.roles.len() as int * KINDS + ROLE;
        self.roles.push(name.to_string());
        self.created(&role_key(name), e);
    }

    pub fn create_user(&mut self, name: &str, roles: Vec<string>) {
        let e = self.users.len() as int * KINDS + USER;
        self.users.push(User { roles: roles });
        self.created(&user_key(name), e);
    }

    pub fn create_policy(&mut self, policy: Policy) {
        let e = self.policies.len() as int * KINDS + POLICY;
        let key = policy_key(&policy.on, &policy.name);
        self.policies.push(policy);
        self.created(&key, e);
    }

    pub fn drop_policy(&mut self, table: &str, name: &str) {
        self.dropped(&policy_key(table, name));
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
        self.created(name, id * KINDS + INDEX);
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

    /// Drops the table or view of that name; a table with its indexes and policies.
    pub fn drop_name(&mut self, name: &str) {
        let table = self.table(name);
        if table >= 0 {
            for i in 0..self.policies.len() {
                if self.policies[i].table == table && self.is_policy(i as int) {
                    let policy = self.policies[i].name.clone();
                    self.drop_policy(name, &policy);
                }
            }
            for i in 0..self.indexes.len() {
                if self.indexes[i].table == table {
                    let index = self.indexes[i].name.clone();
                    if self.index(&index) == i as int {
                        self.drop_name(&index);
                    }
                }
            }
        }
        self.dropped(name);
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

    /// How long the log is: `touched` after it finds the changes made since.
    pub fn log_size(&self) -> usize {
        self.undo.len()
    }

    /// Where the running statement began in the log.
    pub fn statement_start(&self) -> usize {
        self.mark
    }

    /// The rows changed since the log had `from` entries, each slot once, in
    /// the order they were first changed, with the row it had before (if it
    /// had one) and the row it has now (if it is alive).
    pub fn touched(&self, from: usize) -> Vec<Touch> {
        let mut out: Vec<Touch> = Vec::new();
        let mut seen: HashMap<String, int> = HashMap::new();
        for i in from..self.undo.len() {
            let u = &self.undo[i];
            if u.change == Change::Inserted || u.change == Change::Deleted || u.change == Change::Updated {
                let key = format!("{}:{}", u.object, u.slot);
                if !seen.contains_key(&key) {
                    seen.insert(key, 1);
                    let t = &self.tables[u.object as usize];
                    let slot = u.slot as usize;
                    let alive = t.alive[slot];
                    out.push(Touch { table: u.object, had: u.change != Change::Inserted, old: Rc::clone(&u.row), alive: alive, new: Rc::clone(&t.rows[slot]) });
                }
            }
        }
        out
    }

    /// The changes of the running statement to rows, in every table.
    pub fn changes(&self) -> Changes {
        let mut out = Changes { removed: vec![], removed_from: vec![], added: vec![], added_to: vec![] };
        for t in self.touched(self.mark).iter() {
            if t.had {
                out.removed.push(Rc::clone(&t.old));
                out.removed_from.push(t.table);
            }
            if t.alive {
                out.added.push(Rc::clone(&t.new));
                out.added_to.push(t.table);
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
                self.schema += 1;
                if object % KINDS == INDEX {
                    let key = self.index_key(object / KINDS);
                    let table = self.indexes[(object / KINDS) as usize].table as usize;
                    let t = &mut self.tables[table];
                    t.keys[key].live = false;
                    t.keys[key].clear();
                }
            } else if change == Change::Dropped {
                let name = self.undo[last].name.clone();
                self.names.insert(name, object);
                self.schema += 1;
                if object % KINDS == INDEX {
                    let key = self.index_key(object / KINDS);
                    let table = self.indexes[(object / KINDS) as usize].table as usize;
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
            } else if change == Change::Dropped && object % KINDS == TABLE {
                self.tables[(object / KINDS) as usize] = Table::new(vec![]);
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
