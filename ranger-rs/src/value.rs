//! A value (NULL, INT, TEXT): comparing, three-valued logic, hash keys, text form.
use ranger::prelude::*;
use std::rc::Rc;

/// The static type of a column or an expression; `Any` is the untyped NULL.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ty {
    Any,
    Int,
    Text,
}

/// The operators and scalar functions, in `ast` and in `plan`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op {
    Neg,
    Not,
    Concat,
    Mul,
    Div,
    Mod,
    Add,
    Sub,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    IsNull,
    /// x, member, ...
    InList,
    /// x, low, high
    Between,
    Like,
    /// condition, result, ..., [else]
    CaseWhen,
    /// x, value, result, ..., [else]
    CaseOf,
    Length,
    Upper,
    Lower,
    Substr,
    Abs,
    Coalesce,
    Nullif,
}

#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Int(long),
    Text(Rc<String>),
}

pub struct Tuple {
    pub v: Vec<Value>,
}

/// A row is never changed once it is made, so it can be shared.
pub type Row = Rc<Tuple>;

pub struct Rows {
    pub list: Vec<Row>,
}

pub fn row(v: Vec<Value>) -> Row {
    Rc::new(Tuple { v: v })
}

pub fn no_rows() -> Rc<Rows> {
    Rc::new(Rows { list: vec![] })
}

pub fn text(s: &str) -> Value {
    Value::Text(Rc::new(s.to_string()))
}

/// The largest INT, 2^63 - 1. It is computed, because a target may read a
/// literal past 2^53 as a double.
pub fn largest() -> long {
    let a: long = 2147483647;
    let b: long = 4294967298;
    a * b + 1
}

/// The smallest INT, -2^63.
pub fn smallest() -> long {
    let m: long = largest();
    0 - m - 1
}

pub fn show(v: &Value) -> string {
    match v {
        Value::Null => "NULL".to_string(),
        Value::Int(n) => format!("{}", n),
        Value::Text(s) => s.to_string(),
    }
}

/// The literal of a value in SQL: `NULL`, the decimal INT (with `-` when
/// negative), or the TEXT between single quotes with each `'` doubled.
pub fn sql_literal(v: &Value) -> string {
    match v {
        Value::Null => "NULL".to_string(),
        Value::Int(n) => format!("{}", n),
        Value::Text(s) => {
            let mut out = String::new();
            out.push('\'');
            let mut first = true;
            for piece in s.split('\'') {
                if !first {
                    out.push_str("''");
                }
                out.push_str(piece);
                first = false;
            }
            out.push('\'');
            out
        }
    }
}

// ---- the value form: `N`, `I<decimal>` or `T<n>:<n bytes>`

/// Appends the value form of a value.
pub fn put_form(out: &mut String, v: &Value) {
    match v {
        Value::Null => out.push('N'),
        Value::Int(n) => out.push_str(&format!("I{}", n)),
        Value::Text(s) => {
            out.push_str(&format!("T{}:", s.as_bytes().len()));
            out.push_str(s);
        }
    }
}

/// A value read in the value form and the offset after it; `next` is -1
/// when the bytes there are not a value.
pub struct FormRead {
    pub v: Value,
    pub next: int,
}

fn form_read(v: Value, next: int) -> FormRead {
    FormRead { v: v, next: next }
}

fn is_digit_byte(b: &[u8], at: usize) -> bool {
    at < b.len() && b[at] >= 48 && b[at] <= 57
}

/// Reads the value in the value form that starts at byte `at` of `b`. An
/// INT outside the range, or a TEXT longer than the bytes left, is not one.
pub fn read_form(b: &[u8], at: usize) -> FormRead {
    let broken = form_read(Value::Null, -1);
    if at >= b.len() {
        return broken;
    }
    let c = b[at];
    let mut i = at + 1;
    if c == 78 {
        return form_read(Value::Null, i as int);
    }
    if c == 73 {
        let negative = i < b.len() && b[i] == 45;
        if negative {
            i += 1;
        }
        if !is_digit_byte(b, i) {
            return broken;
        }
        // counted down, so that the smallest INT fits
        let mut n: long = 0;
        while is_digit_byte(b, i) {
            let d: long = (b[i] as int - 48) as long;
            if n < -1000000000000000 && n < (smallest() + d) / 10 {
                return broken;
            }
            n = n * 10 - d;
            i += 1;
        }
        if !negative {
            if n == smallest() {
                return broken;
            }
            n = 0 - n;
        }
        return form_read(Value::Int(n), i as int);
    }
    if c == 84 {
        let mut n: int = 0;
        let mut digits: int = 0;
        while is_digit_byte(b, i) && digits < 12 {
            n = n * 10 + (b[i] as int - 48);
            i += 1;
            digits += 1;
        }
        if digits == 0 || i >= b.len() || b[i] != 58 {
            return broken;
        }
        i += 1;
        if i as int + n > b.len() as int {
            return broken;
        }
        let end = i + n as usize;
        let t = String::from_utf8_lossy(&b[i..end]).to_string();
        return form_read(text(&t), end as int);
    }
    broken
}

