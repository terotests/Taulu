//! Each statement, transactions, locking and committing to the database file,
//! and the printed result.

use crate::ast::Statement;
use crate::binder;
use crate::catalog::{Catalog, Policy, View};
use crate::eval::{eval, eval_all, Env};
use crate::exec;
use crate::journal::{Journal, Op};
use crate::parser::Parser;
use crate::plan::InsertSource;
use crate::security;
use crate::sync::{self, Copies};
use crate::value::{Error, Row};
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
/// was checked when it was committed, and what a view reads may be gone.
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
            Statement::Sync(_) if open => Err(Error::Transaction),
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
        if open && matches!(statement, Statement::SetUser(_)) {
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
        Ok(())
    }

    fn rollback(&mut self) -> Result<(), Error> {
        self.ops.clear();
        self.sql.clear();
        self.catalog.rollback()
    }

    fn sync(&mut self, path: &str) -> Result<String, Error> {
        let Some(journal) = &mut self.journal else { return Err(Error::Storage) };
        let (pushed, rejected) = sync::sync(&mut self.catalog, journal, &mut self.copies, path, run_sql)?;
        Ok(format!("pushed {} rejected {}\n", pushed, rejected))
    }

    /// Takes the lock of the file and applies what other processes committed.
    fn take(&mut self, lock: Lock) -> Result<(), Error> {
        let Some(journal) = &mut self.journal else { return Ok(()) };
        let copies = &mut self.copies;
        journal.take(lock, &mut self.catalog, &mut |catalog, op| copies.read(catalog, op, run_sql))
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
        Statement::CreateTable { name, columns } => {
            catalog.create_table(&name, binder::bind_columns(&columns)?)?;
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
            let added = log.is_some().then(|| rows.clone());
            let count = catalog.insert(&table, rows)?;
            if let (Some(log), Some(added)) = (log, added) {
                log.extend(added.into_iter().map(|row| Op::Add(table.clone(), row)));
            }
            return Ok(format!("inserted {}\n", count));
        }
        Statement::Update { table, set, filter } => {
            let plan = binder::bind_update(catalog, &table, &set, &filter)?;
            let mut changes = exec::matching(&table, &plan, catalog)?;
            let old: Option<Vec<Row>> = log.is_some().then(|| changes.iter().map(|(_, r)| r.clone()).collect());
            for (_, row) in &mut changes {
                let mut new = row.to_vec();
                let env = Env { rows: std::slice::from_ref(row), outer: None, catalog };
                for (column, expr) in &plan.set {
                    new[*column] = eval(expr, &env)?;
                }
                *row = new.into();
            }
            security::check_new(&plan.guard, changes.iter().map(|(_, row)| row), catalog)?;
            let new: Option<Vec<Row>> = log.is_some().then(|| changes.iter().map(|(_, r)| r.clone()).collect());
            let count = catalog.update(&table, changes)?;
            if let (Some(log), Some(old), Some(new)) = (log, old, new) {
                log.extend(old.into_iter().map(|row| Op::Remove(table.clone(), row)));
                log.extend(new.into_iter().map(|row| Op::Add(table.clone(), row)));
            }
            return Ok(format!("updated {}\n", count));
        }
        Statement::Delete { table, filter } => {
            let plan = binder::bind_update(catalog, &table, &[], &filter)?;
            let found = exec::matching(&table, &plan, catalog)?;
            let places: Vec<u32> = found.iter().map(|(p, _)| *p).collect();
            let count = catalog.delete(&table, &places)?;
            if let Some(log) = log {
                log.extend(found.into_iter().map(|(_, row)| Op::Remove(table.clone(), row)));
            }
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
