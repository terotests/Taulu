//! Tables with their rows, constraints, key indexes and the indexes of CREATE
//! INDEX; views; roles, users and policies; how each was defined; and the record of
//! changes that ROLLBACK undoes.

use crate::ast::{Action, Query, Type};
use crate::plan::Expr;
use crate::value::{Error, FastBuild, Row, Value};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub name: String,
    pub ty: Type,
    pub not_null: bool,
    pub unique: bool,
    pub default: Value,
}

/// The user that always exists and owns everything.
pub const ADMIN: &str = "admin";

/// The tables that the engine fills: what a local copy has not pushed yet, and what
/// the server did not take.
pub const PENDING: &str = "taulu_pending";
pub const REJECTED: &str = "taulu_rejected";

/// From this many records on that must search a table for a row, an index of the
/// whole rows is made.
const MANY_SEARCHES: usize = 3;

type KeyIndex = HashMap<Value, u32, FastBuild>;

/// An index of CREATE INDEX: the places of the rows of each key. A row with NULL
/// in one of its columns has no key.
pub struct Index {
    pub name: String,
    pub columns: Vec<usize>,
    pub unique: bool,
    places: HashMap<Box<[Value]>, Vec<u32>, FastBuild>,
}

impl Index {
    fn new(name: &str, columns: Vec<usize>, unique: bool) -> Index {
        Index { name: name.to_string(), columns, unique, places: HashMap::default() }
    }

    /// The key of a row, None when it has a NULL.
    fn key(&self, row: &Row) -> Option<Box<[Value]>> {
        let key: Box<[Value]> = self.columns.iter().map(|&c| row[c].clone()).collect();
        (!key.iter().any(Value::is_null)).then_some(key)
    }

    /// Whether the row has another key than `old`.
    fn moves(&self, old: &Row, new: &Row) -> bool {
        self.columns.iter().any(|&c| old[c] != new[c])
    }

    fn add(&mut self, place: u32, row: &Row) {
        if let Some(key) = self.key(row) {
            self.places.entry(key).or_default().push(place);
        }
    }

    /// Costs the number of rows that share the key.
    fn remove(&mut self, place: u32, row: &Row) {
        let Some(key) = self.key(row) else { return };
        if let Some(places) = self.places.get_mut(&key) {
            if let Some(at) = places.iter().position(|p| *p == place) {
                places.remove(at);
            }
            if places.is_empty() {
                self.places.remove(&key);
            }
        }
    }

    fn fill(&mut self, rows: &[Option<Row>]) {
        self.places.clear();
        for (place, row) in rows.iter().enumerate() {
            if let Some(row) = row {
                self.add(place as u32, row);
            }
        }
    }

    /// The places of the rows with the key.
    pub fn find(&self, key: &[Value]) -> &[u32] {
        self.places.get(key).map_or(&[], |p| p.as_slice())
    }

    /// Whether two rows have the same key.
    fn has_duplicate(&self) -> bool {
        self.places.values().any(|p| p.len() > 1)
    }
}

/// A policy of a table: the rows for which `cond` is true are for the roles to read,
/// and with `all` (FOR ALL) also to change.
pub struct Policy {
    pub name: String,
    pub all: bool,
    pub roles: Vec<String>,
    pub cond: Rc<Expr>,
}

/// A foreign key of a table: its `columns` refer to the `parent_columns` of `parent`,
/// in order.
#[derive(Clone)]
pub struct ForeignKey {
    pub columns: Vec<usize>,
    pub parent: String,
    pub parent_columns: Vec<usize>,
    pub on_delete: Action,
    pub on_update: Action,
}

impl ForeignKey {
    /// The key of a child row; None when a column of it is NULL, then it is not checked.
    pub fn key(&self, row: &Row) -> Option<Box<[Value]>> {
        key_of(&self.columns, row)
    }

    /// The key of a parent row that child rows may refer to.
    pub fn parent_key(&self, row: &Row) -> Option<Box<[Value]>> {
        key_of(&self.parent_columns, row)
    }
}

/// The values of the columns, None when one is NULL.
fn key_of(columns: &[usize], row: &Row) -> Option<Box<[Value]>> {
    let key: Box<[Value]> = columns.iter().map(|&c| row[c].clone()).collect();
    (!key.iter().any(Value::is_null)).then_some(key)
}

/// What a table holds its rows to besides NOT NULL and UNIQUE.
#[derive(Clone, Default)]
pub struct Constraints {
    /// The column of the PRIMARY KEY.
    pub primary: Option<usize>,
    /// Conditions that no row may make 0.
    pub checks: Vec<Rc<Expr>>,
    pub foreign: Vec<ForeignKey>,
}

