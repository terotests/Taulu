//! LENGTH, UPPER, LOWER, SUBSTR, ABS, LIKE and the arithmetic operators on values.
//! NULL in gives NULL out everywhere. Texts are UTF-8; a character is one code
//! point, and only the ASCII letters have another case.

use crate::ast::BinOp;
use crate::value::{position, Error, Value};
use std::rc::Rc;

/// `+ - * / %`; dividing by 0 gives NULL, a result outside the 64 bits `overflow`.
pub fn arithmetic(op: BinOp, a: &Value, b: &Value) -> Result<Value, Error> {
    let (Value::Int(a), Value::Int(b)) = (a, b) else { return Ok(Value::Null) };
    let result = match op {
        BinOp::Add => a.checked_add(*b),
        BinOp::Sub => a.checked_sub(*b),
        BinOp::Mul => a.checked_mul(*b),
        BinOp::Div if *b != 0 => a.checked_div(*b),
        // The smallest INT % -1 is 0.
        BinOp::Mod if *b != 0 => Some(a.wrapping_rem(*b)),
        _ => return Ok(Value::Null),
    };
    result.map(Value::Int).ok_or(Error::Overflow)
}

pub fn negate(a: &Value) -> Result<Value, Error> {
    match a {
        Value::Int(i) => i.checked_neg().map(Value::Int).ok_or(Error::Overflow),
        _ => Ok(Value::Null),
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
        Value::Text(t) => Value::Int(t.chars().count() as i64),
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
    let from = position(start.saturating_sub(1));
    let count = position(*len);
    if t.is_ascii() {
        let from = from.min(t.len());
        let to = from.saturating_add(count).min(t.len());
        return Value::text(&t[from..to]);
    }
    // The byte where the character numbered `n` from 0 starts, or the end.
    let byte = |n: usize| t.char_indices().nth(n).map_or(t.len(), |(b, _)| b);
    let begin = byte(from);
    let end = t[begin..].char_indices().nth(count).map_or(t.len(), |(b, _)| begin + b);
    Value::text(&t[begin..end])
}

pub fn abs(a: &Value) -> Result<Value, Error> {
    match a {
        Value::Int(i) => i.checked_abs().map(Value::Int).ok_or(Error::Overflow),
        _ => Ok(Value::Null),
    }
}

/// `text LIKE pattern`; None when either is NULL.
pub fn like(text: &Value, pattern: &Value) -> Option<bool> {
    match (text, pattern) {
        (Value::Text(t), Value::Text(p)) if t.is_ascii() && p.is_ascii() => {
            Some(matches(t.as_bytes(), p.as_bytes(), b'%', b'_', u8::eq_ignore_ascii_case))
        }
        (Value::Text(t), Value::Text(p)) => {
            let (t, p): (Vec<char>, Vec<char>) = (t.chars().collect(), p.chars().collect());
            Some(matches(&t, &p, '%', '_', char::eq_ignore_ascii_case))
        }
        _ => None,
    }
}

/// Matches characters (bytes of an ASCII text, or code points).
fn matches<C: Copy + PartialEq>(
    text: &[C],
    pattern: &[C],
    any: C,
    one: C,
    same: fn(&C, &C) -> bool,
) -> bool {
    let (mut t, mut p) = (0, 0);
    // Behind the last `%`, and where the text it is followed by was tried.
    let mut retry: Option<(usize, usize)> = None;
    while t < text.len() {
        if pattern.get(p) == Some(&any) {
            p += 1;
            retry = Some((p, t));
        } else if pattern.get(p).is_some_and(|c| *c == one || same(c, &text[t])) {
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
    pattern[p..].iter().all(|c| *c == any)
}

#[cfg(test)]
#[path = "../tests/functions_test.rs"]
mod tests;
