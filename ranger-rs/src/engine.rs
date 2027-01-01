//! Each statement, transactions, and the printed result.
use ranger::prelude::*;
use std::rc::Rc;

use crate::ast::*;
use crate::binder::Binder;
use crate::catalog::Catalog;
use crate::evaluate::Ctx;
use crate::exec;
use crate::parser::Parser;
use crate::plan::*;
use crate::value;
use crate::value::{Row, Value};

/// Runs a script from an empty database and returns everything it prints.
pub fn run(script: &str) -> string {
    let mut parser = Parser::new(script);
    let mut engine = Engine { cat: Catalog::new() };
    let mut out = String::new();
    while !parser.at_end() {
        match parser.statement() {
            Ok(s) => {
                engine.cat.begin_statement();
                let result = engine.execute(&s);
                engine.cat.end_statement(result.is_ok());
                match result {
                    Ok(text) => out.push_str(&text),
                    Err(kind) => out.push_str(&format!("error: {}\n", kind)),
                }
            }
            Err(kind) => {
                parser.skip();
                out.push_str(&format!("error: {}\n", kind));
            }
        }
    }
    out
}

struct Engine {
    cat: Catalog,
}

fn done(ok: bool) -> Result<string, string> {
    if ok {
        Ok("ok\n".to_string())
    } else {
        Err(fail("transaction"))
    }
}

fn context(b: &Binder) -> Ctx {
    Ctx::new(b.queries, b.sources, b.works)
}

impl Engine {
    /// What the statement prints, or the kind of its error.
    fn execute(&mut self, s: &Statement) -> Result<string, string> {
        match s {
            Statement::Select(q) => self.select(q),
            Statement::Insert(i) => self.insert(i),
            Statement::Update(u) => self.update(u),
            Statement::Delete(d) => self.delete(d),
            Statement::CreateTable(c) => {
                if self.cat.exists(&c.name) {
                    return Err(fail("table"));
                }
                let cols = Binder::new().table_columns(c)?;
                self.cat.create_table(&c.name, cols);
                done(true)
            }
            Statement::CreateView(c) => {
                if self.cat.exists(&c.name) {
                    return Err(fail("table"));
                }
                let mut binder = Binder::new();
                binder.view(&self.cat, &c.cols, &c.query)?;
                let mut names: Vec<string> = Vec::new();
                for n in c.cols.iter() {
                    names.push(n.clone());
                }
                self.cat.create_view(&c.name, names, Rc::clone(&c.query));
                done(true)
            }
            Statement::DropTable(name) => {
                if self.cat.table(name) < 0 {
                    return Err(fail("table"));
                }
                self.cat.drop_name(name);
                done(true)
            }
            Statement::DropView(name) => {
                if self.cat.view(name) < 0 {
                    return Err(fail("table"));
                }
                self.cat.drop_name(name);
                done(true)
            }
            Statement::Begin => done(self.cat.begin()),
            Statement::Commit => done(self.cat.commit()),
            Statement::Rollback => done(self.cat.rollback()),
        }
    }

    fn select(&mut self, q: &Query) -> Result<string, string> {
        let mut binder = Binder::new();
        let plan = binder.query(&self.cat, q)?;
        let mut ctx = context(&binder);
        let rows = exec::run(&mut ctx, &self.cat, &plan, -1);
        if ctx.failed() {
            return Err(ctx.error.clone());
        }
        let mut out = String::new();
        for i in 0..plan.cols.len() {
            if i > 0 {
                out.push('|');
            }
            out.push_str(&plan.cols[i].name);
        }
        out.push('\n');
        for r in rows.list.iter() {
            for i in 0..r.v.len() {
                if i > 0 {
                    out.push('|');
                }
                out.push_str(&value::show(&r.v[i]));
            }
            out.push('\n');
        }
        out.push_str(&format!("({} rows)\n", rows.list.len()));
        Ok(out)
    }

    /// All rows are computed before the first one is stored.
    fn insert(&mut self, s: &Insert) -> Result<string, string> {
        let mut binder = Binder::new();
        let plan = binder.insert(&self.cat, s)?;
        let mut ctx = context(&binder);
        let mut given: Vec<Row> = Vec::new();
        if let Some(q) = &plan.query {
            let rows = exec::run(&mut ctx, &self.cat, q, -1);
            for r in rows.list.iter() {
                given.push(Rc::clone(r));
            }
        }
        let empty = value::row(vec![]);
        for r in plan.rows.iter() {
            given.push(ctx.eval_row(&self.cat, &r.items, &empty));
        }
        if ctx.failed() {
            return Err(ctx.error.clone());
        }
        let mut places: Vec<int> = Vec::new();
        for _ in 0..self.cat.tables[plan.table as usize].cols.len() {
            places.push(-1);
        }
        for i in 0..plan.map.len() {
            places[plan.map[i] as usize] = i as int;
        }
        for g in given.iter() {
            let mut v: Vec<Value> = Vec::with_capacity(places.len());
            for c in 0..places.len() {
                if places[c] >= 0 {
                    v.push(g.v[places[c] as usize].clone());
                } else {
                    v.push(self.cat.tables[plan.table as usize].cols[c].default.clone());
                }
            }
            if !self.cat.insert(plan.table, &value::row(v)) {
                return Err(fail("constraint"));
            }
        }
        Ok(format!("inserted {}\n", given.len()))
    }

    fn update(&mut self, s: &Update) -> Result<string, string> {
        let mut binder = Binder::new();
        let plan = binder.change(&self.cat, &s.table, &s.cond, &s.sets)?;
        let mut ctx = context(&binder);
        let slots = exec::matching_slots(&mut ctx, &self.cat, &plan.select);
        let mut rows: Vec<Row> = Vec::with_capacity(slots.len());
        for slot in slots.iter() {
            let old = Rc::clone(&self.cat.tables[plan.table as usize].rows[*slot as usize]);
            let mut v: Vec<Value> = Vec::with_capacity(old.v.len());
            for x in old.v.iter() {
                v.push(x.clone());
            }
            for a in plan.sets.iter() {
                let x = ctx.eval(&self.cat, &a.e, &old);
                v[a.col as usize] = x;
            }
            rows.push(value::row(v));
        }
        if ctx.failed() {
            return Err(ctx.error.clone());
        }
        if !self.cat.update(plan.table, &slots, &rows) {
            return Err(fail("constraint"));
        }
        Ok(format!("updated {}\n", slots.len()))
    }

    fn delete(&mut self, s: &Delete) -> Result<string, string> {
        let mut binder = Binder::new();
        let sets: Vec<Assign> = vec![];
        let plan = binder.change(&self.cat, &s.table, &s.cond, &sets)?;
        let mut ctx = context(&binder);
        let slots = exec::matching_slots(&mut ctx, &self.cat, &plan.select);
        if ctx.failed() {
            return Err(ctx.error.clone());
        }
        for slot in slots.iter() {
            self.cat.delete(plan.table, *slot);
        }
        Ok(format!("deleted {}\n", slots.len()))
    }
}
