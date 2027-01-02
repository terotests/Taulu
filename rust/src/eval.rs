//! The value of a bound expression for a row, subqueries included.

use crate::ast::{BinOp, Func};
use crate::catalog::{Catalog, Table};
use crate::exec;
use crate::functions;
use crate::plan::{ColumnRef, Expr, SubResult, Subquery, ValueSet};
use crate::value::{and, compare, not, Error, KeyTable, Row, Value};
use std::cmp::Ordering;
use std::rc::Rc;

/// What an expression sees: one row of each source of its query, and the same of
/// the enclosing query.
pub struct Env<'a> {
    pub rows: &'a [Row],
    pub outer: Option<&'a Env<'a>>,
    pub catalog: &'a Catalog,
}

const NULL: Value = Value::Null;

impl<'a> Env<'a> {
    fn column(&self, c: &ColumnRef) -> &Value {
        let mut env = self;
        for _ in 0..c.depth {
            match env.outer {
                Some(outer) => env = outer,
                None => return &NULL,
            }
        }
        &env.rows[c.source][c.column]
    }
}

/// The value without a copy when it is a column or a constant.
fn borrow<'x>(expr: &'x Expr, env: &'x Env, slot: &'x mut Value) -> Result<&'x Value, Error> {
    match expr {
        Expr::Const(v) => Ok(v),
        Expr::CurrentUser => Ok(env.catalog.user()),
        Expr::Column(c) => Ok(env.column(c)),
        _ => {
            *slot = eval(expr, env)?;
            Ok(slot)
        }
    }
}

/// Whether the row passes the condition.
pub fn passes(cond: &Expr, env: &Env) -> Result<bool, Error> {
    Ok(truth(cond, env)? == Some(true))
}

/// `constraint` when the row breaks a CHECK of the table: its condition is 0. A
/// condition that is NULL lets the row through.
pub fn check_row(table: &Table, row: &Row, catalog: &Catalog) -> Result<(), Error> {
    let env = Env { rows: std::slice::from_ref(row), outer: None, catalog };
    for check in &table.constraints.checks {
        if truth(check, &env)? == Some(false) {
            return Err(Error::Constraint);
        }
    }
    Ok(())
}

