// taulu: an in-memory SQL engine in strict Ranger Rust.
// Lexer -> parser (Ex, Query, Stmt) -> binder (BE, BQuery: names resolved,
// types and arity checked) -> executor.
use ranger::prelude::*;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

// ---------------------------------------------------------------- values

#[derive(Clone)]
enum Val {
    Null,
    Int(i64),
    Text(String),
}

struct Row {
    v: Vec<Val>,
}

fn cmp_val(a: &Val, b: &Val) -> Ordering {
    match a {
        Val::Null => match b {
            Val::Null => Ordering::Equal,
            _ => Ordering::Less,
        },
        Val::Int(x) => match b {
            Val::Int(y) => x.cmp(y),
            Val::Null => Ordering::Greater,
            _ => Ordering::Less,
        },
        Val::Text(x) => match b {
            Val::Text(y) => x.cmp(y),
            _ => Ordering::Greater,
        },
    }
}

fn is_null(v: &Val) -> bool {
    match v {
        Val::Null => true,
        _ => false,
    }
}

fn show(v: &Val) -> String {
    match v {
        Val::Null => String::from("NULL"),
        Val::Int(i) => i.to_string(),
        Val::Text(s) => s.clone(),
    }
}

// An unambiguous text form, for hashing one value or several in a row.
fn key_of(v: &Val) -> String {
    match v {
        Val::Null => String::from("n"),
        Val::Int(i) => format!("i{}", i),
        Val::Text(s) => format!("t{}:{}", s.len(), s),
    }
}

fn row_key(r: &Row) -> String {
    let mut k = String::new();
    for v in r.v.iter() {
        k.push_str(&key_of(v));
    }
    k
}

// 0 false, 1 true, 2 unknown
fn truth(v: &Val) -> i64 {
    match v {
        Val::Int(i) => {
            if *i == 0 {
                0
            } else {
                1
            }
        }
        _ => 2,
    }
}

fn from_truth(t: i64) -> Val {
    if t == 2 {
        Val::Null
    } else {
        Val::Int(t)
    }
}

fn negate(t: i64) -> i64 {
    if t == 2 {
        2
    } else {
        1 - t
    }
}

// ---------------------------------------------------------------- lexer

const T_EOF: i64 = 0;
const T_NAME: i64 = 1;
const T_KW: i64 = 2;
const T_INT: i64 = 3;
const T_STR: i64 = 4;
const T_SYM: i64 = 5;
const T_BAD: i64 = 6;

struct Tok {
    k: i64,
    s: String,
    n: i64,
}

fn is_digit(c: i64) -> bool {
    c >= 48 && c <= 57
}

