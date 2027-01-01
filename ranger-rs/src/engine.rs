//! Each statement, transactions, and the printed result.
use ranger::prelude::*;
use std::rc::Rc;

use crate::ast::*;
use crate::binder::Binder;
use crate::catalog::Catalog;
use crate::evaluate::Ctx;
use crate::exec;
use crate::journal;
use crate::parser::Parser;
use crate::plan::*;
use crate::value;
use crate::value::{Row, Value};
use crate::vfs;
use crate::vfs::Disk;

/// Runs a script from an empty database and returns everything it prints.
pub fn run(script: &str) -> string {
    let mut engine = Engine::new();
    engine.script(script)
}

/// Runs a script on the database of a file, which is created when it does not
/// exist. `storage` when the file cannot be used or is not a database; then
/// nothing of the script has run.
pub fn run_file(script: &str, path: &str) -> Result<string, string> {
    let mut engine = Engine::new();
    engine.attach(path)?;
    Ok(engine.script(script))
}

fn storage() -> string {
    fail("storage")
}

/// `file`: the database is in `disk`, whose records this process has read up
/// to `end`. `pending` has the ops of the open transaction; `locked` is true
/// while the process holds the lock of the file.
struct Engine {
    cat: Catalog,
    file: bool,
    disk: Disk,
    end: int,
    pending: string,
    locked: bool,
    loading: bool,
}

fn is_schema(s: &Statement) -> bool {
    match s {
        Statement::CreateTable(_) => true,
        Statement::CreateView(_) => true,
        Statement::DropTable(_) => true,
        Statement::DropView(_) => true,
        Statement::CreateIndex(_) => true,
        Statement::DropIndex(_) => true,
        _ => false,
    }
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
    fn new() -> Engine {
        Engine { cat: Catalog::new(), file: false, disk: Disk { fd: -1 }, end: 0, pending: String::new(), locked: false, loading: false }
    }

    /// Everything the script prints.
    fn script(&mut self, script: &str) -> string {
        let mut parser = Parser::new(script);
        let mut out = String::new();
        while !parser.at_end() {
            match parser.statement() {
                Ok(s) => {
                    let text = if is_schema(&s) { parser.text() } else { String::new() };
                    match self.statement(&s, &text) {
                        Ok(t) => out.push_str(&t),
                        Err(kind) => out.push_str(&format!("error: {}\n", kind)),
                    }
                }
                Err(kind) => {
                    parser.skip();
                    out.push_str(&format!("error: {}\n", kind));
                }
            }
        }
        // a transaction still open leaves nothing in the file
        self.release();
        out
    }

    /// Runs a statement; a failed one changes nothing.
    fn step(&mut self, s: &Statement) -> Result<string, string> {
        self.cat.begin_statement();
        let result = self.execute(s);
        self.cat.end_statement(result.is_ok());
        result
    }

    /// Runs a statement with the database file: under its lock, after the
    /// records of other processes, and with what it commits in the file
    /// before it returns.
    fn statement(&mut self, s: &Statement, text: &str) -> Result<string, string> {
        if !self.file {
            return self.step(s);
        }
        let open = self.cat.in_transaction();
        match s {
            Statement::Commit => {
                if open && !self.save() {
                    self.cat.rollback();
                    self.pending = String::new();
                    self.release();
                    return Err(storage());
                }
                let result = self.step(s);
                self.release();
                return result;
            }
            Statement::Rollback => {
                let result = self.step(s);
                self.pending = String::new();
                self.release();
                return result;
            }
            _ => {}
        }
        if !open {
            let query = match s {
                Statement::Select(_) => true,
                _ => false,
            };
            if !self.take(!query) {
                return Err(storage());
            }
        }
        self.cat.begin_statement();
        let mut result = self.execute(s);
        if result.is_ok() {
            let ops = self.ops(s, text);
            self.pending.push_str(&ops);
            if !self.cat.in_transaction() && !self.save() {
                result = Err(storage());
            }
        }
        self.cat.end_statement(result.is_ok());
        if !self.cat.in_transaction() {
            self.pending = String::new();
            self.release();
        }
        result
    }

    /// The ops of a statement that has just succeeded.
    fn ops(&self, s: &Statement, text: &str) -> string {
        match s {
            Statement::Insert(i) => journal::row_ops(&i.table, &self.cat.changes()),
            Statement::Update(u) => journal::row_ops(&u.table, &self.cat.changes()),
            Statement::Delete(d) => journal::row_ops(&d.table, &self.cat.changes()),
            _ => {
                if is_schema(s) {
                    journal::schema_op(text)
                } else {
                    String::new()
                }
            }
        }
    }

    // ---- the database file

    /// Opens the file, gives a new one its first line and reads it all.
    fn attach(&mut self, path: &str) -> Result<bool, string> {
        self.disk = vfs::open(path);
        if self.disk.fd < 0 || !vfs::lock(&self.disk, true) {
            return Err(storage());
        }
        self.file = true;
        self.locked = true;
        let size = vfs::size(&self.disk);
        let made = size == 0 && vfs::append(&self.disk, journal::HEADER) && vfs::flush(&self.disk);
        let mut reader = journal::read_after(&self.disk, 0);
        let ok = (size > 0 || made) && reader.header();
        if ok {
            self.end = reader.end;
            self.apply(&mut reader);
        }
        self.release();
        if ok {
            Ok(true)
        } else {
            Err(storage())
        }
    }

    /// Takes the lock of the file and reads what other processes have appended.
    fn take(&mut self, exclusive: bool) -> bool {
        if !vfs::lock(&self.disk, exclusive) {
            return false;
        }
        self.locked = true;
        if vfs::size(&self.disk) > self.end {
            let mut reader = journal::read_after(&self.disk, self.end);
            self.apply(&mut reader);
        }
        true
    }

    fn release(&mut self) {
        if self.locked {
            vfs::unlock(&self.disk);
            self.locked = false;
        }
    }

    /// Applies the records of a reader in order.
    fn apply(&mut self, reader: &mut journal::Reader) {
        let mut applier = journal::Applier::new();
        loop {
            match reader.next() {
                Some(ops) => {
                    for op in ops.iter() {
                        if op.kind == journal::SCHEMA {
                            // the statement sees the tables without empty slots
                            applier.finish(&mut self.cat);
                            let mut parser = Parser::new(&format!("{};", op.text));
                            if let Ok(s) = parser.statement() {
                                self.loading = true;
                                let _ = self.step(&s);
                                self.loading = false;
                            }
                        } else {
                            applier.apply(&mut self.cat, op);
                        }
                    }
                    self.end = reader.end;
                }
                None => break,
            }
        }
        applier.finish(&mut self.cat);
    }

    /// Appends the record of the ops committed now; false when that failed.
    fn save(&mut self) -> bool {
        if self.pending == "" {
            return true;
        }
        let end = journal::append_record(&self.disk, self.end, &self.pending);
        self.pending = String::new();
        if end < 0 {
            return false;
        }
        self.end = end;
        true
    }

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
            Statement::CreateIndex(c) => {
                let plan = Binder::new().index(&self.cat, c)?;
                // a file was checked when it was written
                if !self.cat.create_index(&c.name, plan.table, plan.cols, c.unique, !self.loading) {
                    return Err(fail("constraint"));
                }
                done(true)
            }
            Statement::DropIndex(name) => {
                Binder::new().drop_index(&self.cat, name)?;
                self.cat.drop_index(name);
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