pub struct Table {
    pub columns: Rc<[Column]>,
    pub constraints: Constraints,
    /// A row keeps its place; a deleted one leaves None.
    rows: Vec<Option<Row>>,
    live: usize,
    /// For each UNIQUE column the place of each key that is not NULL.
    keys: Vec<Option<KeyIndex>>,
    indexes: Vec<Index>,
    policies: Vec<Policy>,
    /// The places of equal rows, made when rows are searched for by their values.
    equal: Option<HashMap<Row, Vec<u32>, FastBuild>>,
    /// How often a record searched the whole table for rows.
    searches: usize,
    /// Set while many rows change at once: the indexes are made again after.
    bulk: bool,
    /// How many rows have been read, for the tests of what an index saves.
    read: Cell<usize>,
}

impl Table {
    fn new(columns: Vec<Column>) -> Table {
        let keys = columns.iter().map(|c| c.unique.then(KeyIndex::default)).collect();
        Table {
            columns: columns.into(),
            constraints: Constraints::default(),
            rows: Vec::new(),
            live: 0,
            keys,
            indexes: Vec::new(),
            policies: Vec::new(),
            equal: None,
            searches: 0,
            bulk: false,
            read: Cell::new(0),
        }
    }

    /// The rows with their places.
    pub fn rows(&self) -> impl Iterator<Item = (u32, &Row)> {
        let rows = self.rows.iter().enumerate();
        rows.filter_map(|(i, r)| r.as_ref().map(|r| (i as u32, r))).inspect(|_| self.count(1))
    }

    fn count(&self, rows: usize) {
        self.read.set(self.read.get() + rows);
    }

