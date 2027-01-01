//! LENGTH, UPPER, LOWER, SUBSTR, ABS, LIKE and the arithmetic operators on values.
//! NULL in gives NULL out everywhere.

use crate::ast::BinOp;
use crate::value::Value;
use std::rc::Rc;

/// `+ - * / %`; dividing by 0 gives NULL.
pub fn arithmetic(op: BinOp, a: &Value, b: &Value) -> Value {
    let (Value::Int(a), Value::Int(b)) = (a, b) else { return Value::Null };
    let result = match op {
        BinOp::Add => a.wrapping_add(*b),
        BinOp::Sub => a.wrapping_sub(*b),
        BinOp::Mul => a.wrapping_mul(*b),
        BinOp::Div if *b != 0 => a.wrapping_div(*b),
        BinOp::Mod if *b != 0 => a.wrapping_rem(*b),
        _ => return Value::Null,
    };
    Value::Int(result)
}

pub fn negate(a: &Value) -> Value {
    match a {
        Value::Int(i) => Value::Int(i.wrapping_neg()),
        _ => Value::Null,
    }
}

/// `a || b`; an INT joins in decimal.
pub fn concat(a: &Value, b: &Value) -> Value {
    match (a, b) {
        (Value::Null, _) | (_, Value::Null) => Value::Null,
        (Value::Text(a), Value::Text(b)) => {
            let mut text = String::with_capacity(a.len() + b.len());
            text.push_str(a);
            text.push_str(b);
            Value::Text(Rc::from(text))
        }
        _ => Value::Text(Rc::from(format!("{}{}", a, b))),
    }
}

pub fn length(a: &Value) -> Value {
    match a {
        Value::Text(t) => Value::Int(t.len() as i64),
        _ => Value::Null,
    }
}

pub fn upper(a: &Value) -> Value {
    match a {
        Value::Text(t) => Value::Text(Rc::from(t.to_ascii_uppercase())),
        _ => Value::Null,
    }
}

pub fn lower(a: &Value) -> Value {
    match a {
        Value::Text(t) => Value::Text(Rc::from(t.to_ascii_lowercase())),
        _ => Value::Null,
    }
}

/// At most `len` characters from the one numbered `start`, counting from 1.
pub fn substr(a: &Value, start: &Value, len: &Value) -> Value {
    let (Value::Text(t), Value::Int(start), Value::Int(len)) = (a, start, len) else {
        return Value::Null;
    };
    let from = (*start - 1).clamp(0, t.len() as i64);
    let to = from.saturating_add((*len).max(0)).min(t.len() as i64);
    Value::text(t.get(from as usize..to as usize).unwrap_or(""))
}

pub fn abs(a: &Value) -> Value {
    match a {
        Value::Int(i) => Value::Int(i.wrapping_abs()),
        _ => Value::Null,
    }
}

/// `text LIKE pattern`; None when either is NULL.
pub fn like(text: &Value, pattern: &Value) -> Option<bool> {
    match (text, pattern) {
        (Value::Text(t), Value::Text(p)) => Some(matches(t.as_bytes(), p.as_bytes())),
        _ => None,
    }
}

fn matches(text: &[u8], pattern: &[u8]) -> bool {
    let (mut t, mut p) = (0, 0);
    // Behind the last `%`, and where the text it is followed by was tried.
    let mut retry: Option<(usize, usize)> = None;
    while t < text.len() {
        if pattern.get(p) == Some(&b'%') {
            p += 1;
            retry = Some((p, t));
        } else if pattern.get(p).is_some_and(|c| *c == b'_' || c.eq_ignore_ascii_case(&text[t])) {
            p += 1;
            t += 1;
        } else if let Some((after, from)) = retry {
            p = after;
            t = from + 1;
            retry = Some((after, t));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|c| *c == b'%')
}

#[cfg(test)]
#[path = "../tests/functions_test.rs"]
mod tests;
