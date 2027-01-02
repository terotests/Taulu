//! Each statement, transactions, and the printed result.
use ranger::prelude::*;
use std::rc::Rc;

use crate::ast::*;
use crate::binder::Binder;
use crate::catalog::{Catalog, Policy, Touch};
use crate::evaluate::Ctx;
use crate::exec;
use crate::functions;
use crate::journal;
use crate::parser::Parser;
use crate::plan::*;
use crate::security;
use crate::security::is_schema;
use crate::sync;
use crate::sync::Ledger;
use crate::value;
use crate::value::{KeyTable, Row, Value};
use crate::vfs;
use crate::vfs::Disk;

/// Runs a script from an empty database as a user and returns everything it
/// prints. With "" the user is the owner.
pub fn run(script: &str, user: &str) -> string {
    let mut engine = Engine::new();
    engine.start(user);
    engine.script(script)
}

/// Runs a script on the database of a file, which is created when it does not
/// exist. With "" the user is the owner, or the user of a local copy.
/// `storage` when the file cannot be used or is not a database, `permission`
/// when it is the local copy of another user; then nothing of the script has run.
pub fn run_file(script: &str, path: &str, user: &str) -> Result<string, string> {
    let mut engine = open(path, user)?;
    Ok(engine.script(script))
}

/// A session on the database of a file, as one process has it, see
/// `run_file`; `script` runs scripts on it one after the other.
pub fn open(path: &str, user: &str) -> Result<Engine, string> {
    let mut engine = Engine::new();
    engine.start(user);
    engine.attach(path)?;
    Ok(engine)
}

/// A session on the database of the file at `path`, or on an empty database
/// in memory when `path` is "", as `user` (the owner when it is "").
pub fn session(path: &str, user: &str) -> Result<Engine, string> {
    let name = value::show(&functions::lower(&value::text(user)));
    if path == "" {
        let mut engine = Engine::new();
        engine.start(&name);
        return Ok(engine);
    }
    open(path, &name)
}

fn storage() -> string {
    fail("storage")
}

/// What a statement gives: `ok`, a count with its word, what a SYNC pushed
/// and rejected, the rows of a query, or the kind of its error.
pub enum Outcome {
    Done,
    Count(Count),
    Synced(Synced),
    Rows(Listing),
    Error(string),
}

/// `word` is `inserted`, `updated` or `deleted`.
pub struct Count {
    pub word: string,
    pub n: int,
}

pub struct Synced {
    pub pushed: int,
    pub rejected: int,
}

/// The names of the columns of a query, in lower case, and its rows.
pub struct Listing {
    pub cols: Vec<string>,
    pub rows: Vec<Row>,
}

fn count(word: &str, n: usize) -> Outcome {
    Outcome::Count(Count { word: word.to_string(), n: n as int })
}

/// The statement's outcome, or its error as an outcome.
pub fn outcome(result: Result<Outcome, string>) -> Outcome {
    match result {
        Ok(o) => o,
        Err(kind) => Outcome::Error(kind),
    }
}

/// What a script prints for an outcome.
pub fn show(o: &Outcome) -> string {
    match o {
        Outcome::Done => "ok\n".to_string(),
        Outcome::Count(c) => format!("{} {}\n", c.word, c.n),
        Outcome::Synced(x) => format!("pushed {} rejected {}\n", x.pushed, x.rejected),
        Outcome::Error(kind) => format!("error: {}\n", kind),
        Outcome::Rows(l) => {
            let mut out = l.cols.join("|");
            out.push('\n');
            for r in l.rows.iter() {
                for i in 0..r.v.len() {
                    if i > 0 {
                        out.push('|');
                    }
                    out.push_str(&value::show(&r.v[i]));
                }
                out.push('\n');
            }
            out.push_str(&format!("({} rows)\n", l.rows.len()));
            out
        }
    }
}