    /// The number of rows read so far.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn rows_read(&self) -> usize {
        self.read.get()
    }

    /// The row at the place, if it is still there.
    pub fn row(&self, place: u32) -> Option<&Row> {
        self.rows.get(place as usize)?.as_ref()
    }

    /// The place the next row added gets.
    pub fn end(&self) -> u32 {
        self.rows.len() as u32
    }

    /// Whether the columns are those of a UNIQUE column or of a UNIQUE index, in
    /// any order: a key that finds one row.
    pub fn is_key(&self, columns: &[usize]) -> bool {
        self.is_key_without(columns, None)
    }

    /// The same, as if the index at the place were not there.
    fn is_key_without(&self, columns: &[usize], skip: Option<usize>) -> bool {
        let unique = columns.len() == 1 && self.columns[columns[0]].unique;
        unique || (0..self.indexes.len()).any(|i| Some(i) != skip && self.is_index_of(i, columns))
    }

    /// Whether the index at the place is UNIQUE and of exactly the columns.
    fn is_index_of(&self, place: usize, columns: &[usize]) -> bool {
        let index = &self.indexes[place];
        index.unique && index.columns.len() == columns.len() && columns.iter().all(|c| index.columns.contains(c))
    }

    /// The place among the indexes of a UNIQUE index of exactly the columns.
    fn key_index(&self, columns: &[usize]) -> Option<usize> {
        (0..self.indexes.len()).find(|&i| self.is_index_of(i, columns))
    }

    /// Whether a row has the values of `key` in the columns; found by a key when
    /// the columns are one.
    pub fn has_key(&self, columns: &[usize], key: &[Value]) -> bool {
        if columns.len() == 1 && self.keys[columns[0]].is_some() {
            return self.lookup(columns[0], &key[0]).is_some();
        }
        if let Some(place) = self.key_index(columns) {
            let index = &self.indexes[place];
            let ordered: Vec<Value> =
                index.columns.iter().filter_map(|ic| columns.iter().position(|c| c == ic)).map(|i| key[i].clone()).collect();
            return !self.find(place, &ordered).is_empty();
        }
        self.rows().any(|(_, row)| columns.iter().zip(key).all(|(&c, v)| row[c] == *v))
    }

    /// The row whose UNIQUE column has the key.
    pub fn lookup(&self, column: usize, key: &Value) -> Option<(u32, &Row)> {
        let place = *self.keys[column].as_ref()?.get(key)?;
        let found = self.rows[place as usize].as_ref().map(|r| (place, r));
        self.count(found.is_some() as usize);
        found
    }

    pub fn indexes(&self) -> &[Index] {
        &self.indexes
    }

    pub fn policies(&self) -> &[Policy] {
        &self.policies
    }

    /// Whether the row has as many values as the table has columns, of their types.
    pub fn fits(&self, row: &Row) -> bool {
        let of_type = |(c, v): (&Column, &Value)| match v {
            Value::Null => true,
            Value::Int(_) => c.ty == Type::Int,
            Value::Text(_) => c.ty == Type::Text,
        };
        row.len() == self.columns.len() && self.columns.iter().zip(row.iter()).all(of_type)
    }

    /// The place of a row equal to `row`, found by a key of it if it has one. The
    /// first search without a key costs a pass over the table, the next ones nothing.
    fn place_of(&mut self, row: &Row) -> Option<u32> {
        let key = self.keys.iter().zip(row.iter()).position(|(k, v)| k.is_some() && !v.is_null());
        if let Some(column) = key {
            return self.lookup(column, &row[column]).filter(|(_, r)| *r == row).map(|(p, _)| p);
        }
        if self.equal.is_none() {
            let mut equal: HashMap<Row, Vec<u32>, FastBuild> = HashMap::default();
            for (place, row) in self.rows() {
                equal.entry(row.clone()).or_default().push(place);
            }
            self.equal = Some(equal);
        }
        self.equal.as_ref()?.get(row)?.last().copied()
    }

    /// The rows whose key in the index is `key`; none when it has a NULL.
    pub fn find(&self, index: usize, key: &[Value]) -> Vec<(u32, &Row)> {
        let Some(index) = self.indexes.get(index) else { return Vec::new() };
        let found: Vec<(u32, &Row)> = index
            .find(key)
            .iter()
            .filter_map(|&p| self.rows[p as usize].as_ref().map(|r| (p, r)))
            .collect();
        self.count(found.len());
        found
    }

    fn index_row(&mut self, place: u32, row: &Row) {
        for (index, key) in self.keys.iter_mut().zip(row.iter()) {
            if let (Some(index), false) = (index, key.is_null()) {
                index.insert(key.clone(), place);
            }
        }
        if let Some(equal) = &mut self.equal {
            equal.entry(row.clone()).or_default().push(place);
        }
        if !self.bulk {
            self.indexes.iter_mut().for_each(|i| i.add(place, row));
        }
    }

    fn unindex_row(&mut self, place: u32, row: &Row) {
        for (index, key) in self.keys.iter_mut().zip(row.iter()) {
            if let Some(index) = index {
                // While an UPDATE is undone the key may already be another row's.
                if index.get(key) == Some(&place) {
                    index.remove(key);
                }
            }
        }
        if let Some(places) = self.equal.as_mut().and_then(|e| e.get_mut(row)) {
            if let Some(at) = places.iter().rposition(|p| *p == place) {
                places.remove(at);
            }
        }
        if !self.bulk {
            self.indexes.iter_mut().for_each(|i| i.remove(place, row));
        }
    }

    /// Before `count` rows change: when they are many, the indexes are made again
    /// in one pass after (`end_bulk`) instead of changed row by row.
    fn begin_bulk(&mut self, count: usize) {
        self.bulk = !self.indexes.is_empty() && count > 32 && count * 4 >= self.live;
    }

    fn end_bulk(&mut self) {
        if self.bulk {
            self.bulk = false;
            let rows = &self.rows;
            self.indexes.iter_mut().for_each(|i| i.fill(rows));
        }
    }

    fn check_not_null(&self, row: &Row) -> Result<(), Error> {
        let broken = self.columns.iter().zip(row.iter()).any(|(c, v)| c.not_null && v.is_null());
        if broken { Err(Error::Constraint) } else { Ok(()) }
    }

    fn check_insert(&self, rows: &[Row]) -> Result<(), Error> {
        for row in rows {
            self.check_not_null(row)?;
        }
        for (c, index) in self.keys.iter().enumerate() {
            let Some(index) = index else { continue };
            let mut seen: HashSet<&Value, FastBuild> = HashSet::default();
            for key in rows.iter().map(|r| &r[c]).filter(|k| !k.is_null()) {
                if index.contains_key(key) || (rows.len() > 1 && !seen.insert(key)) {
                    return Err(Error::Constraint);
                }
            }
        }
        for index in self.indexes.iter().filter(|i| i.unique) {
            let mut seen: HashSet<Box<[Value]>, FastBuild> = HashSet::default();
            for key in rows.iter().filter_map(|r| index.key(r)) {
                if !index.find(&key).is_empty() || (rows.len() > 1 && !seen.insert(key)) {
                    return Err(Error::Constraint);
                }
            }
        }
        Ok(())
    }

    /// `changes` are in the order of their places.
    fn check_update(&self, changes: &[(u32, Row)]) -> Result<(), Error> {
        for (_, row) in changes {
            self.check_not_null(row)?;
        }
        for (c, index) in self.keys.iter().enumerate() {
            let Some(index) = index else { continue };
            let moves = |place: u32, new: &Row| {
                self.rows[place as usize].as_ref().is_some_and(|old| old[c] != new[c])
            };
            let mut seen: HashSet<&Value, FastBuild> = HashSet::default();
            for (place, row) in changes {
                let key = &row[c];
                if key.is_null() || !moves(*place, row) {
                    continue;
                }
                // The row that has the key now must itself get another one.
                let taken = index.get(key).is_some_and(|holder| {
                    match changes.binary_search_by_key(holder, |(p, _)| *p) {
                        Ok(i) => !moves(*holder, &changes[i].1),
                        Err(_) => true,
                    }
                });
                if taken || !seen.insert(key) {
                    return Err(Error::Constraint);
                }
            }
        }
        for index in self.indexes.iter().filter(|i| i.unique) {
            let moves = |place: u32, new: &Row| {
                self.rows[place as usize].as_ref().is_some_and(|old| index.moves(old, new))
            };
            let mut seen: HashSet<Box<[Value]>, FastBuild> = HashSet::default();
            for (place, row) in changes {
                let Some(key) = index.key(row).filter(|_| moves(*place, row)) else { continue };
                let taken = index.find(&key).iter().any(|holder| {
                    match changes.binary_search_by_key(holder, |(p, _)| *p) {
                        Ok(i) => !moves(*holder, &changes[i].1),
                        Err(_) => true,
                    }
                });
                if taken || !seen.insert(key) {
                    return Err(Error::Constraint);
                }
            }
        }
        Ok(())
    }

    /// Puts rows in the given places; gives what was there.
    fn replace(&mut self, changes: Vec<(u32, Row)>) -> Vec<(u32, Row)> {
        self.begin_bulk(changes.len());
        let mut old = Vec::with_capacity(changes.len());
        for (place, _) in &changes {
            if let Some(row) = self.rows[*place as usize].take() {
                self.unindex_row(*place, &row);
                old.push((*place, row));
            }
        }
        for (place, row) in changes {
            self.index_row(place, &row);
            self.rows[place as usize] = Some(row);
        }
        self.end_bulk();
        old
    }

    /// Removes the row at the place.
    fn take(&mut self, place: u32) {
        if let Some(row) = self.rows[place as usize].take() {
            self.unindex_row(place, &row);
            self.live -= 1;
        }
    }

    /// Drops the empty places when they are the most.
    fn compact(&mut self) {
        if self.rows.len() < 64 || self.live * 2 > self.rows.len() {
            return;
        }
        let rows: Vec<Row> = self.rows.drain(..).flatten().collect();
        self.keys.iter_mut().flatten().for_each(|i| i.clear());
        self.equal.iter_mut().for_each(|e| e.clear());
        self.bulk = !self.indexes.is_empty();
        for (place, row) in rows.iter().enumerate() {
            self.index_row(place as u32, row);
        }
        self.rows = rows.into_iter().map(Some).collect();
        self.end_bulk();
    }
}

