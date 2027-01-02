//! The script to tokens.

use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    /// A name or the name of a function, in lower case.
    Name(String),
    /// A keyword, in upper case.
    Key(&'static str),
    Int(i64),
    /// A run of digits past the largest INT; true when it is 9223372036854775808,
    /// which is the smallest INT after a unary `-`.
    Big(bool),
    Text(Rc<str>),
    Sym(&'static str),
    /// Something that is no token: a syntax error wherever it stands.
    Bad,
}

/// Sorted, for binary search.
const KEYWORDS: [&str; 83] = [
    "ACTION", "ALL", "AND", "AS", "ASC", "BEGIN", "BETWEEN", "BY", "CASCADE", "CASE", "CHECK",
    "COMMIT", "CREATE", "CROSS", "CURRENT", "CURRENT_USER", "DEFAULT", "DELETE", "DESC",
    "DISTINCT", "DROP", "ELSE", "END", "EXCEPT", "EXISTS", "FOLLOWING", "FOR", "FOREIGN",
    "FROM", "GROUP", "HAVING", "IN", "INDEX", "INNER", "INSERT", "INT", "INTERSECT", "INTO",
    "IS", "JOIN", "KEY", "LEFT", "LIKE", "LIMIT", "NO", "NOT", "NULL", "OFFSET", "ON", "OR",
    "ORDER", "OUTER", "OVER", "PARTITION", "POLICY", "PRECEDING", "PRIMARY", "RECURSIVE",
    "REFERENCES", "RESTRICT", "ROLE", "ROLLBACK", "ROW", "ROWS", "SELECT", "SET", "SYNC",
    "TABLE", "TEXT", "THEN", "TO", "UNBOUNDED", "UNION", "UNIQUE", "UPDATE", "USER", "USING",
    "VACUUM", "VALUES", "VIEW", "WHEN", "WHERE", "WITH",
];

fn keyword(word: &str) -> Option<&'static str> {
    KEYWORDS
        .binary_search_by(|k| k.bytes().cmp(word.bytes().map(|b| b.to_ascii_uppercase())))
        .ok()
        .map(|i| KEYWORDS[i])
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn tokenize(script: &str) -> Vec<Token> {
    located(script).0
}

/// The tokens with where each starts and ends in the script (in bytes).
pub fn located(script: &str) -> (Vec<Token>, Vec<(usize, usize)>) {
    let src = script.as_bytes();
    let mut out = Vec::new();
    let mut spans = Vec::new();
    let mut at = 0;
    while at < src.len() {
        let b = src[at];
        let start = at;
        if b.is_ascii_whitespace() {
            at += 1;
        } else if b == b'-' && src.get(at + 1) == Some(&b'-') {
            while at < src.len() && src[at] != b'\n' {
                at += 1;
            }
        } else if is_word(b) {
            while at < src.len() && is_word(src[at]) {
                at += 1;
            }
            let word = &script[start..at];
            out.push(if b.is_ascii_digit() {
                number(word)
            } else {
                match keyword(word) {
                    Some(k) => Token::Key(k),
                    None => Token::Name(word.to_ascii_lowercase()),
                }
            });
        } else if b == b'\'' {
            out.push(text(script, &mut at));
        } else {
            let pair = src.get(at..at + 2).unwrap_or(b"");
            let (symbol, len) = symbol(b, pair);
            out.push(symbol);
            at += len;
        }
        if out.len() > spans.len() {
            spans.push((start, at));
        }
    }
    (out, spans)
}

/// A word that starts with a digit: an integer literal when it is all digits
/// (leading zeros allowed), of any size.
fn number(word: &str) -> Token {
    if !word.bytes().all(|b| b.is_ascii_digit()) {
        return Token::Bad;
    }
    // Counted with one more than the largest INT, so that its magnitude fits.
    let mut n: u64 = 0;
    for d in word.bytes() {
        match n.checked_mul(10).and_then(|n| n.checked_add((d - b'0') as u64)) {
            Some(next) if next <= 1 << 63 => n = next,
            _ => return Token::Big(false),
        }
    }
    match i64::try_from(n) {
        Ok(i) => Token::Int(i),
        Err(_) => Token::Big(true),
    }
}

/// A text literal that starts at `at`; moves `at` behind it.
fn text(script: &str, at: &mut usize) -> Token {
    let src = script.as_bytes();
    let mut value = String::new();
    let mut from = *at + 1;
    loop {
        match src[from..].iter().position(|&b| b == b'\'') {
            None => {
                *at = src.len();
                return Token::Bad;
            }
            Some(n) => {
                value.push_str(&script[from..from + n]);
                from += n + 1;
                if src.get(from) != Some(&b'\'') {
                    *at = from;
                    return Token::Text(Rc::from(value));
                }
                value.push('\'');
                from += 1;
            }
        }
    }
}

fn symbol(b: u8, pair: &[u8]) -> (Token, usize) {
    let two = match pair {
        b"<>" | b"!=" => "<>",
        b"<=" => "<=",
        b">=" => ">=",
        b"||" => "||",
        _ => "",
    };
    if !two.is_empty() {
        return (Token::Sym(two), 2);
    }
    let one = match b {
        b'(' => "(",
        b')' => ")",
        b',' => ",",
        b';' => ";",
        b'.' => ".",
        b'*' => "*",
        b'/' => "/",
        b'%' => "%",
        b'+' => "+",
        b'-' => "-",
        b'=' => "=",
        b'<' => "<",
        b'>' => ">",
        b'?' => "?",
        _ => return (Token::Bad, 1),
    };
    (Token::Sym(one), 1)
}

#[cfg(test)]
#[path = "../tests/lexer_test.rs"]
mod tests;