/// The session of `user`; `given` when the user was named, not assumed.
/// `access` is what the user may do, made when the catalog had `access_at`
/// changes of its schema (-1: not made yet).
///
/// `file`: the database is in `disk` at `path`, whose records this process has
/// read up to `end`, and `ledger` is what they say about copies. The first
/// line of the file gave its `generation` and the size it had when it was
/// made compact, `compacted`; its records start at `records_at`. `pending` has
/// the ops of the open transaction and `written` the statements that made
/// them; `locked` is true while the process holds the lock of the file.
/// `values` are those of the parameters of the statement being run.
pub struct Engine {
    cat: Catalog,
    user: string,
    given: bool,
    access: Rc<Access>,
    access_at: int,
    file: bool,
    path: string,
    disk: Disk,
    end: int,
    generation: int,
    compacted: int,
    records_at: int,
    ledger: Ledger,
    pending: string,
    written: Vec<string>,
    locked: bool,
    loading: bool,
    values: Vec<Value>,
}

/// The access of a user whom no policy limits.
fn open_access(user: &str) -> Rc<Access> {
    Rc::new(Access { user: user.to_string(), guards: vec![] })
}

fn done(ok: bool) -> Result<Outcome, string> {
    if ok {
        Ok(Outcome::Done)
    } else {
        Err(fail("transaction"))
    }
}

/// `overflow` when a CHECK of the rows could not be computed, else
/// `constraint` when a row breaks one.
fn keep_checks(ctx: &mut Ctx, cat: &Catalog, checks: &Vec<PExpr>, rows: &Vec<Row>) -> Result<bool, string> {
    let mut kept = true;
    if checks.len() > 0 {
        for r in rows.iter() {
            kept = ctx.keeps(cat, checks, r) && kept;
        }
    }
    if ctx.failed() {
        return Err(ctx.error.clone());
    }
    if !kept {
        return Err(fail("constraint"));
    }
    Ok(true)
}

fn context(b: &Binder) -> Ctx {
    Ctx::new(b.queries, b.sources, b.works)
}

impl Engine {
    fn new() -> Engine {
        Engine { cat: sync::empty_catalog(), user: security::OWNER.to_string(), given: false, access: open_access(security::OWNER), access_at: -1, file: false, path: String::new(), disk: Disk { fd: -1 }, end: 0, generation: 0, compacted: 0, records_at: 0, ledger: Ledger::new(), pending: String::new(), written: vec![], locked: false, loading: false, values: vec![] }
    }

    /// Names the user of the session, unless it is "".
    fn start(&mut self, user: &str) {
        if user != "" {
            self.user = user.to_string();
            self.given = true;
            self.access_at = -1;
        }
    }

    /// What the user of the session may do with each table.
    fn access(&mut self) -> Rc<Access> {
        if self.access_at != self.cat.schema {
            self.access = open_access(&self.user);
            if self.user != security::OWNER {
                let mine = security::mine(&self.cat, &self.user);
                let access = Binder::of(Rc::clone(&self.access)).access(&self.cat, &mine);
                self.access = Rc::new(access);
            }
            self.access_at = self.cat.schema;
        }
        Rc::clone(&self.access)
    }

    /// Everything the script prints.
    pub fn script(&mut self, script: &str) -> string {
        let mut parser = Parser::new(script);
        let mut out = String::new();
        while !parser.at_end() {
            match parser.statement() {
                Ok(s) => {
                    // a script gives no values
                    let none: Vec<Value> = vec![];
                    let result = self.run_parsed(&parser, &s, &none, false);
                    out.push_str(&show(&outcome(result)));
                }
                Err(kind) => {
                    parser.skip();
                    out.push_str(&show(&Outcome::Error(kind)));
                }
            }
        }
        // a transaction still open leaves nothing in the file
        self.release();
        out
    }

