//! The database, and the statements that change it.

use crate::ast::{ColumnDef, Expr, InsertSource, Named, Stmt};
use crate::bind::Binder;
use crate::exec::{eval, passes, run_query, Frame};
use crate::lexer::{lex, Tok};
use crate::parser::parse;
use crate::value::{Error, Res, Row, Set, Ty, Value};
use std::collections::HashMap;
use std::fmt::Write;
use std::rc::Rc;

#[derive(Clone)]
pub struct Table {
    defs: Rc<Vec<ColumnDef>>,
    pub rows: Rc<Vec<Row>>,
    /// The non-NULL values of each UNIQUE column (unused for the others).
    unique: Vec<Set<Value>>,
}

/// What a name in the database stands for.
#[derive(Clone)]
pub enum Relation {
    Table(Rc<Table>),
    View(Rc<Named>),
}

pub type Relations = HashMap<String, Relation>;

impl Table {
    pub fn columns(&self) -> Vec<(String, Ty)> {
        self.defs.iter().map(|d| (d.name.clone(), d.ty)).collect()
    }
    fn column(&self, name: &str) -> Res<usize> {
        self.defs.iter().position(|d| d.name == name).ok_or(Error::Column)
    }
    fn check_not_null(&self, row: &[Value]) -> Res<()> {
        let bad = self.defs.iter().zip(row).any(|(d, v)| d.not_null && v.is_null());
        if bad { Err(Error::Constraint) } else { Ok(()) }
    }
}

#[derive(Default)]
struct Db {
    relations: Relations,
    /// The tables and views as they were at BEGIN.
    saved: Option<Relations>,
}

pub fn run_script(src: &[u8]) -> String {
    let toks = lex(src);
    let mut db = Db::default();
    let mut out = String::new();
    for stmt in toks.split(|t| *t == Tok::Semi) {
        if stmt.is_empty() {
            continue;
        }
        if let Err(e) = parse(stmt).and_then(|s| db.run(s, &mut out)) {
            let _ = writeln!(out, "error: {}", e.name());
        }
    }
    out
}

fn has_duplicates<'a>(names: impl Iterator<Item = &'a String>) -> bool {
    let mut seen = std::collections::HashSet::new();
    names.into_iter().any(|n| !seen.insert(n))
}

impl Db {
    fn table(&self, name: &str) -> Res<&Rc<Table>> {
        match self.relations.get(name) {
            Some(Relation::Table(t)) => Ok(t),
            _ => Err(Error::Table),
        }
    }

    /// Checks that CREATE may use the name.
    fn check_free(&self, name: &str) -> Res<()> {
        if self.relations.contains_key(name) { Err(Error::Table) } else { Ok(()) }
    }

