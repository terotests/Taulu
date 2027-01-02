//! The script to tokens.
use ranger::prelude::*;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tok {
    Name,
    Keyword,
    Function,
    Int,
    Text,
    Symbol,
    /// A character or an unfinished text that no statement can contain.
    Bad,
    End,
}

/// Words and names are in lower case; `num` is the value of an integer.
/// An integer past the INT range has the text `BIG`, except 2^63, which is
/// `MIN` with the smallest INT as its value (it fits only after a `-`).
/// `at` and `end` are the byte offsets of the token in the script.
pub struct Token {
    pub kind: Tok,
    pub text: string,
    pub num: long,
    pub at: int,
    pub end: int,
}

const KEYWORDS: &str = "create table int text primary key not null unique default drop insert into values select update set where delete from begin commit rollback distinct group by having union all except intersect order asc desc limit offset as cross join inner on left outer is in between and like or case when then else end exists with recursive view over partition rows unbounded preceding current row following index role user policy for to using sync vacuum current_user check references foreign cascade restrict action no";

const FUNCTIONS: &str = "length upper lower substr abs coalesce nullif count sum avg min max row_number rank dense_rank ntile lag lead first_value last_value";

/// 1 for keywords, 2 for functions.
fn word_table() -> HashMap<String, int> {
    let mut words: HashMap<String, int> = HashMap::new();
    for w in KEYWORDS.split(' ') {
        words.insert(w.to_string(), 1);
    }
    for w in FUNCTIONS.split(' ') {
        words.insert(w.to_string(), 2);
    }
    words
}

/// -2^63, computed: a target may read a literal past 2^53 as a double.
fn smallest_int() -> long {
    let a: long = 2147483647;
    let b: long = 4294967298;
    0 - a * b - 2
}

fn is_digit(c: int) -> bool {
    c >= 48 && c <= 57
}

fn is_letter(c: int) -> bool {
    (c >= 97 && c <= 122) || (c >= 65 && c <= 90) || c == 95
}

pub const BIG: &str = "big";
pub const MIN: &str = "min";

fn token(kind: Tok, text: string, num: long, at: usize, end: usize) -> Token {
    Token { kind: kind, text: text, num: num, at: at as int, end: end as int }
}

/// The UTF-8 text of the bytes `from..to`, which start and end at characters.
pub fn utf8(b: &[u8], from: usize, to: usize) -> string {
    String::from_utf8_lossy(&b[from..to]).to_string()
}

/// The tokens of the script; the last one is `End`.
pub fn tokenize(src: &str) -> Vec<Token> {
    let words = word_table();
    let b = src.as_bytes();
    let n = b.len();
    let mut out: Vec<Token> = Vec::new();
    let mut i: usize = 0;
    while i < n {
        let start = i;
        let c = b[i] as int;
        let d: int = if i + 1 < n { b[i + 1] as int } else { 0 };
        if c == 32 || (c >= 9 && c <= 13) {
            i += 1;
        } else if c == 45 && d == 45 {
            while i < n && b[i] as int != 10 {
                i += 1;
            }
        } else if is_letter(c) {
            let mut s = String::new();
            while i < n && (is_letter(b[i] as int) || is_digit(b[i] as int)) {
                let u = b[i];
                if u >= 65 && u <= 90 {
                    s.push((u + 32) as char);
                } else {
                    s.push(u as char);
                }
                i += 1;
            }
            let class: int = match words.get(&s) {
                Some(k) => *k,
                None => 0,
            };
            let kind = if class == 1 {
                Tok::Keyword
            } else if class == 2 {
                Tok::Function
            } else {
                Tok::Name
            };
            out.push(token(kind, s, 0, start, i));
        } else if is_digit(c) {
            // counted down from 0, so that 2^63 still fits as the smallest INT;
            // below 10^15 in size a digit more cannot leave the range
            let mut down: long = 0;
            let mut big = false;
            while i < n && is_digit(b[i] as int) {
                let d: long = (b[i] as int - 48) as long;
                if big || (down < -1000000000000000 && down < (smallest_int() + d) / 10) {
                    big = true;
                } else {
                    down = down * 10 - d;
                }
                i += 1;
            }
            let mut mark = String::new();
            let mut num: long = 0;
            if big {
                mark = BIG.to_string();
            } else if down < -1000000000000000 && down == smallest_int() {
                mark = MIN.to_string();
                num = down;
            } else {
                num = 0 - down;
            }
            out.push(token(Tok::Int, mark, num, start, i));
        } else if c == 39 {
            // the text is cut at quotes, which are never inside a character
            let mut s = String::new();
            let mut closed = false;
            i += 1;
            let mut piece = i;
            while i < n && !closed {
                if b[i] as int != 39 {
                    i += 1;
                } else if i + 1 < n && b[i + 1] as int == 39 {
                    s.push_str(&utf8(b, piece, i + 1));
                    i += 2;
                    piece = i;
                } else {
                    s.push_str(&utf8(b, piece, i));
                    closed = true;
                    i += 1;
                }
            }
            if !closed {
                s.push_str(&utf8(b, piece, n));
            }
            out.push(token(if closed { Tok::Text } else { Tok::Bad }, s, 0, start, i));
        } else {
            let two = (c == 124 && d == 124) || (c == 33 && d == 61) || (c == 60 && (d == 61 || d == 62)) || (c == 62 && d == 61);
            let mut s = String::new();
            s.push(b[i] as char);
            if two {
                s.push(b[i + 1] as char);
                i += 1;
            }
            i += 1;
            let known = two || "();,.*/%+-=<>?".contains(s.as_str());
            out.push(token(if known { Tok::Symbol } else { Tok::Bad }, s, 0, start, i));
        }
    }
    out.push(token(Tok::End, String::new(), 0, n, n));
    out
}
