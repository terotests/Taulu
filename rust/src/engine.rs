//! Each statement, transactions, locking and committing to the database file,
//! and the printed result.

use crate::ast::{Action, Statement};
use crate::binder;
use crate::catalog::{Catalog, Policy, View};
use crate::eval::{check_row, eval, eval_all, Env};
use crate::exec;
use crate::journal::{record, Journal, Op};
use crate::parser::Parser;
use crate::plan::InsertSource;
use crate::security;
use crate::sync::{self, Copies};
use crate::value::{Error, FastBuild, Row, Value};
use std::collections::{HashMap, VecDeque};
use crate::vfs::Lock;
use std::fmt::Write;
use std::rc::Rc;

/// Runs the statements of a script on an empty database in memory; gives what
/// they print.
#[cfg_attr(not(test), allow(dead_code))]
pub fn run(script: &str) -> String {
    let mut out = String::new();
    let _ = run_with(script, None, None, &mut |text| out.push_str(text));
    out
}

/// Runs the statements of a script, on the database file when a path is given,
/// as the user when one is given, and prints each result as soon as it is there.
/// `storage` when the file cannot be opened or is not a database, `permission` when
/// it is the local copy of another user; then nothing runs.
pub fn run_with(
    script: &str,
    path: Option<&str>,
    user: Option<&str>,
    print: &mut dyn FnMut(&str),
) -> Result<(), Error> {
    let mut engine = Engine {
        catalog: Catalog::default(),
        journal: None,
        copies: Copies::default(),
        ops: Vec::new(),
        sql: Vec::new(),
    };
    if let Some(path) = path {
        engine.journal = Some(Journal::open(path)?);
        engine.take(Lock::Shared)?;
        engine.release()?;
    }
    engine.catalog.set_user(&security::session_user(user, engine.copies.user())?);
    let mut parser = Parser::new(script);
    while let Some(statement) = parser.next_statement() {
        let result = statement.and_then(|s| engine.statement(s, &parser));
        match result {
            Ok(text) => print(&text),
            Err(kind) => print(&format!("error: {}\n", kind)),
        }
    }
    // A transaction still open leaves nothing in the file.
    if let Some(journal) = &mut engine.journal {
        let _ = journal.release();
    }
    Ok(())
}

/// Runs the statement of a `Q` op of the file. The UNIQUE of an index made there
/// was checked when it was committed, and what a view or a foreign key names may be
/// gone or made later (a compact file keeps the order things were made in).
fn run_sql(catalog: &mut Catalog, sql: &str) {
    catalog.set_statement(sql);
    let mut parser = Parser::new(sql);
    while let Some(statement) = parser.next_statement() {
        match statement {
            Ok(Statement::CreateIndex { name, table, columns, unique }) => {
                if let Ok(places) = binder::bind_index(catalog, &name, &table, &columns) {
                    let _ = catalog.create_index(&name, &table, places, unique, false);
                }
            }
            Ok(Statement::CreateView { name, columns, query }) => {
                let _ = catalog.create_view(&name, View { columns, query });
            }
            Ok(Statement::CreateTable { name, columns, checks, foreign }) => {
                if let Ok((columns, constraints)) = binder::bind_table_from_file(catalog, &name, &columns, &checks, &foreign) {
                    let _ = catalog.create_constrained(&name, columns, constraints);
                }
            }
            Ok(statement) => {
                let _ = execute(catalog, statement, sql, None);
            }
            Err(_) => {}
        }
    }
}

struct Engine {
    catalog: Catalog,
    journal: Option<Journal>,
    /// What the file says about local copies.
    copies: Copies,
    /// The changes of the open transaction, for the file, and the statements that
    /// made them.
    ops: Vec<Op>,
    sql: Vec<String>,
}