pub struct View {
    pub columns: Option<Vec<String>>,
    pub query: Rc<Query>,
}

pub enum Relation {
    Table(Table),
    View(Rc<View>),
}

/// What a CREATE statement made.
#[derive(Clone, Debug, PartialEq)]
pub enum Object {
    Relation(String),
    /// The table and the name.
    Index(String, String),
    Policy(String, String),
    Role(String),
    User(String),
}

/// An object that exists, and the statement that made it.
pub type Definition = (Object, Rc<str>);

/// A change, with what it takes to undo it.
enum Change {
    Created(String),
    Dropped(String, Relation),
    /// Rows were added from this place on.
    Inserted(String, usize),
    Updated(String, Vec<(u32, Row)>),
    Deleted(String, Vec<(u32, Row)>),
    /// The index of the name was made.
    CreatedIndex(String),
    /// The index was dropped from the table, at this place among its indexes.
    DroppedIndex(String, usize, Index),
    /// The policy of the name was made on the table.
    CreatedPolicy(String, String),
    DroppedPolicy(String, usize, Policy),
    /// The definition with the number was added.
    Defined(u64),
    Undefined(Vec<(u64, Definition)>),
}

/// Where the changes of a statement begin; see `Catalog::savepoint`.
#[derive(Clone, Copy, Debug)]
pub struct Savepoint {
    at: usize,
    began: bool,
}

pub struct Catalog {
    relations: HashMap<String, Relation>,
    roles: HashSet<String>,
    /// The roles of each user that was created.
    users: HashMap<String, Vec<String>>,
    /// The user everything is done as, a text.
    user: Value,
    /// How the objects that exist were made, in that order.
    definitions: BTreeMap<u64, Definition>,
    /// The CREATE statement that runs, as written, and the number of the next.
    statement: Rc<str>,
    next: u64,
    /// The table of each index.
    index_tables: HashMap<String, String>,
    /// The changes since BEGIN; None outside a transaction.
    changes: Option<Vec<Change>>,
}

/// Whether the engine fills the table of the name.
fn is_system(name: &str) -> bool {
    name == PENDING || name == REJECTED
}

fn system_table(columns: &[(&str, Type)]) -> Relation {
    let column = |(name, ty): &(&str, Type)| Column {
        name: name.to_string(),
        ty: *ty,
        not_null: false,
        unique: false,
        default: Value::Null,
    };
    Relation::Table(Table::new(columns.iter().map(column).collect()))
}

/// An empty database, used as `admin`.
impl Default for Catalog {
    fn default() -> Catalog {
        let pending = system_table(&[("n", Type::Int), ("sql", Type::Text)]);
        let rejected = system_table(&[("n", Type::Int), ("reason", Type::Text), ("sql", Type::Text)]);
        Catalog {
            relations: [(PENDING.to_string(), pending), (REJECTED.to_string(), rejected)].into(),
            roles: HashSet::new(),
            users: HashMap::new(),
            user: Value::text(ADMIN),
            definitions: BTreeMap::new(),
            statement: Rc::from(""),
            next: 0,
            index_tables: HashMap::new(),
            changes: None,
        }
    }
}

