//! Local copies of a server database: what a database file says about them, the
//! server side (trying the pending records of a copy as its user, remembering what
//! became of each, making the snapshot of a user) and SYNC itself.
//!
//! The server side works on its catalog and on records as bytes only, so that it may
//! also run in another process than the copy.

use crate::catalog::{Catalog, Object, PENDING, REJECTED};
use crate::journal::{apply, ops, record, records, Journal, Op};
use crate::security;
use crate::value::{Error, Row, Value};
use crate::vfs::same_file;
use std::collections::HashMap;

/// Runs the statement of a `Q` op against the catalog.
pub type RunSql = fn(&mut Catalog, &str);

/// What became of a transaction: None when it was accepted, else the reason.
pub type Outcome = Option<String>;

/// What a database file says about local copies.
#[derive(Debug, Default, PartialEq)]
pub struct Copies {
    /// Set when the file is a local copy itself.
    local: Option<Local>,
    /// On a server the user of each copy; the first has the id 1.
    users: Vec<String>,
    /// What became of the transaction of a copy with a number.
    decided: HashMap<(i64, i64), Outcome>,
    /// The transaction whose record is being read.
    current: (i64, i64),
}

#[derive(Clone, Debug, PartialEq)]
struct Local {
    id: i64,
    user: String,
    /// The number of its last transaction.
    seq: i64,
    /// How many transactions are not on the server.
    pending: i64,
}

impl Copies {
    /// The user of the local copy, when the file is one.
    pub fn user(&self) -> Option<&str> {
        self.local.as_ref().map(|local| local.user.as_str())
    }

    /// Carries out an op of the file that is not about a row.
    pub fn read(&mut self, catalog: &mut Catalog, op: &Op, run_sql: RunSql) {
        match op {
            Op::Sql(sql) => run_sql(catalog, sql),
            Op::Register(_, user) => self.users.push(user.clone()),
            Op::Push(copy, seq) => match &mut self.local {
                Some(local) => local.seq = *seq,
                None => {
                    self.current = (*copy, *seq);
                    self.decided.insert(self.current, None);
                }
            },
            Op::Reject(reason) => {
                self.decided.insert(self.current, Some(reason.clone()));
            }
            Op::Outcome(copy, seq, reason) => {
                let outcome = (!reason.is_empty()).then(|| reason.clone());
                self.decided.insert((*copy, *seq), outcome);
            }
            Op::Snapshot(id, user, seq) => {
                let local = Local { id: *id, user: user.clone(), seq: *seq, pending: 0 };
                *self = Copies { local: Some(local), ..Copies::default() };
                catalog.clear();
                catalog.set_user(user);
            }
            Op::Returned(n, reason, sql) => {
                catalog.fill(REJECTED, vec![Value::Int(*n), Value::text(reason), Value::text(sql)]);
            }
            Op::Statements(sql) => {
                if let Some(local) = &mut self.local {
                    local.pending += 1;
                    catalog.fill(PENDING, vec![Value::Int(local.pending), Value::text(sql)]);
                }
            }
            Op::Add(..) | Op::Remove(..) => {}
        }
    }

    /// Whether the file is a local copy.
    pub fn is_local(&self) -> bool {
        self.local.is_some()
    }

    /// The ops of the one record of a compact file of an ordinary database (not a
    /// local copy): the copies, what became of their transactions, how everything
    /// that exists was defined, in that order, and every row. None when it is empty.
    pub fn compact(&self, catalog: &Catalog) -> Vec<Op> {
        let mut out: Vec<Op> = self.users.iter().enumerate().map(|(i, user)| Op::Register(i as i64 + 1, user.clone())).collect();
        let mut decided: Vec<(&(i64, i64), &Outcome)> = self.decided.iter().collect();
        decided.sort_by_key(|(key, _)| **key);
        for (&(copy, seq), outcome) in decided {
            out.push(Op::Outcome(copy, seq, outcome.clone().unwrap_or_default()));
        }
        out.extend(catalog.definitions().map(|(_, sql)| Op::Sql(sql.to_string())));
        for (object, _) in catalog.definitions() {
            let Object::Relation(name) = object else { continue };
            let Ok(table) = catalog.table(name) else { continue };
            out.extend(table.rows().map(|(_, row)| Op::Add(name.clone(), row.clone())));
        }
        out
    }