    /// Runs a statement; writes to `out` only when it succeeds.
    fn run(&mut self, stmt: Stmt, out: &mut String) -> Res<()> {
        match stmt {
            Stmt::Query(q) => {
                let q = Binder::new(&self.relations).query(&q)?;
                let rows = run_query(&q, None)?;
                out.push_str(&q.names.join("|"));
                out.push('\n');
                for r in rows.iter() {
                    for (i, v) in r.iter().enumerate() {
                        if i > 0 {
                            out.push('|');
                        }
                        v.push_to(out);
                    }
                    out.push('\n');
                }
                let _ = writeln!(out, "({} rows)", rows.len());
                return Ok(());
            }
            Stmt::Insert(name, cols, source) => {
                let n = self.insert(&name, cols, source)?;
                let _ = writeln!(out, "inserted {n}");
                return Ok(());
            }
            Stmt::Update(name, sets, filter) => {
                let n = self.update(&name, &sets, filter.as_ref())?;
                let _ = writeln!(out, "updated {n}");
                return Ok(());
            }
            Stmt::Delete(name, filter) => {
                let n = self.delete(&name, filter.as_ref())?;
                let _ = writeln!(out, "deleted {n}");
                return Ok(());
            }
            Stmt::Create(name, defs) => {
                self.check_free(&name)?;
                if has_duplicates(defs.iter().map(|d| &d.name)) {
                    return Err(Error::Column);
                }
                for d in &defs {
                    fits(&d.default, d.ty)?;
                }
                let unique = vec![Set::default(); defs.len()];
                let table = Table { defs: Rc::new(defs), rows: Rc::default(), unique };
                self.relations.insert(name, Relation::Table(Rc::new(table)));
            }
            Stmt::Drop(name) => {
                self.table(&name)?;
                self.relations.remove(&name);
            }
            Stmt::CreateView(view) => {
                self.check_free(&view.name)?;
                Binder::new(&self.relations).named(&view, false)?;
                self.relations.insert(view.name.clone(), Relation::View(Rc::new(view)));
            }
            Stmt::DropView(name) => {
                if !matches!(self.relations.get(&name), Some(Relation::View(_))) {
                    return Err(Error::Table);
                }
                self.relations.remove(&name);
            }
            Stmt::Begin => {
                if self.saved.is_some() {
                    return Err(Error::Transaction);
                }
                self.saved = Some(self.relations.clone());
            }
            Stmt::Commit => {
                self.saved.take().ok_or(Error::Transaction)?;
            }
            Stmt::Rollback => {
                self.relations = self.saved.take().ok_or(Error::Transaction)?;
            }
        }
        out.push_str("ok\n");
        Ok(())
    }

    fn insert(
        &mut self,
        name: &str,
        cols: Option<Vec<String>>,
        source: InsertSource,
    ) -> Res<usize> {
        let table = self.table(name)?;
        let targets: Vec<usize> = match &cols {
            Some(cols) => {
                if has_duplicates(cols.iter()) {
                    return Err(Error::Column);
                }
                cols.iter().map(|c| table.column(c)).collect::<Res<_>>()?
            }
            None => (0..table.defs.len()).collect(),
        };
        let check = |types: &[Ty]| -> Res<()> {
            if types.len() != targets.len() {
                return Err(Error::Arity);
            }
            for (t, c) in types.iter().zip(&targets) {
                t.unify(table.defs[*c].ty)?;
            }
            Ok(())
        };
        let mut binder = Binder::new(&self.relations);
        let input: Vec<Row> = match &source {
            InsertSource::Values(rows) => {
                binder.open(None);
                let mut bound = Vec::new();
                for r in rows {
                    let (es, ts): (Vec<_>, Vec<_>) =
                        r.iter().map(|e| binder.expr(e)).collect::<Res<Vec<_>>>()?.into_iter().unzip();
                    check(&ts)?;
                    bound.push(es);
                }
                let fr = Frame { parent: None, rows: Vec::new(), aggs: Vec::new() };
                bound
                    .iter()
                    .map(|r| r.iter().map(|e| eval(e, &fr)).collect::<Res<Vec<_>>>().map(Rc::new))
                    .collect::<Res<_>>()?
            }
            InsertSource::Query(q) => {
                let q = binder.query(q)?;
                check(&q.types)?;
                run_query(&q, None)?.to_vec()
            }
        };
        // Its plans share the rows, which are about to change.
        drop(binder);
        let defaults: Vec<Value> = table.defs.iter().map(|d| d.default.clone()).collect();
        let mut added = Vec::with_capacity(input.len());
        for r in &input {
            let mut row = defaults.clone();
            for (v, c) in r.iter().zip(&targets) {
                row[*c] = v.clone();
            }
            table.check_not_null(&row)?;
            added.push(Rc::new(row));
        }
        let mut new_values = Vec::new();
        for (c, _) in table.defs.iter().enumerate().filter(|(_, d)| d.unique) {
            let mut fresh: Set<Value> = Set::default();
            for v in added.iter().map(|r| &r[c]).filter(|v| !v.is_null()) {
                if table.unique[c].contains(v) || !fresh.insert(v.clone()) {
                    return Err(Error::Constraint);
                }
            }
            new_values.push((c, fresh));
        }
        let table = self.table_mut(name)?;
        for (c, fresh) in new_values {
            table.unique[c].extend(fresh);
        }
        let n = added.len();
        Rc::make_mut(&mut table.rows).extend(added);
        Ok(n)
    }

