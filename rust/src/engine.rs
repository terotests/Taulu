//! Each statement, transactions, locking and committing to the database file,
//! and the printed result.

use crate::ast::Statement;
use crate::binder;
use crate::catalog::{Catalog, View};
use crate::eval::{eval, eval_all, Env};
use crate::exec;
use crate::journal::{Journal, Op};
use crate::parser::Parser;
use crate::plan::InsertSource;
use crate::value::{Error, Row};
use crate::vfs::Lock;
use std::fmt::Write;

/// Runs the statements of a script on an empty database in memory; gives what
/// they print.
#[cfg_attr(not(test), allow(dead_code))]
pub fn run(script: &str) -> String {
    let mut out = String::new();
    let _ = run_with(script, None, &mut |text| out.push_str(text));
    out
}

/// Runs the statements of a script, on the database file when a path is given,
/// and prints each result as soon as it is there. `storage` when the file cannot
/// be opened or is not a database; then nothing runs.
pub fn run_with(script: &str, path: Option<&str>, print: &mut dyn FnMut(&str)) -> Result<(), Error> {
    let mut engine = Engine { catalog: Catalog::default(), journal: None, pending: Vec::new() };
    if let Some(path) = path {
        let mut journal = Journal::open(path)?;
        journal.take(Lock::Shared, &mut engine.catalog, &mut run_sql)?;
        journal.release()?;
        engine.journal = Some(journal);
    }
    let mut parser = Parser::new(script);
    while let Some(statement) = parser.next_statement() {
        let result = statement.and_then(|s| engine.statement(s, parser.statement_text()));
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
/// was checked when it was committed.
fn run_sql(catalog: &mut Catalog, sql: &str) {
    let mut parser = Parser::new(sql);
    while let Some(statement) = parser.next_statement() {
        match statement {
            Ok(Statement::CreateIndex { name, table, columns, unique }) => {
                if let Ok(places) = binder::bind_index(catalog, &name, &table, &columns) {
                    let _ = catalog.create_index(&name, &table, places, unique, false);
                }
            }
            Ok(statement) => {
                let _ = execute(catalog, statement, "", None);
            }
            Err(_) => {}
        }
    }
}

struct Engine {
    catalog: Catalog,
    journal: Option<Journal>,
    /// The changes of the open transaction, for the file.
    pending: Vec<Op>,
}

impl Engine {
    /// Runs a statement; with a file, under its lock, and commits to it.
    fn statement(&mut self, statement: Statement, text: &str) -> Result<String, Error> {
        let catalog = &mut self.catalog;
        let Some(journal) = &mut self.journal else {
            return execute(catalog, statement, text, None);
        };
        let open = catalog.in_transaction();
        match statement {
            Statement::Begin if !open => {
                journal.take(Lock::Exclusive, catalog, &mut run_sql)?;
                self.pending.clear();
                execute(catalog, statement, text, None)
            }
            Statement::Commit if open => {
                let written = journal.commit(&self.pending);
                self.pending.clear();
                let ended = match written {
                    Ok(()) => catalog.commit(),
                    Err(kind) => catalog.rollback().and(Err(kind)),
                };
                journal.release()?;
                ended.map(|_| "ok\n".to_string())
            }
            Statement::Rollback if open => {
                self.pending.clear();
                let ended = catalog.rollback();
                journal.release()?;
                ended.map(|_| "ok\n".to_string())
            }
            Statement::Begin | Statement::Commit | Statement::Rollback => Err(Error::Transaction),
            _ if open => execute(catalog, statement, text, Some(&mut self.pending)),
            Statement::Query(_) => {
                journal.take(Lock::Shared, catalog, &mut run_sql)?;
                let result = execute(catalog, statement, text, None);
                journal.release()?;
                result
            }
            _ => {
                journal.take(Lock::Exclusive, catalog, &mut run_sql)?;
                catalog.begin()?;
                let mut ops = Vec::new();
                let mut result = execute(catalog, statement, text, Some(&mut ops));
                if result.is_ok() {
                    result = journal.commit(&ops).and(result);
                }
                match result {
                    Ok(_) => catalog.commit()?,
                    Err(_) => catalog.rollback()?,
                }
                journal.release()?;
                result
            }
        }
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
    let definition = matches!(
        statement,
        Statement::CreateTable { .. }
            | Statement::DropTable(_)
            | Statement::CreateView { .. }
            | Statement::DropView(_)
            | Statement::CreateIndex { .. }
            | Statement::DropIndex(_)
    );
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
            let added = log.is_some().then(|| rows.clone());
            let count = catalog.insert(&table, rows)?;
            if let (Some(log), Some(added)) = (log, added) {
                log.extend(added.into_iter().map(|row| Op::Add(table.clone(), row)));
            }
            return Ok(format!("inserted {}\n", count));
        }
        Statement::Update { table, set, filter } => {
            let plan = binder::bind_update(catalog, &table, &set, &filter)?;
            let mut changes = exec::matching(&table, &plan.joins, catalog)?;
            let old: Option<Vec<Row>> = log.is_some().then(|| changes.iter().map(|(_, r)| r.clone()).collect());
            for (_, row) in &mut changes {
                let mut new = row.to_vec();
                let env = Env { rows: std::slice::from_ref(row), outer: None, catalog };
                for (column, expr) in &plan.set {
                    new[*column] = eval(expr, &env)?;
                }
                *row = new.into();
            }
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
            let found = exec::matching(&table, &plan.joins, catalog)?;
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