pub fn is_null(v: &Value) -> bool {
    match v {
        Value::Null => true,
        _ => false,
    }
}

/// -1, 0 or 1. NULL is below everything and equal to NULL; texts go by code point.
pub fn compare(a: &Value, b: &Value) -> int {
    match a {
        Value::Null => {
            if is_null(b) {
                0
            } else {
                -1
            }
        }
        Value::Int(x) => match b {
            Value::Int(y) => {
                if x < y {
                    -1
                } else if x > y {
                    1
                } else {
                    0
                }
            }
            Value::Null => 1,
            _ => -1,
        },
        Value::Text(x) => match b {
            Value::Text(y) => compare_text(x, y),
            _ => 1,
        },
    }
}

/// -1, 0 or 1 by code point, which is the order of the UTF-8 bytes. The
/// targets whose own strings are UTF-16 (JavaScript, Java) would put U+FF01
/// after U+1F600, so they compare surrogates as above every other unit.
pub fn compare_text(a: &str, b: &str) -> int {
    let c: int = ranger::native!(
        rust: { a.cmp(b) as int },
        es6: "taulu_compare_text({a}, {b})",
        es6_polyfill: "function taulu_unit(c) { return c >= 0xE000 ? c - 0x800 : (c >= 0xD800 ? c + 0x2000 : c); }\nfunction taulu_compare_text(a, b) { if (a === b) return 0; const n = Math.min(a.length, b.length); for (let i = 0; i < n; i++) { const x = a.charCodeAt(i); const y = b.charCodeAt(i); if (x !== y) return taulu_unit(x) < taulu_unit(y) ? -1 : 1; } return a.length < b.length ? -1 : (a.length > b.length ? 1 : 0); }",
        go: "int64(strings.Compare({a}, {b}))",
        cpp: "({a} < {b} ? -1 : ({a} == {b} ? 0 : 1))",
        python: "(-1 if {a} < {b} else (0 if {a} == {b} else 1))",
        php: "(strcmp({a}, {b}) < 0 ? -1 : ({a} === {b} ? 0 : 1))",
        java7: "((java.util.function.BiFunction<String, String, Integer>) (x, y) -> {{ int n = Math.min(x.length(), y.length()); for (int i = 0; i < n; i++) {{ int p = x.charAt(i); int q = y.charAt(i); if (p != q) {{ p = p >= 0xE000 ? p - 0x800 : (p >= 0xD800 ? p + 0x2000 : p); q = q >= 0xE000 ? q - 0x800 : (q >= 0xD800 ? q + 0x2000 : q); return p < q ? -1 : 1; }} }} return Integer.compare(x.length(), y.length()) < 0 ? -1 : (x.length() == y.length() ? 0 : 1); }}).apply({a}, {b})",
    );
    c
}

// ---- three-valued logic: 1 true, 0 false, NULL unknown

pub fn truth(b: bool) -> Value {
    if b {
        Value::Int(1)
    } else {
        Value::Int(0)
    }
}

/// A condition passes when it is neither 0 nor NULL.
pub fn is_true(v: &Value) -> bool {
    match v {
        Value::Int(n) => *n != 0,
        _ => false,
    }
}

pub fn is_false(v: &Value) -> bool {
    match v {
        Value::Int(n) => *n == 0,
        _ => false,
    }
}

pub fn not(v: &Value) -> Value {
    match v {
        Value::Int(n) => truth(*n == 0),
        _ => Value::Null,
    }
}

pub fn and(a: &Value, b: &Value) -> Value {
    if is_false(a) || is_false(b) {
        Value::Int(0)
    } else if is_null(a) || is_null(b) {
        Value::Null
    } else {
        Value::Int(1)
    }
}

pub fn or(a: &Value, b: &Value) -> Value {
    if is_true(a) || is_true(b) {
        Value::Int(1)
    } else if is_null(a) || is_null(b) {
        Value::Null
    } else {
        Value::Int(0)
    }
}