    fn table_mut(&mut self, name: &str) -> Res<&mut Table> {
        match self.relations.get_mut(name) {
            Some(Relation::Table(t)) => Ok(Rc::make_mut(t)),
            _ => Err(Error::Table),
        }
    }

    fn update(
        &mut self,
        name: &str,
        sets: &[(String, Expr)],
        filter: Option<&Expr>,
    ) -> Res<usize> {
        let table = self.table(name)?;
        if has_duplicates(sets.iter().map(|(c, _)| c)) {
            return Err(Error::Column);
        }
        let mut changed = Vec::new();
        let mut unique = Vec::new();
        {
            let mut binder = Binder::new(&self.relations);
            binder.open(Some((name.to_string(), table.columns())));
            let mut bound = Vec::new();
            for (c, e) in sets {
                let c = table.column(c)?;
                let (e, t) = binder.expr(e)?;
                t.unify(table.defs[c].ty)?;
                bound.push((c, e));
            }
            let filter: Vec<_> =
                filter.map(|e| binder.condition(e)).transpose()?.into_iter().collect();
            let mut fr = Frame { parent: None, rows: vec![Rc::default()], aggs: Vec::new() };
            for (i, row) in table.rows.iter().enumerate() {
                fr.rows[0] = row.clone();
                if !passes(&filter, &fr)? {
                    continue;
                }
                let mut new = (**row).clone();
                for (c, e) in &bound {
                    new[*c] = eval(e, &fr)?;
                }
                changed.push((i, Rc::new(new)));
            }
            for (_, r) in &changed {
                table.check_not_null(r)?;
            }
            for (c, _) in bound.iter().filter(|(c, _)| table.defs[*c].unique) {
                // Take the old values out first: only the finished table counts.
                let mut values = table.unique[*c].clone();
                for (i, _) in &changed {
                    values.remove(&table.rows[*i][*c]);
                }
                for (_, r) in &changed {
                    if !r[*c].is_null() && !values.insert(r[*c].clone()) {
                        return Err(Error::Constraint);
                    }
                }
                unique.push((*c, values));
            }
        }
        let n = changed.len();
        if n > 0 {
            let table = self.table_mut(name)?;
            for (c, values) in unique {
                table.unique[c] = values;
            }
            let rows = Rc::make_mut(&mut table.rows);
            for (i, r) in changed {
                rows[i] = r;
            }
        }
        Ok(n)
    }

    fn delete(&mut self, name: &str, filter: Option<&Expr>) -> Res<usize> {
        let table = self.table(name)?;
        let mut keep = Vec::new();
        let mut gone = Vec::new();
        {
            let mut binder = Binder::new(&self.relations);
            binder.open(Some((name.to_string(), table.columns())));
            let filter: Vec<_> =
                filter.map(|e| binder.condition(e)).transpose()?.into_iter().collect();
            let mut fr = Frame { parent: None, rows: vec![Rc::default()], aggs: Vec::new() };
            for row in table.rows.iter() {
                fr.rows[0] = row.clone();
                if passes(&filter, &fr)? {
                    gone.push(row.clone());
                } else {
                    keep.push(row.clone());
                }
            }
        }
        if !gone.is_empty() {
            let table = self.table_mut(name)?;
            for (c, values) in table.unique.iter_mut().enumerate() {
                for r in &gone {
                    values.remove(&r[c]);
                }
            }
            table.rows = Rc::new(keep);
        }
        Ok(gone.len())
    }
}

fn fits(v: &Value, ty: Ty) -> Res<()> {
    match (v, ty) {
        (Value::Int(_), Ty::Text) | (Value::Text(_), Ty::Int) => Err(Error::Type),
        _ => Ok(()),
    }
}
