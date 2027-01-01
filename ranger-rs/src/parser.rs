//! Tokens to `ast`; every `syntax` error.
use ranger::prelude::*;
use std::rc::Rc;

use crate::ast::*;
use crate::lexer::{tokenize, utf8, Tok, Token};
use crate::value::{text, Op, Ty, Value};

/// The level of an operand of `||`.
const UNARY_LEVEL: int = 8;

/// `src` has the bytes of the script; `start` is the first token of the last
/// statement read.
pub struct Parser {
    src: Vec<u8>,
    toks: Vec<Token>,
    pos: usize,
    start: usize,
}

fn syntax() -> string {
    "syntax".to_string()
}

fn need(ok: bool) -> Result<bool, string> {
    if ok {
        Ok(true)
    } else {
        Err(syntax())
    }
}

impl Parser {
    pub fn new(src: &str) -> Parser {
        Parser { src: src.as_bytes().to_vec(), toks: tokenize(src), pos: 0, start: 0 }
    }

    // ---- tokens

    fn is(&self, kind: Tok, text: &str) -> bool {
        self.toks[self.pos].kind == kind && self.toks[self.pos].text == text
    }

    fn is_word(&self, word: &str) -> bool {
        self.is(Tok::Keyword, word)
    }

    fn is_symbol(&self, s: &str) -> bool {
        self.is(Tok::Symbol, s)
    }

    fn next_is_word(&self, word: &str) -> bool {
        self.pos + 1 < self.toks.len() && self.toks[self.pos + 1].kind == Tok::Keyword && self.toks[self.pos + 1].text == word
    }

    fn word(&mut self, word: &str) -> bool {
        let hit = self.is_word(word);
        if hit {
            self.pos += 1;
        }
        hit
    }

    fn symbol(&mut self, s: &str) -> bool {
        let hit = self.is_symbol(s);
        if hit {
            self.pos += 1;
        }
        hit
    }

    fn is_name(&self) -> bool {
        self.toks[self.pos].kind == Tok::Name
    }

    fn name(&mut self) -> Result<string, string> {
        if !self.is_name() {
            return Err(syntax());
        }
        let s = self.toks[self.pos].text.clone();
        self.pos += 1;
        Ok(s)
    }

    fn number(&mut self) -> Result<int, string> {
        if self.toks[self.pos].kind != Tok::Int {
            return Err(syntax());
        }
        let n = self.toks[self.pos].num;
        self.pos += 1;
        Ok(n)
    }

    // ---- statements

    /// Skips empty statements; true when the script has nothing more.
    pub fn at_end(&mut self) -> bool {
        while self.is_symbol(";") {
            self.pos += 1;
        }
        self.toks[self.pos].kind == Tok::End
    }

    /// The next statement with its `;`.
    pub fn statement(&mut self) -> Result<Statement, string> {
        self.start = self.pos;
        let s = self.statement_body()?;
        need(self.symbol(";"))?;
        Ok(s)
    }

    /// The last statement read, as written, without its `;`.
    pub fn text(&self) -> string {
        let from = self.toks[self.start].at as usize;
        let to = self.toks[self.pos - 2].end as usize;
        utf8(&self.src, from, to)
    }

    /// The last statement read, everything from its first word up to its `;`.
    pub fn written(&self) -> string {
        let from = self.toks[self.start].at as usize;
        let to = self.toks[self.pos - 1].at as usize;
        utf8(&self.src, from, to)
    }

    /// After a syntax error: moves to after the next `;`.
    pub fn skip(&mut self) {
        while self.toks[self.pos].kind != Tok::End && !self.is_symbol(";") {
            self.pos += 1;
        }
        self.symbol(";");
    }