impl Catalog {
    // Users, roles and policies

    pub fn user(&self) -> &Value {
        &self.user
    }

    /// From now on everything is done as the user.
    pub fn set_user(&mut self, name: &str) {
        self.user = Value::text(name);
    }

    pub fn has_role(&self, name: &str) -> bool {
        self.roles.contains(name)
    }

    /// The roles of the current user; none for one that was not created.
    pub fn user_roles(&self) -> &[String] {
        match &self.user {
            Value::Text(name) => self.users.get(&**name).map_or(&[], |r| r.as_slice()),
            _ => &[],
        }
    }

    pub fn create_role(&mut self, name: &str) -> Result<(), Error> {
        if name == ADMIN || !self.roles.insert(name.to_string()) {
            return Err(Error::Table);
        }
        self.define(Object::Role(name.to_string()));
        Ok(())
    }

    pub fn create_user(&mut self, name: &str, roles: Vec<String>) -> Result<(), Error> {
        if name == ADMIN || self.users.contains_key(name) || !roles.iter().all(|r| self.has_role(r)) {
            return Err(Error::Table);
        }
        self.users.insert(name.to_string(), roles);
        self.define(Object::User(name.to_string()));
        Ok(())
    }

    pub fn create_policy(&mut self, table: &str, policy: Policy) -> Result<(), Error> {
        let name = policy.name.clone();
        let t = self.writable_mut(table)?;
        if t.policies.iter().any(|p| p.name == name) {
            return Err(Error::Table);
        }
        t.policies.push(policy);
        self.record(|| Change::CreatedPolicy(table.to_string(), name.clone()));
        self.define(Object::Policy(table.to_string(), name));
        Ok(())
    }

    pub fn drop_policy(&mut self, table: &str, name: &str) -> Result<(), Error> {
        let t = self.writable_mut(table)?;
        let place = t.policies.iter().position(|p| p.name == name).ok_or(Error::Table)?;
        let policy = t.policies.remove(place);
        self.record(|| Change::DroppedPolicy(table.to_string(), place, policy));
        self.undefine(|o| *o == Object::Policy(table.to_string(), name.to_string()));
        Ok(())
    }

    // Definitions

    /// The CREATE statement that runs next, as written.
    pub fn set_statement(&mut self, text: &str) {
        self.statement = Rc::from(text);
    }

    /// The objects that exist, in the order they were made.
    pub fn definitions(&self) -> impl Iterator<Item = &Definition> {
        self.definitions.values()
    }

    fn define(&mut self, object: Object) {
        let number = self.next;
        self.next += 1;
        self.definitions.insert(number, (object, self.statement.clone()));
        self.record(|| Change::Defined(number));
    }

    fn undefine(&mut self, gone: impl Fn(&Object) -> bool) {
        let found = self.definitions.iter().filter(|(_, (object, _))| gone(object));
        let numbers: Vec<u64> = found.map(|(number, _)| *number).collect();
        let removed = numbers.into_iter().filter_map(|n| Some((n, self.definitions.remove(&n)?)));
        let removed = removed.collect();
        self.record(|| Change::Undefined(removed));
    }

    // Tables

    /// Empties the database.
    pub fn clear(&mut self) {
        *self = Catalog::default();
    }

    /// Adds a row to a table that the engine fills; ROLLBACK does not undo it.
    pub fn fill(&mut self, name: &str, values: Vec<Value>) {
        if let Ok(table) = self.table_mut(name) {
            table.rows.push(Some(values.into()));
            table.live += 1;
        }
    }

    pub fn relation(&self, name: &str) -> Option<&Relation> {
        self.relations.get(name)
    }

    pub fn table(&self, name: &str) -> Result<&Table, Error> {
        match self.relations.get(name) {
            Some(Relation::Table(t)) => Ok(t),
            _ => Err(Error::Table),
        }
    }

    /// A table that statements may change.
    pub fn writable(&self, name: &str) -> Result<&Table, Error> {
        if is_system(name) { Err(Error::Table) } else { self.table(name) }
    }

    fn writable_mut(&mut self, name: &str) -> Result<&mut Table, Error> {
        if is_system(name) { Err(Error::Table) } else { self.table_mut(name) }
    }

    /// The place of a row of the table with these values.
    pub fn place_of(&mut self, name: &str, row: &Row) -> Result<Option<u32>, Error> {
        Ok(self.writable_mut(name)?.place_of(row))
    }

    fn table_mut(&mut self, name: &str) -> Result<&mut Table, Error> {
        match self.relations.get_mut(name) {
            Some(Relation::Table(t)) => Ok(t),
            _ => Err(Error::Table),
        }
    }