impl Engine {
    /// Runs a statement; with a file, under its lock, and commits to it.
    fn statement(&mut self, statement: Statement, parser: &Parser) -> Result<String, Error> {
        let open = self.catalog.in_transaction();
        if self.journal.is_none() {
            self.check(&statement, open)?;
            return execute(&mut self.catalog, statement, parser.statement_text(), None);
        }
        match statement {
            Statement::Begin if !open => {
                self.take(Lock::Exclusive)?;
                self.catalog.begin()?;
                Ok("ok\n".to_string())
            }
            Statement::Commit if open => {
                let ended = self.commit();
                self.release()?;
                ended.map(|_| "ok\n".to_string())
            }
            Statement::Rollback if open => {
                let ended = self.rollback();
                self.release()?;
                ended.map(|_| "ok\n".to_string())
            }
            Statement::Begin | Statement::Commit | Statement::Rollback => Err(Error::Transaction),
            Statement::Sync(_) | Statement::Vacuum if open => Err(Error::Transaction),
            _ if open => self.change(statement, parser, open),
            Statement::Query(_) => {
                self.take(Lock::Shared)?;
                let result = execute(&mut self.catalog, statement, "", None);
                self.release()?;
                result
            }
            Statement::Sync(path) => {
                self.take(Lock::Exclusive)?;
                let result = self.sync(&path);
                self.release()?;
                result
            }
            Statement::Vacuum => {
                self.check(&statement, open)?;
                self.take(Lock::Exclusive).map_err(|_| Error::Storage)?;
                let result = self.vacuum();
                self.release()?;
                result.map(|_| "ok\n".to_string()).map_err(|_| Error::Storage)
            }
            _ => {
                self.take(Lock::Exclusive)?;
                let result = self.alone(statement, parser);
                self.release()?;
                result
            }
        }
    }

    /// Whether the user may run the statement, and it may stand here.
    fn check(&self, statement: &Statement, open: bool) -> Result<(), Error> {
        security::may_run(statement, &self.catalog, self.copies.user().is_some())?;
        if open && matches!(statement, Statement::SetUser(_) | Statement::Vacuum) {
            return Err(Error::Transaction);
        }
        Ok(())
    }

    /// Runs a statement in a transaction of its own.
    fn alone(&mut self, statement: Statement, parser: &Parser) -> Result<String, Error> {
        self.catalog.begin()?;
        let result = self.change(statement, parser, false);
        match result {
            Ok(_) => self.commit().and(result),
            Err(_) => self.rollback().and(result),
        }
    }

    /// Runs a statement in the transaction, and keeps what it changed for the file.
    fn change(&mut self, statement: Statement, parser: &Parser, open: bool) -> Result<String, Error> {
        self.check(&statement, open)?;
        let before = self.ops.len();
        let result = execute(&mut self.catalog, statement, parser.statement_text(), Some(&mut self.ops));
        if self.ops.len() > before && self.copies.user().is_some() {
            self.sql.push(parser.statement_source().to_string());
        }
        result
    }

    /// Writes what the transaction changed to the file and ends it; when that fails
    /// the transaction is rolled back.
    fn commit(&mut self) -> Result<(), Error> {
        let Some(journal) = &mut self.journal else { return self.catalog.commit() };
        let mut ops = std::mem::take(&mut self.ops);
        let marks = if ops.is_empty() { Vec::new() } else { self.copies.marks(&self.sql) };
        self.sql.clear();
        if !marks.is_empty() {
            ops.splice(0..0, marks.iter().cloned());
        }
        if let Err(kind) = journal.commit(&ops) {
            return self.catalog.rollback().and(Err(kind));
        }
        self.catalog.commit()?;
        marks.iter().for_each(|mark| self.copies.read(&mut self.catalog, mark, run_sql));
        self.vacuum_if_large();
        Ok(())
    }

    /// Replaces the file, whose exclusive lock is held and all of it read, with a
    /// compact file of the same database: a local copy's last snapshot and pending
    /// records, or one record of everything. Nothing without a file.
    fn vacuum(&mut self) -> Result<(), Error> {
        let Some(journal) = &mut self.journal else { return Ok(()) };
        let body = if self.copies.is_local() {
            journal.from_snapshot()?
        } else {
            let ops = self.copies.compact(&self.catalog);
            if ops.is_empty() { Vec::new() } else { record(&ops) }
        };
        journal.replace(&body)
    }

    /// After a record was appended: a VACUUM when the file has grown large. The
    /// commit stands when it fails.
    fn vacuum_if_large(&mut self) {
        if self.journal.as_ref().is_some_and(Journal::is_large) {
            let _ = self.vacuum();
        }
    }

    fn rollback(&mut self) -> Result<(), Error> {
        self.ops.clear();
        self.sql.clear();
        self.catalog.rollback()
    }

    fn sync(&mut self, path: &str) -> Result<String, Error> {
        let Some(journal) = &mut self.journal else { return Err(Error::Storage) };
        let (pushed, rejected) = sync::sync(&mut self.catalog, journal, &mut self.copies, path, run_sql)?;
        self.vacuum_if_large();
        Ok(format!("pushed {} rejected {}\n", pushed, rejected))
    }