    fn statement_body(&mut self) -> Result<Statement, string> {
        if self.at_query() {
            let q = self.query()?;
            return Ok(Statement::Select(Box::new(q)));
        }
        if self.word("insert") {
            return self.insert();
        }
        if self.word("update") {
            return self.update();
        }
        if self.word("delete") {
            need(self.word("from"))?;
            let table = self.name()?;
            let cond = self.condition("where")?;
            return Ok(Statement::Delete(Delete { table: table, cond: cond }));
        }
        if self.word("begin") {
            return Ok(Statement::Begin);
        }
        if self.word("commit") {
            return Ok(Statement::Commit);
        }
        if self.word("rollback") {
            return Ok(Statement::Rollback);
        }
        if self.word("set") {
            need(self.word("user"))?;
            let user = self.name()?;
            return Ok(Statement::SetUser(user));
        }
        if self.word("sync") {
            need(self.toks[self.pos].kind == Tok::Text)?;
            let path = self.toks[self.pos].text.clone();
            self.pos += 1;
            return Ok(Statement::Sync(path));
        }
        if self.word("drop") {
            if self.word("view") {
                let view = self.name()?;
                return Ok(Statement::DropView(view));
            }
            if self.word("index") {
                let index = self.name()?;
                return Ok(Statement::DropIndex(index));
            }
            if self.word("policy") {
                let policy = self.name()?;
                need(self.word("on"))?;
                let on = self.name()?;
                return Ok(Statement::DropPolicy(DropPolicy { name: policy, table: on }));
            }
            need(self.word("table"))?;
            let table = self.name()?;
            return Ok(Statement::DropTable(table));
        }
        need(self.word("create"))?;
        if self.word("view") {
            let name = self.name()?;
            let cols = self.name_list()?;
            need(self.word("as"))?;
            let q = self.query()?;
            return Ok(Statement::CreateView(CreateView { name: name, cols: cols, query: Rc::new(q) }));
        }
        if self.word("role") {
            let role = self.name()?;
            return Ok(Statement::CreateRole(role));
        }
        if self.word("user") {
            let user = self.name()?;
            let roles = if self.word("role") { self.names()? } else { vec![] };
            return Ok(Statement::CreateUser(CreateUser { name: user, roles: roles }));
        }
        if self.word("policy") {
            return self.create_policy();
        }
        let unique = self.word("unique");
        if unique || self.word("index") {
            if unique {
                need(self.word("index"))?;
            }
            return self.create_index(unique);
        }
        need(self.word("table"))?;
        self.create_table()
    }

    /// After `CREATE [UNIQUE] INDEX`.
    fn create_index(&mut self, unique: bool) -> Result<Statement, string> {
        let name = self.name()?;
        need(self.word("on"))?;
        let table = self.name()?;
        need(self.is_symbol("("))?;
        let cols = self.name_list()?;
        Ok(Statement::CreateIndex(CreateIndex { name: name, table: table, cols: cols, unique: unique }))
    }

    /// After `CREATE POLICY`.
    fn create_policy(&mut self) -> Result<Statement, string> {
        let name = self.name()?;
        need(self.word("on"))?;
        let table = self.name()?;
        let mut all = true;
        if self.word("for") {
            all = self.word("all");
            need(all || self.word("select"))?;
        }
        need(self.word("to"))?;
        let roles = self.names()?;
        need(self.word("using"))?;
        need(self.symbol("("))?;
        let cond = self.expr()?;
        need(self.symbol(")"))?;
        Ok(Statement::CreatePolicy(CreatePolicy { name: name, table: table, all: all, roles: roles, cond: Rc::new(cond) }))
    }

    fn create_table(&mut self) -> Result<Statement, string> {
        let name = self.name()?;
        need(self.symbol("("))?;
        let mut cols: Vec<ColumnDef> = Vec::new();
        let mut primary: int = 0;
        loop {
            let col = self.name()?;
            let ty = if self.word("int") {
                Ty::Int
            } else {
                need(self.word("text"))?;
                Ty::Text
            };
            let mut def = ColumnDef { name: col, ty: ty, not_null: false, unique: false, default: Value::Null, negative_text: false };
            loop {
                if self.word("primary") {
                    need(self.word("key"))?;
                    def.not_null = true;
                    def.unique = true;
                    primary += 1;
                } else if self.word("not") {
                    need(self.word("null"))?;
                    def.not_null = true;
                } else if self.word("unique") {
                    def.unique = true;
                } else if self.word("default") {
                    let minus = self.symbol("-");
                    let v = self.literal()?;
                    def.default = match &v {
                        Value::Int(n) => Value::Int(if minus { -*n } else { *n }),
                        Value::Text(_) => {
                            def.negative_text = minus;
                            v.clone()
                        }
                        Value::Null => Value::Null,
                    };
                } else {
                    break;
                }
            }
            cols.push(def);
            if !self.symbol(",") {
                break;
            }
        }
        need(self.symbol(")"))?;
        if primary > 1 {
            return Err(syntax());
        }
        Ok(Statement::CreateTable(CreateTable { name: name, cols: cols }))
    }

