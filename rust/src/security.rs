//! Users, roles and policies: who the session is, the rows of a table a user may
//! read or change, whether a user may add a row, and who may run which statement.

use crate::ast::Statement;
use crate::catalog::{Catalog, ADMIN};
use crate::eval::{check_row, passes, Env};
use crate::plan::Guard;
use crate::value::{Error, Row, Value};

/// The user a session starts as: the one that was asked for, else the user of the
/// local copy, else `admin`. `permission` when a copy belongs to somebody else.
pub fn session_user(asked: Option<&str>, copy: Option<&str>) -> Result<String, Error> {
    let asked = asked.map(str::to_ascii_lowercase);
    match (asked, copy) {
        (Some(asked), Some(copy)) if asked != copy => Err(Error::Permission),
        (_, Some(copy)) => Ok(copy.to_string()),
        (asked, None) => Ok(asked.unwrap_or_else(|| ADMIN.to_string())),
    }
}

/// Whether the current user may run the statement: only `admin` defines things and
/// changes the user, and in a local copy nobody does.
pub fn may_run(statement: &Statement, catalog: &Catalog, in_copy: bool) -> Result<(), Error> {
    let of_owner = statement.is_definition() || matches!(statement, Statement::SetUser(_));
    if of_owner && (in_copy || !is_admin(catalog)) { Err(Error::Permission) } else { Ok(()) }
}

fn is_admin(catalog: &Catalog) -> bool {
    matches!(catalog.user(), Value::Text(name) if **name == *ADMIN)
}

/// What limits the rows of a table that the current user reads.
pub fn reading(catalog: &Catalog, table: &str) -> Guard {
    guard(catalog, table, false)
}

/// What limits the rows that the current user changes, and what may become of them.
pub fn changing(catalog: &Catalog, table: &str) -> Guard {
    guard(catalog, table, true)
}

fn guard(catalog: &Catalog, table: &str, change: bool) -> Guard {
    let policies = catalog.table(table).ok()?.policies();
    if policies.is_empty() || is_admin(catalog) {
        return None;
    }
    let roles = catalog.user_roles();
    let of_user = policies.iter().filter(|p| p.roles.iter().any(|role| roles.contains(role)));
    Some(of_user.filter(|p| p.all || !change).map(|p| p.cond.clone()).collect())
}

/// Whether the row passes the guard. The condition of a policy cannot fail: it has
/// no subquery.
pub fn allows(guard: &Guard, row: &Row, catalog: &Catalog) -> bool {
    let Some(conditions) = guard else { return true };
    let env = Env { rows: std::slice::from_ref(row), outer: None, catalog };
    conditions.iter().any(|cond| passes(cond, &env) == Ok(true))
}

/// `constraint` when a row that is added to the table breaks one of its CHECKs, as
/// constraints see it: whoever the user is.
pub fn check_constraints(catalog: &Catalog, table: &str, row: &Row) -> Result<(), Error> {
    check_row(catalog.table(table)?, row, catalog)
}

/// `permission` when a new row does not pass the guard.
pub fn check_new<'r>(
    guard: &Guard,
    mut rows: impl Iterator<Item = &'r Row>,
    catalog: &Catalog,
) -> Result<(), Error> {
    if guard.is_none() || rows.all(|row| allows(guard, row, catalog)) {
        Ok(())
    } else {
        Err(Error::Permission)
    }
}

#[cfg(test)]
#[path = "../tests/security_test.rs"]
mod tests;