    /// The ops before the changes of the next transaction in the file of a local
    /// copy, where `sql` is its statements; none in another file.
    pub fn marks(&self, sql: &[String]) -> Vec<Op> {
        match &self.local {
            Some(local) => vec![Op::Push(local.id, local.seq + 1), Op::Statements(sql.join("; "))],
            None => Vec::new(),
        }
    }
}

// The server side

/// A server database as its file says.
#[derive(Default)]
pub struct Server {
    catalog: Catalog,
    copies: Copies,
}

impl Server {
    /// Adds a local copy of the user; gives its id and the record that says so.
    pub fn register(&mut self, user: &str) -> (i64, Vec<u8>) {
        self.copies.users.push(user.to_string());
        let id = self.copies.users.len() as i64;
        (id, record(&[Op::Register(id, user.to_string())]))
    }

    /// Whether the copy with the id was registered for the user.
    pub fn knows(&self, id: i64, user: &str) -> bool {
        let place = usize::try_from(id - 1).ok();
        place.and_then(|p| self.copies.users.get(p)).is_some_and(|u| u == user)
    }

    /// Tries the pending records of a copy in order, as its user. Gives what became
    /// of each and the records to append to the file of the server. A transaction
    /// that was decided before is not tried again.
    pub fn push(&mut self, user: &str, pending: &[u8]) -> Result<(Vec<Outcome>, Vec<u8>), Error> {
        self.catalog.set_user(user);
        let (mut outcomes, mut written) = (Vec::new(), Vec::new());
        for payload in records(pending).0 {
            let mut list = ops(payload)?;
            let Some(&Op::Push(copy, seq)) = list.first() else { return Err(Error::Storage) };
            if let Some(outcome) = self.copies.decided.get(&(copy, seq)) {
                outcomes.push(outcome.clone());
                continue;
            }
            let outcome = self.transaction(&list)?;
            match &outcome {
                None => list.retain(|op| !matches!(op, Op::Statements(_))),
                Some(reason) => list = vec![Op::Push(copy, seq), Op::Reject(reason.clone())],
            }
            written.extend(record(&list));
            self.copies.decided.insert((copy, seq), outcome.clone());
            outcomes.push(outcome);
        }
        Ok((outcomes, written))
    }

    /// Makes the changes of a transaction, or none when one of them fails. The
    /// foreign keys are judged after the last change, on all it changed.
    fn transaction(&mut self, changes: &[Op]) -> Result<Outcome, Error> {
        self.catalog.begin()?;
        let (mut added, mut removed) = (Vec::new(), Vec::new());
        for change in changes {
            let tried = match change {
                Op::Remove(table, row) => {
                    removed.push((table.clone(), row.clone()));
                    self.remove(table, row)
                }
                Op::Add(table, row) => {
                    added.push((table.clone(), row.clone()));
                    self.add(table, row)
                }
                _ => Ok(()),
            };
            if let Err(reason) = tried {
                self.catalog.rollback()?;
                return Ok(Some(reason.to_string()));
            }
        }
        if self.catalog.check_references(&added, &removed).is_err() {
            self.catalog.rollback()?;
            return Ok(Some("constraint".to_string()));
        }
        self.catalog.commit()?;
        Ok(None)
    }