    fn insert(&mut self) -> Result<Statement, string> {
        need(self.word("into"))?;
        let table = self.name()?;
        let cols = self.name_list()?;
        let mut rows: Vec<ValueList> = Vec::new();
        if self.at_query() {
            let q = self.query()?;
            return Ok(Statement::Insert(Insert { table: table, cols: cols, rows: rows, query: Some(Box::new(q)) }));
        }
        need(self.word("values"))?;
        loop {
            need(self.symbol("("))?;
            let items = self.expr_list()?;
            need(self.symbol(")"))?;
            rows.push(ValueList { items: items });
            if !self.symbol(",") {
                break;
            }
        }
        Ok(Statement::Insert(Insert { table: table, cols: cols, rows: rows, query: None }))
    }

    fn update(&mut self) -> Result<Statement, string> {
        let table = self.name()?;
        need(self.word("set"))?;
        let mut sets: Vec<Assign> = Vec::new();
        loop {
            let col = self.name()?;
            need(self.symbol("="))?;
            let e = self.expr()?;
            sets.push(Assign { col: col, e: e });
            if !self.symbol(",") {
                break;
            }
        }
        let cond = self.condition("where")?;
        Ok(Statement::Update(Update { table: table, sets: sets, cond: cond }))
    }

    /// An optional `(name, ...)`; no names when it is missing.
    fn name_list(&mut self) -> Result<Vec<string>, string> {
        if !self.symbol("(") {
            return Ok(vec![]);
        }
        let names = self.names()?;
        need(self.symbol(")"))?;
        Ok(names)
    }

    /// `name, ...`
    fn names(&mut self) -> Result<Vec<string>, string> {
        let mut names: Vec<string> = Vec::new();
        loop {
            let n = self.name()?;
            names.push(n);
            if !self.symbol(",") {
                break;
            }
        }
        Ok(names)
    }

    fn condition(&mut self, word: &str) -> Result<Option<Expr>, string> {
        if self.word(word) {
            let e = self.expr()?;
            return Ok(Some(e));
        }
        Ok(None)
    }

    // ---- queries

    fn at_query(&self) -> bool {
        self.is_word("select") || self.is_word("with")
    }

    pub fn query(&mut self) -> Result<Query, string> {
        let mut with: Vec<Cte> = Vec::new();
        let mut recursive = false;
        if self.word("with") {
            recursive = self.word("recursive");
            loop {
                let name = self.name()?;
                let cols = self.name_list()?;
                need(self.word("as"))?;
                let q = self.subquery()?;
                with.push(Cte { name: name, cols: cols, query: q });
                if !self.symbol(",") {
                    break;
                }
            }
        }
        let mut parts: Vec<Part> = Vec::new();
        let first = self.select()?;
        parts.push(Part { op: SetOp::First, select: first });
        loop {
            let op = if self.word("union") {
                if self.word("all") {
                    SetOp::UnionAll
                } else {
                    SetOp::Union
                }
            } else if self.word("except") {
                SetOp::Except
            } else if self.word("intersect") {
                SetOp::Intersect
            } else {
                break;
            };
            let s = self.select()?;
            parts.push(Part { op: op, select: s });
        }
        let order = self.order_by()?;
        let mut limit: int = -1;
        let mut offset: int = 0;
        if self.word("limit") {
            limit = self.number()?;
            if self.word("offset") {
                offset = self.number()?;
            }
        }
        Ok(Query { recursive: recursive, with: with, parts: parts, order: order, limit: limit, offset: offset })
    }

    /// `( query )`
    fn subquery(&mut self) -> Result<Box<Query>, string> {
        need(self.symbol("("))?;
        let q = self.query()?;
        need(self.symbol(")"))?;
        Ok(Box::new(q))
    }

    fn order_by(&mut self) -> Result<Vec<OrderKey>, string> {
        let mut keys: Vec<OrderKey> = Vec::new();
        if self.word("order") {
            need(self.word("by"))?;
            loop {
                let start = self.pos;
                let e = self.expr()?;
                let bare = self.pos == start + 1;
                let desc = self.word("desc");
                if !desc {
                    self.word("asc");
                }
                keys.push(OrderKey { e: e, bare: bare, desc: desc });
                if !self.symbol(",") {
                    break;
                }
            }
        }
        Ok(keys)
    }

