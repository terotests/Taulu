//! The value of a bound expression for a row, subqueries included.
use ranger::prelude::*;
use std::rc::Rc;

use crate::catalog::Catalog;
use crate::exec;
use crate::exec::JoinTable;
use crate::functions;
use crate::plan::*;
use crate::value;
use crate::value::{KeyTable, Op, Row, Rows, Value};

/// The result of a query that is run once per statement. `keys` are its
/// values without NULL, made when IN asks for them.
pub struct Kept {
    ready: bool,
    rows: Rc<Rows>,
    hashed: bool,
    keys: Rc<KeyTable>,
    has_null: bool,
}

/// The state of a running statement.
///
/// `stack` has the current row of every enclosing query; the outermost query
/// that the running one can see is at `base`. `error` is the first error found
/// while running; values computed after it do not matter. `read` counts the
/// rows read from tables, by a scan or through an index.
pub struct Ctx {
    pub stack: Vec<Row>,
    pub base: usize,
    pub error: string,
    pub kept: Vec<Kept>,
    pub joins: Vec<Rc<JoinTable>>,
    pub work: Vec<Rc<Rows>>,
    pub read: int,
}

impl Ctx {
    /// With places for so many queries, sources and recursive queries.
    pub fn new(queries: int, sources: int, works: int) -> Ctx {
        let mut ctx = Ctx { stack: vec![], base: 0, error: String::new(), kept: vec![], joins: vec![], work: vec![], read: 0 };
        for _ in 0..queries {
            ctx.kept.push(Kept { ready: false, rows: value::no_rows(), hashed: false, keys: Rc::new(KeyTable::new()), has_null: false });
        }
        for _ in 0..sources {
            ctx.joins.push(Rc::new(exec::no_join_table()));
        }
        for _ in 0..works {
            ctx.work.push(value::no_rows());
        }
        ctx
    }

    pub fn failed(&self) -> bool {
        self.error != ""
    }

    /// Keeps the first error of the statement.
    pub fn fail(&mut self, kind: &str) {
        if !self.failed() {
            self.error = kind.to_string();
        }
    }

    /// The value of a computation that may fail; NULL after a failure.
    fn checked(&mut self, r: Result<Value, string>) -> Value {
        match r {
            Ok(v) => v,
            Err(kind) => {
                self.fail(&kind);
                Value::Null
            }
        }
    }

    /// The rows of a query that no row is needed for, from the first run when
    /// there was one. At most `want` rows are needed when that is not -1.
    pub fn rows_of(&mut self, cat: &Catalog, q: &PQuery, want: int) -> Rc<Rows> {
        if q.correlated {
            return exec::run(self, cat, q, want);
        }
        let id = q.id as usize;
        if !self.kept[id].ready {
            let rows = exec::run(self, cat, q, want);
            self.kept[id].rows = rows;
            self.kept[id].ready = true;
        }
        Rc::clone(&self.kept[id].rows)
    }

    /// The rows of a subquery in an expression over `row`.
    fn subquery(&mut self, cat: &Catalog, q: &PQuery, row: &Row, want: int) -> Rc<Rows> {
        self.stack.push(Rc::clone(row));
        let rows = self.rows_of(cat, q, want);
        self.stack.pop();
        rows
    }

    pub fn eval(&mut self, cat: &Catalog, e: &PExpr, row: &Row) -> Value {
        match e {
            PExpr::Const(c) => c.v.clone(),
            PExpr::Col(i) => row.v[*i as usize].clone(),
            PExpr::Outer(o) => self.stack[self.base + o.level as usize].v[o.col as usize].clone(),
            PExpr::Win(i) => row.v[row.v.len() - 1 - *i as usize].clone(),
            PExpr::Call(c) => self.call(cat, c, row),
            PExpr::Chain(c) => {
                let mut acc = self.eval(cat, &c.first, row);
                for s in c.steps.iter() {
                    let v = self.eval(cat, &s.e, row);
                    let r = functions::arithmetic(s.op, &acc, &v);
                    acc = self.checked(r);
                }
                acc
            }
            PExpr::Scalar(q) => {
                let rows = self.subquery(cat, q, row, 2);
                if rows.list.len() == 0 {
                    return Value::Null;
                }
                if rows.list.len() > 1 {
                    self.fail("cardinality");
                }
                rows.list[0].v[0].clone()
            }
            PExpr::Exists(q) => value::truth(self.subquery(cat, q, row, 1).list.len() > 0),
            PExpr::InQuery(q) => {
                let x = self.eval(cat, &q.x, row);
                let rows = self.subquery(cat, &q.query, row, -1);
                self.in_rows(&x, &q.query, &rows)
            }
        }
    }

