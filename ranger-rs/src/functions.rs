//! LENGTH, UPPER, LOWER, SUBSTR, ABS, LIKE and the arithmetic operators on values.
use ranger::prelude::*;

use crate::value;
use crate::value::{Op, Value};

/// `+ - * / %`. Division truncates toward zero and is NULL for a zero divisor.
pub fn arithmetic(op: Op, a: &Value, b: &Value) -> Value {
    match a {
        Value::Int(x) => match b {
            Value::Int(y) => integers(op, *x, *y),
            _ => Value::Null,
        },
        _ => Value::Null,
    }
}

fn integers(op: Op, x: int, y: int) -> Value {
    match op {
        Op::Add => Value::Int(x + y),
        Op::Sub => Value::Int(x - y),
        Op::Mul => Value::Int(x * y),
        Op::Div => {
            if y == 0 {
                Value::Null
            } else {
                Value::Int(x / y)
            }
        }
        _ => {
            if y == 0 {
                Value::Null
            } else {
                Value::Int(x % y)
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

pub fn negate(v: &Value) -> Value {
    match v {
        Value::Int(n) => Value::Int(-*n),
        _ => Value::Null,
    }
}

pub fn abs(v: &Value) -> Value {
    match v {
        Value::Int(n) => Value::Int(if *n < 0 { -*n } else { *n }),
        _ => Value::Null,
    }
}

pub fn length(v: &Value) -> Value {
    match v {
        Value::Text(s) => Value::Int(s.as_bytes().len() as int),
        _ => Value::Null,
    }
}

pub fn upper(v: &Value) -> Value {
    match v {
        Value::Text(s) => value::text(&s.to_uppercase()),
        _ => Value::Null,
    }
}

pub fn lower(v: &Value) -> Value {
    match v {
        Value::Text(s) => value::text(&s.to_lowercase()),
        _ => Value::Null,
    }
}

/// `len` characters from `start`, which counts from 1.
pub fn substr(v: &Value, start: &Value, len: &Value) -> Value {
    match v {
        Value::Text(s) => match start {
            Value::Int(from) => match len {
                Value::Int(count) => {
                    let size = s.as_bytes().len() as int;
                    let lo = if *from < 1 { 0 } else { *from - 1 };
                    if lo >= size || *count <= 0 {
                        return value::text("");
                    }
                    let hi = if *count > size - lo { size } else { lo + *count };
                    value::text(&s[lo as usize..hi as usize])
                }
                _ => Value::Null,
            },
            _ => Value::Null,
        },
        _ => Value::Null,
    }
}

fn fold(c: u8) -> int {
    if c >= 65 && c <= 90 {
        c as int + 32
    } else {
        c as int
    }
}

/// `%` is any run of characters, `_` exactly one, letters match in either case.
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
        } else if j < p.len() && (p[j] == 95 || fold(p[j]) == fold(s[i])) {
            i += 1;
            j += 1;
        } else if star >= 0 {
            retry += 1;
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
pub fn unary(op: Op, a: &Value) -> Value {
    match op {
        Op::Neg => negate(a),
        Op::Not => value::not(a),
        Op::IsNull => value::truth(value::is_null(a)),
        Op::Length => length(a),
        Op::Upper => upper(a),
        Op::Lower => lower(a),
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
