//! The library interface: a program opens a session on a database, runs one
//! statement at a time with the values of its `?` parameters given apart from
//! the SQL text, gets typed results, and closes the session.
//!
//! `serve` runs the requests of `taulu --api`: one per line, the SQL as a
//! TEXT value and then its values, each in the value form of the database
//! file, and answers each in that form.
use ranger::prelude::*;

use crate::engine;
use crate::engine::{Engine, Outcome};
use crate::value;
use crate::value::Value;

/// A session on a database; `closed` after `close`.
pub struct Db {
    engine: Engine,
    closed: bool,
}

/// A session on the database file at `path`, created when it does not exist,
/// or on an empty database in memory when `path` is "". `user` "" is the
/// owner, or the user of a local copy. `storage` when the file cannot be used
/// or is not a database, `permission` when it is the local copy of another user.
pub fn open(path: &str, user: &str) -> Result<Db, string> {
    let e = engine::session(path, user)?;
    Ok(Db { engine: e, closed: false })
}

impl Db {
    /// Runs one statement (a final `;` and white space or comments around it
    /// are allowed) with a value for each of its `?`, in order. What a script
    /// keeps between statements the session keeps between calls. An error is
    /// an outcome too; after it the session goes on.
    pub fn run(&mut self, sql: &str, values: &Vec<Value>) -> Outcome {
        if self.closed {
            return Outcome::Error("storage".to_string());
        }
        self.engine.run(sql, values)
    }

    /// Ends the session as the end of a script does: an open transaction is
    /// rolled back and the lock of the file let go.
    pub fn close(&mut self) {
        if !self.closed {
            self.engine.close();
            self.closed = true;
        }
    }
}

// ---- requests and answers in the value form

fn put_list(out: &mut String, list: &Vec<Value>) {
    for i in 0..list.len() {
        if i > 0 {
            out.push(' ');
        }
        value::put_form(out, &list[i]);
    }
    out.push('\n');
}

/// An outcome as `taulu --api` prints it: `ok`, `inserted N`, `pushed A
/// rejected B`, `error: KIND`, or `rows C R`, the names as TEXT values and
/// the rows, a line each, with their values in the value form.
pub fn answer(o: &Outcome) -> string {
    match o {
        Outcome::Rows(l) => {
            let mut out = format!("rows {} {}\n", l.cols.len(), l.rows.len());
            let mut names: Vec<Value> = Vec::with_capacity(l.cols.len());
            for c in l.cols.iter() {
                names.push(value::text(c));
            }
            put_list(&mut out, &names);
            for r in l.rows.iter() {
                put_list(&mut out, &r.v);
            }
            out
        }
        _ => engine::show(o),
    }
}

/// A request read from a line: `ok` is false when the line is not in the
/// form, and `next` is where the next line starts.
pub struct Request {
    pub ok: bool,
    pub sql: string,
    pub values: Vec<Value>,
    pub next: usize,
}

/// The offset after the line break at or after `at`, or the end.
fn after_line(b: &[u8], at: usize) -> usize {
    let mut i = at;
    while i < b.len() && b[i] != 10 {
        i += 1;
    }
    if i < b.len() {
        i += 1;
    }
    i
}

fn broken(b: &[u8], at: usize) -> Request {
    Request { ok: false, sql: String::new(), values: vec![], next: after_line(b, at) }
}

/// The request whose line starts at `at`: `T<n>:<sql>`, then ` <value>` for
/// each value, then a line break (or the end of the input).
pub fn request(b: &[u8], at: usize) -> Request {
    let first = value::read_form(b, at);
    let sql = match &first.v {
        Value::Text(s) => s.to_string(),
        _ => String::new(),
    };
    if first.next < 0 || b[at] != 84 {
        return broken(b, at);
    }
    let mut values: Vec<Value> = Vec::new();
    let mut i = first.next as usize;
    while i < b.len() && b[i] != 10 {
        if b[i] != 32 {
            return broken(b, i);
        }
        let r = value::read_form(b, i + 1);
        if r.next < 0 {
            return broken(b, i + 1);
        }
        values.push(r.v);
        i = r.next as usize;
    }
    Request { ok: true, sql: sql, values: values, next: after_line(b, i) }
}

/// Runs the requests of `input` on the session, in order, and returns what
/// they print; a line not in the form prints `error: syntax`.
pub fn serve(db: &mut Db, input: &str) -> string {
    let b = input.as_bytes().to_vec();
    let mut out = String::new();
    let mut at: usize = 0;
    while at < b.len() {
        let r = request(&b, at);
        if r.ok {
            let o = db.run(&r.sql, &r.values);
            out.push_str(&answer(&o));
        } else {
            out.push_str("error: syntax\n");
        }
        at = r.next;
    }
    out
}