    fn select(&mut self) -> Result<Select, string> {
        need(self.word("select"))?;
        let distinct = self.word("distinct");
        let mut items: Vec<Item> = Vec::new();
        loop {
            let item = self.item()?;
            items.push(item);
            if !self.symbol(",") {
                break;
            }
        }
        let mut sources: Vec<Source> = Vec::new();
        if self.word("from") {
            self.from(&mut sources)?;
        }
        let cond = self.condition("where")?;
        let mut group: Vec<Expr> = Vec::new();
        if self.word("group") {
            need(self.word("by"))?;
            loop {
                let key = self.group_key()?;
                group.push(key);
                if !self.symbol(",") {
                    break;
                }
            }
        }
        let having = self.condition("having")?;
        Ok(Select { distinct: distinct, items: items, sources: sources, cond: cond, group: group, having: having })
    }

    /// Only a column is in the grammar, but an aggregate here is an error of its own.
    fn group_key(&mut self) -> Result<Expr, string> {
        let plain = self.is_name();
        let e = self.expr()?;
        let column = match &e {
            Expr::Column(_) => plain,
            _ => has_aggregate(&e, true),
        };
        if column {
            Ok(e)
        } else {
            Err(syntax())
        }
    }

    fn item(&mut self) -> Result<Item, string> {
        if self.symbol("*") {
            return Ok(Item::Star);
        }
        if self.is_name() && self.pos + 2 < self.toks.len() && self.toks[self.pos + 1].text == "." && self.toks[self.pos + 2].text == "*" {
            let table = self.name()?;
            self.pos += 2;
            return Ok(Item::TableStar(table));
        }
        let e = self.expr()?;
        let alias = self.alias()?;
        Ok(Item::Value(ItemExpr { e: e, alias: alias }))
    }

    /// An optional `[AS] name`, empty when there is none.
    fn alias(&mut self) -> Result<string, string> {
        if self.word("as") || self.is_name() {
            return self.name();
        }
        Ok(String::new())
    }

    fn from(&mut self, sources: &mut Vec<Source>) -> Result<bool, string> {
        let first = self.source(false)?;
        sources.push(first);
        loop {
            let mut left = false;
            let mut on = true;
            if self.symbol(",") {
                on = false;
            } else if self.word("cross") {
                need(self.word("join"))?;
                on = false;
            } else if self.word("left") {
                self.word("outer");
                need(self.word("join"))?;
                left = true;
            } else if self.word("inner") {
                need(self.word("join"))?;
            } else if !self.word("join") {
                return Ok(true);
            }
            let mut s = self.source(left)?;
            if on {
                need(self.word("on"))?;
                let cond = self.expr()?;
                s.on = Some(cond);
            }
            sources.push(s);
        }
    }

    fn source(&mut self, left: bool) -> Result<Source, string> {
        if self.is_symbol("(") {
            let q = self.subquery()?;
            self.word("as");
            let name = self.name()?;
            return Ok(Source { table: String::new(), query: Some(q), name: name, left: left, on: None });
        }
        let table = self.name()?;
        let alias = self.alias()?;
        let name = if alias == "" { table.clone() } else { alias };
        Ok(Source { table: table, query: None, name: name, left: left, on: None })
    }

    // ---- expressions

    pub fn expr(&mut self) -> Result<Expr, string> {
        self.level(1)
    }

    fn expr_list(&mut self) -> Result<Vec<Expr>, string> {
        let mut list: Vec<Expr> = Vec::new();
        loop {
            let e = self.expr()?;
            list.push(e);
            if !self.symbol(",") {
                break;
            }
        }
        Ok(list)
    }

    /// The operator at the current token, `Not` when the expression ends here.
    fn operator(&self) -> Op {
        let kind = self.toks[self.pos].kind;
        if kind != Tok::Symbol && kind != Tok::Keyword {
            return Op::Not;
        }
        if kind == Tok::Keyword {
            if self.is_word("is") {
                return Op::IsNull;
            }
            if self.is_word("in") || (self.is_word("not") && self.next_is_word("in")) {
                return Op::InList;
            }
            if self.is_word("between") || (self.is_word("not") && self.next_is_word("between")) {
                return Op::Between;
            }
            if self.is_word("like") || (self.is_word("not") && self.next_is_word("like")) {
                return Op::Like;
            }
        }
        binary_op(&self.toks[self.pos].text)
    }

