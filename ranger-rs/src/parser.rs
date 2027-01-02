//! Tokens to `ast`; every `syntax` error.
use ranger::prelude::*;
use std::rc::Rc;

use crate::ast::*;
use crate::lexer::{tokenize, utf8, Tok, Token, MIN};
use crate::value::{sql_literal, text, Op, Ty, Value};

/// The level of an operand of `||`.
const UNARY_LEVEL: int = 8;

/// How deep a statement may nest: parentheses, operators with their operands,
/// calls, CASE, IN, BETWEEN, LIKE, IS NULL, subqueries and set operations are
/// a level each. Deeper is a `syntax` error, found before anything recurses
/// further, so that every later step stays within the stack.
pub const MAX_DEPTH: int = 420;

/// `src` has the bytes of the script; `start` is the first token of the last
/// statement read and `stop` the `;` (or the end) after it. `params` are the
/// `?` tokens of that statement, in the order written.
pub struct Parser {
    src: Vec<u8>,
    toks: Vec<Token>,
    pos: usize,
    start: usize,
    stop: usize,
    depth: int,
    params: Vec<usize>,
}

fn syntax() -> string {
    "syntax".to_string()
}

fn overflow() -> string {
    "overflow".to_string()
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
        Parser { src: src.as_bytes().to_vec(), toks: tokenize(src), pos: 0, start: 0, stop: 0, depth: 0, params: vec![] }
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

    /// `levels` deeper; `syntax` past `MAX_DEPTH`.
    fn enter(&mut self, levels: int) -> Result<bool, string> {
        self.depth += levels;
        need(self.depth <= MAX_DEPTH)
    }

    fn leave(&mut self, levels: int) {
        self.depth -= levels;
    }

    /// An integer literal; `overflow` past the INT range.
    fn integer(&mut self) -> Result<long, string> {
        if self.toks[self.pos].kind != Tok::Int {
            return Err(syntax());
        }
        if self.toks[self.pos].text != "" {
            return Err(overflow());
        }
        let n = self.toks[self.pos].num;
        self.pos += 1;
        Ok(n)
    }

    /// A count or an offset, cut to `MOST`.
    fn number(&mut self) -> Result<int, string> {
        let n = self.integer()?;
        Ok(position(n))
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
        self.depth = 0;
        self.params = vec![];
        let s = self.statement_body()?;
        self.stop = self.pos;
        need(self.symbol(";"))?;
        Ok(s)
    }

    /// The only statement of the text, which may end with a `;`; `syntax`
    /// when the text has none or more than one.
    pub fn only_statement(&mut self) -> Result<Statement, string> {
        self.start = self.pos;
        self.depth = 0;
        self.params = vec![];
        need(self.toks[self.pos].kind != Tok::End)?;
        let s = self.statement_body()?;
        self.stop = self.pos;
        self.symbol(";");
        need(self.toks[self.pos].kind == Tok::End)?;
        Ok(s)
    }

    /// The number of `?` in the last statement read.
    pub fn params(&self) -> int {
        self.params.len() as int
    }

    /// The last statement read, as written, without its `;`.
    pub fn text(&self) -> string {
        let from = self.toks[self.start].at as usize;
        let to = self.toks[self.stop - 1].end as usize;
        utf8(&self.src, from, to)
    }

    /// The last statement read, everything from its first word up to its `;`,
    /// with each `?` replaced by the literal of its value; there is a value
    /// for each.
    pub fn written_with(&self, values: &Vec<Value>) -> string {
        let mut at = self.toks[self.start].at as usize;
        let mut out = String::new();
        for i in 0..self.params.len() {
            let t = &self.toks[self.params[i]];
            out.push_str(&utf8(&self.src, at, t.at as usize));
            out.push_str(&sql_literal(&values[i]));
            at = t.end as usize;
        }
        out.push_str(&utf8(&self.src, at, self.toks[self.stop].at as usize));
        out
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
        if self.word("vacuum") {
            return Ok(Statement::Vacuum);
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

    /// The columns, then `)`. A CHECK or FOREIGN KEY item is a constraint
    /// of the table, which may stand between the columns and after them.
    fn create_table(&mut self) -> Result<Statement, string> {
        let name = self.name()?;
        need(self.symbol("("))?;
        let mut c = CreateTable { name: name, cols: vec![], checks: vec![], foreign: vec![] };
        let mut primary: int = 0;
        loop {
            if self.word("foreign") {
                need(self.word("key"))?;
                need(self.is_symbol("("))?;
                let cols = self.name_list()?;
                let f = self.references(cols)?;
                c.foreign.push(f);
            } else if self.is_word("check") {
                self.check(&mut c)?;
            } else {
                let def = self.column_def(&mut c)?;
                if def.primary {
                    primary += 1;
                }
                c.cols.push(def);
            }
            if !self.symbol(",") {
                break;
            }
        }
        need(self.symbol(")"))?;
        if primary > 1 || c.cols.len() == 0 {
            return Err(syntax());
        }
        Ok(Statement::CreateTable(c))
    }

    /// A column with its constraints; its CHECKs and REFERENCES go to the table.
    fn column_def(&mut self, c: &mut CreateTable) -> Result<ColumnDef, string> {
        let col = self.name()?;
        let ty = if self.word("int") {
            Ty::Int
        } else {
            need(self.word("text"))?;
            Ty::Text
        };
        let mut def = ColumnDef { name: col, ty: ty, primary: false, not_null: false, unique: false, default: Value::Null, negative_text: false };
        loop {
            if self.word("primary") {
                need(self.word("key"))?;
                need(!def.primary)?;
                def.primary = true;
                def.not_null = true;
                def.unique = true;
            } else if self.word("not") {
                need(self.word("null"))?;
                def.not_null = true;
            } else if self.word("unique") {
                def.unique = true;
            } else if self.word("default") {
                let minus = self.symbol("-");
                let v = self.literal(minus)?;
                if let Value::Text(_) = &v {
                    def.negative_text = minus;
                }
                def.default = v;
            } else if self.is_word("check") {
                self.check(c)?;
            } else if self.is_word("references") {
                let f = self.references(vec![def.name.clone()])?;
                c.foreign.push(f);
            } else {
                break;
            }
        }
        Ok(def)
    }

    /// `CHECK (cond)`.
    fn check(&mut self, c: &mut CreateTable) -> Result<bool, string> {
        need(self.word("check"))?;
        need(self.symbol("("))?;
        let cond = self.expr()?;
        need(self.symbol(")"))?;
        c.checks.push(Rc::new(cond));
        Ok(true)
    }

    /// `REFERENCES parent [(cols)] [ON DELETE action] [ON UPDATE action]`,
    /// the ON clauses in either order, each at most once.
    fn references(&mut self, cols: Vec<string>) -> Result<ForeignDef, string> {
        need(self.word("references"))?;
        let parent = self.name()?;
        let parent_cols = self.name_list()?;
        let mut f = ForeignDef { cols: cols, parent: parent, parent_cols: parent_cols, on_delete: Action::NoAction, on_update: Action::NoAction };
        let mut deletes = false;
        let mut updates = false;
        while self.word("on") {
            if self.word("delete") {
                need(!deletes)?;
                deletes = true;
                f.on_delete = self.action()?;
            } else {
                need(self.word("update"))?;
                need(!updates)?;
                updates = true;
                f.on_update = self.action()?;
            }
        }
        Ok(f)
    }

    /// `NO ACTION`, `RESTRICT`, `CASCADE` or `SET NULL`.
    fn action(&mut self) -> Result<Action, string> {
        if self.word("no") {
            need(self.word("action"))?;
            return Ok(Action::NoAction);
        }
        if self.word("restrict") {
            return Ok(Action::Restrict);
        }
        if self.word("cascade") {
            return Ok(Action::Cascade);
        }
        need(self.word("set"))?;
        need(self.word("null"))?;
        Ok(Action::SetNull)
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

    /// A query; its parts are functions of their own, see `level`.
    pub fn query(&mut self) -> Result<Query, string> {
        let mut q = Query { recursive: false, with: vec![], parts: vec![], order: vec![], limit: -1, offset: 0 };
        if self.word("with") {
            self.with(&mut q)?;
        }
        self.parts(&mut q)?;
        self.order_and_limit(&mut q)?;
        Ok(q)
    }

    /// After `WITH`.
    fn with(&mut self, q: &mut Query) -> Result<bool, string> {
        q.recursive = self.word("recursive");
        loop {
            let name = self.name()?;
            let cols = self.name_list()?;
            need(self.word("as"))?;
            let sub = self.subquery()?;
            q.with.push(Cte { name: name, cols: cols, query: sub });
            if !self.symbol(",") {
                break;
            }
        }
        Ok(true)
    }

    /// The SELECTs and the set operations between them, a level each.
    fn parts(&mut self, q: &mut Query) -> Result<bool, string> {
        let first = self.select()?;
        q.parts.push(Part { op: SetOp::First, select: first });
        let mut levels: int = 0;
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
            self.enter(1)?;
            levels += 1;
            let s = self.select()?;
            q.parts.push(Part { op: op, select: s });
        }
        self.leave(levels);
        Ok(true)
    }

    fn order_and_limit(&mut self, q: &mut Query) -> Result<bool, string> {
        q.order = self.order_by()?;
        if self.word("limit") {
            q.limit = self.number()?;
            if self.word("offset") {
                q.offset = self.number()?;
            }
        }
        Ok(true)
    }

    /// `( query )`
    fn subquery(&mut self) -> Result<Box<Query>, string> {
        need(self.symbol("("))?;
        self.enter(1)?;
        let q = self.query()?;
        self.leave(1);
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

    /// A SELECT; its parts are functions of their own, see `level`.
    fn select(&mut self) -> Result<Select, string> {
        need(self.word("select"))?;
        let distinct = self.word("distinct");
        let items = self.items()?;
        self.select_rest(distinct, items)
    }

    fn items(&mut self) -> Result<Vec<Item>, string> {
        let mut items: Vec<Item> = Vec::new();
        loop {
            let item = self.item()?;
            items.push(item);
            if !self.symbol(",") {
                break;
            }
        }
        Ok(items)
    }

    /// FROM, WHERE, GROUP BY and HAVING.
    fn select_rest(&mut self, distinct: bool, items: Vec<Item>) -> Result<Select, string> {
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
    ///
    /// The parts are functions of their own: nested expressions recurse
    /// through here, and small frames let a stack that is small by default
    /// (JavaScript's) hold `MAX_DEPTH` levels.
    fn level(&mut self, min: int) -> Result<Expr, string> {
        if min <= NOT_LEVEL && self.is_word("not") {
            let x = self.negation()?;
            return self.operators(x, min, NOT_LEVEL);
        }
        let x = self.unary()?;
        self.operators(x, min, UNARY_LEVEL)
    }

    /// `NOT ... NOT x`
    fn negation(&mut self) -> Result<Expr, string> {
        let mut count: int = 0;
        while self.word("not") {
            count += 1;
        }
        self.enter(count)?;
        let x = self.level(COMPARE_LEVEL)?;
        self.leave(count);
        let once = negate(x, true);
        Ok(negate(once, count % 2 == 0))
    }

    /// The operators after `first`, whose own level is `after`.
    fn operators(&mut self, first: Expr, min: int, after: int) -> Result<Expr, string> {
        let mut last = after;
        let mut left = first;
        loop {
            let op = self.operator();
            let prec = level_of(op);
            // what binds tighter than the last operator was left over by its operand
            if prec == 0 || prec < min || prec > last || (prec == COMPARE_LEVEL && last == COMPARE_LEVEL) {
                break;
            }
            last = prec;
            // each operator of a chain is a level around the ones before it
            let mut levels: int = 0;
            if prec == COMPARE_LEVEL {
                self.enter(1)?;
                levels = 1;
                left = self.comparison(left, op)?;
            } else if op == Op::And || op == Op::Or || op == Op::Concat {
                let mut args: Vec<Expr> = vec![left];
                while self.operator() == op {
                    self.pos += 1;
                    self.enter(1)?;
                    levels += 1;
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
                    self.enter(1)?;
                    levels += 1;
                    let e = self.level(prec + 1)?;
                    steps.push(Step { op: step_op, e: e });
                }
                left = Expr::Chain(Chain { first: Box::new(left), steps: steps });
            }
            self.leave(levels);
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
        let levels = count;
        self.enter(levels)?;
        // 2^63 is the smallest INT right after a `-`, which it takes
        let x = if count > 0 && self.toks[self.pos].kind == Tok::Int && self.toks[self.pos].text == MIN {
            count -= 1;
            let v = self.literal(true)?;
            lit(v)
        } else {
            self.primary()?
        };
        self.leave(levels);
        if count == 0 {
            return Ok(x);
        }
        let once = call(Op::Neg, vec![x]);
        if count % 2 == 0 {
            return Ok(call(Op::Neg, vec![once]));
        }
        Ok(once)
    }

    /// NULL, a text or an integer; `negated` when a `-` came before it,
    /// which an integer takes.
    fn literal(&mut self, negated: bool) -> Result<Value, string> {
        if self.word("null") {
            return Ok(Value::Null);
        }
        if self.toks[self.pos].kind == Tok::Text {
            let v = text(&self.toks[self.pos].text);
            self.pos += 1;
            return Ok(v);
        }
        if negated && self.toks[self.pos].kind == Tok::Int && self.toks[self.pos].text == MIN {
            let smallest = self.toks[self.pos].num;
            self.pos += 1;
            return Ok(Value::Int(smallest));
        }
        let n = self.integer()?;
        if negated {
            let m: long = 0 - n;
            return Ok(Value::Int(m));
        }
        Ok(Value::Int(n))
    }

    /// Only dispatches, see `level`.
    fn primary(&mut self) -> Result<Expr, string> {
        let kind = self.toks[self.pos].kind;
        if kind == Tok::Name {
            return self.column();
        }
        if kind == Tok::Function {
            return self.function();
        }
        if self.is_symbol("(") {
            return self.parenthesized();
        }
        if self.word("case") {
            return self.case();
        }
        if self.word("exists") {
            return self.exists();
        }
        if self.word("current_user") {
            return Ok(Expr::User);
        }
        if self.is_symbol("?") {
            self.params.push(self.pos);
            self.pos += 1;
            return Ok(Expr::Param(self.params.len() as int));
        }
        self.constant()
    }

    fn column(&mut self) -> Result<Expr, string> {
        let first = self.name()?;
        if self.symbol(".") {
            let second = self.name()?;
            return Ok(Expr::Column(ColumnRef { table: first, name: second }));
        }
        Ok(Expr::Column(ColumnRef { table: String::new(), name: first }))
    }

    /// `(expr)` or `(query)`.
    fn parenthesized(&mut self) -> Result<Expr, string> {
        if self.next_is_word("select") || self.next_is_word("with") {
            let q = self.subquery()?;
            return Ok(Expr::Scalar(q));
        }
        self.pos += 1;
        self.enter(1)?;
        let e = self.expr()?;
        self.leave(1);
        need(self.symbol(")"))?;
        Ok(e)
    }

    fn exists(&mut self) -> Result<Expr, string> {
        let q = self.subquery()?;
        Ok(Expr::Exists(q))
    }

    fn constant(&mut self) -> Result<Expr, string> {
        let v = self.literal(false)?;
        Ok(lit(v))
    }

    /// After `CASE`.
    fn case(&mut self) -> Result<Expr, string> {
        self.enter(1)?;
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
        self.leave(1);
        Ok(call(op, args))
    }

    // ---- functions

    /// A call: one level, the window included.
    fn function(&mut self) -> Result<Expr, string> {
        self.enter(1)?;
        let e = self.call()?;
        self.leave(1);
        Ok(e)
    }

    fn call(&mut self) -> Result<Expr, string> {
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
