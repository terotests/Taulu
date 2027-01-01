#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tok {
    /// Keyword, lower case.
    Kw(&'static str),
    /// Name, lower case.
    Name(String),
    Int(i64),
    Str(String),
    Sym(&'static str),
    Semi,
    /// Anything that is no token of the language.
    Bad,
}

const KEYWORDS: &[&str] = &[
    "create", "table", "primary", "key", "not", "null", "unique", "default", "drop", "insert",
    "into", "values", "select", "update", "set", "where", "delete", "from", "begin", "commit",
    "rollback", "distinct", "group", "by", "having", "union", "all", "except", "intersect",
    "order", "asc", "desc", "limit", "offset", "as", "cross", "join", "inner", "on", "left",
    "outer", "and", "or", "is", "in", "between", "like", "case", "when", "then", "else", "end",
    "exists", "int", "text", "with", "recursive", "view", "over", "partition", "rows",
    "unbounded", "preceding", "following", "current", "row",
];

const SYMBOLS: &[&str] = &[
    "||", "<>", "!=", "<=", ">=", "(", ")", ",", ".", "*", "/", "%", "+", "-", "=", "<", ">",
];

pub fn lex(src: &[u8]) -> Vec<Tok> {
    let mut toks = Vec::new();
    let mut i = 0;
    while i < src.len() {
        let c = src[i];
        if c.is_ascii_whitespace() || c == 0x0b {
            i += 1;
        } else if src[i..].starts_with(b"--") {
            while i < src.len() && src[i] != b'\n' {
                i += 1;
            }
        } else if c == b';' {
            toks.push(Tok::Semi);
            i += 1;
        } else if c.is_ascii_digit() {
            let start = i;
            while i < src.len() && src[i].is_ascii_digit() {
                i += 1;
            }
            let digits = std::str::from_utf8(&src[start..i]).unwrap_or("");
            toks.push(digits.parse().map_or(Tok::Bad, Tok::Int));
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < src.len() && (src[i].is_ascii_alphanumeric() || src[i] == b'_') {
                i += 1;
            }
            let word = String::from_utf8_lossy(&src[start..i]).to_ascii_lowercase();
            toks.push(match KEYWORDS.iter().find(|k| **k == word) {
                Some(k) => Tok::Kw(k),
                None => Tok::Name(word),
            });
        } else if c == b'\'' {
            i += 1;
            let mut text = Vec::new();
            let mut closed = false;
            while i < src.len() {
                if src[i] == b'\'' {
                    if src.get(i + 1) == Some(&b'\'') {
                        i += 1;
                    } else {
                        i += 1;
                        closed = true;
                        break;
                    }
                }
                text.push(src[i]);
                i += 1;
            }
            toks.push(if closed {
                Tok::Str(String::from_utf8_lossy(&text).into_owned())
            } else {
                Tok::Bad
            });
        } else if let Some(s) = SYMBOLS.iter().find(|s| src[i..].starts_with(s.as_bytes())) {
            toks.push(Tok::Sym(s));
            i += s.len();
        } else {
            toks.push(Tok::Bad);
            i += 1;
        }
    }
    toks
}