    /// Takes the lock of the file and applies what other processes committed.
    fn take(&mut self, lock: Lock) -> Result<(), Error> {
        let Some(journal) = &mut self.journal else { return Ok(()) };
        if journal.lock(lock, false)? {
            // The file was replaced: it is read again from its start.
            let user = self.catalog.user().to_string();
            self.catalog.clear();
            self.catalog.set_user(&user);
            self.copies = Copies::default();
        }
        let copies = &mut self.copies;
        let caught = journal.catch_up(&mut self.catalog, &mut |catalog, op| copies.read(catalog, op, run_sql));
        if caught.is_err() {
            let _ = journal.release();
        }
        caught
    }

    fn release(&mut self) -> Result<(), Error> {
        self.journal.as_mut().map_or(Ok(()), Journal::release)
    }
}

/// Runs one statement. All errors come before the first change.
/// With `log` the changes it made are added to it, when it succeeds; `text` is the
/// statement as written.
fn execute(
    catalog: &mut Catalog,
    statement: Statement,
    text: &str,
    log: Option<&mut Vec<Op>>,
) -> Result<String, Error> {
    let definition = statement.is_definition();
    if definition {
        catalog.set_statement(text);
    }
    match statement {
        Statement::CreateTable { name, columns, checks, foreign } => {
            let (columns, constraints) = binder::bind_table(catalog, &name, &columns, &checks, &foreign)?;
            catalog.create_constrained(&name, columns, constraints)?;
        }
        Statement::DropTable(name) => catalog.drop_table(&name)?,
        Statement::CreateView { name, columns, query } => {
            let view = View { columns, query };
            binder::bind_view(catalog, &view)?;
            catalog.create_view(&name, view)?;
        }
        Statement::DropView(name) => catalog.drop_view(&name)?,
        Statement::CreateIndex { name, table, columns, unique } => {
            let places = binder::bind_index(catalog, &name, &table, &columns)?;
            catalog.create_index(&name, &table, places, unique, true)?;
        }
        Statement::DropIndex(name) => catalog.drop_index(&name)?,
        Statement::CreateRole(name) => catalog.create_role(&name)?,
        Statement::CreateUser { name, roles } => catalog.create_user(&name, roles)?,
        Statement::CreatePolicy { name, table, all, roles, cond } => {
            let cond = Rc::new(binder::bind_policy(catalog, &name, &table, &roles, &cond)?);
            catalog.create_policy(&table, Policy { name, all, roles, cond })?;
        }
        Statement::DropPolicy { name, table } => catalog.drop_policy(&table, &name)?,
        Statement::SetUser(name) => catalog.set_user(&name),
        // The engine runs it when it has a file.
        Statement::Sync(_) => return Err(Error::Storage),
        // Without a file there is nothing to make compact.
        Statement::Vacuum => {}
        Statement::Begin => catalog.begin()?,
        Statement::Commit => catalog.commit()?,
        Statement::Rollback => catalog.rollback()?,
        Statement::Insert { table, columns, source } => {
            let plan = binder::bind_insert(catalog, &table, &columns, &source)?;
            let given: Vec<Row> = match &plan.source {
                InsertSource::Query(query) => exec::run_query(query, None, catalog, None)?,
                InsertSource::Values(rows) => {
                    let env = Env { rows: &[], outer: None, catalog };
                    rows.iter()
                        .map(|row| eval_all(row, &env).map(Row::from))
                        .collect::<Result<_, _>>()?
                }
            };
            let whole = plan.columns.iter().enumerate().all(|(i, c)| *c == Ok(i));
            let rows = if whole {
                given
            } else {
                let fill = |row: &Row| {
                    let values = plan.columns.iter().map(|c| match c {
                        Ok(place) => row[*place].clone(),
                        Err(default) => default.clone(),
                    });
                    values.collect()
                };
                given.iter().map(fill).collect()
            };
            security::check_new(&plan.guard, rows.iter(), catalog)?;
            let count = Effects::run(catalog, log, |effects, catalog| effects.insert(catalog, &table, rows))?;
            return Ok(format!("inserted {}\n", count));
        }
        Statement::Update { table, set, filter } => {
            let plan = binder::bind_update(catalog, &table, &set, &filter)?;
            let mut changes = exec::matching(&table, &plan, catalog)?;
            for (_, row) in &mut changes {
                let mut new = row.to_vec();
                let env = Env { rows: std::slice::from_ref(row), outer: None, catalog };
                for (column, expr) in &plan.set {
                    new[*column] = eval(expr, &env)?;
                }
                *row = new.into();
            }
            security::check_new(&plan.guard, changes.iter().map(|(_, row)| row), catalog)?;
            let count = Effects::run(catalog, log, |effects, catalog| effects.update(catalog, &table, changes))?;
            return Ok(format!("updated {}\n", count));
        }
        Statement::Delete { table, filter } => {
            let plan = binder::bind_update(catalog, &table, &[], &filter)?;
            let found = exec::matching(&table, &plan, catalog)?;
            let places: Vec<u32> = found.iter().map(|(p, _)| *p).collect();
            let count = Effects::run(catalog, log, |effects, catalog| effects.delete(catalog, &table, &places))?;
            return Ok(format!("deleted {}\n", count));
        }
        Statement::Query(query) => {
            let plan = binder::bind_query(catalog, &query)?;
            let rows = exec::run_query(&plan, None, catalog, None)?;
            return Ok(table_text(&plan.names, &rows));
        }
    }
    if let (Some(log), true) = (log, definition) {
        log.push(Op::Sql(text.to_string()));
    }
    Ok("ok\n".to_string())
}