    /// Runs one statement, with or without a final `;`, whose parameters have
    /// these values. The session keeps its user, its open transaction and its
    /// lock for the next one.
    pub fn run(&mut self, sql: &str, values: &Vec<Value>) -> Outcome {
        let mut parser = Parser::new(sql);
        let result = match parser.only_statement() {
            Ok(s) => self.run_parsed(&parser, &s, values, true),
            Err(kind) => Err(kind),
        };
        outcome(result)
    }

    /// Ends the session as the end of a script does: an open transaction is
    /// rolled back and the lock let go. The file is closed.
    pub fn close(&mut self) {
        if self.cat.in_transaction() {
            self.cat.rollback();
        }
        self.forget();
        self.release();
        if self.file {
            vfs::close(&self.disk);
            self.disk = Disk { fd: -1 };
        }
    }

    /// Runs the statement the parser has just read, with the values of its
    /// parameters; `given` when they come from a program, not a script.
    /// `parameter` when the statement is kept, comes from a script or has
    /// another number of them.
    fn run_parsed(&mut self, parser: &Parser, s: &Statement, values: &Vec<Value>, given: bool) -> Result<Outcome, string> {
        let params = parser.params();
        let kept = match s {
            Statement::CreateTable(_) | Statement::CreateView(_) | Statement::CreateIndex(_) | Statement::CreatePolicy(_) => true,
            _ => false,
        };
        if (params > 0 && (kept || !given)) || params != values.len() as int {
            return Err(fail("parameter"));
        }
        let text = if is_schema(s) {
            parser.text()
        } else if self.file {
            parser.written_with(values)
        } else {
            String::new()
        };
        self.values = vec![];
        for v in values.iter() {
            self.values.push(v.clone());
        }
        let result = self.statement(s, &text);
        self.values = vec![];
        result
    }

    /// Runs a statement; a failed one changes nothing.
    fn step(&mut self, s: &Statement, text: &str) -> Result<Outcome, string> {
        self.cat.begin_statement();
        let result = self.perform(s, text);
        self.cat.end_statement(result.is_ok());
        result
    }

    /// Runs a statement that the user may run. A CREATE leaves its text in the
    /// catalog.
    fn perform(&mut self, s: &Statement, text: &str) -> Result<Outcome, string> {
        if !self.loading {
            security::permit(s, &self.user, self.ledger.copy > 0)?;
        }
        let out = self.execute(s)?;
        match s {
            Statement::CreateTable(_) | Statement::CreateView(_) | Statement::CreateIndex(_) | Statement::CreateRole(_) | Statement::CreateUser(_) | Statement::CreatePolicy(_) => self.cat.define(text),
            _ => {}
        }
        Ok(out)
    }

    /// Forgets the changes of the open transaction that were to be written.
    fn forget(&mut self) {
        self.pending = String::new();
        self.written = vec![];
    }

    /// Runs a statement with the database file: under its lock, after the
    /// records of other processes, and with what it commits in the file
    /// before it returns.
    fn statement(&mut self, s: &Statement, text: &str) -> Result<Outcome, string> {
        match s {
            // (not named `path`: a binding with the name of a field is taken for the field in JavaScript)
            Statement::Sync(server) => return self.sync(server),
            Statement::Vacuum => return self.vacuum(),
            _ => {}
        }
        if !self.file {
            return self.step(s, text);
        }
        let open = self.cat.in_transaction();
        match s {
            Statement::Commit => {
                if open && !self.save() {
                    self.cat.rollback();
                    self.forget();
                    self.release();
                    return Err(storage());
                }
                let result = self.step(s, text);
                self.release();
                return result;
            }
            Statement::Rollback => {
                let result = self.step(s, text);
                self.forget();
                self.release();
                return result;
            }
            _ => {}
        }
        if !open {
            let query = match s {
                Statement::Select(_) | Statement::SetUser(_) => true,
                _ => false,
            };
            if let Err(kind) = self.take(!query) {
                self.release();
                return Err(kind);
            }
        }
        self.cat.begin_statement();
        let mut result = self.perform(s, text);
        if result.is_ok() {
            let ops = self.ops(s, text);
            self.pending.push_str(&ops);
            if ops != "" && !is_schema(s) {
                self.written.push(text.to_string());
            }
            if !self.cat.in_transaction() && !self.save() {
                result = Err(storage());
            }
        }
        self.cat.end_statement(result.is_ok());
        if !self.cat.in_transaction() {
            self.forget();
            self.release();
        }
        result
    }

