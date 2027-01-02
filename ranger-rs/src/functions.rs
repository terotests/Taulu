//! LENGTH, UPPER, LOWER, SUBSTR, ABS, LIKE and the arithmetic operators on values.
use ranger::prelude::*;

use crate::value;
use crate::value::{Op, Value};

/// The error of a result outside the INT range.
pub fn overflow() -> string {
    "overflow".to_string()
}

/// `+ - * / %`. Division truncates toward zero and is NULL for a zero divisor;
/// a result outside the INT range is `overflow`.
pub fn arithmetic(op: Op, a: &Value, b: &Value) -> Result<Value, string> {
    match a {
        Value::Int(x) => match b {
            Value::Int(y) => integers(op, *x, *y),
            _ => Ok(Value::Null),
        },
        _ => Ok(Value::Null),
    }
}

/// Below 2^31 in size, where `+ - *` cannot leave the range.
fn small(x: long) -> bool {
    x < 2147483648 && x > -2147483648
}

/// Is `x * y` outside the range? Checked before multiplying, with divisions
/// that cannot overflow themselves.
fn product_overflows(x: long, y: long) -> bool {
    if x == 0 || y == 0 || (small(x) && small(y)) {
        return false;
    }
    let max = value::largest();
    let min = value::smallest();
    if x > 0 {
        if y > 0 {
            x > max / y
        } else {
            y < min / x
        }
    } else if y > 0 {
        x < min / y
    } else {
        y < max / x
    }
}

fn integers(op: Op, x: long, y: long) -> Result<Value, string> {
    let quick = small(x) && small(y);
    match op {
        Op::Add => {
            if !quick && ((y > 0 && x > value::largest() - y) || (y < 0 && x < value::smallest() - y)) {
                return Err(overflow());
            }
            Ok(Value::Int(x + y))
        }
        Op::Sub => {
            if !quick && ((y < 0 && x > value::largest() + y) || (y > 0 && x < value::smallest() + y)) {
                return Err(overflow());
            }
            Ok(Value::Int(x - y))
        }
        Op::Mul => {
            if product_overflows(x, y) {
                return Err(overflow());
            }
            Ok(Value::Int(x * y))
        }
        Op::Div => {
            if y == 0 {
                Ok(Value::Null)
            } else if y == -1 {
                negate(&Value::Int(x))
            } else {
                Ok(Value::Int(x / y))
            }
        }
        _ => {
            if y == 0 {
                Ok(Value::Null)
            } else if y == -1 || y == 1 {
                Ok(Value::Int(0))
            } else {
                Ok(Value::Int(x % y))
            }
        }
    }
}

/// `= <> < <= > >=`: 1, 0 or NULL.
pub fn comparison(op: Op, a: &Value, b: &Value) -> Value {
    if value::is_null(a) || value::is_null(b) {
        return Value::Null;
    }
    let c = value::compare(a, b);
    value::truth(match op {
        Op::Eq => c == 0,
        Op::Ne => c != 0,
        Op::Lt => c < 0,
        Op::Le => c <= 0,
        Op::Gt => c > 0,
        _ => c >= 0,
    })
}

/// `-x`; only the smallest INT has no negation in the range.
pub fn negate(v: &Value) -> Result<Value, string> {
    match v {
        Value::Int(n) => {
            if *n == value::smallest() {
                return Err(overflow());
            }
            let m: long = 0 - *n;
            Ok(Value::Int(m))
        }
        _ => Ok(Value::Null),
    }
}

pub fn abs(v: &Value) -> Result<Value, string> {
    match v {
        Value::Int(n) => {
            if *n < 0 {
                negate(v)
            } else {
                Ok(v.clone())
            }
        }
        _ => Ok(Value::Null),
    }
}

// Texts are worked on as their UTF-8 bytes, which every target has at once:
// a character is a first byte and the continuation bytes (0b10xxxxxx) after it.

fn continues(b: u8) -> bool {
    b >= 128 && b < 192
}

/// The number of characters (code points), not of bytes.
pub fn length(v: &Value) -> Value {
    match v {
        Value::Text(s) => {
            let mut n: int = 0;
            for b in s.bytes() {
                if !continues(b) {
                    n += 1;
                }
            }
            Value::Int(n)
        }
        _ => Value::Null,
    }
}

/// The text with the ASCII letters in `lo..=hi` turned to the other case;
/// every other character stays as it is.
fn ascii_case(s: &str, lo: u8, hi: u8, up: bool) -> string {
    let mut b = s.as_bytes().to_vec();
    for i in 0..b.len() {
        if b[i] >= lo && b[i] <= hi {
            b[i] = if up { b[i] - 32 } else { b[i] + 32 };
        }
    }
    String::from_utf8_lossy(&b).to_string()
}

