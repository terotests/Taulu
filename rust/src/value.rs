//! A value (NULL, INT, TEXT), comparing, three-valued logic, hash keys, text form.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::rc::Rc;

/// The kinds of errors a statement can end with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Syntax,
    Table,
    Column,
    Type,
    Aggregate,
    Arity,
    Constraint,
    Cardinality,
    Transaction,
    Storage,
    Permission,
    /// An INT literal or result outside the 64 bits.
    Overflow,
    /// A `?` where none may stand, or a count of values that differs from the
    /// count of `?`.
    Parameter,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::Syntax => "syntax",
            Error::Table => "table",
            Error::Column => "column",
            Error::Type => "type",
            Error::Aggregate => "aggregate",
            Error::Arity => "arity",
            Error::Constraint => "constraint",
            Error::Cardinality => "cardinality",
            Error::Transaction => "transaction",
            Error::Storage => "storage",
            Error::Permission => "permission",
            Error::Overflow => "overflow",
            Error::Parameter => "parameter",
        })
    }
}

/// The derived order is the order of ORDER BY: NULL below everything, texts by
/// character code. The derived equality is that of GROUP BY: two NULLs are equal.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Value {
    Null,
    Int(i64),
    Text(Rc<str>),
}

/// A row is shared, never changed in place.
pub type Row = Rc<[Value]>;

impl Value {
    pub fn text(s: &str) -> Value {
        Value::Text(Rc::from(s))
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// The value as a condition: None is unknown.
    pub fn truth(&self) -> Option<bool> {
        match self {
            Value::Null => None,
            Value::Int(i) => Some(*i != 0),
            Value::Text(_) => Some(false),
        }
    }

    pub fn from_truth(t: Option<bool>) -> Value {
        match t {
            None => Value::Null,
            Some(b) => Value::Int(b as i64),
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Value::Null => f.write_str("NULL"),
            Value::Int(i) => write!(f, "{}", i),
            Value::Text(t) => f.write_str(t),
        }
    }
}

/// The value form of the database file and of `--api`: `N`, `I<decimal>`
/// (with `-` when negative) or `T<n>:<n bytes>`.
pub fn write_form(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Null => out.push(b'N'),
        Value::Int(i) => out.extend_from_slice(format!("I{}", i).as_bytes()),
        Value::Text(t) => {
            out.extend_from_slice(format!("T{}:", t.len()).as_bytes());
            out.extend_from_slice(t.as_bytes());
        }
    }
}

/// A decimal number at `at`; moves `at` behind it.
pub fn number(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let start = *at;
    let mut n: u64 = 0;
    while let Some(d) = bytes.get(*at).filter(|b| b.is_ascii_digit()) {
        n = n.checked_mul(10)?.checked_add((d - b'0') as u64)?;
        *at += 1;
    }
    (*at > start).then_some(n)
}

/// The byte at `at` if it is `byte`; moves `at` behind it.
pub fn expect(bytes: &[u8], at: &mut usize, byte: u8) -> Option<()> {
    (bytes.get(*at) == Some(&byte)).then(|| *at += 1)
}

/// A value in the value form at `at`; moves `at` behind it.
pub fn read_form(bytes: &[u8], at: &mut usize) -> Option<Value> {
    let kind = *bytes.get(*at)?;
    *at += 1;
    match kind {
        b'N' => Some(Value::Null),
        b'I' => {
            let negative = expect(bytes, at, b'-').is_some();
            let n = number(bytes, at)? as i128;
            Some(Value::Int(i64::try_from(if negative { -n } else { n }).ok()?))
        }
        b'T' => {
            let length = number(bytes, at)? as usize;
            expect(bytes, at, b':')?;
            let text = bytes.get(*at..at.checked_add(length)?)?;
            *at += length;
            Some(Value::Text(Rc::from(String::from_utf8_lossy(text).as_ref())))
        }
        _ => None,
    }
}

/// The SQL literal of a value: `NULL`, the decimal INT (with `-` when negative), or
/// the TEXT between single quotes with each `'` doubled.
pub fn literal(value: &Value) -> String {
    match value {
        Value::Null => "NULL".to_string(),
        Value::Int(i) => i.to_string(),
        Value::Text(t) => format!("'{}'", t.replace('\'', "''")),
    }
}