fn is_alpha(c: i64) -> bool {
    (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c == 95
}

fn keywords() -> HashMap<String, bool> {
    let all = "create table primary key not null unique default drop insert into values select update set where delete from begin commit rollback distinct as join cross inner left outer on group by having union all except intersect order asc desc limit offset case when then else end and or in is between like exists int text with recursive view over partition rows unbounded preceding following current row";
    let mut m: HashMap<String, bool> = HashMap::new();
    for w in all.split(' ') {
        m.insert(w.to_string(), true);
    }
    m
}

fn piece(b: &Vec<u8>, from: usize, to: usize) -> String {
    String::from_utf8_lossy(&b[from..to]).to_string()
}

fn lex(src: &str) -> Vec<Tok> {
    let kws = keywords();
    let b: Vec<u8> = src.as_bytes().to_vec();
    let n: usize = b.len();
    let mut out: Vec<Tok> = Vec::new();
    let mut i: usize = 0;
    while i < n {
        let c = b[i] as i64;
        let d: i64 = if i + 1 < n { b[i + 1] as i64 } else { 0 };
        if c == 32 || (c >= 9 && c <= 13) {
            i += 1;
        } else if c == 45 && d == 45 {
            while i < n && b[i] as i64 != 10 {
                i += 1;
            }
        } else if is_digit(c) {
            let mut v: i64 = 0;
            while i < n && is_digit(b[i] as i64) {
                v = v * 10 + (b[i] as i64 - 48);
                i += 1;
            }
            out.push(Tok { k: T_INT, s: String::new(), n: v });
        } else if is_alpha(c) {
            let start = i;
            while i < n && (is_alpha(b[i] as i64) || is_digit(b[i] as i64)) {
                i += 1;
            }
            let w = piece(&b, start, i).to_ascii_lowercase();
            // a name cannot hit an inherited property: keywords are looked up
            // in a map whose hits must be one of the words put in
            let kind = if kws.contains_key(&w) { T_KW } else { T_NAME };
            out.push(Tok { k: kind, s: w, n: 0 });
        } else if c == 39 {
            let mut text = String::new();
            let mut closed = false;
            i += 1;
            let mut start = i;
            while i < n && !closed {
                if b[i] as i64 == 39 {
                    text.push_str(&piece(&b, start, i));
                    if i + 1 < n && b[i + 1] as i64 == 39 {
                        text.push_str("'");
                        i += 2;
                        start = i;
                    } else {
                        i += 1;
                        closed = true;
                    }
                } else {
                    i += 1;
                }
            }
            out.push(Tok { k: if closed { T_STR } else { T_BAD }, s: text, n: 0 });
        } else {
            let mut s = piece(&b, i, i + 1);
            let mut kind = T_SYM;
            if (c == 60 && (d == 61 || d == 62)) || (c == 62 && d == 61) || (c == 33 && d == 61) || (c == 124 && d == 124) {
                s = piece(&b, i, i + 2);
                i += 2;
                if s == "!=" {
                    s = String::from("<>");
                }
            } else {
                i += 1;
                if !"(),;.*/%+-=<>".contains(s.as_str()) {
                    kind = T_BAD;
                }
            }
            out.push(Tok { k: kind, s: s, n: 0 });
        }
    }
    out.push(Tok { k: T_EOF, s: String::new(), n: 0 });
    out
}

// ---------------------------------------------------------------- syntax tree

const OP_ADD: i64 = 0;
const OP_SUB: i64 = 1;
const OP_MUL: i64 = 2;
const OP_DIV: i64 = 3;
const OP_MOD: i64 = 4;
const OP_EQ: i64 = 10;
const OP_NE: i64 = 11;
const OP_LT: i64 = 12;
const OP_LE: i64 = 13;
const OP_GT: i64 = 14;
const OP_GE: i64 = 15;
const OP_AND: i64 = 20;
const OP_OR: i64 = 21;
const OP_CAT: i64 = 22;

enum Ex {
    Lit(Val),
    Col(String, String),
    Neg(Box<Ex>),
    Not(Box<Ex>),
    Bin(i64, Box<Ex>, Box<Ex>),
    IsNull(Box<Ex>, bool),
    InList(Box<Ex>, Vec<Ex>, bool),
    InQ(Box<Ex>, Box<Query>, bool),
    Between(Box<Ex>, Box<Ex>, Box<Ex>, bool),
    Like(Box<Ex>, Box<Ex>, bool),
    // operand (0 or 1), whens, thens, else (0 or 1)
    Case(Vec<Ex>, Vec<Ex>, Vec<Ex>, Vec<Ex>),
    Exists(Box<Query>),
    Sub(Box<Query>),
    Call(String, Vec<Ex>),
    // name, arguments, DISTINCT, *
    Agg(String, Vec<Ex>, bool, bool),
    Win(Box<WinEx>),
}

// name(args) OVER (PARTITION BY part ORDER BY order ROWS BETWEEN lo AND hi)
struct WinEx {
    name: String,
    args: Vec<Ex>,
    star: bool,
    part: Vec<Ex>,
    order: Vec<OrdKey>,
    lo: Bound,
    hi: Bound,
}

// One end of a window frame.
const B_START: i64 = 0; // of the partition
const B_ROW: i64 = 1; // n rows after the current one
const B_PEER: i64 = 2; // the last peer of the current row
const B_END: i64 = 3; // of the partition

#[derive(Clone, Copy)]
struct Bound {
    k: i64,
    n: i64,
}

struct Query {
    withs: Vec<With>,
    cores: Vec<Core>,
    ops: Vec<i64>,
    order: Vec<OrdKey>,
    limit: i64,
    offset: i64,
}

// One name of a WITH list. rec: RECURSIVE stands before the list.
struct With {
    name: String,
    cols: Vec<String>,
    q: Query,
    rec: bool,
}

const SET_UNION: i64 = 0;
const SET_UNION_ALL: i64 = 1;
const SET_EXCEPT: i64 = 2;
const SET_INTERSECT: i64 = 3;

struct Core {
    distinct: bool,
    items: Vec<Item>,
    srcs: Vec<Src>,
    cond: Vec<Ex>,
    group: Vec<Ex>,
    having: Vec<Ex>,
}

// star: 0 expression, 1 `*`, 2 `name.*` (the name is in alias)
struct Item {
    star: i64,
    e: Ex,
    alias: String,
}

const J_CROSS: i64 = 0;
const J_INNER: i64 = 1;
const J_LEFT: i64 = 2;

struct Src {
    join: i64,
    table: String,
    alias: String,
    sub: Vec<Query>,
    on: Vec<Ex>,
}

struct OrdKey {
    e: Ex,
    desc: bool,
}

#[derive(Clone)]
struct ColDef {
    name: String,
    t: i64,
    pk: bool,
    notnull: bool,
    uniq: bool,
    def: Val,
}

enum Stmt {
    Begin,
    Commit,
    Rollback,
    Create(String, Vec<ColDef>),
    DropT(String),
    CreateView(String, Vec<String>, Rc<Query>),
    DropView(String),
    InsertV(String, Vec<String>, Vec<Vec<Ex>>),
    InsertQ(String, Vec<String>, Box<Query>),
    Update(String, Vec<String>, Vec<Ex>, Vec<Ex>),
    Delete(String, Vec<Ex>),
    Select(Box<Query>),
}

fn has_agg_all(l: &Vec<Ex>, or_win: bool) -> bool {
    for e in l.iter() {
        if has_agg(e, or_win) {
            return true;
        }
    }
    false
}

// Does the expression hold an aggregate (or_win: or a window function) of its
// own query?
fn has_agg(e: &Ex, or_win: bool) -> bool {
    match e {
        Ex::Lit(_) => false,
        Ex::Col(_, _) => false,
        Ex::Neg(a) => has_agg(a, or_win),
        Ex::Not(a) => has_agg(a, or_win),
        Ex::Bin(_, a, b) => has_agg(a, or_win) || has_agg(b, or_win),
        Ex::IsNull(a, _) => has_agg(a, or_win),
        Ex::InList(a, l, _) => has_agg(a, or_win) || has_agg_all(l, or_win),
        Ex::InQ(a, _, _) => has_agg(a, or_win),
        Ex::Between(a, b, c, _) => has_agg(a, or_win) || has_agg(b, or_win) || has_agg(c, or_win),
        Ex::Like(a, b, _) => has_agg(a, or_win) || has_agg(b, or_win),
        Ex::Case(a, b, c, d) => has_agg_all(a, or_win) || has_agg_all(b, or_win) || has_agg_all(c, or_win) || has_agg_all(d, or_win),
        Ex::Exists(_) => false,
        Ex::Sub(_) => false,
        Ex::Call(_, l) => has_agg_all(l, or_win),
        Ex::Agg(_, _, _, _) => true,
        Ex::Win(w) => {
            if or_win || has_agg_all(&w.args, or_win) || has_agg_all(&w.part, or_win) {
                return true;
            }
            for o in w.order.iter() {
                if has_agg(&o.e, or_win) {
                    return true;
                }
            }
            false
        }
    }
}

// ---------------------------------------------------------------- parser

struct Parser {
    toks: Vec<Tok>,
    i: usize,
}

fn syntax() -> String {
    String::from("syntax")
}

fn bx(e: Ex) -> Box<Ex> {
    Box::new(e)
}

// The value of a non-negative integer literal; -1 for anything else.
fn int_literal(e: &Ex) -> i64 {
    match e {
        Ex::Lit(v) => match v {
            Val::Int(n) => *n,
            _ => -1,
        },
        _ => -1,
    }
}

impl Parser {
    fn is(&self, k: i64, s: &str) -> bool {
        self.toks[self.i].k == k && self.toks[self.i].s == s
    }

    fn is_kw(&self, s: &str) -> bool {
        self.is(T_KW, s)
    }

    fn kw(&mut self, s: &str) -> bool {
        if self.is(T_KW, s) {
            self.i += 1;
            return true;
        }
        false
    }

    fn sym(&mut self, s: &str) -> bool {
        if self.is(T_SYM, s) {
            self.i += 1;
            return true;
        }
        false
    }

    fn need_kw(&mut self, s: &str) -> Result<bool, String> {
        if self.kw(s) {
            return Ok(true);
        }
        Err(syntax())
    }

    fn need_sym(&mut self, s: &str) -> Result<bool, String> {
        if self.sym(s) {
            return Ok(true);
        }
        Err(syntax())
    }

    fn is_name(&self) -> bool {
        self.toks[self.i].k == T_NAME
    }

    fn name(&mut self) -> Result<String, String> {
        if !self.is_name() {
            return Err(syntax());
        }
        let s = self.toks[self.i].s.clone();
        self.i += 1;
        Ok(s)
    }

    fn number(&mut self) -> Result<i64, String> {
        if self.toks[self.i].k != T_INT {
            return Err(syntax());
        }
        let n = self.toks[self.i].n;
        self.i += 1;
        Ok(n)
    }

    fn skip_statement(&mut self) {
        while self.toks[self.i].k != T_EOF && !self.is(T_SYM, ";") {
            self.i += 1;
        }
        if self.toks[self.i].k != T_EOF {
            self.i += 1;
        }
    }

    // ---- statements

    fn statement(&mut self) -> Result<Stmt, String> {
        let s = self.stmt_body()?;
        if !self.is(T_SYM, ";") {
            return Err(syntax());
        }
        Ok(s)
    }

    fn stmt_body(&mut self) -> Result<Stmt, String> {
        if self.at_query() {
            let q = self.query()?;
            return Ok(Stmt::Select(Box::new(q)));
        }
        if self.kw("begin") {
            return Ok(Stmt::Begin);
        }
        if self.kw("commit") {
            return Ok(Stmt::Commit);
        }
        if self.kw("rollback") {
            return Ok(Stmt::Rollback);
        }
        if self.kw("create") {
            return self.create();
        }
        if self.kw("drop") {
            let is_view = self.kw("view");
            if !is_view {
                self.need_kw("table")?;
            }
            let t = self.name()?;
            if is_view {
                return Ok(Stmt::DropView(t));
            }
            return Ok(Stmt::DropT(t));
        }
        if self.kw("insert") {
            return self.insert();
        }
        if self.kw("update") {
            let t = self.name()?;
            self.need_kw("set")?;
            let mut cols: Vec<String> = Vec::new();
            let mut exprs: Vec<Ex> = Vec::new();
            loop {
                let c = self.name()?;
                self.need_sym("=")?;
                let e = self.expr()?;
                cols.push(c);
                exprs.push(e);
                if !self.sym(",") {
                    break;
                }
            }
            let w = self.opt_cond("where")?;
            return Ok(Stmt::Update(t, cols, exprs, w));
        }
        if self.kw("delete") {
            self.need_kw("from")?;
            let t = self.name()?;
            let w = self.opt_cond("where")?;
            return Ok(Stmt::Delete(t, w));
        }
        Err(syntax())
    }

    fn opt_cond(&mut self, word: &str) -> Result<Vec<Ex>, String> {
        let mut out: Vec<Ex> = Vec::new();
        if self.kw(word) {
            let e = self.expr()?;
            out.push(e);
        }
        Ok(out)
    }

    fn create(&mut self) -> Result<Stmt, String> {
        if self.kw("view") {
            let v = self.name()?;
            let cols = self.opt_names()?;
            self.need_kw("as")?;
            let q = self.query()?;
            return Ok(Stmt::CreateView(v, cols, Rc::new(q)));
        }
        self.need_kw("table")?;
        let t = self.name()?;
        self.need_sym("(")?;
        let mut cols: Vec<ColDef> = Vec::new();
        let mut pks: i64 = 0;
        loop {
            let c = self.coldef()?;
            if c.pk {
                pks += 1;
            }
            cols.push(c);
            if !self.sym(",") {
                break;
            }
        }
        self.need_sym(")")?;
        if pks > 1 {
            return Err(syntax());
        }
        Ok(Stmt::Create(t, cols))
    }

    fn coldef(&mut self) -> Result<ColDef, String> {
        let name = self.name()?;
        let mut t: i64 = TY_INT;
        if self.kw("text") {
            t = TY_TEXT;
        } else {
            self.need_kw("int")?;
        }
        let mut pk = false;
        let mut notnull = false;
        let mut uniq = false;
        let mut def = Val::Null;
        // a DEFAULT of the wrong type is reported when the statement runs
        let mut go = true;
        let mut bad = false;
        while go {
            if self.kw("primary") {
                self.need_kw("key")?;
                pk = true;
                notnull = true;
                uniq = true;
            } else if self.kw("not") {
                self.need_kw("null")?;
                notnull = true;
            } else if self.kw("unique") {
                uniq = true;
            } else if self.kw("default") {
                let minus = self.sym("-");
                let k = self.toks[self.i].k;
                if k == T_INT {
                    let n = self.toks[self.i].n;
                    def = Val::Int(if minus { 0 - n } else { n });
                    bad = t != TY_INT;
                } else if k == T_STR {
                    def = Val::Text(self.toks[self.i].s.clone());
                    bad = minus || t != TY_TEXT;
                } else if self.is_kw("null") {
                    def = Val::Null;
                    bad = false;
                } else {
                    return Err(syntax());
                }
                self.i += 1;
            } else {
                go = false;
            }
        }
        if bad {
            t = TY_BAD;
        }
        Ok(ColDef { name: name, t: t, pk: pk, notnull: notnull, uniq: uniq, def: def })
    }

    // [(name, ...)]
    fn opt_names(&mut self) -> Result<Vec<String>, String> {
        let mut out: Vec<String> = Vec::new();
        if self.sym("(") {
            loop {
                let c = self.name()?;
                out.push(c);
                if !self.sym(",") {
                    break;
                }
            }
            self.need_sym(")")?;
        }
        Ok(out)
    }

    fn insert(&mut self) -> Result<Stmt, String> {
        self.need_kw("into")?;
        let t = self.name()?;
        let cols = self.opt_names()?;
        if self.at_query() {
            let q = self.query()?;
            return Ok(Stmt::InsertQ(t, cols, Box::new(q)));
        }
        self.need_kw("values")?;
        let mut rows: Vec<Vec<Ex>> = Vec::new();
        loop {
            self.need_sym("(")?;
            let r = self.expr_list()?;
            self.need_sym(")")?;
            rows.push(r);
            if !self.sym(",") {
                break;
            }
        }
        Ok(Stmt::InsertV(t, cols, rows))
    }

    fn expr_list(&mut self) -> Result<Vec<Ex>, String> {
        let mut out: Vec<Ex> = Vec::new();
        loop {
            let e = self.expr()?;
            out.push(e);
            if !self.sym(",") {
                break;
            }
        }
        Ok(out)
    }

    // ---- queries

    fn at_query(&self) -> bool {
        self.is_kw("select") || self.is_kw("with")
    }

    fn with_list(&mut self) -> Result<Vec<With>, String> {
        let mut out: Vec<With> = Vec::new();
        if self.kw("with") {
            let rec = self.kw("recursive");
            loop {
                let name = self.name()?;
                let cols = self.opt_names()?;
                self.need_kw("as")?;
                self.need_sym("(")?;
                let q = self.query()?;
                self.need_sym(")")?;
                out.push(With { name: name, cols: cols, q: q, rec: rec });
                if !self.sym(",") {
                    break;
                }
            }
        }
        Ok(out)
    }

    fn query(&mut self) -> Result<Query, String> {
        let withs = self.with_list()?;
        let mut cores: Vec<Core> = Vec::new();
        let mut ops: Vec<i64> = Vec::new();
        loop {
            let c = self.core()?;
            cores.push(c);
            if self.kw("union") {
                if self.kw("all") {
                    ops.push(SET_UNION_ALL);
                } else {
                    ops.push(SET_UNION);
                }
            } else if self.kw("except") {
                ops.push(SET_EXCEPT);
            } else if self.kw("intersect") {
                ops.push(SET_INTERSECT);
            } else {
                break;
            }
        }
        let mut order: Vec<OrdKey> = Vec::new();
        if self.kw("order") {
            self.need_kw("by")?;
            order = self.order_list()?;
        }
        let mut limit: i64 = -1;
        let mut offset: i64 = 0;
        if self.kw("limit") {
            limit = self.number()?;
            if self.kw("offset") {
                offset = self.number()?;
            }
        }
        Ok(Query { withs: withs, cores: cores, ops: ops, order: order, limit: limit, offset: offset })
    }

    fn order_list(&mut self) -> Result<Vec<OrdKey>, String> {
        let mut out: Vec<OrdKey> = Vec::new();
        loop {
            let e = self.expr()?;
            let mut desc = false;
            if self.kw("desc") {
                desc = true;
            } else {
                self.kw("asc");
            }
            out.push(OrdKey { e: e, desc: desc });
            if !self.sym(",") {
                break;
            }
        }
        Ok(out)
    }

    fn core(&mut self) -> Result<Core, String> {
        self.need_kw("select")?;
        let distinct = self.kw("distinct");
        let mut items: Vec<Item> = Vec::new();
        loop {
            let it = self.item()?;
            items.push(it);
            if !self.sym(",") {
                break;
            }
        }
        let mut srcs: Vec<Src> = Vec::new();
        if self.kw("from") {
            let first = self.source(J_CROSS)?;
            srcs.push(first);
            loop {
                let mut join: i64 = J_CROSS;
                if self.sym(",") {
                    join = J_CROSS;
                } else if self.kw("cross") {
                    self.need_kw("join")?;
                } else if self.kw("inner") {
                    self.need_kw("join")?;
                    join = J_INNER;
                } else if self.kw("join") {
                    join = J_INNER;
                } else if self.kw("left") {
                    self.kw("outer");
                    self.need_kw("join")?;
                    join = J_LEFT;
                } else {
                    break;
                }
                let s = self.source(join)?;
                srcs.push(s);
            }
        }
        let cond = self.opt_cond("where")?;
        let mut group: Vec<Ex> = Vec::new();
        if self.kw("group") {
            self.need_kw("by")?;
            group = self.expr_list()?;
            for g in group.iter() {
                let is_col = match g {
                    Ex::Col(_, _) => true,
                    _ => false,
                };
                // an aggregate or a window function here is an `aggregate` error, found by the binder
                if !is_col && !has_agg(g, true) {
                    return Err(syntax());
                }
            }
        }
        let having = self.opt_cond("having")?;
        Ok(Core { distinct: distinct, items: items, srcs: srcs, cond: cond, group: group, having: having })
    }

    fn item(&mut self) -> Result<Item, String> {
        if self.sym("*") {
            return Ok(Item { star: 1, e: Ex::Lit(Val::Null), alias: String::new() });
        }
        if self.is_name() && self.toks[self.i + 1].k == T_SYM && self.toks[self.i + 1].s == "." {
            if self.toks[self.i + 2].k == T_SYM && self.toks[self.i + 2].s == "*" {
                let n = self.name()?;
                self.i += 2;
                return Ok(Item { star: 2, e: Ex::Lit(Val::Null), alias: n });
            }
        }
        let e = self.expr()?;
        let mut alias = String::new();
        if self.kw("as") {
            alias = self.name()?;
        } else if self.is_name() {
            alias = self.name()?;
        }
        Ok(Item { star: 0, e: e, alias: alias })
    }

    fn source(&mut self, join: i64) -> Result<Src, String> {
        let mut table = String::new();
        let mut alias = String::new();
        let mut sub: Vec<Query> = Vec::new();
        if self.sym("(") {
            let q = self.query()?;
            self.need_sym(")")?;
            sub.push(q);
            self.kw("as");
            alias = self.name()?;
        } else {
            table = self.name()?;
            if self.kw("as") {
                alias = self.name()?;
            } else if self.is_name() {
                alias = self.name()?;
            } else {
                alias = table.clone();
            }
        }
        let mut on: Vec<Ex> = Vec::new();
        if join != J_CROSS {
            self.need_kw("on")?;
            let e = self.expr()?;
            on.push(e);
        }
        Ok(Src { join: join, table: table, alias: alias, sub: sub, on: on })
    }

    // ---- expressions

    fn expr(&mut self) -> Result<Ex, String> {
        let mut l = self.and_expr()?;
        while self.kw("or") {
            let r = self.and_expr()?;
            l = Ex::Bin(OP_OR, bx(l), bx(r));
        }
        Ok(l)
    }

    fn and_expr(&mut self) -> Result<Ex, String> {
        let mut l = self.not_expr()?;
        while self.kw("and") {
            let r = self.not_expr()?;
            l = Ex::Bin(OP_AND, bx(l), bx(r));
        }
        Ok(l)
    }

    fn not_expr(&mut self) -> Result<Ex, String> {
        if self.kw("not") {
            let e = self.not_expr()?;
            return Ok(Ex::Not(bx(e)));
        }
        self.comparison()
    }

    fn cmp_op(&self) -> i64 {
        if self.toks[self.i].k != T_SYM {
            return -1;
        }
        match self.toks[self.i].s.as_str() {
            "=" => OP_EQ,
            "<>" => OP_NE,
            "<" => OP_LT,
            "<=" => OP_LE,
            ">" => OP_GT,
            ">=" => OP_GE,
            _ => -1,
        }
    }

    fn comparison(&mut self) -> Result<Ex, String> {
        let l = self.additive()?;
        let op = self.cmp_op();
        if op >= 0 {
            self.i += 1;
            let r = self.additive()?;
            return Ok(Ex::Bin(op, bx(l), bx(r)));
        }
        if self.kw("is") {
            let neg = self.kw("not");
            self.need_kw("null")?;
            return Ok(Ex::IsNull(bx(l), neg));
        }
        let neg = self.kw("not");
        if self.kw("in") {
            self.need_sym("(")?;
            if self.at_query() {
                let q = self.query()?;
                self.need_sym(")")?;
                return Ok(Ex::InQ(bx(l), Box::new(q), neg));
            }
            let list = self.expr_list()?;
            self.need_sym(")")?;
            return Ok(Ex::InList(bx(l), list, neg));
        }
        if self.kw("between") {
            let a = self.additive()?;
            self.need_kw("and")?;
            let b = self.additive()?;
            return Ok(Ex::Between(bx(l), bx(a), bx(b), neg));
        }
        if self.kw("like") {
            let p = self.additive()?;
            return Ok(Ex::Like(bx(l), bx(p), neg));
        }
        if neg {
            return Err(syntax());
        }
        Ok(l)
    }

    fn additive(&mut self) -> Result<Ex, String> {
        let mut l = self.term()?;
        loop {
            let mut op: i64 = OP_ADD;
            if self.sym("+") {
                op = OP_ADD;
            } else if self.sym("-") {
                op = OP_SUB;
            } else {
                break;
            }
            let r = self.term()?;
            l = Ex::Bin(op, bx(l), bx(r));
        }
        Ok(l)
    }

    fn term(&mut self) -> Result<Ex, String> {
        let mut l = self.concat()?;
        loop {
            let mut op: i64 = OP_MUL;
            if self.sym("*") {
                op = OP_MUL;
            } else if self.sym("/") {
                op = OP_DIV;
            } else if self.sym("%") {
                op = OP_MOD;
            } else {
                break;
            }
            let r = self.concat()?;
            l = Ex::Bin(op, bx(l), bx(r));
        }
        Ok(l)
    }

    fn concat(&mut self) -> Result<Ex, String> {
        let mut l = self.unary()?;
        while self.sym("||") {
            let r = self.unary()?;
            l = Ex::Bin(OP_CAT, bx(l), bx(r));
        }
        Ok(l)
    }

    fn unary(&mut self) -> Result<Ex, String> {
        if self.sym("-") {
            let e = self.unary()?;
            return Ok(Ex::Neg(bx(e)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Ex, String> {
        let k = self.toks[self.i].k;
        if k == T_INT {
            let n = self.number()?;
            return Ok(Ex::Lit(Val::Int(n)));
        }
        if k == T_STR {
            let s = self.toks[self.i].s.clone();
            self.i += 1;
            return Ok(Ex::Lit(Val::Text(s)));
        }
        if k == T_NAME {
            let n = self.name()?;
            if self.sym("(") {
                return self.call(n);
            }
            if self.sym(".") {
                let c = self.name()?;
                return Ok(Ex::Col(n, c));
            }
            return Ok(Ex::Col(String::new(), n));
        }
        if self.kw("null") {
            return Ok(Ex::Lit(Val::Null));
        }
        if self.sym("(") {
            if self.at_query() {
                let q = self.query()?;
                self.need_sym(")")?;
                return Ok(Ex::Sub(Box::new(q)));
            }
            let e = self.expr()?;
            self.need_sym(")")?;
            return Ok(e);
        }
        if self.kw("exists") {
            self.need_sym("(")?;
            let q = self.query()?;
            self.need_sym(")")?;
            return Ok(Ex::Exists(Box::new(q)));
        }
        if self.kw("case") {
            return self.case_expr();
        }
        Err(syntax())
    }

    fn case_expr(&mut self) -> Result<Ex, String> {
        let mut operand: Vec<Ex> = Vec::new();
        let mut whens: Vec<Ex> = Vec::new();
        let mut thens: Vec<Ex> = Vec::new();
        if !self.is_kw("when") {
            let x = self.expr()?;
            operand.push(x);
        }
        self.need_kw("when")?;
        loop {
            let c = self.expr()?;
            self.need_kw("then")?;
            let r = self.expr()?;
            whens.push(c);
            thens.push(r);
            if !self.kw("when") {
                break;
            }
        }
        let other = self.opt_cond("else")?;
        self.need_kw("end")?;
        Ok(Ex::Case(operand, whens, thens, other))
    }

    fn call(&mut self, name: String) -> Result<Ex, String> {
        let is_agg = match name.as_str() {
            "count" | "sum" | "avg" | "min" | "max" => true,
            _ => false,
        };
        let is_fn = match name.as_str() {
            "length" | "upper" | "lower" | "substr" | "abs" | "coalesce" | "nullif" => true,
            _ => false,
        };
        let is_win = match name.as_str() {
            "row_number" | "rank" | "dense_rank" | "ntile" | "lag" | "lead" | "first_value" | "last_value" => true,
            _ => false,
        };
        if !is_agg && !is_fn && !is_win {
            return Err(syntax());
        }
        let mut args: Vec<Ex> = Vec::new();
        let mut star = false;
        let mut distinct = false;
        if name == "count" {
            if self.sym("*") {
                star = true;
            } else if self.kw("distinct") {
                distinct = true;
            }
        }
        if !star && (distinct || !self.is(T_SYM, ")")) {
            args = self.expr_list()?;
        }
        self.need_sym(")")?;
        if is_win || (is_agg && self.is_kw("over")) {
            if distinct {
                return Err(syntax());
            }
            return self.over(name, args, star);
        }
        if is_agg {
            return Ok(Ex::Agg(name, args, distinct, star));
        }
        Ok(Ex::Call(name, args))
    }

    // The OVER part of a window function.
    fn over(&mut self, name: String, args: Vec<Ex>, star: bool) -> Result<Ex, String> {
        if name == "ntile" && args.len() == 1 && int_literal(&args[0]) < 1 {
            return Err(syntax());
        }
        if (name == "lag" || name == "lead") && args.len() > 1 && int_literal(&args[1]) < 0 {
            return Err(syntax());
        }
        self.need_kw("over")?;
        self.need_sym("(")?;
        let mut part: Vec<Ex> = Vec::new();
        let mut order: Vec<OrdKey> = Vec::new();
        if self.kw("partition") {
            self.need_kw("by")?;
            part = self.expr_list()?;
        }
        if self.kw("order") {
            self.need_kw("by")?;
            order = self.order_list()?;
        }
        // without ORDER BY all rows are peers, so this is the whole partition
        let mut lo = Bound { k: B_START, n: 0 };
        let mut hi = Bound { k: B_PEER, n: 0 };
        if self.kw("rows") {
            self.need_kw("between")?;
            lo = self.bound()?;
            self.need_kw("and")?;
            hi = self.bound()?;
        }
        self.need_sym(")")?;
        Ok(Ex::Win(Box::new(WinEx { name: name, args: args, star: star, part: part, order: order, lo: lo, hi: hi })))
    }

    fn bound(&mut self) -> Result<Bound, String> {
        if self.kw("unbounded") {
            if self.kw("preceding") {
                return Ok(Bound { k: B_START, n: 0 });
            }
            self.need_kw("following")?;
            return Ok(Bound { k: B_END, n: 0 });
        }
        if self.kw("current") {
            self.need_kw("row")?;
            return Ok(Bound { k: B_ROW, n: 0 });
        }
        let n = self.number()?;
        if self.kw("preceding") {
            return Ok(Bound { k: B_ROW, n: 0 - n });
        }
        self.need_kw("following")?;
        Ok(Bound { k: B_ROW, n: n })
    }
}

// ---------------------------------------------------------------- bound tree

const TY_ANY: i64 = 0;
const TY_INT: i64 = 1;
const TY_TEXT: i64 = 2;
const TY_BAD: i64 = 3;

const F_LENGTH: i64 = 0;
const F_UPPER: i64 = 1;
const F_LOWER: i64 = 2;
const F_SUBSTR: i64 = 3;
const F_ABS: i64 = 4;

enum BE {
    Const(Val),
    // enclosing queries up, source, column
    Col(usize, usize, usize),
    AggRef(usize),
    WinRef(usize),
    Neg(Box<BE>),
    Not(Box<BE>),
    Arith(i64, Box<BE>, Box<BE>),
    Cmp(i64, Box<BE>, Box<BE>),
    And(Box<BE>, Box<BE>),
    Or(Box<BE>, Box<BE>),
    Cat(Box<BE>, Box<BE>),
    IsNull(Box<BE>, bool),
    InList(Box<BE>, Vec<BE>, bool),
    InQ(Box<BE>, Box<BQuery>, bool),
    Between(Box<BE>, Box<BE>, Box<BE>, bool),
    Like(Box<BE>, Box<BE>, bool),
    CaseW(Vec<BE>, Vec<BE>, Box<BE>),
    CaseX(Box<BE>, Vec<BE>, Vec<BE>, Box<BE>),
    Exists(Box<BQuery>),
    Sub(Box<BQuery>),
    Func(i64, Vec<BE>),
    Coalesce(Vec<BE>),
    NullIf(Box<BE>, Box<BE>),
}

struct BT {
    e: BE,
    t: i64,
}

const A_STAR: i64 = 0;
const A_COUNT: i64 = 1;
const A_SUM: i64 = 2;
const A_AVG: i64 = 3;
const A_MIN: i64 = 4;
const A_MAX: i64 = 5;

struct AggSpec {
    f: i64,
    distinct: bool,
    arg: BE,
}

// Window functions: the aggregates above, over a frame, and these.
const W_ROW_NUMBER: i64 = 10;
const W_RANK: i64 = 11;
const W_DENSE_RANK: i64 = 12;
const W_NTILE: i64 = 13;
const W_LAG: i64 = 14;
const W_LEAD: i64 = 15;
const W_FIRST: i64 = 16;
const W_LAST: i64 = 17;

struct WinSpec {
    f: i64,
    arg: BE,
    // the value of LAG and LEAD where there is no row
    other: BE,
    // k of NTILE, n of LAG and LEAD
    n: i64,
    part: Vec<BE>,
    okeys: Vec<BE>,
    desc: Vec<bool>,
    lo: Bound,
    hi: Bound,
}

// Where the rows of a source come from.
const S_TABLE: i64 = 0; // at: index in tables
const S_QUERY: i64 = 1; // the source's own query, in sub
const S_DEF: i64 = 2; // a WITH name or a view; at: index in defs
const S_WORK: i64 = 3; // the new rows of a recursive query; at: its uid

struct BSrc {
    join: i64,
    from: i64,
    at: i64,
    sub: Vec<BQuery>,
    width: usize,
    uid: i64,
    on: Vec<BE>,
    // WHERE conditions that can be judged once this source is joined
    post: Vec<BE>,
    // equalities probe = build; build uses this source only
    probe: Vec<BE>,
    build: Vec<BE>,
}

struct BOrd {
    // output column, or -1: the next of okeys
    out: i64,
    desc: bool,
}

struct BCore {
    srcs: Vec<BSrc>,
    cond: Vec<BE>,
    grouped: bool,
    group: Vec<BE>,
    having: Vec<BE>,
    aggs: Vec<AggSpec>,
    wins: Vec<WinSpec>,
    items: Vec<BE>,
    distinct: bool,
    ords: Vec<BOrd>,
    okeys: Vec<BE>,
    names: Vec<String>,
    types: Vec<i64>,
}

struct BQuery {
    uid: i64,
    // uses no column of an enclosing query, so one run per statement is enough
    closed: bool,
    // `first UNION [ALL] step`, where step reads the rows of this query
    rec: bool,
    cores: Vec<BCore>,
    ops: Vec<i64>,
    ords: Vec<BOrd>,
    names: Vec<String>,
    types: Vec<i64>,
    limit: i64,
    offset: i64,
}

// What an expression uses of its own query.
struct Uses {
    lo: i64,
    hi: i64,
    outer: bool,
    sub: bool,
}

fn uses_all(l: &Vec<BE>, u: &mut Uses) {
    for e in l.iter() {
        uses(e, u);
    }
}

fn uses(e: &BE, u: &mut Uses) {
    match e {
        BE::Const(_) => {}
        BE::Col(d, s, _) => {
            if *d > 0 {
                u.outer = true;
            } else {
                let k = *s as i64;
                if u.hi < 0 || k < u.lo {
                    u.lo = k;
                }
                if k > u.hi {
                    u.hi = k;
                }
            }
        }
        BE::AggRef(_) => {}
        BE::WinRef(_) => {}
        BE::Neg(a) => uses(a, u),
        BE::Not(a) => uses(a, u),
        BE::Arith(_, a, b) => {
            uses(a, u);
            uses(b, u);
        }
        BE::Cmp(_, a, b) => {
            uses(a, u);
            uses(b, u);
        }
        BE::And(a, b) => {
            uses(a, u);
            uses(b, u);
        }
        BE::Or(a, b) => {
            uses(a, u);
            uses(b, u);
        }
        BE::Cat(a, b) => {
            uses(a, u);
            uses(b, u);
        }
        BE::IsNull(a, _) => uses(a, u),
        BE::InList(a, l, _) => {
            uses(a, u);
            uses_all(l, u);
        }
        BE::InQ(a, _, _) => {
            uses(a, u);
            u.sub = true;
        }
        BE::Between(a, b, c, _) => {
            uses(a, u);
            uses(b, u);
            uses(c, u);
        }
        BE::Like(a, b, _) => {
            uses(a, u);
            uses(b, u);
        }
        BE::CaseW(a, b, c) => {
            uses_all(a, u);
            uses_all(b, u);
            uses(c, u);
        }
        BE::CaseX(x, a, b, c) => {
            uses(x, u);
            uses_all(a, u);
            uses_all(b, u);
            uses(c, u);
        }
        BE::Exists(_) => u.sub = true,
        BE::Sub(_) => u.sub = true,
        BE::Func(_, l) => uses_all(l, u),
        BE::Coalesce(l) => uses_all(l, u),
        BE::NullIf(a, b) => {
            uses(a, u);
            uses(b, u);
        }
    }
}

fn uses_of(e: &BE) -> Uses {
    let mut u = Uses { lo: -1, hi: -1, outer: false, sub: false };
    uses(e, &mut u);
    u
}

fn split_and(e: BE, out: &mut Vec<BE>) {
    match e {
        BE::And(a, b) => {
            split_and(*a, out);
            split_and(*b, out);
        }
        other => out.push(other),
    }
}

// For `a = b` at source k: 1 when b is the build side, 2 when a is, else 0.
fn equi_side(e: &BE, k: i64) -> i64 {
    match e {
        BE::Cmp(op, a, b) => {
            if *op != OP_EQ {
                return 0;
            }
            let ua = uses_of(a);
            let ub = uses_of(b);
            if ua.sub || ub.sub {
                return 0;
            }
            if ua.hi < k && ub.lo == k && ub.hi == k && !ub.outer {
                return 1;
            }
            if ub.hi < k && ua.lo == k && ua.hi == k && !ua.outer {
                return 2;
            }
            0
        }
        _ => 0,
    }
}

fn add_equi(s: &mut BSrc, e: BE, side: i64) {
    match e {
        BE::Cmp(_, a, b) => {
            if side == 1 {
                s.probe.push(*a);
                s.build.push(*b);
            } else {
                s.probe.push(*b);
                s.build.push(*a);
            }
        }
        _ => {}
    }
}

fn merge(a: i64, b: i64) -> Result<i64, String> {
    if a == TY_ANY {
        return Ok(b);
    }
    if b == TY_ANY || a == b {
        return Ok(a);
    }
    Err(String::from("type"))
}

fn want(t: i64, ty: i64) -> Result<bool, String> {
    if t == TY_ANY || t == ty {
        return Ok(true);
    }
    Err(String::from("type"))
}

// ---------------------------------------------------------------- engine

// The keys of one UNIQUE column. A struct, not a bare map in a Vec: Ranger's C++
// and PHP output copies a map taken out of a Vec, so an insert there is lost.
struct KeySet {
    m: HashMap<String, bool>,
}

struct Table {
    name: String,
    cols: Vec<ColDef>,
    rows: Vec<Rc<Row>>,
    // keys of each UNIQUE column, valid when idx_ok
    idx: Vec<KeySet>,
    idx_ok: bool,
}

// A view is bound anew by each statement that uses it.
struct View {
    name: String,
    cols: Vec<String>,
    q: Rc<Query>,
}

// What a scope allows at the moment.
const M_PRE: i64 = 0; // WHERE, ON, GROUP BY: columns, no aggregates
const M_PLAIN: i64 = 1; // items of a query that is not grouped
const M_GROUPED: i64 = 2; // items, HAVING, ORDER BY of a grouped query
const M_ARG: i64 = 3; // inside an aggregate

#[derive(Clone)]
struct ScopeSrc {
    name: String,
    cols: Vec<String>,
    types: Vec<i64>,
}

// What a name in FROM stands for: src has the name and the columns.
#[derive(Clone)]
struct Named {
    from: i64,
    at: i64,
    src: ScopeSrc,
}

struct Scope {
    srcs: Vec<ScopeSrc>,
    mode: i64,
    gsrc: Vec<usize>,
    gcol: Vec<usize>,
    aggs: Vec<AggSpec>,
    // window functions are allowed now (in the items and ORDER BY)
    win_ok: bool,
    wins: Vec<WinSpec>,
}

struct Tup {
    r: Vec<Rc<Row>>,
}

// The row a query is at: source rows, values of its aggregates and of its
// window functions.
struct Frame {
    t: Rc<Tup>,
    aggs: Rc<Row>,
    wins: Rc<Row>,
}

// A row of a window function's input: part numbers its partition, at is its
// place in the query's rows, x the argument.
struct WinRow {
    part: i64,
    at: usize,
    key: Row,
    x: Val,
}

struct RowSet {
    rows: Vec<Rc<Row>>,
}

struct Index {
    m: HashMap<String, i64>,
    lists: Vec<Vec<i64>>,
}

struct InSet {
    m: HashMap<String, bool>,
    has_null: bool,
    n: i64,
}

struct CoreOut {
    rows: Vec<Rc<Row>>,
    keys: Vec<Rc<Row>>,
}

struct Ent {
    row: Rc<Row>,
    key: Rc<Row>,
}

struct Engine {
    tables: Vec<Table>,
    views: Vec<View>,
    snap: Vec<Table>,
    snap_views: Vec<View>,
    in_tx: bool,
    // binder
    scopes: Vec<Scope>,
    // the WITH names, innermost last
    withs: Vec<Named>,
    // scopes and WITH names below these are out of sight
    scope_floor: usize,
    with_floor: usize,
    // the views this statement has used so far
    used: Vec<Named>,
    // the queries of WITH names and views; each runs at most once
    defs: Vec<Rc<BQuery>>,
    min_ref: i64,
    next_uid: i64,
    // executor, per statement
    failed: bool,
    frames: Vec<Frame>,
    results: HashMap<i64, Rc<RowSet>>,
    scans: HashMap<i64, Rc<RowSet>>,
    // the new rows of each recursive query that is running
    work: HashMap<i64, Rc<RowSet>>,
    indexes: HashMap<i64, Rc<Index>>,
    insets: HashMap<i64, Rc<InSet>>,
}

fn copy_tables(from: &Vec<Table>) -> Vec<Table> {
    let mut out: Vec<Table> = Vec::new();
    for t in from.iter() {
        let mut rows: Vec<Rc<Row>> = Vec::new();
        for r in t.rows.iter() {
            rows.push(Rc::clone(r));
        }
        let mut idx: Vec<KeySet> = Vec::new();
        for _ in 0..t.cols.len() {
            idx.push(KeySet { m: HashMap::new() });
        }
        out.push(Table { name: t.name.clone(), cols: t.cols.clone(), rows: rows, idx: idx, idx_ok: false });
    }
    out
}

fn copy_views(from: &Vec<View>) -> Vec<View> {
    let mut out: Vec<View> = Vec::new();
    for v in from.iter() {
        out.push(View { name: v.name.clone(), cols: v.cols.clone(), q: Rc::clone(&v.q) });
    }
    out
}

// The last one of that name, from index floor on, or -1.
fn find_named(l: &Vec<Named>, floor: usize, name: &str) -> i64 {
    let mut i: i64 = l.len() as i64 - 1;
    while i >= floor as i64 {
        if l[i as usize].src.name == name {
            return i;
        }
        i -= 1;
    }
    -1
}

// Does the query of a WITH RECURSIVE name read that name? Only the second
// SELECT of a set operation can, in its own FROM.
fn reads_itself(w: &With) -> bool {
    if !w.rec || w.q.cores.len() != 2 {
        return false;
    }
    for inner in w.q.withs.iter() {
        if inner.name == w.name {
            return false;
        }
    }
    for s in w.q.cores[1].srcs.iter() {
        if s.sub.len() == 0 && s.table == w.name {
            return true;
        }
    }
    false
}

// The column names of a WITH name or a view.
fn header(cols: &Vec<String>, names: &Vec<String>) -> Result<Vec<String>, String> {
    if cols.len() == 0 {
        return Ok(names.clone());
    }
    if cols.len() != names.len() {
        return Err(kind("arity"));
    }
    Ok(cols.clone())
}

fn kind(s: &str) -> String {
    s.to_string()
}

fn like_match(text: &str, pat: &str) -> bool {
    let t: Vec<u8> = text.to_ascii_lowercase().as_bytes().to_vec();
    let p: Vec<u8> = pat.to_ascii_lowercase().as_bytes().to_vec();
    let n = t.len();
    let m = p.len();
    let mut i: usize = 0;
    let mut j: usize = 0;
    let mut star = false;
    let mut star_j: usize = 0;
    let mut star_i: usize = 0;
    while i < n {
        let pc: i64 = if j < m { p[j] as i64 } else { -1 };
        if pc == 37 {
            star = true;
            star_j = j;
            star_i = i;
            j += 1;
        } else if pc == 95 || pc == t[i] as i64 {
            i += 1;
            j += 1;
        } else if star {
            star_i += 1;
            i = star_i;
            j = star_j + 1;
        } else {
            return false;
        }
    }
    while j < m {
        if p[j] as i64 != 37 {
            return false;
        }
        j += 1;
    }
    true
}

fn sort_rows(ents: &mut Vec<Ent>, ords: &Vec<BOrd>) {
    let mut desc: Vec<bool> = Vec::new();
    for o in ords.iter() {
        desc.push(o.desc);
    }
    ents.sort_by(|a, b| cmp_keys(&a.key, &b.key, &desc));
}

fn sort_window(rows: &mut Vec<WinRow>, desc: &Vec<bool>) {
    rows.sort_by(|a, b| cmp_window(a, b, desc));
}

fn cmp_window(a: &WinRow, b: &WinRow, desc: &Vec<bool>) -> Ordering {
    if a.part != b.part {
        return a.part.cmp(&b.part);
    }
    cmp_keys(&a.key, &b.key, desc)
}

// The place in a partition of n rows where a frame of row i begins or, with
// past = 1, the place after its end. peer_end is the place after the last peer.
fn frame_edge(b: Bound, i: i64, peer_end: i64, n: i64, past: i64) -> i64 {
    if b.k == B_START {
        return 0;
    }
    if b.k == B_END {
        return n;
    }
    if b.k == B_PEER {
        return peer_end;
    }
    let at = i + b.n + past;
    if at < 0 {
        return 0;
    }
    if at > n {
        return n;
    }
    at
}

// The group of row i when n rows are cut into k groups, larger ones first.
fn ntile(i: i64, n: i64, k: i64) -> i64 {
    let size = n / k;
    let larger = n % k;
    let split = larger * (size + 1);
    if i < split {
        return i / (size + 1) + 1;
    }
    larger + (i - split) / size + 1
}

fn cmp_keys(a: &Row, b: &Row, desc: &Vec<bool>) -> Ordering {
    let mut i: usize = 0;
    while i < desc.len() {
        let o = cmp_val(&a.v[i], &b.v[i]);
        if o != Ordering::Equal {
            if desc[i] {
                return o.reverse();
            }
            return o;
        }
        i += 1;
    }
    Ordering::Equal
}

fn distinct_rows(rows: &Vec<Rc<Row>>) -> Vec<Rc<Row>> {
    let mut seen: HashMap<String, bool> = HashMap::new();
    let mut out: Vec<Rc<Row>> = Vec::new();
    for r in rows.iter() {
        let k = row_key(r);
        if !seen.contains_key(&k) {
            seen.insert(k, true);
            out.push(Rc::clone(r));
        }
    }
    out
}

fn set_op(op: i64, a: &Vec<Rc<Row>>, b: &Vec<Rc<Row>>) -> Vec<Rc<Row>> {
    let mut all: Vec<Rc<Row>> = Vec::new();
    if op == SET_UNION || op == SET_UNION_ALL {
        for r in a.iter() {
            all.push(Rc::clone(r));
        }
        for r in b.iter() {
            all.push(Rc::clone(r));
        }
        if op == SET_UNION_ALL {
            return all;
        }
        return distinct_rows(&all);
    }
    let mut right: HashMap<String, bool> = HashMap::new();
    for r in b.iter() {
        right.insert(row_key(r), true);
    }
    for r in a.iter() {
        if right.contains_key(&row_key(r)) == (op == SET_INTERSECT) {
            all.push(Rc::clone(r));
        }
    }
    distinct_rows(&all)
}

impl Engine {
    fn new() -> Engine {
        Engine {
            tables: Vec::new(),
            views: Vec::new(),
            snap: Vec::new(),
            snap_views: Vec::new(),
            in_tx: false,
            scopes: Vec::new(),
            withs: Vec::new(),
            scope_floor: 0,
            with_floor: 0,
            used: Vec::new(),
            defs: Vec::new(),
            min_ref: 0,
            next_uid: 0,
            failed: false,
            frames: Vec::new(),
            results: HashMap::new(),
            scans: HashMap::new(),
            work: HashMap::new(),
            indexes: HashMap::new(),
            insets: HashMap::new(),
        }
    }

    fn reset(&mut self) {
        self.scopes = Vec::new();
        self.withs = Vec::new();
        self.scope_floor = 0;
        self.with_floor = 0;
        self.used = Vec::new();
        self.defs = Vec::new();
        self.min_ref = 1000000;
        self.next_uid = 0;
        self.failed = false;
        self.frames = Vec::new();
        self.results = HashMap::new();
        self.scans = HashMap::new();
        self.work = HashMap::new();
        self.indexes = HashMap::new();
        self.insets = HashMap::new();
    }

    fn uid(&mut self) -> i64 {
        self.next_uid += 1;
        self.next_uid
    }

    fn table_index(&self, name: &str) -> i64 {
        let mut i: usize = 0;
        while i < self.tables.len() {
            if self.tables[i].name == name {
                return i as i64;
            }
            i += 1;
        }
        -1
    }

    fn view_index(&self, name: &str) -> i64 {
        let mut i: usize = 0;
        while i < self.views.len() {
            if self.views[i].name == name {
                return i as i64;
            }
            i += 1;
        }
        -1
    }

    // Tables and views share their names.
    fn need_free(&self, name: &str) -> Result<bool, String> {
        if self.table_index(name) >= 0 || self.view_index(name) >= 0 {
            return Err(kind("table"));
        }
        Ok(true)
    }

    fn need_table(&self, name: &str) -> Result<usize, String> {
        let i = self.table_index(name);
        if i < 0 {
            return Err(kind("table"));
        }
        Ok(i as usize)
    }

    fn need_column(&self, ti: usize, name: &str) -> Result<usize, String> {
        let mut i: usize = 0;
        while i < self.tables[ti].cols.len() {
            if self.tables[ti].cols[i].name == name {
                return Ok(i);
            }
            i += 1;
        }
        Err(kind("column"))
    }

    // ---------------------------------------------------------- binder

    fn push_scope(&mut self) {
        self.scopes.push(Scope { srcs: Vec::new(), mode: M_PRE, gsrc: Vec::new(), gcol: Vec::new(), aggs: Vec::new(), win_ok: false, wins: Vec::new() });
    }

    fn set_mode(&mut self, m: i64) {
        let top = self.scopes.len() - 1;
        self.scopes[top].mode = m;
    }

    fn table_scope_src(&self, ti: usize, name: &str) -> ScopeSrc {
        let mut cols: Vec<String> = Vec::new();
        let mut types: Vec<i64> = Vec::new();
        for c in self.tables[ti].cols.iter() {
            cols.push(c.name.clone());
            types.push(c.t);
        }
        ScopeSrc { name: name.to_string(), cols: cols, types: types }
    }

    // Takes a column of scope k, checking that the scope allows it now.
    fn use_column(&mut self, k: usize, s: usize, c: usize) -> Result<BT, String> {
        if self.scopes[k].mode == M_GROUPED {
            let mut found = false;
            let mut i: usize = 0;
            while i < self.scopes[k].gsrc.len() {
                if self.scopes[k].gsrc[i] == s && self.scopes[k].gcol[i] == c {
                    found = true;
                }
                i += 1;
            }
            if !found {
                return Err(kind("aggregate"));
            }
        }
        if (k as i64) < self.min_ref {
            self.min_ref = k as i64;
        }
        let depth = self.scopes.len() - 1 - k;
        let t = self.scopes[k].srcs[s].types[c];
        Ok(BT { e: BE::Col(depth, s, c), t: t })
    }

    fn resolve(&mut self, tbl: &str, name: &str) -> Result<BT, String> {
        let mut k: i64 = self.scopes.len() as i64 - 1;
        while k >= self.scope_floor as i64 {
            let ku = k as usize;
            let mut hits: i64 = 0;
            let mut named = false;
            let mut fs: usize = 0;
            let mut fc: usize = 0;
            let mut s: usize = 0;
            while s < self.scopes[ku].srcs.len() {
                if tbl == "" || self.scopes[ku].srcs[s].name == tbl {
                    named = true;
                    let mut c: usize = 0;
                    while c < self.scopes[ku].srcs[s].cols.len() {
                        if self.scopes[ku].srcs[s].cols[c] == name {
                            hits += 1;
                            fs = s;
                            fc = c;
                        }
                        c += 1;
                    }
                }
                s += 1;
            }
            if hits == 1 {
                return self.use_column(ku, fs, fc);
            }
            if hits > 1 || (named && tbl != "") {
                return Err(kind("column"));
            }
            k -= 1;
        }
        if tbl != "" {
            return Err(kind("table"));
        }
        Err(kind("column"))
    }

    fn bind_typed(&mut self, e: &Ex, ty: i64) -> Result<BE, String> {
        let b = self.bind(e)?;
        want(b.t, ty)?;
        Ok(b.e)
    }

    fn bind_conds(&mut self, l: &Vec<Ex>) -> Result<Vec<BE>, String> {
        let mut out: Vec<BE> = Vec::new();
        for e in l.iter() {
            let b = self.bind_typed(e, TY_INT)?;
            split_and(b, &mut out);
        }
        Ok(out)
    }

    fn bind_bin(&mut self, op: i64, a: &Ex, b: &Ex) -> Result<BT, String> {
        let x = self.bind(a)?;
        let y = self.bind(b)?;
        if op == OP_CAT {
            return Ok(BT { e: BE::Cat(Box::new(x.e), Box::new(y.e)), t: TY_TEXT });
        }
        if op >= OP_EQ && op <= OP_GE {
            merge(x.t, y.t)?;
            return Ok(BT { e: BE::Cmp(op, Box::new(x.e), Box::new(y.e)), t: TY_INT });
        }
        want(x.t, TY_INT)?;
        want(y.t, TY_INT)?;
        if op == OP_AND {
            return Ok(BT { e: BE::And(Box::new(x.e), Box::new(y.e)), t: TY_INT });
        }
        if op == OP_OR {
            return Ok(BT { e: BE::Or(Box::new(x.e), Box::new(y.e)), t: TY_INT });
        }
        Ok(BT { e: BE::Arith(op, Box::new(x.e), Box::new(y.e)), t: TY_INT })
    }

    fn bind(&mut self, e: &Ex) -> Result<BT, String> {
        match e {
            Ex::Lit(v) => {
                let t = match v {
                    Val::Null => TY_ANY,
                    Val::Int(_) => TY_INT,
                    Val::Text(_) => TY_TEXT,
                };
                Ok(BT { e: BE::Const(v.clone()), t: t })
            }
            Ex::Col(t, n) => self.resolve(t, n),
            Ex::Neg(a) => {
                let x = self.bind_typed(a, TY_INT)?;
                Ok(BT { e: BE::Neg(Box::new(x)), t: TY_INT })
            }
            Ex::Not(a) => {
                let x = self.bind_typed(a, TY_INT)?;
                Ok(BT { e: BE::Not(Box::new(x)), t: TY_INT })
            }
            Ex::Bin(op, a, b) => self.bind_bin(*op, a, b),
            Ex::IsNull(a, neg) => {
                let x = self.bind(a)?;
                Ok(BT { e: BE::IsNull(Box::new(x.e), *neg), t: TY_INT })
            }
            Ex::InList(a, l, neg) => {
                let x = self.bind(a)?;
                let mut t = x.t;
                let mut items: Vec<BE> = Vec::new();
                for m in l.iter() {
                    let y = self.bind(m)?;
                    t = merge(t, y.t)?;
                    items.push(y.e);
                }
                Ok(BT { e: BE::InList(Box::new(x.e), items, *neg), t: TY_INT })
            }
            Ex::InQ(a, q, neg) => {
                let x = self.bind(a)?;
                let bq = self.bind_query(q)?;
                if bq.types.len() != 1 {
                    return Err(kind("arity"));
                }
                merge(x.t, bq.types[0])?;
                Ok(BT { e: BE::InQ(Box::new(x.e), Box::new(bq), *neg), t: TY_INT })
            }
            Ex::Between(a, b, c, neg) => {
                let x = self.bind(a)?;
                let y = self.bind(b)?;
                let z = self.bind(c)?;
                let t = merge(x.t, y.t)?;
                merge(t, z.t)?;
                Ok(BT { e: BE::Between(Box::new(x.e), Box::new(y.e), Box::new(z.e), *neg), t: TY_INT })
            }
            Ex::Like(a, b, neg) => {
                let x = self.bind_typed(a, TY_TEXT)?;
                let y = self.bind_typed(b, TY_TEXT)?;
                Ok(BT { e: BE::Like(Box::new(x), Box::new(y), *neg), t: TY_INT })
            }
            Ex::Case(x, whens, thens, other) => self.bind_case(x, whens, thens, other),
            Ex::Exists(q) => {
                let bq = self.bind_query(q)?;
                Ok(BT { e: BE::Exists(Box::new(bq)), t: TY_INT })
            }
            Ex::Sub(q) => {
                let bq = self.bind_query(q)?;
                if bq.types.len() != 1 {
                    return Err(kind("arity"));
                }
                let t = bq.types[0];
                Ok(BT { e: BE::Sub(Box::new(bq)), t: t })
            }
            Ex::Call(n, args) => self.bind_call(n, args),
            Ex::Agg(n, args, distinct, star) => self.bind_agg(n, args, *distinct, *star),
            Ex::Win(w) => self.bind_win(w),
        }
    }

    fn bind_case(&mut self, x: &Vec<Ex>, whens: &Vec<Ex>, thens: &Vec<Ex>, other: &Vec<Ex>) -> Result<BT, String> {
        let mut conds: Vec<BE> = Vec::new();
        let mut vals: Vec<BE> = Vec::new();
        let mut operand: Vec<BE> = Vec::new();
        let mut xt: i64 = TY_INT;
        for o in x.iter() {
            let b = self.bind(o)?;
            xt = b.t;
            operand.push(b.e);
        }
        for w in whens.iter() {
            let b = self.bind(w)?;
            xt = merge(xt, b.t)?;
            conds.push(b.e);
        }
        let mut t: i64 = TY_ANY;
        for r in thens.iter() {
            let b = self.bind(r)?;
            t = merge(t, b.t)?;
            vals.push(b.e);
        }
        let mut last = BE::Const(Val::Null);
        for r in other.iter() {
            let b = self.bind(r)?;
            t = merge(t, b.t)?;
            last = b.e;
        }
        if operand.len() == 0 {
            return Ok(BT { e: BE::CaseW(conds, vals, Box::new(last)), t: t });
        }
        let first = operand.pop().unwrap();
        Ok(BT { e: BE::CaseX(Box::new(first), conds, vals, Box::new(last)), t: t })
    }

    fn bind_call(&mut self, name: &str, args: &Vec<Ex>) -> Result<BT, String> {
        let n = args.len();
        let mut es: Vec<BE> = Vec::new();
        let mut ts: Vec<i64> = Vec::new();
        for a in args.iter() {
            let b = self.bind(a)?;
            es.push(b.e);
            ts.push(b.t);
        }
        if name == "coalesce" {
            if n < 2 {
                return Err(kind("arity"));
            }
            let mut t: i64 = TY_ANY;
            for x in ts.iter() {
                t = merge(t, *x)?;
            }
            return Ok(BT { e: BE::Coalesce(es), t: t });
        }
        if name == "nullif" {
            if n != 2 {
                return Err(kind("arity"));
            }
            merge(ts[0], ts[1])?;
            let b = es.pop().unwrap();
            let a = es.pop().unwrap();
            return Ok(BT { e: BE::NullIf(Box::new(a), Box::new(b)), t: ts[0] });
        }
        let need: usize = if name == "substr" { 3 } else { 1 };
        if n != need {
            return Err(kind("arity"));
        }
        if name == "abs" {
            want(ts[0], TY_INT)?;
            return Ok(BT { e: BE::Func(F_ABS, es), t: TY_INT });
        }
        want(ts[0], TY_TEXT)?;
        if name == "length" {
            return Ok(BT { e: BE::Func(F_LENGTH, es), t: TY_INT });
        }
        if name == "upper" {
            return Ok(BT { e: BE::Func(F_UPPER, es), t: TY_TEXT });
        }
        if name == "lower" {
            return Ok(BT { e: BE::Func(F_LOWER, es), t: TY_TEXT });
        }
        want(ts[1], TY_INT)?;
        want(ts[2], TY_INT)?;
        Ok(BT { e: BE::Func(F_SUBSTR, es), t: TY_TEXT })
    }

    fn bind_agg(&mut self, name: &str, args: &Vec<Ex>, distinct: bool, star: bool) -> Result<BT, String> {
        if self.scopes.len() == 0 {
            return Err(kind("aggregate"));
        }
        let top = self.scopes.len() - 1;
        if self.scopes[top].mode != M_GROUPED {
            return Err(kind("aggregate"));
        }
        let mut f: i64 = A_STAR;
        let mut arg = BE::Const(Val::Null);
        let mut t: i64 = TY_INT;
        if !star {
            if args.len() != 1 {
                return Err(kind("arity"));
            }
            self.set_mode(M_ARG);
            let b = self.bind(&args[0])?;
            self.set_mode(M_GROUPED);
            if name == "count" {
                f = A_COUNT;
            } else if name == "sum" || name == "avg" {
                want(b.t, TY_INT)?;
                f = if name == "sum" { A_SUM } else { A_AVG };
            } else {
                f = if name == "min" { A_MIN } else { A_MAX };
                t = b.t;
            }
            arg = b.e;
        }
        let at = self.scopes[top].aggs.len();
        self.scopes[top].aggs.push(AggSpec { f: f, distinct: distinct, arg: arg });
        Ok(BT { e: BE::AggRef(at), t: t })
    }

    fn bind_win(&mut self, w: &WinEx) -> Result<BT, String> {
        if self.scopes.len() == 0 {
            return Err(kind("aggregate"));
        }
        let top = self.scopes.len() - 1;
        if !self.scopes[top].win_ok || self.scopes[top].mode == M_ARG {
            return Err(kind("aggregate"));
        }
        self.scopes[top].win_ok = false;
        let f: i64 = match w.name.as_str() {
            "row_number" => W_ROW_NUMBER,
            "rank" => W_RANK,
            "dense_rank" => W_DENSE_RANK,
            "ntile" => W_NTILE,
            "lag" => W_LAG,
            "lead" => W_LEAD,
            "first_value" => W_FIRST,
            "last_value" => W_LAST,
            "sum" => A_SUM,
            "avg" => A_AVG,
            "min" => A_MIN,
            "max" => A_MAX,
            _ => {
                if w.star {
                    A_STAR
                } else {
                    A_COUNT
                }
            }
        };
        let n = w.args.len();
        let mut least: usize = 1;
        let mut most: usize = 1;
        if f == A_STAR || f == W_ROW_NUMBER || f == W_RANK || f == W_DENSE_RANK {
            least = 0;
            most = 0;
        } else if f == W_LAG || f == W_LEAD {
            most = 3;
        }
        if n < least || n > most {
            return Err(kind("arity"));
        }
        let mut arg = BE::Const(Val::Null);
        let mut other = BE::Const(Val::Null);
        let mut count: i64 = 1;
        let mut t: i64 = TY_INT;
        if f == W_NTILE {
            count = int_literal(&w.args[0]);
        } else if n > 0 {
            let b = self.bind(&w.args[0])?;
            arg = b.e;
            if f == A_SUM || f == A_AVG {
                want(b.t, TY_INT)?;
            } else if f != A_COUNT {
                t = b.t;
            }
            if n > 1 {
                count = int_literal(&w.args[1]);
            }
            if n > 2 {
                let d = self.bind(&w.args[2])?;
                t = merge(t, d.t)?;
                other = d.e;
            }
        }
        let mut part: Vec<BE> = Vec::new();
        for p in w.part.iter() {
            let b = self.bind(p)?;
            part.push(b.e);
        }
        let mut okeys: Vec<BE> = Vec::new();
        let mut desc: Vec<bool> = Vec::new();
        for o in w.order.iter() {
            let b = self.bind(&o.e)?;
            okeys.push(b.e);
            desc.push(o.desc);
        }
        self.scopes[top].win_ok = true;
        let at = self.scopes[top].wins.len();
        self.scopes[top].wins.push(WinSpec {
            f: f,
            arg: arg,
            other: other,
            n: count,
            part: part,
            okeys: okeys,
            desc: desc,
            lo: w.lo,
            hi: w.hi,
        });
        Ok(BT { e: BE::WinRef(at), t: t })
    }

    // Binds the query of a WITH name or a view: it sees no columns of the
    // queries around it. The result is what the name stands for.
    fn define(&mut self, name: &str, cols: &Vec<String>, q: &Query, rec: bool) -> Result<Named, String> {
        let floor = self.scope_floor;
        self.scope_floor = self.scopes.len();
        let b = self.bind_named(q, name, cols, rec)?;
        self.scope_floor = floor;
        let src = ScopeSrc { name: name.to_string(), cols: b.names.clone(), types: b.types.clone() };
        let at = self.defs.len() as i64;
        self.defs.push(Rc::new(b));
        Ok(Named { from: S_DEF, at: at, src: src })
    }

    // Brings the names of a WITH list in sight, one after the other.
    fn bind_withs(&mut self, l: &Vec<With>) -> Result<bool, String> {
        let mut own: Vec<String> = Vec::new();
        for w in l.iter() {
            if own.contains(&w.name) {
                return Err(kind("table"));
            }
            own.push(w.name.clone());
            let d = self.define(&w.name, &w.cols, &w.q, reads_itself(w))?;
            self.withs.push(d);
        }
        Ok(true)
    }

    fn use_view(&mut self, name: &str) -> Result<Named, String> {
        let seen = find_named(&self.used, 0, name);
        if seen >= 0 {
            return Ok(self.used[seen as usize].clone());
        }
        let vi = self.view_index(name);
        if vi < 0 {
            return Err(kind("table"));
        }
        let cols = self.views[vi as usize].cols.clone();
        let q = Rc::clone(&self.views[vi as usize].q);
        let d = self.define_view(name, &cols, &q)?;
        self.used.push(d.clone());
        Ok(d)
    }

    // A view does not see the WITH names of the query that uses it.
    fn define_view(&mut self, name: &str, cols: &Vec<String>, q: &Query) -> Result<Named, String> {
        let floor = self.with_floor;
        self.with_floor = self.withs.len();
        let d = self.define(name, cols, q, false)?;
        self.with_floor = floor;
        Ok(d)
    }

    fn find_source(&mut self, name: &str) -> Result<Named, String> {
        let w = find_named(&self.withs, self.with_floor, name);
        if w >= 0 {
            return Ok(self.withs[w as usize].clone());
        }
        let ti = self.table_index(name);
        if ti >= 0 {
            return Ok(Named { from: S_TABLE, at: ti, src: self.table_scope_src(ti as usize, name) });
        }
        self.use_view(name)
    }

    fn bind_query(&mut self, q: &Query) -> Result<BQuery, String> {
        self.bind_named(q, "", &Vec::new(), false)
    }

    // cols, when there are any, name the output columns. With rec the second
    // SELECT may read the rows of the query itself by its name.
    fn bind_named(&mut self, q: &Query, name: &str, cols: &Vec<String>, rec: bool) -> Result<BQuery, String> {
        let outer_withs = self.withs.len();
        self.bind_withs(&q.withs)?;
        let uid = self.uid();
        let base = self.scopes.len() as i64;
        let outer_min = self.min_ref;
        self.min_ref = 1000000;
        let single = q.cores.len() == 1;
        let mut cores: Vec<BCore> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        let mut types: Vec<i64> = Vec::new();
        let mut ords: Vec<BOrd> = Vec::new();
        let mut ops: Vec<i64> = Vec::new();
        for c in q.cores.iter() {
            let b = self.bind_core(c, &q.order, single)?;
            if cores.len() == 0 {
                names = b.names.clone();
                types = b.types.clone();
                if rec {
                    let src = ScopeSrc { name: name.to_string(), cols: header(cols, &names)?, types: types.clone() };
                    self.withs.push(Named { from: S_WORK, at: uid, src: src });
                }
            } else {
                if b.types.len() != types.len() {
                    return Err(kind("arity"));
                }
                let mut i: usize = 0;
                while i < types.len() {
                    let m = merge(types[i], b.types[i])?;
                    types[i] = m;
                    i += 1;
                }
            }
            cores.push(b);
        }
        for o in q.ops.iter() {
            ops.push(*o);
        }
        if single {
            for o in cores[0].ords.iter() {
                ords.push(BOrd { out: o.out, desc: o.desc });
            }
        } else {
            for o in q.order.iter() {
                let at = self.order_output(&o.e, &names)?;
                if at < 0 {
                    return Err(kind("column"));
                }
                ords.push(BOrd { out: at, desc: o.desc });
            }
        }
        let closed = self.min_ref >= base;
        if outer_min < self.min_ref {
            self.min_ref = outer_min;
        }
        while self.withs.len() > outer_withs {
            self.withs.pop();
        }
        names = header(cols, &names)?;
        Ok(BQuery { uid: uid, closed: closed, rec: rec, cores: cores, ops: ops, ords: ords, names: names, types: types, limit: q.limit, offset: q.offset })
    }

    // The output column an ORDER BY key means, or -1 for an expression.
    fn order_output(&self, e: &Ex, names: &Vec<String>) -> Result<i64, String> {
        match e {
            Ex::Lit(v) => match v {
                Val::Int(n) => {
                    if *n < 1 || *n > names.len() as i64 {
                        return Err(kind("arity"));
                    }
                    Ok(*n - 1)
                }
                _ => Ok(-1),
            },
            Ex::Col(t, n) => {
                if t == "" {
                    let mut i: usize = 0;
                    while i < names.len() {
                        if names[i] == *n {
                            return Ok(i as i64);
                        }
                        i += 1;
                    }
                }
                Ok(-1)
            }
            _ => Ok(-1),
        }
    }

    // Binds a source; its columns go to views.
    fn bind_source(&mut self, s: &Src, views: &mut Vec<ScopeSrc>) -> Result<BSrc, String> {
        let uid = self.uid();
        let mut from: i64 = S_QUERY;
        let mut at: i64 = -1;
        let mut view = ScopeSrc { name: s.alias.clone(), cols: Vec::new(), types: Vec::new() };
        let mut sub: Vec<BQuery> = Vec::new();
        if s.sub.len() == 0 {
            let d = self.find_source(&s.table)?;
            from = d.from;
            at = d.at;
            view.cols = d.src.cols.clone();
            view.types = d.src.types.clone();
        } else {
            // the scope of this query is not pushed yet: its other sources
            // are out of sight, enclosing queries are not
            let q = self.bind_query(&s.sub[0])?;
            view.cols = q.names.clone();
            view.types = q.types.clone();
            sub.push(q);
        }
        let width = view.types.len();
        views.push(view);
        Ok(BSrc {
            join: s.join,
            from: from,
            at: at,
            sub: sub,
            width: width,
            uid: uid,
            on: Vec::new(),
            post: Vec::new(),
            probe: Vec::new(),
            build: Vec::new(),
        })
    }

    fn bind_core(&mut self, c: &Core, order: &Vec<OrdKey>, single: bool) -> Result<BCore, String> {
        let base = self.scopes.len() as i64;
        let outer_min = self.min_ref;
        self.min_ref = 1000000;
        let mut srcs: Vec<BSrc> = Vec::new();
        let mut views: Vec<ScopeSrc> = Vec::new();
        for s in c.srcs.iter() {
            let b = self.bind_source(s, &mut views)?;
            srcs.push(b);
        }
        self.push_scope();
        let top = self.scopes.len() - 1;
        let mut ons: Vec<Vec<BE>> = Vec::new();
        let mut k: usize = 0;
        for view in views {
            self.scopes[top].srcs.push(view);
            let on = self.bind_conds(&c.srcs[k].on)?;
            ons.push(on);
            k += 1;
        }
        let mut cond = self.bind_conds(&c.cond)?;
        let mut group: Vec<BE> = Vec::new();
        let mut gsrc: Vec<usize> = Vec::new();
        let mut gcol: Vec<usize> = Vec::new();
        for g in c.group.iter() {
            let b = self.bind(g)?;
            match &b.e {
                BE::Col(d, s, col) => {
                    if *d == 0 {
                        gsrc.push(*s);
                        gcol.push(*col);
                    }
                }
                _ => {}
            }
            group.push(b.e);
        }
        let mut grouped = c.group.len() > 0 || c.having.len() > 0;
        for it in c.items.iter() {
            if it.star == 0 && has_agg(&it.e, false) {
                grouped = true;
            }
        }
        if single {
            for o in order.iter() {
                if has_agg(&o.e, false) {
                    grouped = true;
                }
            }
        }
        self.scopes[top].gsrc = gsrc;
        self.scopes[top].gcol = gcol;
        self.set_mode(if grouped { M_GROUPED } else { M_PLAIN });
        let having = self.bind_conds(&c.having)?;
        self.scopes[top].win_ok = true;

        let mut items: Vec<BE> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        let mut types: Vec<i64> = Vec::new();
        for it in c.items.iter() {
            if it.star > 0 {
                if it.star == 1 && srcs.len() == 0 {
                    return Err(syntax());
                }
                let mut found = false;
                let mut s: usize = 0;
                while s < srcs.len() {
                    if it.star == 1 || self.scopes[top].srcs[s].name == it.alias {
                        found = true;
                        let mut i: usize = 0;
                        while i < srcs[s].width {
                            let b = self.use_column(top, s, i)?;
                            items.push(b.e);
                            types.push(b.t);
                            names.push(self.scopes[top].srcs[s].cols[i].clone());
                            i += 1;
                        }
                    }
                    s += 1;
                }
                if !found {
                    return Err(kind("table"));
                }
            } else {
                let b = self.bind(&it.e)?;
                let mut name = it.alias.clone();
                if name == "" {
                    name = match &it.e {
                        Ex::Col(_, n) => n.clone(),
                        _ => String::from("?"),
                    };
                }
                items.push(b.e);
                types.push(b.t);
                names.push(name);
            }
        }

        let mut ords: Vec<BOrd> = Vec::new();
        let mut okeys: Vec<BE> = Vec::new();
        if single {
            for o in order.iter() {
                let at = self.order_output(&o.e, &names)?;
                if at < 0 {
                    let b = self.bind(&o.e)?;
                    okeys.push(b.e);
                }
                ords.push(BOrd { out: at, desc: o.desc });
            }
        }
        let sc = self.scopes.pop().unwrap();
        let aggs = sc.aggs;
        let wins = sc.wins;
        let closed = self.min_ref >= base;
        if outer_min < self.min_ref {
            self.min_ref = outer_min;
        }
        cond = self.plan(&mut srcs, ons, cond, closed);
        Ok(BCore {
            srcs: srcs,
            cond: cond,
            grouped: grouped,
            group: group,
            having: having,
            aggs: aggs,
            wins: wins,
            items: items,
            distinct: c.distinct,
            ords: ords,
            okeys: okeys,
            names: names,
            types: types,
        })
    }

    // Moves WHERE conditions down to the join step where they can be judged
    // and turns equalities into hash lookups. Conditions with subqueries (and
    // those after one) stay, so that no cardinality error gets lost.
    // Returns the WHERE conditions left.
    fn plan(&mut self, srcs: &mut Vec<BSrc>, ons: Vec<Vec<BE>>, cond: Vec<BE>, closed: bool) -> Vec<BE> {
        let mut rest: Vec<BE> = Vec::new();
        if srcs.len() == 0 {
            return cond;
        }
        let mut on_sub = false;
        for on in ons.iter() {
            for e in on.iter() {
                if uses_of(e).sub {
                    on_sub = true;
                }
            }
        }
        let mut k: usize = 0;
        for on in ons {
            let mut keep: Vec<BE> = Vec::new();
            for e in on {
                let side = if on_sub { 0 } else { equi_side(&e, k as i64) };
                if side > 0 {
                    add_equi(&mut srcs[k], e, side);
                } else {
                    keep.push(e);
                }
            }
            srcs[k].on = keep;
            k += 1;
        }
        let mut stop = on_sub;
        for e in cond {
            let u = uses_of(&e);
            if u.sub {
                stop = true;
            }
            if stop {
                rest.push(e);
            } else {
                let at: usize = if u.hi < 0 { 0 } else { u.hi as usize };
                let mut side: i64 = 0;
                if srcs[at].join != J_LEFT && (at > 0 || !closed) {
                    side = equi_side(&e, at as i64);
                }
                if side > 0 {
                    add_equi(&mut srcs[at], e, side);
                } else {
                    srcs[at].post.push(e);
                }
            }
        }
        rest
    }

    // ---------------------------------------------------------- evaluation

    // A runtime failure (always `cardinality`) sets self.failed and goes on
    // with NULL; the statement is dropped at its end.
    fn eval(&mut self, e: &BE) -> Val {
        match e {
            BE::Const(v) => v.clone(),
            BE::Col(d, s, c) => {
                let at = self.frames.len() - 1 - *d;
                self.frames[at].t.r[*s].v[*c].clone()
            }
            BE::AggRef(i) => {
                let at = self.frames.len() - 1;
                self.frames[at].aggs.v[*i].clone()
            }
            BE::WinRef(i) => {
                let at = self.frames.len() - 1;
                self.frames[at].wins.v[*i].clone()
            }
            BE::Neg(a) => match self.eval(a) {
                Val::Int(x) => Val::Int(0 - x),
                _ => Val::Null,
            },
            BE::Not(a) => {
                let x = self.eval(a);
                from_truth(negate(truth(&x)))
            }
            BE::Arith(op, a, b) => {
                let x = self.eval(a);
                let y = self.eval(b);
                arith(*op, &x, &y)
            }
            BE::Cmp(op, a, b) => {
                let x = self.eval(a);
                let y = self.eval(b);
                from_truth(compare(*op, &x, &y))
            }
            BE::And(a, b) => {
                let x = self.eval(a);
                let p = truth(&x);
                if p == 0 {
                    return Val::Int(0);
                }
                let y = self.eval(b);
                let q = truth(&y);
                if q == 0 {
                    return Val::Int(0);
                }
                from_truth(if p == 2 || q == 2 { 2 } else { 1 })
            }
            BE::Or(a, b) => {
                let x = self.eval(a);
                let p = truth(&x);
                if p == 1 {
                    return Val::Int(1);
                }
                let y = self.eval(b);
                let q = truth(&y);
                if q == 1 {
                    return Val::Int(1);
                }
                from_truth(if p == 2 || q == 2 { 2 } else { 0 })
            }
            BE::Cat(a, b) => {
                let x = self.eval(a);
                let y = self.eval(b);
                if is_null(&x) || is_null(&y) {
                    return Val::Null;
                }
                let mut s = show(&x);
                s.push_str(&show(&y));
                Val::Text(s)
            }
            BE::IsNull(a, neg) => {
                let x = self.eval(a);
                from_truth(if is_null(&x) != *neg { 1 } else { 0 })
            }
            BE::InList(a, l, neg) => {
                let x = self.eval(a);
                let mut r: i64 = 0;
                for m in l.iter() {
                    let y = self.eval(m);
                    let t = compare(OP_EQ, &x, &y);
                    if t == 1 || (t == 2 && r == 0) {
                        r = t;
                    }
                }
                from_truth(if *neg { negate(r) } else { r })
            }
            BE::InQ(a, q, neg) => {
                let x = self.eval(a);
                let r = self.in_query(&x, q);
                from_truth(if *neg { negate(r) } else { r })
            }
            BE::Between(a, b, c, neg) => {
                let x = self.eval(a);
                let y = self.eval(b);
                let z = self.eval(c);
                let p = compare(OP_GE, &x, &y);
                let q = compare(OP_LE, &x, &z);
                let mut r: i64 = 1;
                if p == 0 || q == 0 {
                    r = 0;
                } else if p == 2 || q == 2 {
                    r = 2;
                }
                from_truth(if *neg { negate(r) } else { r })
            }
            BE::Like(a, b, neg) => {
                let x = self.eval(a);
                let y = self.eval(b);
                if is_null(&x) || is_null(&y) {
                    return Val::Null;
                }
                let hit = like_match(&show(&x), &show(&y));
                from_truth(if hit != *neg { 1 } else { 0 })
            }
            BE::CaseW(conds, vals, other) => {
                let mut i: usize = 0;
                while i < conds.len() {
                    let c = self.eval(&conds[i]);
                    if truth(&c) == 1 {
                        return self.eval(&vals[i]);
                    }
                    i += 1;
                }
                self.eval(other)
            }
            BE::CaseX(x, conds, vals, other) => {
                let v = self.eval(x);
                let mut i: usize = 0;
                while i < conds.len() {
                    let c = self.eval(&conds[i]);
                    if compare(OP_EQ, &v, &c) == 1 {
                        return self.eval(&vals[i]);
                    }
                    i += 1;
                }
                self.eval(other)
            }
            BE::Exists(q) => {
                let r = self.run_query(q);
                from_truth(if r.rows.len() > 0 { 1 } else { 0 })
            }
            BE::Sub(q) => {
                let r = self.run_query(q);
                if r.rows.len() > 1 {
                    self.failed = true;
                }
                if r.rows.len() != 1 {
                    return Val::Null;
                }
                r.rows[0].v[0].clone()
            }
            BE::Func(f, args) => {
                let mut vs: Vec<Val> = Vec::new();
                let mut nulls = false;
                for a in args.iter() {
                    let v = self.eval(a);
                    if is_null(&v) {
                        nulls = true;
                    }
                    vs.push(v);
                }
                if nulls {
                    return Val::Null;
                }
                func(*f, &vs)
            }
            BE::Coalesce(args) => {
                for a in args.iter() {
                    let v = self.eval(a);
                    if !is_null(&v) {
                        return v;
                    }
                }
                Val::Null
            }
            BE::NullIf(a, b) => {
                let x = self.eval(a);
                let y = self.eval(b);
                if compare(OP_EQ, &x, &y) == 1 {
                    return Val::Null;
                }
                x
            }
        }
    }

    fn all_true(&mut self, l: &Vec<BE>) -> bool {
        for e in l.iter() {
            let v = self.eval(e);
            if truth(&v) != 1 {
                return false;
            }
        }
        true
    }

    fn in_query(&mut self, x: &Val, q: &BQuery) -> i64 {
        if !q.closed {
            let r = self.run_query(q);
            let mut res: i64 = 0;
            for m in r.rows.iter() {
                let t = compare(OP_EQ, x, &m.v[0]);
                if t == 1 {
                    return 1;
                }
                if t == 2 {
                    res = 2;
                }
            }
            return res;
        }
        if !self.insets.contains_key(&q.uid) {
            let r = self.run_query(q);
            let mut m: HashMap<String, bool> = HashMap::new();
            let mut has_null = false;
            for y in r.rows.iter() {
                if is_null(&y.v[0]) {
                    has_null = true;
                } else {
                    m.insert(key_of(&y.v[0]), true);
                }
            }
            let n = r.rows.len() as i64;
            self.insets.insert(q.uid, Rc::new(InSet { m: m, has_null: has_null, n: n }));
        }
        match self.insets.get(&q.uid) {
            Some(set) => {
                if set.n == 0 {
                    return 0;
                }
                if is_null(x) {
                    return 2;
                }
                if set.m.contains_key(&key_of(x)) {
                    return 1;
                }
                if set.has_null {
                    2
                } else {
                    0
                }
            }
            None => 0,
        }
    }

    // ---------------------------------------------------------- queries

    fn run_query(&mut self, q: &BQuery) -> Rc<RowSet> {
        if q.closed {
            if let Some(r) = self.results.get(&q.uid) {
                return Rc::clone(r);
            }
        }
        if q.rec {
            return self.run_recursive(q);
        }
        let first = self.run_core(&q.cores[0]);
        let mut rows = first.rows;
        let keys = first.keys;
        let mut i: usize = 1;
        while i < q.cores.len() {
            let next = self.run_core(&q.cores[i]);
            rows = set_op(q.ops[i - 1], &rows, &next.rows);
            i += 1;
        }
        if q.ords.len() > 0 {
            let single = q.cores.len() == 1;
            let mut ents: Vec<Ent> = Vec::new();
            let mut j: usize = 0;
            while j < rows.len() {
                let mut kv: Vec<Val> = Vec::new();
                let mut at: usize = 0;
                for o in q.ords.iter() {
                    if o.out >= 0 {
                        kv.push(rows[j].v[o.out as usize].clone());
                    } else if single {
                        kv.push(keys[j].v[at].clone());
                        at += 1;
                    }
                }
                ents.push(Ent { row: Rc::clone(&rows[j]), key: Rc::new(Row { v: kv }) });
                j += 1;
            }
            sort_rows(&mut ents, &q.ords);
            let mut sorted_rows: Vec<Rc<Row>> = Vec::new();
            for e in ents.iter() {
                sorted_rows.push(Rc::clone(&e.row));
            }
            rows = sorted_rows;
        }
        if q.limit >= 0 {
            let mut cut: Vec<Rc<Row>> = Vec::new();
            let mut j: i64 = q.offset;
            while j < rows.len() as i64 && j - q.offset < q.limit {
                cut.push(Rc::clone(&rows[j as usize]));
                j += 1;
            }
            rows = cut;
        }
        let res = Rc::new(RowSet { rows: rows });
        if q.closed {
            self.results.insert(q.uid, Rc::clone(&res));
        }
        res
    }

    // `first UNION [ALL] step`: step runs on the new rows until none come.
    fn run_recursive(&mut self, q: &BQuery) -> Rc<RowSet> {
        let all = q.ops[0] == SET_UNION_ALL;
        let mut seen: HashMap<String, bool> = HashMap::new();
        let mut rows: Vec<Rc<Row>> = Vec::new();
        let mut step: usize = 0;
        let mut go = true;
        while go {
            let got = self.run_core(&q.cores[step]);
            let mut fresh: Vec<Rc<Row>> = Vec::new();
            for r in got.rows.iter() {
                let mut is_new = true;
                if !all {
                    let k = row_key(r);
                    is_new = !seen.contains_key(&k);
                    if is_new {
                        seen.insert(k, true);
                    }
                }
                if is_new {
                    rows.push(Rc::clone(r));
                    fresh.push(Rc::clone(r));
                }
            }
            step = 1;
            // after a failure the values are not right and might never end
            go = fresh.len() > 0 && !self.failed;
            self.work.insert(q.uid, Rc::new(RowSet { rows: fresh }));
        }
        let res = Rc::new(RowSet { rows: rows });
        self.results.insert(q.uid, Rc::clone(&res));
        res
    }

    fn source_rows(&mut self, s: &BSrc) -> Rc<RowSet> {
        if s.from == S_TABLE {
            return self.scan_table(s.at);
        }
        if s.from == S_DEF {
            let q = Rc::clone(&self.defs[s.at as usize]);
            return self.run_query(&q);
        }
        if s.from == S_WORK {
            if let Some(r) = self.work.get(&s.at) {
                return Rc::clone(r);
            }
        }
        self.run_query(&s.sub[0])
    }

    fn scan_table(&mut self, ti: i64) -> Rc<RowSet> {
        if let Some(r) = self.scans.get(&ti) {
            return Rc::clone(r);
        }
        let mut rows: Vec<Rc<Row>> = Vec::new();
        for r in self.tables[ti as usize].rows.iter() {
            rows.push(Rc::clone(r));
        }
        let res = Rc::new(RowSet { rows: rows });
        self.scans.insert(ti, Rc::clone(&res));
        res
    }

    fn push_frame(&mut self) {
        let none = Rc::new(Row { v: Vec::new() });
        self.frames.push(Frame { t: Rc::new(Tup { r: Vec::new() }), aggs: Rc::clone(&none), wins: none });
    }

    // Puts the query at one of its rows.
    fn load_frame(&mut self, f: &Frame) {
        let top = self.frames.len() - 1;
        self.frames[top].t = Rc::clone(&f.t);
        self.frames[top].aggs = Rc::clone(&f.aggs);
        self.frames[top].wins = Rc::clone(&f.wins);
    }

    fn set_frame(&mut self, t: Rc<Tup>) {
        let top = self.frames.len() - 1;
        self.frames[top].t = t;
    }

    // The joined key of a list of expressions; "" when one is NULL.
    fn join_key(&mut self, l: &Vec<BE>) -> String {
        let mut k = String::new();
        for e in l.iter() {
            let v = self.eval(e);
            if is_null(&v) {
                return String::new();
            }
            k.push_str(&key_of(&v));
        }
        k
    }

    fn index_for(&mut self, s: &BSrc, at: usize, set: &Rc<RowSet>) -> Rc<Index> {
        let stable = s.from == S_TABLE || s.from == S_DEF || (s.from == S_QUERY && s.sub[0].closed);
        if stable {
            if let Some(ix) = self.indexes.get(&s.uid) {
                return Rc::clone(ix);
            }
        }
        let mut m: HashMap<String, i64> = HashMap::new();
        let mut lists: Vec<Vec<i64>> = Vec::new();
        let mut pre: Vec<Rc<Row>> = Vec::new();
        let blank = Rc::new(Row { v: Vec::new() });
        let mut b: usize = 0;
        while b < at {
            pre.push(Rc::clone(&blank));
            b += 1;
        }
        let empty = Rc::new(Tup { r: pre });
        let mut i: usize = 0;
        while i < set.rows.len() {
            self.set_frame(extend(&empty, &set.rows[i]));
            let k = self.join_key(&s.build);
            if k != "" {
                let g: i64 = match m.get(&k) {
                    Some(x) => *x,
                    None => -1,
                };
                if g >= 0 {
                    lists[g as usize].push(i as i64);
                } else {
                    m.insert(k, lists.len() as i64);
                    lists.push(vec![i as i64]);
                }
            }
            i += 1;
        }
        let ix = Rc::new(Index { m: m, lists: lists });
        if stable {
            self.indexes.insert(s.uid, Rc::clone(&ix));
        }
        ix
    }

    // Joins row r to the tuple; true when ON holds.
    fn try_pair(&mut self, s: &BSrc, t: &Rc<Tup>, r: &Rc<Row>, out: &mut Vec<Rc<Tup>>) -> bool {
        let nt = extend(t, r);
        self.set_frame(Rc::clone(&nt));
        if !self.all_true(&s.on) {
            return false;
        }
        if self.all_true(&s.post) {
            out.push(nt);
        }
        true
    }

    // The joined and filtered rows. The frame of the query is on top.
    fn join_sources(&mut self, c: &BCore, sets: &Vec<Rc<RowSet>>) -> Vec<Rc<Tup>> {
        let mut cur: Vec<Rc<Tup>> = vec![Rc::new(Tup { r: Vec::new() })];
        let mut k: usize = 0;
        while k < c.srcs.len() {
            let s = &c.srcs[k];
            let set = &sets[k];
            let mut next: Vec<Rc<Tup>> = Vec::new();
            let hashed = s.probe.len() > 0;
            let mut ixs: Vec<Rc<Index>> = Vec::new();
            if hashed && cur.len() > 0 {
                let ix = self.index_for(s, k, set);
                ixs.push(ix);
            }
            let mut nulls: Vec<Val> = Vec::new();
            let mut w: usize = 0;
            while w < s.width {
                nulls.push(Val::Null);
                w += 1;
            }
            let null_row = Rc::new(Row { v: nulls });
            for t in cur.iter() {
                let mut matched = false;
                if hashed {
                    self.set_frame(Rc::clone(t));
                    let key = self.join_key(&s.probe);
                    let g: i64 = match ixs[0].m.get(&key) {
                        Some(x) => *x,
                        None => -1,
                    };
                    if g >= 0 {
                        for j in ixs[0].lists[g as usize].iter() {
                            if self.try_pair(s, t, &set.rows[*j as usize], &mut next) {
                                matched = true;
                            }
                        }
                    }
                } else {
                    for r in set.rows.iter() {
                        if self.try_pair(s, t, r, &mut next) {
                            matched = true;
                        }
                    }
                }
                if s.join == J_LEFT && !matched {
                    let nt = extend(t, &null_row);
                    self.set_frame(Rc::clone(&nt));
                    if self.all_true(&s.post) {
                        next.push(nt);
                    }
                }
            }
            cur = next;
            k += 1;
        }
        if c.cond.len() == 0 {
            return cur;
        }
        let mut kept: Vec<Rc<Tup>> = Vec::new();
        for t in cur.iter() {
            self.set_frame(Rc::clone(t));
            if self.all_true(&c.cond) {
                kept.push(Rc::clone(t));
            }
        }
        kept
    }

    fn aggregate(&mut self, a: &AggSpec, tups: &Vec<Rc<Tup>>) -> Val {
        if a.f == A_STAR {
            return Val::Int(tups.len() as i64);
        }
        let mut n: i64 = 0;
        let mut sum: i64 = 0;
        let mut best = Val::Null;
        let mut seen: HashMap<String, bool> = HashMap::new();
        for t in tups.iter() {
            self.set_frame(Rc::clone(t));
            let v = self.eval(&a.arg);
            if !is_null(&v) {
                if a.distinct {
                    let k = key_of(&v);
                    if !seen.contains_key(&k) {
                        seen.insert(k, true);
                        n += 1;
                    }
                } else {
                    n += 1;
                }
                if a.f == A_SUM || a.f == A_AVG {
                    sum += int_of(&v);
                } else if a.f == A_MIN {
                    if is_null(&best) || cmp_val(&v, &best) == Ordering::Less {
                        best = v;
                    }
                } else if a.f == A_MAX {
                    if is_null(&best) || cmp_val(&v, &best) == Ordering::Greater {
                        best = v;
                    }
                }
            }
        }
        if a.f == A_COUNT {
            return Val::Int(n);
        }
        if a.f == A_MIN || a.f == A_MAX {
            return best;
        }
        if n == 0 {
            return Val::Null;
        }
        Val::Int(if a.f == A_SUM { sum } else { sum / n })
    }

    // Adds the output row (and its ORDER BY expressions) of the current frame.
    fn emit(&mut self, c: &BCore, seen: &mut HashMap<String, bool>, out: &mut CoreOut) {
        let mut v: Vec<Val> = Vec::new();
        for e in c.items.iter() {
            let x = self.eval(e);
            v.push(x);
        }
        let row = Rc::new(Row { v: v });
        if c.distinct {
            let k = row_key(&row);
            if seen.contains_key(&k) {
                return;
            }
            seen.insert(k, true);
        }
        if c.okeys.len() > 0 {
            let mut kv: Vec<Val> = Vec::new();
            for e in c.okeys.iter() {
                let x = self.eval(e);
                kv.push(x);
            }
            out.keys.push(Rc::new(Row { v: kv }));
        }
        out.rows.push(row);
    }

    // Gives every row the values of the window functions.
    fn run_windows(&mut self, wins: &Vec<WinSpec>, rows: &mut Vec<Frame>) {
        let mut vals: Vec<Row> = Vec::new();
        for w in wins.iter() {
            let v = self.run_window(w, rows);
            vals.push(Row { v: v });
        }
        let mut i: usize = 0;
        while i < rows.len() {
            let mut v: Vec<Val> = Vec::new();
            for c in vals.iter() {
                v.push(c.v[i].clone());
            }
            rows[i].wins = Rc::new(Row { v: v });
            i += 1;
        }
    }

    // The values of one window function, in the order of rows.
    fn run_window(&mut self, w: &WinSpec, rows: &Vec<Frame>) -> Vec<Val> {
        let mut sorted: Vec<WinRow> = Vec::new();
        let mut out: Vec<Val> = Vec::new();
        let mut parts: HashMap<String, i64> = HashMap::new();
        let mut i: usize = 0;
        while i < rows.len() {
            self.load_frame(&rows[i]);
            let mut k = String::new();
            for e in w.part.iter() {
                let v = self.eval(e);
                k.push_str(&key_of(&v));
            }
            let mut part: i64 = match parts.get(&k) {
                Some(x) => *x,
                None => -1,
            };
            if part < 0 {
                part = parts.len() as i64;
                parts.insert(k, part);
            }
            let mut kv: Vec<Val> = Vec::new();
            for e in w.okeys.iter() {
                let v = self.eval(e);
                kv.push(v);
            }
            let x = self.eval(&w.arg);
            sorted.push(WinRow { part: part, at: i, key: Row { v: kv }, x: x });
            out.push(Val::Null);
            i += 1;
        }
        sort_window(&mut sorted, &w.desc);
        let mut from: usize = 0;
        while from < sorted.len() {
            let mut to = from + 1;
            while to < sorted.len() && sorted[to].part == sorted[from].part {
                to += 1;
            }
            if w.f >= W_ROW_NUMBER && w.f <= W_LEAD {
                self.place_values(w, rows, &sorted, from, to, &mut out);
            } else {
                frame_values(w, &sorted, from, to, &mut out);
            }
            from = to;
        }
        out
    }

    // The functions of a row's place in its partition, sorted[from..to].
    fn place_values(&mut self, w: &WinSpec, rows: &Vec<Frame>, sorted: &Vec<WinRow>, from: usize, to: usize, out: &mut Vec<Val>) {
        let n = (to - from) as i64;
        let mut rank: i64 = 1;
        let mut dense: i64 = 1;
        let mut i: i64 = 0;
        while i < n {
            let p = from + i as usize;
            let at = sorted[p].at;
            if i > 0 && cmp_keys(&sorted[p - 1].key, &sorted[p].key, &w.desc) != Ordering::Equal {
                rank = i + 1;
                dense += 1;
            }
            if w.f == W_LAG || w.f == W_LEAD {
                let j = if w.f == W_LAG { i - w.n } else { i + w.n };
                if j >= 0 && j < n {
                    out[at] = sorted[from + j as usize].x.clone();
                } else {
                    self.load_frame(&rows[at]);
                    let d = self.eval(&w.other);
                    out[at] = d;
                }
            } else if w.f == W_ROW_NUMBER {
                out[at] = Val::Int(i + 1);
            } else if w.f == W_RANK {
                out[at] = Val::Int(rank);
            } else if w.f == W_DENSE_RANK {
                out[at] = Val::Int(dense);
            } else {
                out[at] = Val::Int(ntile(i, n, w.n));
            }
            i += 1;
        }
    }

    fn run_core(&mut self, c: &BCore) -> CoreOut {
        // sources first: they do not see this query's frame
        let mut sets: Vec<Rc<RowSet>> = Vec::new();
        for s in c.srcs.iter() {
            let r = self.source_rows(s);
            sets.push(r);
        }
        self.push_frame();
        let tups = self.join_sources(c, &sets);
        // the rows after WHERE, GROUP BY and HAVING
        let mut rows: Vec<Frame> = Vec::new();
        let none = Rc::new(Row { v: Vec::new() });
        if !c.grouped {
            for t in tups.iter() {
                rows.push(Frame { t: Rc::clone(t), aggs: Rc::clone(&none), wins: Rc::clone(&none) });
            }
        } else {
            let mut groups: Vec<Vec<Rc<Tup>>> = Vec::new();
            if c.group.len() == 0 {
                groups.push(tups);
            } else {
                let mut at: HashMap<String, i64> = HashMap::new();
                for t in tups.iter() {
                    self.set_frame(Rc::clone(t));
                    let mut k = String::new();
                    for g in c.group.iter() {
                        let v = self.eval(g);
                        k.push_str(&key_of(&v));
                    }
                    let i: i64 = match at.get(&k) {
                        Some(x) => *x,
                        None => -1,
                    };
                    if i >= 0 {
                        groups[i as usize].push(Rc::clone(t));
                    } else {
                        at.insert(k, groups.len() as i64);
                        groups.push(vec![Rc::clone(t)]);
                    }
                }
            }
            for g in groups.iter() {
                let mut av: Vec<Val> = Vec::new();
                for a in c.aggs.iter() {
                    let v = self.aggregate(a, g);
                    av.push(v);
                }
                // without rows no column is used
                let t = if g.len() > 0 { Rc::clone(&g[0]) } else { Rc::new(Tup { r: Vec::new() }) };
                let row = Frame { t: t, aggs: Rc::new(Row { v: av }), wins: Rc::clone(&none) };
                self.load_frame(&row);
                if self.all_true(&c.having) {
                    rows.push(row);
                }
            }
        }
        if c.wins.len() > 0 {
            self.run_windows(&c.wins, &mut rows);
        }
        let mut out = CoreOut { rows: Vec::new(), keys: Vec::new() };
        let mut seen: HashMap<String, bool> = HashMap::new();
        for row in rows.iter() {
            self.load_frame(row);
            self.emit(c, &mut seen, &mut out);
        }
        self.frames.pop();
        out
    }

    // ---------------------------------------------------------- statements

    fn exec(&mut self, s: &Stmt) -> Result<String, String> {
        self.reset();
        match s {
            Stmt::Begin => {
                if self.in_tx {
                    return Err(kind("transaction"));
                }
                self.snap = copy_tables(&self.tables);
                self.snap_views = copy_views(&self.views);
                self.in_tx = true;
                Ok(kind("ok"))
            }
            Stmt::Commit => {
                if !self.in_tx {
                    return Err(kind("transaction"));
                }
                self.snap = Vec::new();
                self.snap_views = Vec::new();
                self.in_tx = false;
                Ok(kind("ok"))
            }
            Stmt::Rollback => {
                if !self.in_tx {
                    return Err(kind("transaction"));
                }
                self.tables = copy_tables(&self.snap);
                self.views = copy_views(&self.snap_views);
                self.snap = Vec::new();
                self.snap_views = Vec::new();
                self.in_tx = false;
                Ok(kind("ok"))
            }
            Stmt::Create(t, cols) => self.create(t, cols),
            Stmt::DropT(t) => {
                let ti = self.need_table(t)?;
                self.tables.remove(ti);
                Ok(kind("ok"))
            }
            Stmt::CreateView(v, cols, q) => {
                self.need_free(v)?;
                self.define_view(v, cols, q)?;
                self.views.push(View { name: v.clone(), cols: cols.clone(), q: Rc::clone(q) });
                Ok(kind("ok"))
            }
            Stmt::DropView(v) => {
                let vi = self.view_index(v);
                if vi < 0 {
                    return Err(kind("table"));
                }
                self.views.remove(vi as usize);
                Ok(kind("ok"))
            }
            Stmt::InsertV(t, cols, rows) => self.insert_values(t, cols, rows),
            Stmt::InsertQ(t, cols, q) => self.insert_query(t, cols, q),
            Stmt::Update(t, cols, exprs, w) => self.update(t, cols, exprs, w),
            Stmt::Delete(t, w) => self.delete(t, w),
            Stmt::Select(q) => self.select(q),
        }
    }

    fn select(&mut self, q: &Query) -> Result<String, String> {
        let b = self.bind_query(q)?;
        let r = self.run_query(&b);
        if self.failed {
            return Err(kind("cardinality"));
        }
        let mut lines: Vec<String> = Vec::new();
        lines.push(b.names.join("|"));
        for row in r.rows.iter() {
            let mut line = String::new();
            let mut i: usize = 0;
            while i < row.v.len() {
                if i > 0 {
                    line.push_str("|");
                }
                line.push_str(&show(&row.v[i]));
                i += 1;
            }
            lines.push(line);
        }
        lines.push(format!("({} rows)", r.rows.len()));
        Ok(lines.join("\n"))
    }

    fn create(&mut self, t: &str, cols: &Vec<ColDef>) -> Result<String, String> {
        self.need_free(t)?;
        let mut idx: Vec<KeySet> = Vec::new();
        let mut names: HashMap<String, bool> = HashMap::new();
        for c in cols.iter() {
            if c.t == TY_BAD {
                return Err(kind("type"));
            }
            let key = format!("c:{}", c.name);
            if names.contains_key(&key) {
                return Err(kind("column"));
            }
            names.insert(key, true);
            idx.push(KeySet { m: HashMap::new() });
        }
        self.tables.push(Table { name: t.to_string(), cols: cols.clone(), rows: Vec::new(), idx: idx, idx_ok: true });
        Ok(kind("ok"))
    }

    // The columns an INSERT or UPDATE names, as positions.
    fn target_columns(&self, ti: usize, cols: &Vec<String>) -> Result<Vec<usize>, String> {
        let mut out: Vec<usize> = Vec::new();
        for c in cols.iter() {
            let at = self.need_column(ti, c)?;
            if out.contains(&at) {
                return Err(kind("column"));
            }
            out.push(at);
        }
        if cols.len() == 0 {
            let mut i: usize = 0;
            while i < self.tables[ti].cols.len() {
                out.push(i);
                i += 1;
            }
        }
        Ok(out)
    }

    // A full row: the given values in their columns, defaults elsewhere.
    fn full_row(&self, ti: usize, cols: &Vec<usize>, vals: &Vec<Val>) -> Rc<Row> {
        let mut v: Vec<Val> = Vec::new();
        for c in self.tables[ti].cols.iter() {
            v.push(c.def.clone());
        }
        let mut i: usize = 0;
        while i < cols.len() {
            v[cols[i]] = vals[i].clone();
            i += 1;
        }
        Rc::new(Row { v: v })
    }

    fn insert_values(&mut self, t: &str, names: &Vec<String>, rows: &Vec<Vec<Ex>>) -> Result<String, String> {
        let ti = self.need_table(t)?;
        let cols = self.target_columns(ti, names)?;
        let mut bound: Vec<Vec<BE>> = Vec::new();
        for r in rows.iter() {
            if r.len() != cols.len() {
                return Err(kind("arity"));
            }
            let mut b: Vec<BE> = Vec::new();
            let mut i: usize = 0;
            while i < r.len() {
                let ty = self.tables[ti].cols[cols[i]].t;
                let e = self.bind_typed(&r[i], ty)?;
                b.push(e);
                i += 1;
            }
            bound.push(b);
        }
        let mut fresh: Vec<Rc<Row>> = Vec::new();
        for r in bound.iter() {
            let mut vals: Vec<Val> = Vec::new();
            for e in r.iter() {
                let v = self.eval(e);
                vals.push(v);
            }
            fresh.push(self.full_row(ti, &cols, &vals));
        }
        self.add_rows(ti, &fresh)
    }

    fn insert_query(&mut self, t: &str, names: &Vec<String>, q: &Query) -> Result<String, String> {
        let ti = self.need_table(t)?;
        let cols = self.target_columns(ti, names)?;
        let b = self.bind_query(q)?;
        if b.types.len() != cols.len() {
            return Err(kind("arity"));
        }
        let mut i: usize = 0;
        while i < cols.len() {
            want(b.types[i], self.tables[ti].cols[cols[i]].t)?;
            i += 1;
        }
        let r = self.run_query(&b);
        let mut fresh: Vec<Rc<Row>> = Vec::new();
        for row in r.rows.iter() {
            fresh.push(self.full_row(ti, &cols, &row.v));
        }
        self.add_rows(ti, &fresh)
    }

    fn ensure_index(&mut self, ti: usize) {
        if self.tables[ti].idx_ok {
            return;
        }
        let mut c: usize = 0;
        while c < self.tables[ti].cols.len() {
            let mut m: HashMap<String, bool> = HashMap::new();
            if self.tables[ti].cols[c].uniq {
                for r in self.tables[ti].rows.iter() {
                    if !is_null(&r.v[c]) {
                        m.insert(key_of(&r.v[c]), true);
                    }
                }
            }
            self.tables[ti].idx[c] = KeySet { m: m };
            c += 1;
        }
        self.tables[ti].idx_ok = true;
    }

    fn add_rows(&mut self, ti: usize, fresh: &Vec<Rc<Row>>) -> Result<String, String> {
        if self.failed {
            return Err(kind("cardinality"));
        }
        self.ensure_index(ti);
        let width = self.tables[ti].cols.len();
        let mut bad = false;
        // keys of the new rows, per column, kept apart until all rows pass
        let mut c: usize = 0;
        let mut added: Vec<HashMap<String, bool>> = Vec::new();
        while c < width {
            let notnull = self.tables[ti].cols[c].notnull;
            let uniq = self.tables[ti].cols[c].uniq;
            let mut m: HashMap<String, bool> = HashMap::new();
            if notnull || uniq {
                for r in fresh.iter() {
                    if is_null(&r.v[c]) {
                        if notnull {
                            bad = true;
                        }
                    } else if uniq {
                        let k = key_of(&r.v[c]);
                        if m.contains_key(&k) || self.tables[ti].idx[c].m.contains_key(&k) {
                            bad = true;
                        }
                        m.insert(k, true);
                    }
                }
            }
            added.push(m);
            c += 1;
        }
        if bad {
            return Err(kind("constraint"));
        }
        c = 0;
        while c < width {
            if self.tables[ti].cols[c].uniq {
                for r in fresh.iter() {
                    if !is_null(&r.v[c]) {
                        self.tables[ti].idx[c].m.insert(key_of(&r.v[c]), true);
                    }
                }
            }
            c += 1;
        }
        for r in fresh.iter() {
            self.tables[ti].rows.push(Rc::clone(r));
        }
        Ok(format!("inserted {}", fresh.len()))
    }

    // The scope of UPDATE and DELETE: the table's own row.
    fn row_scope(&mut self, ti: usize, t: &str) {
        self.push_scope();
        let view = self.table_scope_src(ti, t);
        self.scopes[0].srcs.push(view);
        self.push_frame();
    }

    fn update(&mut self, t: &str, names: &Vec<String>, exprs: &Vec<Ex>, w: &Vec<Ex>) -> Result<String, String> {
        let ti = self.need_table(t)?;
        let cols = self.target_columns(ti, names)?;
        self.row_scope(ti, t);
        let mut bound: Vec<BE> = Vec::new();
        let mut i: usize = 0;
        while i < cols.len() {
            let ty = self.tables[ti].cols[cols[i]].t;
            let e = self.bind_typed(&exprs[i], ty)?;
            bound.push(e);
            i += 1;
        }
        let cond = self.bind_conds(w)?;
        let old = self.scan_table(ti as i64);
        let mut rows: Vec<Rc<Row>> = Vec::new();
        let mut n: i64 = 0;
        let mut bad = false;
        for r in old.rows.iter() {
            self.set_frame(Rc::new(Tup { r: vec![Rc::clone(r)] }));
            if self.all_true(&cond) {
                n += 1;
                let mut v: Vec<Val> = r.v.clone();
                let mut j: usize = 0;
                while j < cols.len() {
                    let x = self.eval(&bound[j]);
                    if is_null(&x) && self.tables[ti].cols[cols[j]].notnull {
                        bad = true;
                    }
                    v[cols[j]] = x;
                    j += 1;
                }
                rows.push(Rc::new(Row { v: v }));
            } else {
                rows.push(Rc::clone(r));
            }
        }
        if self.failed {
            return Err(kind("cardinality"));
        }
        let mut touched = false;
        for c in cols.iter() {
            if self.tables[ti].cols[*c].uniq {
                touched = true;
                let mut m: HashMap<String, bool> = HashMap::new();
                for r in rows.iter() {
                    if !is_null(&r.v[*c]) {
                        let k = key_of(&r.v[*c]);
                        if m.contains_key(&k) {
                            bad = true;
                        }
                        m.insert(k, true);
                    }
                }
            }
        }
        if bad {
            return Err(kind("constraint"));
        }
        self.tables[ti].rows = rows;
        if touched {
            self.tables[ti].idx_ok = false;
        }
        Ok(format!("updated {}", n))
    }

    fn delete(&mut self, t: &str, w: &Vec<Ex>) -> Result<String, String> {
        let ti = self.need_table(t)?;
        self.row_scope(ti, t);
        let cond = self.bind_conds(w)?;
        let old = self.scan_table(ti as i64);
        let mut rows: Vec<Rc<Row>> = Vec::new();
        let mut n: i64 = 0;
        for r in old.rows.iter() {
            self.set_frame(Rc::new(Tup { r: vec![Rc::clone(r)] }));
            if self.all_true(&cond) {
                n += 1;
            } else {
                rows.push(Rc::clone(r));
            }
        }
        if self.failed {
            return Err(kind("cardinality"));
        }
        if n > 0 {
            self.tables[ti].rows = rows;
            self.tables[ti].idx_ok = false;
        }
        Ok(format!("deleted {}", n))
    }
}

// The functions over a frame, for the partition sorted[from..to]. Both ends of
// the frame only move forward from row to row. out holds NULL so far.
fn frame_values(w: &WinSpec, sorted: &Vec<WinRow>, from: usize, to: usize, out: &mut Vec<Val>) {
    let n = (to - from) as i64;
    // the number and the sum of the values before each place
    let mut counts: Vec<i64> = vec![0];
    let mut sums: Vec<i64> = vec![0];
    let mut count: i64 = 0;
    let mut sum: i64 = 0;
    let mut p = from;
    while p < to {
        if !is_null(&sorted[p].x) {
            count += 1;
            sum += int_of(&sorted[p].x);
        }
        counts.push(count);
        sums.push(sum);
        p += 1;
    }
    // MIN and MAX: the places, from index head on, that are or may become the
    // best of the frame, best first
    let better = if w.f == A_MIN { Ordering::Less } else { Ordering::Greater };
    let mut best: Vec<i64> = Vec::new();
    let mut head: usize = 0;
    let mut next: i64 = 0;
    let mut peer_end: i64 = 0;
    let mut i: i64 = 0;
    while i < n {
        if i == peer_end {
            peer_end += 1;
            while peer_end < n && cmp_keys(&sorted[from + i as usize].key, &sorted[from + peer_end as usize].key, &w.desc) == Ordering::Equal {
                peer_end += 1;
            }
        }
        let lo = frame_edge(w.lo, i, peer_end, n, 0);
        let hi = frame_edge(w.hi, i, peer_end, n, 1);
        let at = sorted[from + i as usize].at;
        if w.f == A_MIN || w.f == A_MAX {
            while next < hi {
                let x = &sorted[from + next as usize].x;
                if !is_null(x) {
                    while best.len() > head && cmp_val(&sorted[from + best[best.len() - 1] as usize].x, x) != better {
                        best.pop();
                    }
                    best.push(next);
                }
                next += 1;
            }
            while head < best.len() && best[head] < lo {
                head += 1;
            }
            if head < best.len() {
                out[at] = sorted[from + best[head] as usize].x.clone();
            }
        } else if lo >= hi {
            if w.f == A_STAR || w.f == A_COUNT {
                out[at] = Val::Int(0);
            }
        } else if w.f == A_STAR {
            out[at] = Val::Int(hi - lo);
        } else if w.f == W_FIRST {
            out[at] = sorted[from + lo as usize].x.clone();
        } else if w.f == W_LAST {
            out[at] = sorted[from + hi as usize - 1].x.clone();
        } else {
            let c = counts[hi as usize] - counts[lo as usize];
            let t = sums[hi as usize] - sums[lo as usize];
            if w.f == A_COUNT {
                out[at] = Val::Int(c);
            } else if c > 0 {
                out[at] = Val::Int(if w.f == A_SUM { t } else { t / c });
            }
        }
        i += 1;
    }
}

fn extend(t: &Tup, r: &Rc<Row>) -> Rc<Tup> {
    let mut v: Vec<Rc<Row>> = Vec::new();
    for x in t.r.iter() {
        v.push(Rc::clone(x));
    }
    v.push(Rc::clone(r));
    Rc::new(Tup { r: v })
}

fn int_of(v: &Val) -> i64 {
    match v {
        Val::Int(i) => *i,
        _ => 0,
    }
}

fn arith(op: i64, a: &Val, b: &Val) -> Val {
    if is_null(a) || is_null(b) {
        return Val::Null;
    }
    let x = int_of(a);
    let y = int_of(b);
    if op == OP_ADD {
        return Val::Int(x + y);
    }
    if op == OP_SUB {
        return Val::Int(x - y);
    }
    if op == OP_MUL {
        return Val::Int(x * y);
    }
    if y == 0 {
        return Val::Null;
    }
    if op == OP_DIV {
        return Val::Int(x / y);
    }
    Val::Int(x % y)
}

// 0 false, 1 true, 2 unknown
fn compare(op: i64, a: &Val, b: &Val) -> i64 {
    if is_null(a) || is_null(b) {
        return 2;
    }
    let o = cmp_val(a, b);
    let less = o == Ordering::Less;
    let equal = o == Ordering::Equal;
    let r = if op == OP_EQ {
        equal
    } else if op == OP_NE {
        !equal
    } else if op == OP_LT {
        less
    } else if op == OP_LE {
        less || equal
    } else if op == OP_GT {
        !less && !equal
    } else {
        !less
    };
    if r {
        1
    } else {
        0
    }
}

fn func(f: i64, v: &Vec<Val>) -> Val {
    if f == F_ABS {
        let x = int_of(&v[0]);
        return Val::Int(if x < 0 { 0 - x } else { x });
    }
    let s = show(&v[0]);
    if f == F_LENGTH {
        return Val::Int(s.len() as i64);
    }
    if f == F_UPPER {
        return Val::Text(s.to_ascii_uppercase());
    }
    if f == F_LOWER {
        return Val::Text(s.to_ascii_lowercase());
    }
    let n = s.len() as i64;
    let from = int_of(&v[1]) - 1;
    let len = int_of(&v[2]);
    if from < 0 || from >= n || len <= 0 {
        return Val::Text(String::new());
    }
    let stop = if from + len > n { n } else { from + len };
    let part: String = s[from as usize..stop as usize].to_string();
    Val::Text(part)
}

fn read_input() -> String {
    let s: string = ranger::native!(
        rust: std::fs::read_to_string("input.sql").unwrap_or_default(),
        es6: "require('fs').readFileSync('input.sql', 'utf8')",
        go: "func() string {{ b, _ := os.ReadFile(\"input.sql\"); return string(b) }}()",
        cpp: "[]() {{ std::ifstream f(\"input.sql\"); return std::string(std::istreambuf_iterator<char>(f), std::istreambuf_iterator<char>()); }}()",
        python: "open(\"input.sql\", encoding=\"utf-8\").read()",
        php: "file_get_contents(\"input.sql\")",
        java7: "((java.util.function.Supplier<String>) () -> {{ try {{ return new String(java.nio.file.Files.readAllBytes(java.nio.file.Paths.get(\"input.sql\"))); }} catch (java.io.IOException e) {{ return \"\"; }} }}).get()",
    );
    s
}

fn main() {
    let src = read_input();
    let mut p = Parser { toks: lex(&src), i: 0 };
    let mut db = Engine::new();
    let mut out: Vec<String> = Vec::new();
    while p.toks[p.i].k != T_EOF {
        if !p.sym(";") {
            let res = match p.statement() {
                Ok(s) => db.exec(&s),
                Err(e) => Err(e),
            };
            match res {
                Ok(text) => out.push(text),
                Err(e) => out.push(format!("error: {}", e)),
            }
            p.skip_statement();
        }
    }
    if out.len() > 0 {
        println!("{}", out.join("\n"));
    }
}