/// A parent row whose key is gone, with what has to happen to the rows that refer to
/// it: the table, whether it was deleted, and its values before and after.
struct Gone {
    table: String,
    deleted: bool,
    rows: Vec<(Row, Option<Row>)>,
}

type Key = Box<[Value]>;

/// What one INSERT, UPDATE or DELETE changes in every table, with the actions of the
/// foreign keys, judged as a whole at its end: NOT NULL and UNIQUE as each table
/// changes, the CHECKs and the foreign keys after the last change.
#[derive(Default)]
struct Effects {
    /// The changes for the file, when they are kept.
    ops: Option<Vec<Op>>,
    /// The rows added or changed: their table and place.
    touched: Vec<(String, u32)>,
    /// The rows deleted and the values of changed rows before.
    removed: Vec<(String, Row)>,
    /// The parent rows whose actions have not run yet.
    waiting: VecDeque<Gone>,
    /// For a foreign key of a table (its place among them), the places of the rows
    /// with each key; made when an action first needs it, with places that may have
    /// changed since, which are checked when they are used.
    children: HashMap<(String, usize), HashMap<Key, Vec<u32>, FastBuild>>,
}

impl Effects {
    /// Makes the changes of a statement with `change` and all they cause, or none when
    /// anything fails; adds them to the log. Gives what `change` gives.
    fn run(
        catalog: &mut Catalog,
        log: Option<&mut Vec<Op>>,
        change: impl FnOnce(&mut Effects, &mut Catalog) -> Result<usize, Error>,
    ) -> Result<usize, Error> {
        let mut effects = Effects { ops: log.is_some().then(Vec::new), ..Effects::default() };
        let savepoint = catalog.savepoint();
        let result = change(&mut effects, catalog).and_then(|count| effects.finish(catalog).map(|_| count));
        match result {
            Ok(count) => {
                catalog.keep(savepoint)?;
                if let (Some(log), Some(ops)) = (log, effects.ops) {
                    log.extend(ops);
                }
                Ok(count)
            }
            Err(kind) => catalog.undo_to(savepoint).and(Err(kind)),
        }
    }

    fn insert(&mut self, catalog: &mut Catalog, table: &str, rows: Vec<Row>) -> Result<usize, Error> {
        let from = catalog.table(table)?.end();
        let added = self.ops.is_some().then(|| rows.clone());
        let count = catalog.insert(table, rows)?;
        if let (Some(ops), Some(added)) = (&mut self.ops, added) {
            ops.extend(added.into_iter().map(|row| Op::Add(table.to_string(), row)));
        }
        self.touched.extend((from..from + count as u32).map(|place| (table.to_string(), place)));
        Ok(count)
    }

    /// `changes` are in the order of their places.
    fn update(&mut self, catalog: &mut Catalog, table: &str, changes: Vec<(u32, Row)>) -> Result<usize, Error> {
        let t = catalog.table(table)?;
        let old: Vec<Row> = changes.iter().filter_map(|(place, _)| t.row(*place).cloned()).collect();
        let new: Vec<(u32, Row)> = changes.clone();
        let count = catalog.update(table, changes)?;
        if let Some(ops) = &mut self.ops {
            ops.extend(old.iter().map(|row| Op::Remove(table.to_string(), row.clone())));
            ops.extend(new.iter().map(|(_, row)| Op::Add(table.to_string(), row.clone())));
        }
        for ((name, place), children) in &mut self.children {
            if name == table {
                let key = catalog.foreign_key(name, *place)?;
                for (place, row) in &new {
                    if let Some(values) = key.key(row) {
                        children.entry(values).or_default().push(*place);
                    }
                }
            }
        }
        self.touched.extend(new.iter().map(|(place, _)| (table.to_string(), *place)));
        self.removed.extend(old.iter().map(|row| (table.to_string(), row.clone())));
        let rows = old.into_iter().zip(new.into_iter().map(|(_, row)| Some(row))).collect();
        self.waiting.push_back(Gone { table: table.to_string(), deleted: false, rows });
        Ok(count)
    }