/// A count or a position computed by the engine (SUBSTR, LIMIT, frames) as an
/// index, as if integers had no bounds: below 0 is 0, past the largest index is
/// the largest index.
pub fn position(n: i64) -> usize {
    usize::try_from(n.max(0)).unwrap_or(usize::MAX)
}

/// SQL comparison: None when either side is NULL.
pub fn compare(a: &Value, b: &Value) -> Option<Ordering> {
    if a.is_null() || b.is_null() {
        None
    } else {
        Some(a.cmp(b))
    }
}

pub fn and(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

pub fn or(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    not(and(not(a), not(b)))
}

pub fn not(a: Option<bool>) -> Option<bool> {
    a.map(|b| !b)
}

/// A fast hasher for keys; the input is not hostile.
#[derive(Default, Clone)]
pub struct FastHasher(u64);

pub type FastBuild = BuildHasherDefault<FastHasher>;

const MIX: u64 = 0x9E37_79B9_7F4A_7C15;

impl Hasher for FastHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(word));
        }
        self.write_u64(bytes.len() as u64);
    }

    fn write_u8(&mut self, n: u8) {
        self.write_u64(n as u64);
    }

    fn write_u64(&mut self, n: u64) {
        let h = (self.0.rotate_left(5) ^ n).wrapping_mul(MIX);
        self.0 = h ^ (h >> 32);
    }

    fn finish(&self) -> u64 {
        self.0.wrapping_mul(MIX)
    }
}

impl Hash for Value {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Value::Null => state.write_u8(1),
            Value::Int(i) => state.write_u64(*i as u64),
            Value::Text(t) => state.write(t.as_bytes()),
        }
    }
}

fn hash_key(key: &[Value]) -> u64 {
    let mut h = FastHasher::default();
    for v in key {
        v.hash(&mut h);
    }
    h.finish()
}

/// A set of keys of `width` values. Keys are numbered from 0 in the order they
/// were first added; two NULLs are equal.
pub struct KeyTable {
    width: usize,
    slots: Vec<u32>,
    hashes: Vec<u64>,
    keys: Vec<Value>,
}

impl KeyTable {
    pub fn new(width: usize) -> KeyTable {
        KeyTable { width, slots: vec![0; 16], hashes: Vec::new(), keys: Vec::new() }
    }

    pub fn len(&self) -> usize {
        self.hashes.len()
    }

    pub fn key(&self, id: usize) -> &[Value] {
        &self.keys[id * self.width..(id + 1) * self.width]
    }

    /// The slot of the key, or the free slot where it belongs.
    fn slot(&self, hash: u64, key: &[Value]) -> usize {
        let mask = self.slots.len() - 1;
        let mut at = (hash >> 20) as usize & mask;
        loop {
            match self.slots[at] {
                0 => return at,
                n => {
                    let id = n as usize - 1;
                    if self.hashes[id] == hash && self.key(id) == key {
                        return at;
                    }
                }
            }
            at = (at + 1) & mask;
        }
    }

    pub fn find(&self, key: &[Value]) -> Option<usize> {
        match self.slots[self.slot(hash_key(key), key)] {
            0 => None,
            n => Some(n as usize - 1),
        }
    }

    /// Adds the key unless it is there; gives its number and whether it is new.
    pub fn insert(&mut self, key: &[Value]) -> (usize, bool) {
        let hash = hash_key(key);
        let at = self.slot(hash, key);
        if self.slots[at] != 0 {
            return (self.slots[at] as usize - 1, false);
        }
        let id = self.len();
        self.slots[at] = id as u32 + 1;
        self.hashes.push(hash);
        self.keys.extend_from_slice(key);
        if self.len() * 2 > self.slots.len() {
            self.grow();
        }
        (id, true)
    }

    fn grow(&mut self) {
        let size = self.slots.len() * 4;
        let mut slots = vec![0u32; size];
        for (id, hash) in self.hashes.iter().enumerate() {
            let mut at = (hash >> 20) as usize & (size - 1);
            while slots[at] != 0 {
                at = (at + 1) & (size - 1);
            }
            slots[at] = id as u32 + 1;
        }
        self.slots = slots;
    }
}

#[cfg(test)]
#[path = "../tests/value_test.rs"]
mod tests;