    /// An expression of operators that bind at least as tightly as `min`.
    /// Chains are loops, so only parentheses make the recursion deeper.
    fn level(&mut self, min: int) -> Result<Expr, string> {
        let mut last = UNARY_LEVEL;
        let mut left = if min <= NOT_LEVEL && self.is_word("not") {
            let mut count: int = 0;
            while self.word("not") {
                count += 1;
            }
            last = NOT_LEVEL;
            let x = self.level(COMPARE_LEVEL)?;
            let once = negate(x, true);
            negate(once, count % 2 == 0)
        } else {
            self.unary()?
        };
        loop {
            let op = self.operator();
            let prec = level_of(op);
            // what binds tighter than the last operator was left over by its operand
            if prec == 0 || prec < min || prec > last || (prec == COMPARE_LEVEL && last == COMPARE_LEVEL) {
                break;
            }
            last = prec;
            if prec == COMPARE_LEVEL {
                left = self.comparison(left, op)?;
            } else if op == Op::And || op == Op::Or || op == Op::Concat {
                let mut args: Vec<Expr> = vec![left];
                while self.operator() == op {
                    self.pos += 1;
                    let e = self.level(prec + 1)?;
                    args.push(e);
                }
                left = call(op, args);
            } else {
                let mut steps: Vec<Step> = Vec::new();
                loop {
                    let step_op = self.operator();
                    if level_of(step_op) != prec {
                        break;
                    }
                    self.pos += 1;
                    let e = self.level(prec + 1)?;
                    steps.push(Step { op: step_op, e: e });
                }
                left = Expr::Chain(Chain { first: Box::new(left), steps: steps });
            }
        }
        Ok(left)
    }

    fn comparison(&mut self, left: Expr, op: Op) -> Result<Expr, string> {
        let operand = COMPARE_LEVEL + 1;
        if op == Op::IsNull {
            self.pos += 1;
            let no = self.word("not");
            need(self.word("null"))?;
            return Ok(negate(call(Op::IsNull, vec![left]), no));
        }
        let no = self.word("not");
        self.pos += 1;
        if op == Op::InList {
            if self.is_symbol("(") && (self.next_is_word("select") || self.next_is_word("with")) {
                let q = self.subquery()?;
                return Ok(negate(Expr::InQuery(InQuery { x: Box::new(left), query: q }), no));
            }
            need(self.symbol("("))?;
            let members = self.expr_list()?;
            let mut args: Vec<Expr> = vec![left];
            for e in members {
                args.push(e);
            }
            need(self.symbol(")"))?;
            return Ok(negate(call(op, args), no));
        }
        if op == Op::Between {
            let low = self.level(operand)?;
            need(self.word("and"))?;
            let high = self.level(operand)?;
            return Ok(negate(call(op, vec![left, low, high]), no));
        }
        let right = self.level(operand)?;
        Ok(negate(call(op, vec![left, right]), no))
    }

    fn unary(&mut self) -> Result<Expr, string> {
        let mut count: int = 0;
        while self.symbol("-") {
            count += 1;
        }
        let x = self.primary()?;
        if count == 0 {
            return Ok(x);
        }
        let once = call(Op::Neg, vec![x]);
        if count % 2 == 0 {
            return Ok(call(Op::Neg, vec![once]));
        }
        Ok(once)
    }

    fn literal(&mut self) -> Result<Value, string> {
        if self.word("null") {
            return Ok(Value::Null);
        }
        if self.toks[self.pos].kind == Tok::Text {
            let v = text(&self.toks[self.pos].text);
            self.pos += 1;
            return Ok(v);
        }
        let n = self.number()?;
        Ok(Value::Int(n))
    }

