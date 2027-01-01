use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

/// The derived order is the ORDER BY order: NULL lowest, text by byte.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Value {
    Null,
    Int(i64),
    Text(Rc<str>),
}

pub type Row = Rc<Vec<Value>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Int,
    Text,
    Untyped,
}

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
}

pub type Res<T> = Result<T, Error>;

impl Error {
    pub fn name(self) -> &'static str {
        match self {
            Error::Syntax => "syntax",
            Error::Table => "table",
            Error::Column => "column",
            Error::Type => "type",
            Error::Aggregate => "aggregate",
            Error::Arity => "arity",
            Error::Constraint => "constraint",
            Error::Cardinality => "cardinality",
            Error::Transaction => "transaction",
        }
    }
}

impl Ty {
    /// The common type of two operands; untyped fits everything.
    pub fn unify(self, other: Ty) -> Res<Ty> {
        match (self, other) {
            (Ty::Untyped, t) | (t, Ty::Untyped) => Ok(t),
            (a, b) if a == b => Ok(a),
            _ => Err(Error::Type),
        }
    }
}

impl Value {
    pub fn bool(b: bool) -> Value {
        Value::Int(b as i64)
    }
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }
    pub fn text(s: &str) -> Value {
        Value::Text(Rc::from(s))
    }
    /// Three-valued truth.
    pub fn truth(&self) -> Option<bool> {
        match self {
            Value::Int(i) => Some(*i != 0),
            _ => None,
        }
    }
    pub fn push_to(&self, out: &mut String) {
        use std::fmt::Write;
        match self {
            Value::Null => out.push_str("NULL"),
            Value::Int(i) => {
                let _ = write!(out, "{i}");
            }
            Value::Text(s) => out.push_str(s),
        }
    }
}

#[derive(Default)]
pub struct FastHasher(u64);

impl FastHasher {
    fn mix(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for FastHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut b = [0u8; 8];
            b[..chunk.len()].copy_from_slice(chunk);
            self.mix(u64::from_le_bytes(b));
        }
    }
    fn write_u8(&mut self, i: u8) {
        self.mix(i as u64);
    }
    fn write_u64(&mut self, i: u64) {
        self.mix(i);
    }
    fn write_i64(&mut self, i: i64) {
        self.mix(i as u64);
    }
    fn write_usize(&mut self, i: usize) {
        self.mix(i as u64);
    }
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }
}

pub type Map<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;
pub type Set<K> = HashSet<K, BuildHasherDefault<FastHasher>>;