    fn in_rows(&mut self, x: &Value, q: &PQuery, rows: &Rc<Rows>) -> Value {
        if rows.list.len() == 0 {
            return Value::Int(0);
        }
        if value::is_null(x) {
            return Value::Null;
        }
        let mut hit = false;
        let mut null = false;
        if q.correlated {
            for r in rows.list.iter() {
                if value::is_null(&r.v[0]) {
                    null = true;
                } else if value::compare(x, &r.v[0]) == 0 {
                    hit = true;
                }
            }
        } else {
            let id = q.id as usize;
            if !self.kept[id].hashed {
                let mut keys = KeyTable::new();
                for r in rows.list.iter() {
                    if value::is_null(&r.v[0]) {
                        self.kept[id].has_null = true;
                    } else {
                        keys.add(r);
                    }
                }
                self.kept[id].keys = Rc::new(keys);
                self.kept[id].hashed = true;
            }
            hit = self.kept[id].keys.find(&value::row(vec![x.clone()])) >= 0;
            null = self.kept[id].has_null;
        }
        if hit {
            Value::Int(1)
        } else if null {
            Value::Null
        } else {
            Value::Int(0)
        }
    }

    /// Operators and functions. AND, OR, CASE, COALESCE and IN stop at the
    /// operand that decides.
    fn call(&mut self, cat: &Catalog, c: &PCall, row: &Row) -> Value {
        match c.op {
            Op::And | Op::Or => {
                let mut acc = value::truth(c.op == Op::And);
                for a in c.args.iter() {
                    let v = self.eval(cat, a, row);
                    acc = if c.op == Op::And { value::and(&acc, &v) } else { value::or(&acc, &v) };
                    if (c.op == Op::And && value::is_false(&acc)) || (c.op == Op::Or && value::is_true(&acc)) {
                        return acc;
                    }
                }
                acc
            }
            Op::Concat => {
                let mut s = String::new();
                let mut null = false;
                for a in c.args.iter() {
                    let v = self.eval(cat, a, row);
                    if value::is_null(&v) {
                        null = true;
                    } else {
                        s.push_str(&value::show(&v));
                    }
                }
                if null {
                    Value::Null
                } else {
                    value::text(&s)
                }
            }
            Op::InList => {
                let x = self.eval(cat, &c.args[0], row);
                let mut acc = Value::Int(0);
                for i in 1..c.args.len() {
                    let v = self.eval(cat, &c.args[i], row);
                    acc = value::or(&acc, &functions::comparison(Op::Eq, &x, &v));
                    if value::is_true(&acc) {
                        return acc;
                    }
                }
                acc
            }
            Op::CaseWhen | Op::CaseOf => self.case(cat, c, row),
            Op::Coalesce => {
                for a in c.args.iter() {
                    let v = self.eval(cat, a, row);
                    if !value::is_null(&v) {
                        return v;
                    }
                }
                Value::Null
            }
            _ => {
                let a = self.eval(cat, &c.args[0], row);
                if c.args.len() == 1 {
                    let r = functions::unary(c.op, &a);
                    return self.checked(r);
                }
                let b = self.eval(cat, &c.args[1], row);
                if c.args.len() == 2 {
                    return functions::binary(c.op, &a, &b);
                }
                let d = self.eval(cat, &c.args[2], row);
                if c.op == Op::Substr {
                    return functions::substr(&a, &b, &d);
                }
                value::and(&functions::comparison(Op::Ge, &a, &b), &functions::comparison(Op::Le, &a, &d))
            }
        }
    }

    fn case(&mut self, cat: &Catalog, c: &PCall, row: &Row) -> Value {
        let n = c.args.len();
        let mut i: usize = 0;
        let mut x = Value::Null;
        if c.op == Op::CaseOf {
            x = self.eval(cat, &c.args[0], row);
            i = 1;
        }
        while i + 1 < n {
            let w = self.eval(cat, &c.args[i], row);
            let hit = if c.op == Op::CaseOf { value::is_true(&functions::comparison(Op::Eq, &x, &w)) } else { value::is_true(&w) };
            if hit {
                return self.eval(cat, &c.args[i + 1], row);
            }
            i += 2;
        }
        if i < n {
            return self.eval(cat, &c.args[i], row);
        }
        Value::Null
    }

    /// The values of several expressions as a row.
    pub fn eval_row(&mut self, cat: &Catalog, list: &Vec<PExpr>, row: &Row) -> Row {
        let mut out: Vec<Value> = Vec::with_capacity(list.len());
        for e in list.iter() {
            let v = self.eval(cat, e, row);
            out.push(v);
        }
        value::row(out)
    }

    /// Does the row keep every CHECK condition? One that is NULL is kept;
    /// after an overflow the caller sees `failed`.
    pub fn keeps(&mut self, cat: &Catalog, checks: &Vec<PExpr>, row: &Row) -> bool {
        for c in checks.iter() {
            let v = self.eval(cat, c, row);
            if value::is_false(&v) {
                return false;
            }
        }
        true
    }

    /// Does the row pass every condition?
    pub fn passes(&mut self, cat: &Catalog, conds: &Vec<PExpr>, row: &Row) -> bool {
        for c in conds.iter() {
            let v = self.eval(cat, c, row);
            if !value::is_true(&v) {
                return false;
            }
        }
        true
    }
}
