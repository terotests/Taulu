//! Each statement, transactions, and the printed result.

use crate::ast::Statement;
use crate::binder;
use crate::catalog::{Catalog, View};
use crate::eval::{eval, eval_all, Env};
use crate::exec;
use crate::parser::Parser;
use crate::plan::InsertSource;
use crate::value::{Error, Row};
use std::fmt::Write;

/// Runs the statements of a script; gives what they print.
pub fn run(script: &str) -> String {
    let mut parser = Parser::new(script);
    let mut catalog = Catalog::default();
    let mut out = String::new();
    while let Some(statement) = parser.next_statement() {
        let result = statement.and_then(|s| execute(&mut catalog, s));
        match result {
            Ok(text) => out.push_str(&text),
            Err(kind) => {
                let _ = writeln!(out, "error: {}", kind);
            }
        }
    }
    out
}

/// Runs one statement. All errors come before the first change.
fn execute(catalog: &mut Catalog, statement: Statement) -> Result<String, Error> {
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
            return Ok(format!("inserted {}\n", catalog.insert(&table, rows)?));
        }
        Statement::Update { table, set, filter } => {
            let plan = binder::bind_update(catalog, &table, &set, &filter)?;
            let mut changes = exec::matching(&table, &plan.joins, catalog)?;
            for (_, row) in &mut changes {
                let mut new = row.to_vec();
                let env = Env { rows: std::slice::from_ref(row), outer: None, catalog };
                for (column, expr) in &plan.set {
                    new[*column] = eval(expr, &env)?;
                }
                *row = new.into();
            }
            return Ok(format!("updated {}\n", catalog.update(&table, changes)?));
        }
        Statement::Delete { table, filter } => {
            let plan = binder::bind_update(catalog, &table, &[], &filter)?;
            let places: Vec<u32> =
                exec::matching(&table, &plan.joins, catalog)?.iter().map(|(p, _)| *p).collect();
            return Ok(format!("deleted {}\n", catalog.delete(&table, &places)?));
        }
        Statement::Query(query) => {
            let plan = binder::bind_query(catalog, &query)?;
            let rows = exec::run_query(&plan, None, catalog, None)?;
            return Ok(table_text(&plan.names, &rows));
        }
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