/// Only `a`-`z` change.
pub fn upper(v: &Value) -> Value {
    match v {
        Value::Text(s) => value::text(&ascii_case(s, 97, 122, true)),
        _ => Value::Null,
    }
}

/// Only `A`-`Z` change.
pub fn lower(v: &Value) -> Value {
    match v {
        Value::Text(s) => value::text(&ascii_case(s, 65, 90, false)),
        _ => Value::Null,
    }
}

/// The byte offset of character `n` (from 0) of `b`, or its length.
fn char_at(b: &[u8], n: int) -> usize {
    let mut seen: int = -1;
    for i in 0..b.len() {
        if !continues(b[i]) {
            seen += 1;
            if seen == n {
                return i;
            }
        }
    }
    b.len()
}

/// `x` within `0..=most`, as a small number.
fn within(x: long, most: int) -> int {
    if x < 0 {
        0
    } else if x > most {
        most
    } else {
        x as int
    }
}

/// `len` characters from `start`, which counts from 1. Positions past the
/// text are cut to it first, so any INT works.
pub fn substr(v: &Value, start: &Value, len: &Value) -> Value {
    match v {
        Value::Text(s) => match start {
            Value::Int(from) => match len {
                Value::Int(count) => {
                    if *count <= 0 {
                        return value::text("");
                    }
                    let b = s.as_bytes();
                    let size = b.len() as int;
                    let lo = if *from < 1 { 0 } else { within(*from - 1, size) };
                    let first = char_at(b, lo);
                    let mut end = first;
                    let mut left: int = within(*count, size);
                    while end < b.len() && left > 0 {
                        end += 1;
                        while end < b.len() && continues(b[end]) {
                            end += 1;
                        }
                        left -= 1;
                    }
                    value::text(&crate::lexer::utf8(b, first, end))
                }
                _ => Value::Null,
            },
            _ => Value::Null,
        },
        _ => Value::Null,
    }
}

/// Only ASCII letters have another case.
fn fold(c: u8) -> int {
    if c >= 65 && c <= 90 {
        c as int + 32
    } else {
        c as int
    }
}

/// `%` is any run of characters, `_` exactly one, ASCII letters match in either case.
pub fn like(v: &Value, pattern: &Value) -> Value {
    match v {
        Value::Text(s) => match pattern {
            Value::Text(p) => value::truth(matches(s, p)),
            _ => Value::Null,
        },
        _ => Value::Null,
    }
}

/// Goes back only to the last `%`, so the work is at most text times pattern.
/// A character of the pattern is its bytes, which equal the text's bytes only
/// where the text has the same character; `_` takes one whole character, and
/// after a `%` the match is tried again from the next character.
fn matches(text: &str, pattern: &str) -> bool {
    let s = text.as_bytes();
    let p = pattern.as_bytes();
    let mut i: usize = 0;
    let mut j: usize = 0;
    let mut star: int = -1;
    let mut retry: usize = 0;
    while i < s.len() {
        if j < p.len() && p[j] == 37 {
            star = j as int;
            retry = i;
            j += 1;
        } else if j < p.len() && p[j] == 95 {
            i += 1;
            while i < s.len() && continues(s[i]) {
                i += 1;
            }
            j += 1;
        } else if j < p.len() && fold(p[j]) == fold(s[i]) {
            i += 1;
            j += 1;
        } else if star >= 0 {
            retry += 1;
            while retry < s.len() && continues(s[retry]) {
                retry += 1;
            }
            i = retry;
            j = star as usize + 1;
        } else {
            return false;
        }
    }
    while j < p.len() && p[j] == 37 {
        j += 1;
    }
    j == p.len()
}

/// An operator or function of one operand.
pub fn unary(op: Op, a: &Value) -> Result<Value, string> {
    match op {
        Op::Neg => negate(a),
        Op::Not => Ok(value::not(a)),
        Op::IsNull => Ok(value::truth(value::is_null(a))),
        Op::Length => Ok(length(a)),
        Op::Upper => Ok(upper(a)),
        Op::Lower => Ok(lower(a)),
        _ => abs(a),
    }
}

/// An operator or function of two operands.
pub fn binary(op: Op, a: &Value, b: &Value) -> Value {
    match op {
        Op::Like => like(a, b),
        Op::Nullif => {
            if value::is_true(&comparison(Op::Eq, a, b)) {
                Value::Null
            } else {
                a.clone()
            }
        }
        _ => comparison(op, a, b),
    }
}