    fn record(&mut self, change: impl FnOnce() -> Change) {
        if let Some(changes) = &mut self.changes {
            changes.push(change());
        }
    }

    /// Whether a table, a view or an index has the name.
    pub fn is_taken(&self, name: &str) -> bool {
        self.relations.contains_key(name) || self.index_tables.contains_key(name)
    }

    /// The table of an index and the index.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn index(&self, name: &str) -> Option<(&str, &Index)> {
        let table = self.index_tables.get(name)?;
        let index = self.table(table).ok()?.indexes.iter().find(|i| i.name == name)?;
        Some((table, index))
    }

    fn create(&mut self, name: &str, relation: Relation) -> Result<(), Error> {
        if self.is_taken(name) {
            return Err(Error::Table);
        }
        self.relations.insert(name.to_string(), relation);
        self.record(|| Change::Created(name.to_string()));
        self.define(Object::Relation(name.to_string()));
        Ok(())
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn create_table(&mut self, name: &str, columns: Vec<Column>) -> Result<(), Error> {
        self.create_constrained(name, columns, Constraints::default())
    }

    pub fn create_constrained(
        &mut self,
        name: &str,
        columns: Vec<Column>,
        constraints: Constraints,
    ) -> Result<(), Error> {
        let mut table = Table::new(columns);
        table.constraints = constraints;
        self.create(name, Relation::Table(table))
    }

    /// The foreign keys that refer to the table: the child table and the place of the
    /// key among its foreign keys, in the order of the names.
    pub fn referring(&self, parent: &str) -> Vec<(String, usize)> {
        let mut found = Vec::new();
        for (name, relation) in &self.relations {
            let Relation::Table(table) = relation else { continue };
            for (place, key) in table.constraints.foreign.iter().enumerate() {
                if key.parent == parent {
                    found.push((name.clone(), place));
                }
            }
        }
        found.sort();
        found
    }

    /// The foreign key at the place among those of the table.
    pub fn foreign_key(&self, table: &str, place: usize) -> Result<&ForeignKey, Error> {
        self.table(table)?.constraints.foreign.get(place).ok_or(Error::Table)
    }

    /// `constraint` when the foreign keys are broken: a row of `added` (a table and
    /// the values of a row that was added or changed) refers to a key that its parent
    /// does not have, or a child row refers to a key of a parent row of `removed`
    /// (deleted, or the values before a change) that its table no longer has. Costs a
    /// lookup per added row and a pass over each child table of the removed rows.
    pub fn check_references(&self, added: &[(String, Row)], removed: &[(String, Row)]) -> Result<(), Error> {
        for (name, row) in added {
            for key in &self.table(name)?.constraints.foreign {
                let Some(values) = key.key(row) else { continue };
                if !self.table(&key.parent)?.has_key(&key.parent_columns, &values) {
                    return Err(Error::Constraint);
                }
            }
        }
        let mut gone: BTreeMap<(String, usize), HashSet<Box<[Value]>, FastBuild>> = BTreeMap::new();
        let mut referring: HashMap<&str, Vec<(String, usize)>> = HashMap::new();
        for (name, row) in removed {
            let parent = self.table(name)?;
            for (child, place) in referring.entry(name).or_insert_with(|| self.referring(name)).iter() {
                let key = self.foreign_key(child, *place)?;
                let Some(values) = key.parent_key(row) else { continue };
                if !parent.has_key(&key.parent_columns, &values) {
                    gone.entry((child.clone(), *place)).or_default().insert(values);
                }
            }
        }
        for ((child, place), keys) in gone {
            let key = self.foreign_key(&child, place)?;
            let table = self.table(&child)?;
            if table.rows().any(|(_, row)| key.key(row).is_some_and(|k| keys.contains(&k))) {
                return Err(Error::Constraint);
            }
        }
        Ok(())
    }

    pub fn create_view(&mut self, name: &str, view: View) -> Result<(), Error> {
        self.create(name, Relation::View(Rc::new(view)))
    }

    fn drop_relation(&mut self, name: &str) {
        if let Some(relation) = self.relations.remove(name) {
            self.record(|| Change::Dropped(name.to_string(), relation));
            self.undefine(|object| match object {
                Object::Relation(table) | Object::Index(table, _) | Object::Policy(table, _) => table == name,
                Object::Role(_) | Object::User(_) => false,
            });
        }
    }

    /// `constraint` while another table refers to it.
    pub fn drop_table(&mut self, name: &str) -> Result<(), Error> {
        self.writable(name)?;
        if self.referring(name).iter().any(|(child, _)| child != name) {
            return Err(Error::Constraint);
        }
        self.index_tables.retain(|_, table| table != name);
        self.drop_relation(name);
        Ok(())
    }

    /// Makes an index of the columns of a table in one pass over it. With `check`
    /// a UNIQUE index fails with `constraint` when two rows have its key.
    pub fn create_index(
        &mut self,
        name: &str,
        table: &str,
        columns: Vec<usize>,
        unique: bool,
        check: bool,
    ) -> Result<(), Error> {
        if self.is_taken(name) {
            return Err(Error::Table);
        }
        let t = self.writable_mut(table)?;
        if columns.is_empty() || columns.iter().any(|&c| c >= t.columns.len()) {
            return Err(Error::Column);
        }
        let mut index = Index::new(name, columns, unique);
        index.fill(&t.rows);
        if check && unique && index.has_duplicate() {
            return Err(Error::Constraint);
        }
        t.indexes.push(index);
        self.index_tables.insert(name.to_string(), table.to_string());
        self.record(|| Change::CreatedIndex(name.to_string()));
        self.define(Object::Index(table.to_string(), name.to_string()));
        Ok(())
    }

    /// `table` when the name is not an index, `constraint` when it is the UNIQUE
    /// index a foreign key refers to.
    pub fn drop_index(&mut self, name: &str) -> Result<(), Error> {
        let table = self.index_tables.get(name).ok_or(Error::Table)?.clone();
        let t = self.table(&table)?;
        let place = t.indexes.iter().position(|i| i.name == name).ok_or(Error::Table)?;
        let uses = |(child, key): &(String, usize)| {
            let key = &self.table(child).ok()?.constraints.foreign[*key];
            Some(t.is_index_of(place, &key.parent_columns) && !t.is_key_without(&key.parent_columns, Some(place)))
        };
        if self.referring(&table).iter().any(|r| uses(r) == Some(true)) {
            return Err(Error::Constraint);
        }
        let t = self.table_mut(&table)?;
        let index = t.indexes.remove(place);
        self.index_tables.remove(name);
        self.undefine(|object| *object == Object::Index(table.clone(), name.to_string()));
        self.record(|| Change::DroppedIndex(table, place, index));
        Ok(())
    }

    pub fn drop_view(&mut self, name: &str) -> Result<(), Error> {
        if !matches!(self.relation(name), Some(Relation::View(_))) {
            return Err(Error::Table);
        }
        self.drop_relation(name);
        Ok(())
    }

    /// Adds the rows, or none of them when one breaks a constraint.
    pub fn insert(&mut self, name: &str, rows: Vec<Row>) -> Result<usize, Error> {
        let table = self.table_mut(name)?;
        table.check_insert(&rows)?;
        let (from, count) = (table.rows.len(), rows.len());
        for row in rows {
            table.index_row(table.rows.len() as u32, &row);
            table.rows.push(Some(row));
        }
        table.live += count;
        self.record(|| Change::Inserted(name.to_string(), from));
        Ok(count)
    }

    /// Replaces rows, given in the order of their places. Constraints are judged
    /// on the finished table; when one is broken nothing changes.
    pub fn update(&mut self, name: &str, changes: Vec<(u32, Row)>) -> Result<usize, Error> {
        let table = self.table_mut(name)?;
        table.check_update(&changes)?;
        let count = changes.len();
        let old = table.replace(changes);
        self.record(|| Change::Updated(name.to_string(), old));
        Ok(count)
    }

    pub fn delete(&mut self, name: &str, places: &[u32]) -> Result<usize, Error> {
        let in_transaction = self.changes.is_some();
        let table = self.table_mut(name)?;
        let mut old = Vec::with_capacity(places.len());
        table.begin_bulk(places.len());
        for &place in places {
            if let Some(row) = table.rows[place as usize].take() {
                table.unindex_row(place, &row);
                old.push((place, row));
            }
        }
        table.end_bulk();
        let count = old.len();
        table.live -= count;
        // The record of a transaction refers to places, so they stay until its end.
        if !in_transaction {
            table.compact();
        }
        self.record(|| Change::Deleted(name.to_string(), old));
        Ok(count)
    }

    /// Removes rows equal to `removed` (one for each) and adds `added`, without
    /// checking constraints: a change another process committed. A row found by a
    /// key costs nothing; the others take one pass over the table together.
    pub fn apply(&mut self, name: &str, removed: Vec<Row>, added: Vec<Row>) {
        let Ok(table) = self.table_mut(name) else { return };
        table.begin_bulk(removed.len() + added.len());
        let mut rest: HashMap<Row, usize, FastBuild> = HashMap::default();
        let key = table.keys.iter().position(Option::is_some);
        for row in removed {
            let found = key.filter(|&c| !row[c].is_null()).and_then(|c| table.lookup(c, &row[c]));
            match found {
                Some((place, old)) if *old == row => {
                    table.take(place);
                }
                _ => *rest.entry(row).or_insert(0) += 1,
            }
        }
        table.searches += !rest.is_empty() as usize;
        if table.searches >= MANY_SEARCHES {
            for (row, count) in rest {
                for _ in 0..count {
                    let Some(place) = table.place_of(&row) else { break };
                    table.take(place);
                }
            }
        } else if !rest.is_empty() {
            for place in 0..table.rows.len() {
                let Some(row) = &table.rows[place] else { continue };
                if let Some(count) = rest.get_mut(row).filter(|n| **n > 0) {
                    *count -= 1;
                    table.take(place as u32);
                }
            }
        }
        for row in added {
            table.index_row(table.rows.len() as u32, &row);
            table.rows.push(Some(row));
            table.live += 1;
        }
        table.end_bulk();
        if self.changes.is_none() {
            self.table_mut(name).map(Table::compact).ok();
        }
    }

    /// After the records of other processes: lets go of what made searching fast.
    pub fn end_apply(&mut self) {
        for relation in self.relations.values_mut() {
            if let Relation::Table(table) = relation {
                table.equal = None;
                table.searches = 0;
            }
        }
    }

    /// Before a statement whose changes may have to be undone when a later one fails:
    /// where its changes begin, and whether it began a transaction for them.
    pub fn savepoint(&mut self) -> Savepoint {
        let began = self.changes.is_none();
        let changes = self.changes.get_or_insert_with(Vec::new);
        Savepoint { at: changes.len(), began }
    }

    /// Undoes what was changed since the savepoint.
    pub fn undo_to(&mut self, savepoint: Savepoint) -> Result<(), Error> {
        let changes = self.changes.as_mut().ok_or(Error::Transaction)?;
        let undone = changes.split_off(savepoint.at.min(changes.len()));
        for change in undone.into_iter().rev() {
            self.undo(change)?;
        }
        if savepoint.began {
            self.changes = None;
        }
        Ok(())
    }

    /// Keeps what was changed since the savepoint.
    pub fn keep(&mut self, savepoint: Savepoint) -> Result<(), Error> {
        if savepoint.began { self.commit() } else { Ok(()) }
    }

    pub fn in_transaction(&self) -> bool {
        self.changes.is_some()
    }

    pub fn begin(&mut self) -> Result<(), Error> {
        if self.changes.is_some() {
            return Err(Error::Transaction);
        }
        self.changes = Some(Vec::new());
        Ok(())
    }

    pub fn commit(&mut self) -> Result<(), Error> {
        for change in self.changes.take().ok_or(Error::Transaction)? {
            if let Change::Deleted(name, _) = change {
                if let Ok(table) = self.table_mut(&name) {
                    table.compact();
                }
            }
        }
        Ok(())
    }

    pub fn rollback(&mut self) -> Result<(), Error> {
        for change in self.changes.take().ok_or(Error::Transaction)?.into_iter().rev() {
            self.undo(change)?;
        }
        Ok(())
    }

    fn undo(&mut self, change: Change) -> Result<(), Error> {
        match change {
            Change::Created(name) => {
                self.relations.remove(&name);
                self.index_tables.retain(|_, table| *table != name);
            }
            Change::Dropped(name, relation) => {
                if let Relation::Table(table) = &relation {
                    for index in &table.indexes {
                        self.index_tables.insert(index.name.clone(), name.clone());
                    }
                }
                self.relations.insert(name, relation);
            }
            Change::CreatedIndex(index) => {
                if let Some(table) = self.index_tables.remove(&index) {
                    self.table_mut(&table)?.indexes.retain(|i| i.name != index);
                }
            }
            Change::DroppedIndex(table, place, mut index) => {
                let t = self.table_mut(&table)?;
                index.fill(&t.rows);
                let name = index.name.clone();
                t.indexes.insert(place.min(t.indexes.len()), index);
                self.index_tables.insert(name, table);
            }
            Change::CreatedPolicy(table, name) => {
                self.table_mut(&table)?.policies.retain(|p| p.name != name);
            }
            Change::DroppedPolicy(table, place, policy) => {
                let policies = &mut self.table_mut(&table)?.policies;
                policies.insert(place.min(policies.len()), policy);
            }
            Change::Defined(number) => {
                // A role or a user is nothing else than its definition.
                match self.definitions.remove(&number) {
                    Some((Object::Role(name), _)) => drop(self.roles.remove(&name)),
                    Some((Object::User(name), _)) => drop(self.users.remove(&name)),
                    _ => {}
                }
            }
            Change::Undefined(definitions) => self.definitions.extend(definitions),
            Change::Inserted(name, from) => {
                let table = self.table_mut(&name)?;
                table.begin_bulk(table.rows.len() - from);
                for place in from..table.rows.len() {
                    if let Some(row) = table.rows[place].take() {
                        table.unindex_row(place as u32, &row);
                        table.live -= 1;
                    }
                }
                table.rows.truncate(from);
                table.end_bulk();
            }
            Change::Updated(name, old) => {
                self.table_mut(&name)?.replace(old);
            }
            Change::Deleted(name, old) => {
                let table = self.table_mut(&name)?;
                for (place, row) in old {
                    table.index_row(place, &row);
                    table.rows[place as usize] = Some(row);
                    table.live += 1;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../tests/catalog_test.rs"]
mod tests;