// ---- hash keys

/// Below 2^26, so that `h * 31 + x` fits 32 bits on every target.
pub const PRIME: int = 67108859;

pub fn hash(v: &Value) -> int {
    match v {
        Value::Null => 7,
        Value::Int(n) => {
            let r: int = (*n % PRIME) as int;
            if r < 0 {
                r + PRIME
            } else {
                r
            }
        }
        Value::Text(s) => {
            let mut h: int = 11;
            for b in s.bytes() {
                h = (h * 31 + b as int) % PRIME;
            }
            h
        }
    }
}

pub fn hash_row(r: &Row) -> int {
    let mut h: int = 0;
    for v in r.v.iter() {
        h = (h * 31 + hash(v)) % PRIME;
    }
    h
}

pub fn same_row(a: &Row, b: &Row) -> bool {
    for i in 0..a.v.len() {
        if compare(&a.v[i], &b.v[i]) != 0 {
            return false;
        }
    }
    true
}

pub fn has_null(r: &Row) -> bool {
    for v in r.v.iter() {
        if is_null(v) {
            return true;
        }
    }
    false
}

/// The distinct rows added so far, numbered from 0 in the order they came. NULLs are equal.
pub struct KeyTable {
    pub keys: Vec<Row>,
    hashes: Vec<int>,
    next: Vec<int>,
    heads: Vec<int>,
}

impl KeyTable {
    pub fn new() -> KeyTable {
        KeyTable { keys: vec![], hashes: vec![], next: vec![], heads: vec![-1; 8] }
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    fn find_hashed(&self, key: &Row, h: int) -> int {
        let mut e = self.heads[h as usize % self.heads.len()];
        while e >= 0 {
            let i = e as usize;
            if self.hashes[i] == h && same_row(&self.keys[i], key) {
                return e;
            }
            e = self.next[i];
        }
        -1
    }

    /// The number of the row equal to `key`, or -1.
    pub fn find(&self, key: &Row) -> int {
        self.find_hashed(key, hash_row(key))
    }

    /// The number of `key`, which is new exactly when `len` grew.
    pub fn add(&mut self, key: &Row) -> int {
        let h = hash_row(key);
        let old = self.find_hashed(key, h);
        if old >= 0 {
            return old;
        }
        let e = self.keys.len();
        self.keys.push(Rc::clone(key));
        self.hashes.push(h);
        self.next.push(-1);
        if e >= self.heads.len() {
            self.grow();
        } else {
            self.link(e);
        }
        e as int
    }

    /// Adds `key`; true when it was not there.
    pub fn insert(&mut self, key: &Row) -> bool {
        let before = self.keys.len();
        self.add(key);
        self.keys.len() > before
    }

    fn link(&mut self, e: usize) {
        let b = self.hashes[e] as usize % self.heads.len();
        self.next[e] = self.heads[b];
        self.heads[b] = e as int;
    }

    fn grow(&mut self) {
        self.heads = vec![-1; self.heads.len() * 4];
        for e in 0..self.keys.len() {
            self.link(e);
        }
    }
}

// ---- sorting

/// Compares two sort keys; `desc[i]` turns the order of the i-th value.
pub fn compare_keys(a: &Row, b: &Row, desc: &Vec<bool>) -> int {
    for i in 0..desc.len() {
        let c = compare(&a.v[i], &b.v[i]);
        if c != 0 {
            return if desc[i] { -c } else { c };
        }
    }
    0
}

/// The positions of `keys` in sorted order (a stable merge sort).
pub fn sort_order(keys: &Vec<Row>, desc: &Vec<bool>) -> Vec<int> {
    let n = keys.len();
    let mut from: Vec<int> = Vec::new();
    for i in 0..n {
        from.push(i as int);
    }
    let mut width: usize = 1;
    while width < n {
        let mut to: Vec<int> = Vec::new();
        let mut lo: usize = 0;
        while lo < n {
            let mid = if lo + width < n { lo + width } else { n };
            let hi = if mid + width < n { mid + width } else { n };
            let mut i = lo;
            let mut j = mid;
            while i < mid || j < hi {
                let left = if i >= mid {
                    false
                } else if j >= hi {
                    true
                } else {
                    compare_keys(&keys[from[i] as usize], &keys[from[j] as usize], desc) <= 0
                };
                if left {
                    to.push(from[i]);
                    i += 1;
                } else {
                    to.push(from[j]);
                    j += 1;
                }
            }
            lo = hi;
        }
        from = to;
        width = width * 2;
    }
    from
}
