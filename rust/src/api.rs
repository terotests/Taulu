//! The library interface: open a session on a database, run one statement at a time
//! with the values of its `?` given apart from the SQL text, get typed results, close.
//! Also the requests of `taulu --api`, which run this interface from outside.

use crate::engine::{self, Engine};
use crate::value::{expect, read_form, write_form, Error, Value};

/// What running a statement gives.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// What prints `ok`.
    Ok,
    /// `inserted`, `updated` or `deleted`, with the number of rows.
    Count(&'static str, u64),
    /// Of a SYNC.
    Synced { pushed: u64, rejected: u64 },
    /// Of a query: the column names and the rows, each a list of values.
    Rows { columns: Vec<String>, rows: Vec<Vec<Value>> },
    /// The statement failed with this kind; the session goes on.
    Error(Error),
}

/// A session on a database.
pub struct Db {
    engine: Engine,
}

/// A session on the database file at `path`, or on a database in memory when `path`
/// is empty, as `user` (`admin` when empty). `storage` when the file is not a
/// database, `permission` when it is the local copy of another user.
pub fn open(path: &str, user: &str) -> Result<Db, Error> {
    let path = (!path.is_empty()).then_some(path);
    let user = (!user.is_empty()).then_some(user);
    Ok(Db { engine: Engine::open(path, user)? })
}

impl Db {
    /// Runs `sql`, one statement, with one value per `?`, in order.
    pub fn run(&mut self, sql: &str, values: &[Value]) -> Outcome {
        match self.engine.run_one(sql, values.to_vec()) {
            Ok(engine::Outcome::Ok) => Outcome::Ok,
            Ok(engine::Outcome::Count(word, n)) => Outcome::Count(word, n as u64),
            Ok(engine::Outcome::Synced(pushed, rejected)) => {
                Outcome::Synced { pushed: pushed as u64, rejected: rejected as u64 }
            }
            Ok(engine::Outcome::Rows(columns, rows)) => {
                Outcome::Rows { columns, rows: rows.iter().map(|row| row.to_vec()).collect() }
            }
            Err(kind) => Outcome::Error(kind),
        }
    }

    /// Ends the session: an open transaction is rolled back, the lock let go. A Db
    /// that is dropped is closed so too.
    pub fn close(mut self) {
        self.engine.close();
    }
}

/// One request of `--api`: the SQL and its values; None when it is not in the form
/// `<text sql> <value> ...\n`. Moves `at` behind the request, or behind the end of
/// the line where the form broke.
pub fn request(input: &[u8], at: &mut usize) -> Option<(String, Vec<Value>)> {
    let mut items = Vec::new();
    let well_formed = loop {
        let item_at = *at;
        match read_form(input, at) {
            Some(value) => items.push(value),
            None => {
                *at = item_at;
                break false;
            }
        }
        if *at == input.len() || expect(input, at, b'\n').is_some() {
            break true;
        }
        if expect(input, at, b' ').is_none() {
            break false;
        }
    };
    let sql = match items.first() {
        Some(Value::Text(sql)) if well_formed => sql.to_string(),
        _ => {
            if !well_formed {
                *at = input[*at..].iter().position(|&b| b == b'\n').map_or(input.len(), |n| *at + n + 1);
            }
            return None;
        }
    };
    items.remove(0);
    Some((sql, items))
}

/// How `--api` prints a result, each line ending with `\n`.
pub fn outcome_text(outcome: &Outcome) -> Vec<u8> {
    let mut out = Vec::new();
    match outcome {
        Outcome::Ok => out.extend_from_slice(b"ok\n"),
        Outcome::Count(word, n) => out.extend_from_slice(format!("{} {}\n", word, n).as_bytes()),
        Outcome::Synced { pushed, rejected } => {
            out.extend_from_slice(format!("pushed {} rejected {}\n", pushed, rejected).as_bytes())
        }
        Outcome::Error(kind) => out.extend_from_slice(format!("error: {}\n", kind).as_bytes()),
        Outcome::Rows { columns, rows } => {
            out.extend_from_slice(format!("rows {} {}\n", columns.len(), rows.len()).as_bytes());
            let names: Vec<Value> = columns.iter().map(|c| Value::text(c)).collect();
            line(&mut out, &mut names.iter());
            for row in rows {
                line(&mut out, &mut row.iter());
            }
        }
    }
    out
}

/// Values in the value form, separated by one space, and a `\n`.
fn line(out: &mut Vec<u8>, values: &mut dyn Iterator<Item = &Value>) {
    for (i, value) in values.enumerate() {
        if i > 0 {
            out.push(b' ');
        }
        write_form(out, value);
    }
    out.push(b'\n');
}

/// Runs the requests of `input` on one session opened as `open(path, user)` and
/// prints each result; the session is closed after the last. When `open` fails
/// nothing runs and its error is given.
pub fn serve(input: &[u8], path: &str, user: &str, print: &mut dyn FnMut(&[u8])) -> Result<(), Error> {
    let mut db = open(path, user)?;
    let mut at = 0;
    while at < input.len() {
        let outcome = match request(input, &mut at) {
            Some((sql, values)) => db.run(&sql, &values),
            None => Outcome::Error(Error::Syntax),
        };
        print(&outcome_text(&outcome));
    }
    db.close();
    Ok(())
}

#[cfg(test)]
#[path = "../tests/api_test.rs"]
mod tests;