    fn delete(&mut self, catalog: &mut Catalog, table: &str, places: &[u32]) -> Result<usize, Error> {
        let t = catalog.table(table)?;
        let old: Vec<Row> = places.iter().filter_map(|place| t.row(*place).cloned()).collect();
        let count = catalog.delete(table, places)?;
        if let Some(ops) = &mut self.ops {
            ops.extend(old.iter().map(|row| Op::Remove(table.to_string(), row.clone())));
        }
        self.removed.extend(old.iter().map(|row| (table.to_string(), row.clone())));
        let rows = old.into_iter().map(|row| (row, None)).collect();
        self.waiting.push_back(Gone { table: table.to_string(), deleted: true, rows });
        Ok(count)
    }

    /// Runs the actions of the foreign keys until nothing is left to change, then
    /// judges the CHECKs of the new rows and the foreign keys.
    fn finish(&mut self, catalog: &mut Catalog) -> Result<(), Error> {
        while let Some(gone) = self.waiting.pop_front() {
            for (child, place) in catalog.referring(&gone.table) {
                self.act(catalog, &gone, &child, place)?;
            }
        }
        let mut added = Vec::new();
        for (name, place) in &self.touched {
            let table = catalog.table(name)?;
            let Some(row) = table.row(*place) else { continue };
            check_row(table, row, catalog)?;
            if !table.constraints.foreign.is_empty() {
                added.push((name.clone(), row.clone()));
            }
        }
        catalog.check_references(&added, &self.removed)
    }

    /// Carries out the action of a foreign key of `child` (at `place` among them) for
    /// the parent rows that are gone.
    fn act(&mut self, catalog: &mut Catalog, gone: &Gone, child: &str, place: usize) -> Result<(), Error> {
        let key = catalog.foreign_key(child, place)?.clone();
        let action = if gone.deleted { key.on_delete } else { key.on_update };
        if matches!(action, Action::NoAction | Action::Restrict) {
            return Ok(());
        }
        // The key each gone parent row had, and the one it has now.
        let mut moved: HashMap<Key, Option<Key>, FastBuild> = HashMap::default();
        for (old, new) in &gone.rows {
            let Some(was) = key.parent_key(old) else { continue };
            let now = new.as_ref().map(|row| key.parent_columns.iter().map(|&c| row[c].clone()).collect::<Key>());
            if now.as_ref() != Some(&was) {
                moved.insert(was, now);
            }
        }
        if moved.is_empty() {
            return Ok(());
        }
        let table = catalog.table(child)?;
        let children = self.children.entry((child.to_string(), place)).or_insert_with(|| {
            let mut children: HashMap<Key, Vec<u32>, FastBuild> = HashMap::default();
            for (place, row) in table.rows() {
                if let Some(values) = key.key(row) {
                    children.entry(values).or_default().push(place);
                }
            }
            children
        });
        let mut found: Vec<(u32, &Key)> = Vec::new();
        for (was, _) in moved.iter() {
            for &p in children.get(was).map_or(&[][..], |p| p.as_slice()) {
                if table.row(p).and_then(|row| key.key(row)).as_ref() == Some(was) {
                    found.push((p, was));
                }
            }
        }
        found.sort_by_key(|(p, _)| *p);
        found.dedup_by_key(|(p, _)| *p);
        if action == Action::Cascade && gone.deleted {
            let places: Vec<u32> = found.iter().map(|(p, _)| *p).collect();
            return self.delete(catalog, child, &places).map(|_| ());
        }
        let mut changes = Vec::new();
        for (p, was) in found {
            let Some(row) = table.row(p) else { continue };
            let mut new = row.to_vec();
            for (i, &c) in key.columns.iter().enumerate() {
                new[c] = match (&action, moved.get(was)) {
                    (Action::Cascade, Some(Some(now))) => now[i].clone(),
                    _ => Value::Null,
                };
            }
            if *new != **row {
                changes.push((p, new.into()));
            }
        }
        if !changes.is_empty() {
            self.update(catalog, child, changes)?;
        }
        Ok(())
    }
}

fn table_text(names: &[String], rows: &[Row]) -> String {
    let mut out = names.join("|");
    out.push('\n');
    for row in rows {
        for (i, value) in row.iter().enumerate() {
            if i > 0 {
                out.push('|');
            }
            let _ = write!(out, "{}", value);
        }
        out.push('\n');
    }
    let _ = writeln!(out, "({} rows)", rows.len());
    out
}

#[cfg(test)]
#[path = "../tests/engine_test.rs"]
mod tests;