pub fn all_pass(conds: &[Expr], env: &Env) -> Result<bool, Error> {
    for cond in conds {
        if !passes(cond, env)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn eval_all(exprs: &[Expr], env: &Env) -> Result<Vec<Value>, Error> {
    exprs.iter().map(|e| eval(e, env)).collect()
}

pub fn eval(expr: &Expr, env: &Env) -> Result<Value, Error> {
    Ok(match expr {
        Expr::Const(v) => v.clone(),
        Expr::CurrentUser => env.catalog.user().clone(),
        Expr::Column(c) => env.column(c).clone(),
        Expr::Neg(a) => functions::negate(&eval(a, env)?)?,
        Expr::Binary(op, a, b) => {
            let (mut a_slot, mut b_slot) = (NULL, NULL);
            let a = borrow(a, env, &mut a_slot)?;
            let b = borrow(b, env, &mut b_slot)?;
            match op {
                BinOp::Concat => functions::concat(a, b),
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                    functions::arithmetic(*op, a, b)?
                }
                _ => Value::from_truth(compare(a, b).map(|o| holds(*op, o))),
            }
        }
        Expr::Case { operand, whens, other } => return case(operand, whens, other, env),
        Expr::Scalar(sub) => match subquery(sub, env, scalar)? {
            SubResult::Value(v) => v,
            _ => NULL,
        },
        Expr::Call(func, args) => return call(*func, args, env),
        // The rest are conditions.
        _ => Value::from_truth(truth(expr, env)?),
    })
}

fn holds(op: BinOp, order: Ordering) -> bool {
    match op {
        BinOp::Eq => order.is_eq(),
        BinOp::Ne => order.is_ne(),
        BinOp::Lt => order.is_lt(),
        BinOp::Le => order.is_le(),
        BinOp::Gt => order.is_gt(),
        BinOp::Ge => order.is_ge(),
        _ => false,
    }
}

/// The value of an expression as a condition; None is unknown.
fn truth(expr: &Expr, env: &Env) -> Result<Option<bool>, Error> {
    let (negated, result) = match expr {
        Expr::Not(a) => (true, truth(a, env)?),
        Expr::And(a, b) => match truth(a, env)? {
            Some(false) => (false, Some(false)),
            left => (false, and(left, truth(b, env)?)),
        },
        Expr::Or(a, b) => match truth(a, env)? {
            Some(true) => (false, Some(true)),
            left => (false, crate::value::or(left, truth(b, env)?)),
        },
        Expr::IsNull(a, negated) => {
            let mut slot = NULL;
            (*negated, Some(borrow(a, env, &mut slot)?.is_null()))
        }
        Expr::InList(a, list, negated) => (*negated, in_list(&eval(a, env)?, list, env)?),
        Expr::InQuery(a, sub, negated) => {
            let a = eval(a, env)?;
            let SubResult::Set(set) = subquery(sub, env, set)? else { return Ok(None) };
            (*negated, in_set(&a, &set))
        }
        Expr::Between(a, low, high, negated) => {
            let a = eval(a, env)?;
            let above = compare(&a, &eval(low, env)?).map(|o| o.is_ge());
            let below = compare(&a, &eval(high, env)?).map(|o| o.is_le());
            (*negated, and(above, below))
        }
        Expr::Like(a, pattern, negated) => {
            let (mut a_slot, mut p_slot) = (NULL, NULL);
            let a = borrow(a, env, &mut a_slot)?;
            (*negated, functions::like(a, borrow(pattern, env, &mut p_slot)?))
        }
        Expr::Exists(sub) => {
            (false, Some(matches!(subquery(sub, env, exists)?, SubResult::Exists(true))))
        }
        _ => {
            let mut slot = NULL;
            (false, borrow(expr, env, &mut slot)?.truth())
        }
    };
    Ok(if negated { not(result) } else { result })
}

fn in_list(a: &Value, list: &[Expr], env: &Env) -> Result<Option<bool>, Error> {
    let mut result = Some(false);
    for member in list {
        let mut slot = NULL;
        match compare(a, borrow(member, env, &mut slot)?) {
            Some(Ordering::Equal) => return Ok(Some(true)),
            Some(_) => {}
            None => result = None,
        }
    }
    Ok(result)
}

fn in_set(a: &Value, set: &ValueSet) -> Option<bool> {
    if set.keys.len() == 0 && !set.has_null {
        Some(false)
    } else if a.is_null() {
        None
    } else if set.keys.find(std::slice::from_ref(a)).is_some() {
        Some(true)
    } else if set.has_null {
        None
    } else {
        Some(false)
    }
}

fn case(
    operand: &Option<Box<Expr>>,
    whens: &[(Expr, Expr)],
    other: &Option<Box<Expr>>,
    env: &Env,
) -> Result<Value, Error> {
    let operand = operand.as_ref().map(|e| eval(e, env)).transpose()?;
    for (when, then) in whens {
        let matched = match &operand {
            None => passes(when, env)?,
            Some(x) => compare(x, &eval(when, env)?) == Some(Ordering::Equal),
        };
        if matched {
            return eval(then, env);
        }
    }
    other.as_ref().map_or(Ok(NULL), |e| eval(e, env))
}

fn call(func: Func, args: &[Expr], env: &Env) -> Result<Value, Error> {
    if func == Func::Coalesce {
        for arg in args {
            let value = eval(arg, env)?;
            if !value.is_null() {
                return Ok(value);
            }
        }
        return Ok(NULL);
    }
    let first = eval(&args[0], env)?;
    Ok(match func {
        Func::Length => functions::length(&first),
        Func::Upper => functions::upper(&first),
        Func::Lower => functions::lower(&first),
        Func::Abs => functions::abs(&first)?,
        Func::Substr => functions::substr(&first, &eval(&args[1], env)?, &eval(&args[2], env)?),
        Func::Nullif if compare(&first, &eval(&args[1], env)?) == Some(Ordering::Equal) => NULL,
        _ => first,
    })
}

// Subqueries

type Run = fn(&Subquery, &Env) -> Result<SubResult, Error>;

/// Runs the subquery, unless the outer columns it uses are as the last time.
fn subquery(sub: &Subquery, env: &Env, run: Run) -> Result<SubResult, Error> {
    if let Some((key, result)) = &*sub.cache.borrow() {
        if sub.captures.iter().zip(key).all(|(c, v)| env.column(c) == v) {
            return Ok(result.clone());
        }
    }
    let result = run(sub, env)?;
    let key = sub.captures.iter().map(|c| env.column(c).clone()).collect();
    *sub.cache.borrow_mut() = Some((key, result.clone()));
    Ok(result)
}

fn scalar(sub: &Subquery, env: &Env) -> Result<SubResult, Error> {
    let rows = exec::run_query(&sub.query, Some(env), env.catalog, Some(2))?;
    match &rows[..] {
        [] => Ok(SubResult::Value(NULL)),
        [row] => Ok(SubResult::Value(row[0].clone())),
        _ => Err(Error::Cardinality),
    }
}

fn exists(sub: &Subquery, env: &Env) -> Result<SubResult, Error> {
    let rows = exec::run_query(&sub.query, Some(env), env.catalog, Some(1))?;
    Ok(SubResult::Exists(!rows.is_empty()))
}

fn set(sub: &Subquery, env: &Env) -> Result<SubResult, Error> {
    let mut set = ValueSet { keys: KeyTable::new(1), has_null: false };
    for row in exec::run_query(&sub.query, Some(env), env.catalog, None)? {
        if row[0].is_null() {
            set.has_null = true;
        } else {
            set.keys.insert(&row);
        }
    }
    Ok(SubResult::Set(Rc::new(set)))
}

#[cfg(test)]
#[path = "../tests/eval_test.rs"]
mod tests;
