//! Users, roles and policies: who the session is, which statements a user may
//! run, which rows of a table a user may read, and which ones change or add.
//!
//! The catalog keeps roles, users and policies as they were made. `mine` says
//! which policies are for a user; the binder checks their conditions and makes
//! the user's `Access`, which queries carry as filters of their tables and
//! which `may_read` and `may_change` judge for a single row.
use ranger::prelude::*;

use crate::ast::*;
use crate::catalog::Catalog;
use crate::evaluate::Ctx;
use crate::plan::{fail, Access, PExpr};
use crate::value;
use crate::value::Row;

/// The owner of every database, whom no policy limits.
pub const OWNER: &str = "admin";

/// Is the statement the owner's alone?
fn owner_only(s: &Statement) -> bool {
    match s {
        Statement::SetUser(_) => true,
        _ => is_schema(s),
    }
}

/// Is it a CREATE or DROP?
pub fn is_schema(s: &Statement) -> bool {
    match s {
        Statement::CreateTable(_) => true,
        Statement::CreateView(_) => true,
        Statement::DropTable(_) => true,
        Statement::DropView(_) => true,
        Statement::CreateIndex(_) => true,
        Statement::DropIndex(_) => true,
        Statement::CreateRole(_) => true,
        Statement::CreateUser(_) => true,
        Statement::CreatePolicy(_) => true,
        Statement::DropPolicy(_) => true,
        _ => false,
    }
}

/// `permission` when the user may not run the statement. In a local copy
/// nobody changes the schema or the user.
pub fn permit(s: &Statement, user: &str, in_copy: bool) -> Result<bool, string> {
    if owner_only(s) && (in_copy || user != OWNER) {
        return Err(fail("permission"));
    }
    Ok(true)
}

// ---- CREATE and DROP: every `table` error

fn known_roles(cat: &Catalog, roles: &Vec<string>) -> Result<bool, string> {
    for r in roles.iter() {
        if cat.role(r) < 0 {
            return Err(fail("table"));
        }
    }
    Ok(true)
}

pub fn check_role(cat: &Catalog, name: &str) -> Result<bool, string> {
    if name == OWNER || cat.role(name) >= 0 {
        return Err(fail("table"));
    }
    Ok(true)
}

pub fn check_user(cat: &Catalog, u: &CreateUser) -> Result<bool, string> {
    if u.name == OWNER || cat.user(&u.name) >= 0 {
        return Err(fail("table"));
    }
    known_roles(cat, &u.roles)
}

/// The names of a new policy; its condition is checked by the binder.
pub fn check_policy(cat: &Catalog, p: &CreatePolicy) -> Result<bool, string> {
    if cat.own_table(&p.table) < 0 || cat.policy(&p.table, &p.name) >= 0 {
        return Err(fail("table"));
    }
    known_roles(cat, &p.roles)
}

pub fn check_drop_policy(cat: &Catalog, p: &DropPolicy) -> Result<bool, string> {
    if cat.policy(&p.table, &p.name) < 0 {
        return Err(fail("table"));
    }
    Ok(true)
}

// ---- rows

/// The numbers of the policies for one of the roles of the user; a user that
/// was never created has no roles.
pub fn mine(cat: &Catalog, user: &str) -> Vec<int> {
    let mut out: Vec<int> = Vec::new();
    let u = cat.user(user);
    if u < 0 {
        return out;
    }
    let roles = &cat.users[u as usize].roles;
    for i in 0..cat.policies.len() {
        let mut hit = false;
        for r in cat.policies[i].roles.iter() {
            hit = hit || roles.contains(r);
        }
        if hit && cat.is_policy(i as int) {
            out.push(i as int);
        }
    }
    out
}

fn any_true(ctx: &mut Ctx, cat: &Catalog, conds: &Vec<PExpr>, row: &Row) -> bool {
    for c in conds.iter() {
        let v = ctx.eval(cat, c, row);
        if value::is_true(&v) {
            return true;
        }
    }
    false
}

/// Does the row of the table exist for the user?
pub fn may_read(ctx: &mut Ctx, cat: &Catalog, access: &Access, table: int, row: &Row) -> bool {
    if table as usize >= access.guards.len() || !access.guards[table as usize].secured {
        return true;
    }
    any_true(ctx, cat, &access.guards[table as usize].read, row)
}

/// May the user change the row, or add it to the table?
pub fn may_change(ctx: &mut Ctx, cat: &Catalog, access: &Access, table: int, row: &Row) -> bool {
    if table as usize >= access.guards.len() || !access.guards[table as usize].secured {
        return true;
    }
    any_true(ctx, cat, &access.guards[table as usize].change, row)
}

/// `permission` when a new row of a statement does not pass its checks.
pub fn check_new(ctx: &mut Ctx, cat: &Catalog, check: &Vec<PExpr>, rows: &Vec<Row>) -> Result<bool, string> {
    if check.len() > 0 {
        for r in rows.iter() {
            if !ctx.passes(cat, check, r) {
                if ctx.failed() {
                    return Err(ctx.error.clone());
                }
                return Err(fail("permission"));
            }
        }
    }
    Ok(true)
}