    fn primary(&mut self) -> Result<Expr, string> {
        let kind = self.toks[self.pos].kind;
        if kind == Tok::Name {
            let first = self.name()?;
            if self.symbol(".") {
                let second = self.name()?;
                return Ok(Expr::Column(ColumnRef { table: first, name: second }));
            }
            return Ok(Expr::Column(ColumnRef { table: String::new(), name: first }));
        }
        if kind == Tok::Function {
            return self.function();
        }
        if self.is_symbol("(") {
            if self.next_is_word("select") || self.next_is_word("with") {
                let q = self.subquery()?;
                return Ok(Expr::Scalar(q));
            }
            self.pos += 1;
            let e = self.expr()?;
            need(self.symbol(")"))?;
            return Ok(e);
        }
        if self.word("case") {
            return self.case();
        }
        if self.word("exists") {
            let q = self.subquery()?;
            return Ok(Expr::Exists(q));
        }
        if self.word("current_user") {
            return Ok(Expr::User);
        }
        let v = self.literal()?;
        Ok(lit(v))
    }

    fn case(&mut self) -> Result<Expr, string> {
        let mut args: Vec<Expr> = Vec::new();
        let mut op = Op::CaseWhen;
        if !self.is_word("when") {
            let x = self.expr()?;
            args.push(x);
            op = Op::CaseOf;
        }
        need(self.word("when"))?;
        loop {
            let w = self.expr()?;
            args.push(w);
            need(self.word("then"))?;
            let r = self.expr()?;
            args.push(r);
            if !self.word("when") {
                break;
            }
        }
        if self.word("else") {
            let e = self.expr()?;
            args.push(e);
        }
        need(self.word("end"))?;
        Ok(call(op, args))
    }

    // ---- functions

    fn function(&mut self) -> Result<Expr, string> {
        let name = self.toks[self.pos].text.clone();
        self.pos += 1;
        need(self.symbol("("))?;
        let star = name == "count" && self.symbol("*");
        let distinct = name == "count" && !star && self.word("distinct");
        let mut args: Vec<Expr> = Vec::new();
        if distinct || (!star && !self.is_symbol(")")) {
            args = self.expr_list()?;
        }
        need(self.symbol(")"))?;
        let op = scalar_function(&name);
        if op != Op::Not {
            return Ok(call(op, args));
        }
        let fun = function_kind(&name);
        let only_window = is_window_only(fun);
        if !distinct && self.word("over") {
            return self.window(fun, star, args);
        }
        if only_window {
            return Err(syntax());
        }
        Ok(Expr::Agg(AggCall { fun: fun, star: star, distinct: distinct, args: args }))
    }

    fn window(&mut self, fun: Fun, star: bool, args: Vec<Expr>) -> Result<Expr, string> {
        let count = args.len();
        let most: usize = if star || fun == Fun::RowNumber || fun == Fun::Rank || fun == Fun::DenseRank {
            0
        } else if fun == Fun::Lag || fun == Fun::Lead {
            3
        } else {
            1
        };
        let extra = count > most || (most > 0 && count == 0);
        let mut n: int = 1;
        let literal: int = if fun == Fun::Ntile { 0 } else { 1 };
        let mut kept: Vec<Expr> = Vec::new();
        let mut i: int = 0;
        for e in args {
            if i == literal && (fun == Fun::Ntile || most == 3) {
                n = int_literal(&e);
            } else {
                kept.push(e);
            }
            i += 1;
        }
        if !extra && (n < 0 || (n == 0 && fun == Fun::Ntile)) {
            return Err(syntax());
        }
        need(self.symbol("("))?;
        let mut partition: Vec<Expr> = Vec::new();
        if self.word("partition") {
            need(self.word("by"))?;
            partition = self.expr_list()?;
        }
        let order = self.order_by()?;
        let framed = self.word("rows");
        let mut start = Bound { side: -1, offset: 0 };
        let mut end = Bound { side: 0, offset: 0 };
        if framed {
            need(self.word("between"))?;
            start = self.bound()?;
            need(self.word("and"))?;
            end = self.bound()?;
        }
        need(self.symbol(")"))?;
        Ok(Expr::Window(Box::new(WinCall { fun: fun, args: kept, n: n, extra: extra, partition: partition, order: order, framed: framed, start: start, end: end })))
    }

    fn bound(&mut self) -> Result<Bound, string> {
        if self.word("current") {
            need(self.word("row"))?;
            return Ok(Bound { side: 0, offset: 0 });
        }
        let unbounded = self.word("unbounded");
        let n = if unbounded { 0 } else { self.number()? };
        let before = self.word("preceding");
        if !before {
            need(self.word("following"))?;
        }
        let sign: int = if before { -1 } else { 1 };
        Ok(Bound { side: if unbounded { sign } else { 0 }, offset: n * sign })
    }
}