    /// The ops of a statement that has just succeeded.
    fn ops(&self, s: &Statement, text: &str) -> string {
        match s {
            Statement::Insert(_) | Statement::Update(_) | Statement::Delete(_) => journal::row_ops(&self.cat, &self.cat.changes()),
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
        self.path = path.to_string();
        self.disk = vfs::open(path);
        if self.disk.fd < 0 || !vfs::lock(&self.disk, true) {
            return Err(storage());
        }
        self.locked = true;
        let made = vfs::size(&self.disk) != 0 || (vfs::append(&self.disk, journal::HEADER) && vfs::flush(&self.disk));
        let result = if made && self.hold(true, true) { self.adopt() } else { Err(storage()) };
        self.release();
        result
    }

    /// Reads the whole file, which is locked, into an empty database; false
    /// when it is not a database.
    fn load(&mut self) -> bool {
        self.cat = sync::empty_catalog();
        self.ledger = Ledger::new();
        self.access_at = -1;
        self.end = 0;
        let mut reader = journal::read_after(&self.disk, 0);
        if !reader.header() {
            return false;
        }
        self.file = true;
        self.generation = reader.generation;
        self.compacted = reader.size;
        self.end = reader.end;
        self.records_at = reader.end;
        self.apply(&mut reader);
        true
    }

    /// Takes the lock of the file at `path`. When the file there is no longer
    /// the one this process has open (its generation differs: it was made
    /// compact), lets the lock go, opens the path again, takes the lock and
    /// reads the file from its start, until they are the same. `fresh`: the
    /// file is open but not read yet. False when that fails.
    fn hold(&mut self, exclusive: bool, fresh: bool) -> bool {
        let mut unread = fresh;
        loop {
            if self.disk.fd < 0 || !vfs::lock(&self.disk, exclusive) {
                return false;
            }
            self.locked = true;
            if unread && !self.load() {
                return false;
            }
            let now = journal::generation_at(&self.path);
            if now < 0 || now == self.generation {
                return true;
            }
            self.release();
            vfs::close(&self.disk);
            self.disk = vfs::open_existing(&self.path);
            unread = true;
        }
    }

    /// The session of a local copy runs as the user of the copy; `permission`
    /// when another one was named.
    fn adopt(&mut self) -> Result<bool, string> {
        if self.ledger.copy > 0 && self.ledger.user != self.user {
            if self.given {
                return Err(fail("permission"));
            }
            let user = self.ledger.user.clone();
            self.start(&user);
        }
        Ok(true)
    }

    /// Takes the lock of the file and reads what other processes have appended.
    fn take(&mut self, exclusive: bool) -> Result<bool, string> {
        if !self.hold(exclusive, false) {
            return Err(storage());
        }
        if vfs::size(&self.disk) > self.end {
            let mut reader = journal::read_after(&self.disk, self.end);
            self.apply(&mut reader);
        }
        self.adopt()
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
            let start = reader.end;
            match reader.next() {
                Some(ops) => {
                    for op in ops.iter() {
                        if op.kind == journal::SCHEMA {
                            // the statement sees the tables without empty slots
                            applier.finish(&mut self.cat);
                            let mut parser = Parser::new(&format!("{};", op.text));
                            if let Ok(s) = parser.statement() {
                                self.loading = true;
                                let _ = self.step(&s, &op.text);
                                self.loading = false;
                            }
                        } else if op.kind == journal::ADD || op.kind == journal::REMOVE {
                            applier.apply(&mut self.cat, op);
                        } else {
                            if op.kind == journal::SNAPSHOT {
                                // everything before it is replaced
                                applier = journal::Applier::new();
                                self.cat = sync::empty_catalog();
                                self.access_at = -1;
                            }
                            self.ledger.note(&mut self.cat, op, start, reader.end);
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
        let copy = self.ledger.copy > 0;
        let sql = if copy { self.written.join("; ") } else { String::new() };
        let payload = if copy { self.ledger.pending_record(&sql, &self.pending) } else { self.pending.clone() };
        let end = journal::append_record(&self.disk, self.end, &payload);
        self.forget();
        if end < 0 {
            return false;
        }
        self.end = end;
        if copy {
            self.ledger.committed(&mut self.cat, &sql);
        }
        self.keep_small();
        true
    }

    // ---- VACUUM

    /// `VACUUM`: makes the file one record of the database as it is now.
    fn vacuum(&mut self) -> Result<Outcome, string> {
        if self.cat.in_transaction() {
            return Err(fail("transaction"));
        }
        if !self.file {
            return Ok(Outcome::Done);
        }
        let result: Result<Outcome, string> = match self.take(true) {
            Ok(_) => {
                if self.compact() {
                    Ok(Outcome::Done)
                } else {
                    Err(storage())
                }
            }
            Err(kind) => Err(kind),
        };
        self.release();
        result
    }

    /// After a record was appended, under the exclusive lock: a file larger
    /// than 1 MiB and than twice its size when it was made compact is made
    /// compact again. If that fails, the file stays as it is.
    fn keep_small(&mut self) {
        if self.end > 1048576 && self.end > 2 * self.compacted {
            self.compact();
        }
    }

    /// Puts a compact file of the database in the place of the file, which
    /// is locked exclusively and read to its end. Then the file at the path
    /// is open, not locked. False when the file is as before.
    fn compact(&mut self) -> bool {
        let records = if self.ledger.copy > 0 {
            // the last snapshot and the pending transactions, byte for byte
            let tail = vfs::read(&self.disk, self.ledger.at);
            let length = (self.end - self.ledger.at) as usize;
            if tail.as_bytes().len() < length {
                return false;
            }
            tail[0..length].to_string()
        } else {
            let mut payload = self.ledger.compact_ops();
            payload.push_str(&journal::contents(&self.cat));
            journal::compact_records(&payload)
        };
        let text = journal::compact_file(self.generation + 1, &records);
        if !journal::replace(&self.path, &text) {
            return false;
        }
        let size = text.as_bytes().len() as int;
        let start = size - records.as_bytes().len() as int;
        self.ledger.from = start + self.ledger.from - self.ledger.at;
        self.ledger.at = start;
        self.records_at = start;
        self.generation += 1;
        self.compacted = size;
        self.end = size;
        self.release();
        vfs::close(&self.disk);
        self.disk = vfs::open_existing(&self.path);
        true
    }

    // ---- SYNC

    /// Brings this local copy, or a file that is to become one, up to date
    /// with the server in the file `path`.
    fn sync(&mut self, path: &str) -> Result<Outcome, string> {
        if !self.file {
            return Err(storage());
        }
        if self.cat.in_transaction() {
            return Err(fail("transaction"));
        }
        if path == self.path {
            return Err(storage());
        }
        let result = match self.take(true) {
            Ok(_) => self.sync_locked(path),
            Err(kind) => Err(kind),
        };
        self.release();
        result
    }

    fn sync_locked(&mut self, path: &str) -> Result<Outcome, string> {
        if self.ledger.copy == 0 && self.end != self.records_at {
            return Err(storage());
        }
        let mut server = Engine::new();
        server.start(&self.user);
        server.path = path.to_string();
        server.disk = vfs::open_existing(path);
        if server.disk.fd < 0 {
            return Err(storage());
        }
        let result = if server.hold(true, true) && server.ledger.copy == 0 { self.sync_with(&mut server) } else { Err(storage()) };
        server.release();
        vfs::close(&server.disk);
        result
    }

    /// SYNC with a server whose file is locked and read.
    fn sync_with(&mut self, server: &mut Engine) -> Result<Outcome, string> {
        let pending = if self.ledger.copy > 0 { vfs::read(&self.disk, self.ledger.from) } else { String::new() };
        let access = server.access();
        let checks = Binder::new().all_checks(&server.cat);
        let x = sync::exchange(&self.ledger, &pending, &mut server.cat, &mut server.ledger, &access, &checks)?;
        if sync::deliver(&x, &server.disk, server.end, &self.disk, self.end) < 0 {
            return Err(storage());
        }
        let mut reader = journal::Reader::new(&x.snapshot, self.end);
        self.apply(&mut reader);
        self.keep_small();
        Ok(Outcome::Synced(Synced { pushed: x.accepted, rejected: x.rejected }))
    }

    /// What the statement prints, or the kind of its error.
    fn execute(&mut self, s: &Statement) -> Result<Outcome, string> {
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
                // made first, so that a foreign key may refer to its own table;
                // a failed statement takes it back
                let t = self.cat.table(&c.name);
                for i in 0..c.cols.len() {
                    if c.cols[i].primary {
                        self.cat.tables[t as usize].primary = i as int;
                    }
                }
                // in a compact file a foreign key may name a table that is not there
                let foreign = match Binder::new().constraints(&self.cat, t, c) {
                    Ok(list) => list,
                    Err(kind) => {
                        if !self.loading {
                            return Err(kind);
                        }
                        vec![]
                    }
                };
                for cond in c.checks.iter() {
                    self.cat.tables[t as usize].checks.push(Rc::clone(cond));
                }
                self.cat.refer(t, foreign);
                done(true)
            }
            Statement::CreateView(c) => {
                if self.cat.exists(&c.name) {
                    return Err(fail("table"));
                }
                // the table of a view in a file may have been dropped since
                if !self.loading {
                    Binder::new().view(&self.cat, &c.cols, &c.query)?;
                }
                let mut names: Vec<string> = Vec::new();
                for n in c.cols.iter() {
                    names.push(n.clone());
                }
                self.cat.create_view(&c.name, names, Rc::clone(&c.query));
                done(true)
            }
            Statement::DropTable(name) => {
                let t = self.cat.own_table(name);
                if t < 0 {
                    return Err(fail("table"));
                }
                if self.cat.referenced(t) {
                    return Err(fail("constraint"));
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
                let index = Binder::new().drop_index(&self.cat, name)?;
                if self.cat.index_in_use(index) {
                    return Err(fail("constraint"));
                }
                self.cat.drop_index(name);
                done(true)
            }
            Statement::CreateRole(name) => {
                security::check_role(&self.cat, name)?;
                self.cat.create_role(name);
                done(true)
            }
            Statement::CreateUser(c) => {
                security::check_user(&self.cat, c)?;
                self.cat.create_user(&c.name, c.roles.clone());
                done(true)
            }
            Statement::CreatePolicy(c) => {
                security::check_policy(&self.cat, c)?;
                // a table of its condition may have been dropped since
                if !self.loading {
                    Binder::new().policy(&self.cat, &c.table, &c.cond)?;
                }
                let table = self.cat.table(&c.table);
                self.cat.create_policy(Policy { name: c.name.clone(), on: c.table.clone(), table: table, all: c.all, roles: c.roles.clone(), cond: Rc::clone(&c.cond) });
                done(true)
            }
            Statement::DropPolicy(d) => {
                security::check_drop_policy(&self.cat, d)?;
                self.cat.drop_policy(&d.table, &d.name);
                done(true)
            }
            Statement::SetUser(name) => {
                if self.cat.in_transaction() {
                    return Err(fail("transaction"));
                }
                self.start(name);
                done(true)
            }
            // only `statement` runs it
            Statement::Sync(_) => Err(storage()),
            Statement::Vacuum => Err(storage()),
            Statement::Begin => done(self.cat.begin()),
            Statement::Commit => done(self.cat.commit()),
            Statement::Rollback => done(self.cat.rollback()),
        }
    }

    fn select(&mut self, q: &Query) -> Result<Outcome, string> {
        let mut binder = Binder::given(self.access(), &self.values);
        let plan = binder.query(&self.cat, q)?;
        let mut ctx = context(&binder);
        let rows = exec::run(&mut ctx, &self.cat, &plan, -1);
        if ctx.failed() {
            return Err(ctx.error.clone());
        }
        let mut cols: Vec<string> = Vec::with_capacity(plan.cols.len());
        for c in plan.cols.iter() {
            cols.push(c.name.clone());
        }
        let mut list: Vec<Row> = Vec::with_capacity(rows.list.len());
        for r in rows.list.iter() {
            list.push(Rc::clone(r));
        }
        Ok(Outcome::Rows(Listing { cols: cols, rows: list }))
    }

    /// All rows are computed before the first one is stored.
    fn insert(&mut self, s: &Insert) -> Result<Outcome, string> {
        let mut binder = Binder::given(self.access(), &self.values);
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
        let mut rows: Vec<Row> = Vec::with_capacity(given.len());
        for g in given.iter() {
            let mut v: Vec<Value> = Vec::with_capacity(places.len());
            for c in 0..places.len() {
                if places[c] >= 0 {
                    v.push(g.v[places[c] as usize].clone());
                } else {
                    v.push(self.cat.tables[plan.table as usize].cols[c].default.clone());
                }
            }
            rows.push(value::row(v));
        }
        security::check_new(&mut ctx, &self.cat, &plan.check, &rows)?;
        let checks = binder.checks(&self.cat, plan.table)?;
        keep_checks(&mut ctx, &self.cat, &checks, &rows)?;
        for r in rows.iter() {
            if !self.cat.insert(plan.table, r) {
                return Err(fail("constraint"));
            }
        }
        self.follow_keys()?;
        Ok(count("inserted", given.len()))
    }

    fn update(&mut self, s: &Update) -> Result<Outcome, string> {
        let mut binder = Binder::given(self.access(), &self.values);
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
        security::check_new(&mut ctx, &self.cat, &plan.check, &rows)?;
        let checks = binder.checks(&self.cat, plan.table)?;
        keep_checks(&mut ctx, &self.cat, &checks, &rows)?;
        if !self.cat.update(plan.table, &slots, &rows) {
            return Err(fail("constraint"));
        }
        self.follow_keys()?;
        Ok(count("updated", slots.len()))
    }

    fn delete(&mut self, s: &Delete) -> Result<Outcome, string> {
        let mut binder = Binder::given(self.access(), &self.values);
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
        self.follow_keys()?;
        Ok(count("deleted", slots.len()))
    }

    // ---- foreign keys

    /// After the rows of a statement are in place: runs the actions of the
    /// foreign keys that refer to rows it removed or whose keys it changed,
    /// then the actions on what those changed, until nothing more changes.
    /// Then the rows an action changed must keep the CHECKs of their tables,
    /// and everything the statement changed must keep every foreign key.
    fn follow_keys(&mut self) -> Result<bool, string> {
        if !self.cat.has_foreign() {
            return Ok(true);
        }
        let start = self.cat.statement_start();
        let mut from = start;
        let mut acted = false;
        while self.cat.log_size() > from {
            let touched = self.cat.touched(from);
            from = self.cat.log_size();
            self.act(&touched)?;
            acted = acted || self.cat.log_size() > from;
        }
        if acted {
            let mut ctx = Ctx::new(0, 0, 0);
            let mut tables: Vec<int> = Vec::new();
            let mut rows: Vec<Vec<Row>> = Vec::new();
            for t in self.cat.touched(start).iter() {
                if t.alive {
                    let mut i: usize = 0;
                    while i < tables.len() && tables[i] != t.table {
                        i += 1;
                    }
                    if i == tables.len() {
                        tables.push(t.table);
                        rows.push(vec![]);
                    }
                    rows[i].push(Rc::clone(&t.new));
                }
            }
            for i in 0..tables.len() {
                let checks = Binder::new().checks(&self.cat, tables[i])?;
                keep_checks(&mut ctx, &self.cat, &checks, &rows[i])?;
            }
        }
        if !self.cat.keys_hold(start) {
            return Err(fail("constraint"));
        }
        Ok(true)
    }

    /// One round of actions: for each foreign key that refers to a table
    /// whose rows `touched` removed or changed, the child rows of the keys
    /// that are gone get the key's action.
    fn act(&mut self, touched: &Vec<Touch>) -> Result<bool, string> {
        let mut parents: Vec<int> = Vec::new();
        for t in touched.iter() {
            if t.had && !parents.contains(&t.table) {
                parents.push(t.table);
            }
        }
        for p in parents.iter() {
            for c in self.cat.children(*p).iter() {
                let child = c[0];
                let f = c[1];
                let mut deleted = KeyTable::new();
                let mut updated = KeyTable::new();
                let mut new_keys: Vec<Row> = Vec::new();
                for t in touched.iter() {
                    if t.had && t.table == *p {
                        let old = self.cat.parent_key(child, f, &t.old);
                        if !value::has_null(&old) {
                            if !t.alive {
                                deleted.add(&old);
                            } else {
                                let new = self.cat.parent_key(child, f, &t.new);
                                if !value::same_row(&old, &new) && updated.insert(&old) {
                                    new_keys.push(new);
                                }
                            }
                        }
                    }
                }
                let fk = &self.cat.tables[child as usize].foreign[f as usize];
                let on_delete = fk.on_delete;
                let on_update = fk.on_update;
                self.act_on(child, f, &deleted, on_delete, true, &new_keys)?;
                self.act_on(child, f, &updated, on_update, false, &new_keys)?;
            }
        }
        Ok(true)
    }

    /// Gives the rows of table `child` that refer to `keys` by foreign key `f`
    /// the action: CASCADE deletes them when `deleting`, or else gives them
    /// `new_keys` (by the numbers of `keys`); SET NULL makes their key NULL.
    fn act_on(&mut self, child: int, f: int, keys: &KeyTable, action: Action, deleting: bool, new_keys: &Vec<Row>) -> Result<bool, string> {
        if keys.len() == 0 || action == Action::NoAction || action == Action::Restrict {
            return Ok(true);
        }
        let slots = self.cat.referring(child, f, keys);
        if deleting && action == Action::Cascade {
            for s in slots.iter() {
                self.cat.delete(child, *s);
            }
            return Ok(true);
        }
        let cols = self.cat.tables[child as usize].foreign[f as usize].cols.clone();
        let mut rows: Vec<Row> = Vec::with_capacity(slots.len());
        for s in slots.iter() {
            let old = Rc::clone(&self.cat.tables[child as usize].rows[*s as usize]);
            let mut v: Vec<Value> = Vec::with_capacity(old.v.len());
            for x in old.v.iter() {
                v.push(x.clone());
            }
            if action == Action::SetNull {
                for c in cols.iter() {
                    v[*c as usize] = Value::Null;
                }
            } else {
                let n = keys.find(&self.cat.child_key(child, f, &old));
                let new = &new_keys[n as usize];
                for j in 0..cols.len() {
                    v[cols[j] as usize] = new.v[j].clone();
                }
            }
            rows.push(value::row(v));
        }
        if slots.len() > 0 && !self.cat.update(child, &slots, &rows) {
            return Err(fail("constraint"));
        }
        Ok(true)
    }
}