    fn remove(&mut self, table: &str, row: &Row) -> Result<(), &'static str> {
        self.check_shape(table, row)?;
        let place = self.catalog.place_of(table, row).ok().flatten().ok_or("conflict")?;
        // Equal rows pass the same policies.
        self.check_policy(table, row)?;
        self.catalog.delete(table, &[place]).map(|_| ()).map_err(|_| "conflict")
    }

    fn add(&mut self, table: &str, row: &Row) -> Result<(), &'static str> {
        self.check_shape(table, row)?;
        self.check_policy(table, row)?;
        security::check_constraints(&self.catalog, table, row).map_err(|_| "constraint")?;
        self.catalog.insert(table, vec![row.clone()]).map(|_| ()).map_err(|_| "constraint")
    }

    fn check_shape(&self, table: &str, row: &Row) -> Result<(), &'static str> {
        let fits = self.catalog.writable(table).is_ok_and(|t| t.fits(row));
        if fits { Ok(()) } else { Err("conflict") }
    }

    fn check_policy(&self, table: &str, row: &Row) -> Result<(), &'static str> {
        let guard = security::changing(&self.catalog, table);
        if security::allows(&guard, row, &self.catalog) { Ok(()) } else { Err("permission") }
    }

    /// The ops that make what the user may see of the database in an empty one: how
    /// everything is defined, and the rows the user may read.
    pub fn snapshot(&mut self, user: &str) -> Vec<Op> {
        self.catalog.set_user(user);
        let mut out = Vec::new();
        for (object, sql) in self.catalog.definitions() {
            if !matches!(object, Object::User(name) if name != user) {
                out.push(Op::Sql(sql.to_string()));
            }
        }
        for (object, _) in self.catalog.definitions() {
            let Object::Relation(name) = object else { continue };
            let Ok(table) = self.catalog.table(name) else { continue };
            let guard = security::reading(&self.catalog, name);
            let rows = table.rows().filter(|(_, row)| security::allows(&guard, row, &self.catalog));
            out.extend(rows.map(|(_, row)| Op::Add(name.clone(), row.clone())));
        }
        out
    }
}

// SYNC

/// Brings a local copy up to date with the server whose database file is at `path`,
/// or makes an empty database one. The caller holds the exclusive lock of `journal`
/// and has read all of it. Gives how many transactions were accepted and rejected.
pub fn sync(
    catalog: &mut Catalog,
    journal: &mut Journal,
    copies: &mut Copies,
    path: &str,
    run_sql: RunSql,
) -> Result<(usize, usize), Error> {
    if (copies.local.is_none() && !journal.is_empty()) || same_file(journal.path(), path) {
        return Err(Error::Storage);
    }
    let mut server = Server::default();
    // Its lock is let go when it goes out of use.
    let mut file = Journal::open_existing(path)?;
    let read = &mut server.copies;
    file.catch_up(&mut server.catalog, &mut |catalog, op| read.read(catalog, op, run_sql))?;
    if server.copies.local.is_some() {
        return Err(Error::Storage);
    }

    let (local, outcomes) = match &copies.local {
        None => {
            let user = catalog.user().to_string();
            let (id, written) = server.register(&user);
            file.append(&written)?;
            (Local { id, user, seq: 0, pending: 0 }, Vec::new())
        }
        Some(local) if server.knows(local.id, &local.user) => {
            let (outcomes, written) = server.push(&local.user, &journal.after_snapshot()?)?;
            file.append(&written)?;
            (local.clone(), outcomes)
        }
        Some(_) => return Err(Error::Storage),
    };

    let mut snapshot = vec![Op::Snapshot(local.id, local.user.clone(), local.seq)];
    for ((_, row), outcome) in catalog.table(PENDING)?.rows().zip(&outcomes) {
        if let (Value::Int(n), Some(reason)) = (&row[0], outcome) {
            snapshot.push(Op::Returned(*n, reason.clone(), row[1].to_string()));
        }
    }
    let rejected = snapshot.len() - 1;
    snapshot.extend(server.snapshot(&local.user));
    file.release()?;
    journal.commit(&snapshot)?;
    apply(catalog, snapshot, &mut |catalog, op| copies.read(catalog, op, run_sql));
    Ok((outcomes.len() - rejected, rejected))
}

#[cfg(test)]
#[path = "../tests/sync_test.rs"]
mod tests;
