//! Tables with their rows, constraints, key indexes and the indexes of CREATE
//! INDEX; views; and the record of changes that ROLLBACK undoes.

use crate::ast::{Query, Type};
use crate::value::{Error, FastBuild, Row, Value};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub name: String,
    pub ty: Type,
    pub not_null: bool,
    pub unique: bool,
    pub default: Value,
}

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

pub struct Table {
    pub columns: Rc<[Column]>,
    /// A row keeps its place; a deleted one leaves None.
    rows: Vec<Option<Row>>,
    live: usize,
    /// For each UNIQUE column the place of each key that is not NULL.
    keys: Vec<Option<KeyIndex>>,
    indexes: Vec<Index>,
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
            rows: Vec::new(),
            live: 0,
            keys,
            indexes: Vec::new(),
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
}

#[derive(Default)]
pub struct Catalog {
    relations: HashMap<String, Relation>,
    /// The table of each index.
    index_tables: HashMap<String, String>,
    /// The changes since BEGIN; None outside a transaction.
    changes: Option<Vec<Change>>,
}

impl Catalog {
    pub fn relation(&self, name: &str) -> Option<&Relation> {
        self.relations.get(name)
    }

    pub fn table(&self, name: &str) -> Result<&Table, Error> {
        match self.relations.get(name) {
            Some(Relation::Table(t)) => Ok(t),
            _ => Err(Error::Table),
        }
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
        Ok(())
    }

    pub fn create_table(&mut self, name: &str, columns: Vec<Column>) -> Result<(), Error> {
        self.create(name, Relation::Table(Table::new(columns)))
    }

    pub fn create_view(&mut self, name: &str, view: View) -> Result<(), Error> {
        self.create(name, Relation::View(Rc::new(view)))
    }

    fn drop_relation(&mut self, name: &str) {
        if let Some(relation) = self.relations.remove(name) {
            self.record(|| Change::Dropped(name.to_string(), relation));
        }
    }

    pub fn drop_table(&mut self, name: &str) -> Result<(), Error> {
        self.table(name)?;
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
        let t = self.table_mut(table)?;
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
        Ok(())
    }

    /// `table` when the name is not an index.
    pub fn drop_index(&mut self, name: &str) -> Result<(), Error> {
        let table = self.index_tables.get(name).ok_or(Error::Table)?.clone();
        let t = self.table_mut(&table)?;
        let place = t.indexes.iter().position(|i| i.name == name).ok_or(Error::Table)?;
        let index = t.indexes.remove(place);
        self.index_tables.remove(name);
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
        table.begin_bulk(removed.len());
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
        if !rest.is_empty() {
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
