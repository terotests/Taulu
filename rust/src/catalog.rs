//! Tables with their rows, constraints and key indexes; views; and the record of
//! changes that ROLLBACK undoes.

use crate::ast::{Query, Type};
use crate::value::{Error, FastBuild, Row, Value};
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

pub struct Table {
    pub columns: Rc<[Column]>,
    /// A row keeps its place; a deleted one leaves None.
    rows: Vec<Option<Row>>,
    live: usize,
    /// For each UNIQUE column the place of each key that is not NULL.
    indexes: Vec<Option<KeyIndex>>,
}

impl Table {
    fn new(columns: Vec<Column>) -> Table {
        let indexes = columns.iter().map(|c| c.unique.then(KeyIndex::default)).collect();
        Table { columns: columns.into(), rows: Vec::new(), live: 0, indexes }
    }

    /// The rows with their places.
    pub fn rows(&self) -> impl Iterator<Item = (u32, &Row)> {
        self.rows.iter().enumerate().filter_map(|(i, r)| r.as_ref().map(|r| (i as u32, r)))
    }

    /// The row whose UNIQUE column has the key.
    pub fn lookup(&self, column: usize, key: &Value) -> Option<(u32, &Row)> {
        let place = *self.indexes[column].as_ref()?.get(key)?;
        self.rows[place as usize].as_ref().map(|r| (place, r))
    }

    fn index_row(&mut self, place: u32, row: &Row) {
        for (index, key) in self.indexes.iter_mut().zip(row.iter()) {
            if let (Some(index), false) = (index, key.is_null()) {
                index.insert(key.clone(), place);
            }
        }
    }

    fn unindex_row(&mut self, place: u32, row: &Row) {
        for (index, key) in self.indexes.iter_mut().zip(row.iter()) {
            if let Some(index) = index {
                // While an UPDATE is undone the key may already be another row's.
                if index.get(key) == Some(&place) {
                    index.remove(key);
                }
            }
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
        for (c, index) in self.indexes.iter().enumerate() {
            let Some(index) = index else { continue };
            let mut seen: HashSet<&Value, FastBuild> = HashSet::default();
            for key in rows.iter().map(|r| &r[c]).filter(|k| !k.is_null()) {
                if index.contains_key(key) || (rows.len() > 1 && !seen.insert(key)) {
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
        for (c, index) in self.indexes.iter().enumerate() {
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
        Ok(())
    }

    /// Puts rows in the given places; gives what was there.
    fn replace(&mut self, changes: Vec<(u32, Row)>) -> Vec<(u32, Row)> {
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
        self.indexes.iter_mut().flatten().for_each(|i| i.clear());
        for (place, row) in rows.iter().enumerate() {
            self.index_row(place as u32, row);
        }
        self.rows = rows.into_iter().map(Some).collect();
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
}

#[derive(Default)]
pub struct Catalog {
    relations: HashMap<String, Relation>,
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

    fn create(&mut self, name: &str, relation: Relation) -> Result<(), Error> {
        if self.relations.contains_key(name) {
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
        self.drop_relation(name);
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
        for &place in places {
            if let Some(row) = table.rows[place as usize].take() {
                table.unindex_row(place, &row);
                old.push((place, row));
            }
        }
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
        let mut rest: HashMap<Row, usize, FastBuild> = HashMap::default();
        let key = table.indexes.iter().position(Option::is_some);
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
            }
            Change::Dropped(name, relation) => {
                self.relations.insert(name, relation);
            }
            Change::Inserted(name, from) => {
                let table = self.table_mut(&name)?;
                for place in from..table.rows.len() {
                    if let Some(row) = table.rows[place].take() {
                        table.unindex_row(place as u32, &row);
                        table.live -= 1;
                    }
                }
                table.rows.truncate(from);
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
