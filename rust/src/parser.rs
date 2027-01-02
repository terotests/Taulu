//! Tokens to `ast`; finds the `syntax` errors.

use crate::ast::*;
use crate::lexer::{located, Token};
use crate::value::{literal, Error, Value};
use std::rc::Rc;

type Parsed<T> = Result<T, Error>;

/// How deep a statement may be nested: deeper is a `syntax` error, found while
/// parsing, so that no later step (binding, evaluating) recurses deeper either.
pub const MAX_DEPTH: usize = 450;

/// The items of a CREATE TABLE, the constraints of the columns with those of the table.
#[derive(Default)]
struct TableParts {
    columns: Vec<ColumnDef>,
    checks: Vec<Expr>,
    foreign: Vec<ForeignKey>,
}

pub struct Parser {
    script: String,
    tokens: Vec<Token>,
    /// Where each token is in the script.
    spans: Vec<(usize, usize)>,
    at: usize,
    /// The index of the `;` that ends the current statement, or of the end.
    end: usize,
    /// The index of the first token of the current statement.
    start: usize,
    /// How many nested constructs the parser is inside of now.
    depth: usize,
    /// The height of the expression parsed last: 0 for a literal or a column, one
    /// more than its highest part for everything else.
    height: usize,
    /// The greatest height of the expressions built in the current nested
    /// construct (a call, a subquery, ...).
    seen: usize,
    /// The values of the `?` of a statement, and how many `?` the current statement
    /// has so far. A script has none.
    values: Vec<Value>,
    params: usize,
}

impl Parser {
    pub fn new(script: &str) -> Parser {
        Parser::with_values(script, Vec::new())
    }

    /// A parser of one statement whose `?` stand for the values, in order.
    pub fn with_values(script: &str, values: Vec<Value>) -> Parser {
        let (tokens, spans) = located(script);
        Parser {
            script: script.to_string(),
            tokens,
            spans,
            at: 0,
            end: 0,
            start: 0,
            depth: 0,
            height: 0,
            seen: 0,
            values,
            params: 0,
        }
    }

    /// How many statements that are not empty the script has.
    pub fn count_statements(&self) -> usize {
        let mut count = 0;
        let mut empty = true;
        for token in &self.tokens {
            if *token == Token::Sym(";") {
                empty = true;
            } else if std::mem::replace(&mut empty, false) {
                count += 1;
            }
        }
        count
    }

    /// The text of the last statement, from its first token to its last.
    pub fn statement_text(&self) -> &str {
        match (self.spans.get(self.start), self.spans.get(self.end.wrapping_sub(1))) {
            (Some(first), Some(last)) if self.start < self.end => &self.script[first.0..last.1],
            _ => "",
        }
    }

    /// The text of the last statement from its first token up to its `;`, or to its
    /// last token when the script ends without one, with each `?` replaced by the
    /// literal of its value.
    pub fn statement_source(&self) -> String {
        let (from, to) = match (self.spans.get(self.start), self.spans.get(self.end)) {
            (Some(first), Some(end)) if self.start < self.end => (first.0, end.0),
            _ => match (self.spans.get(self.start), self.spans.get(self.end.wrapping_sub(1))) {
                (Some(first), Some(last)) if self.start < self.end => (first.0, last.1),
                _ => return String::new(),
            },
        };
        let mut out = String::new();
        let mut at = from;
        let mut values = self.values.iter();
        for i in self.start..self.end {
            if self.tokens[i] == Token::Sym("?") {
                let (start, stop) = self.spans[i];
                out.push_str(&self.script[at..start]);
                out.push_str(&literal(values.next().unwrap_or(&Value::Null)));
                at = stop;
            }
        }
        out.push_str(&self.script[at..to]);
        out
    }

    /// The next statement that is not empty; None at the end of the script.
    /// After an error the parser stands behind the next `;`.
    pub fn next_statement(&mut self) -> Option<Parsed<Statement>> {
        loop {
            let rest = self.tokens.get(self.at..)?;
            if rest.is_empty() {
                return None;
            }
            let length = rest.iter().position(|t| *t == Token::Sym(";")).unwrap_or(rest.len());
            self.end = self.at + length;
            self.start = self.at;
            if length > 0 {
                break;
            }
            self.at += 1;
        }
        (self.depth, self.height, self.seen, self.params) = (0, 0, 0, 0);
        let result = self.statement().and_then(|s| {
            if self.at != self.end {
                Err(Error::Syntax)
            } else if self.params != self.values.len() || (self.params > 0 && s.is_kept()) {
                Err(Error::Parameter)
            } else {
                Ok(s)
            }
        });
        self.at = self.end + 1;
        Some(result)
    }

    // Tokens

    fn peek_at(&self, ahead: usize) -> Option<&Token> {
        self.tokens[..self.end].get(self.at + ahead)
    }

    fn peek(&self) -> Option<&Token> {
        self.peek_at(0)
    }

    fn is_key(&self, key: &str) -> bool {
        matches!(self.peek(), Some(Token::Key(k)) if *k == key)
    }

    fn is_sym_at(&self, ahead: usize, sym: &str) -> bool {
        matches!(self.peek_at(ahead), Some(Token::Sym(s)) if *s == sym)
    }

    fn key(&mut self, key: &str) -> bool {
        let found = self.is_key(key);
        self.at += found as usize;
        found
    }

    fn sym(&mut self, sym: &str) -> bool {
        let found = self.is_sym_at(0, sym);
        self.at += found as usize;
        found
    }

    fn need_key(&mut self, key: &str) -> Parsed<()> {
        if self.key(key) { Ok(()) } else { Err(Error::Syntax) }
    }

    fn need_sym(&mut self, sym: &str) -> Parsed<()> {
        if self.sym(sym) { Ok(()) } else { Err(Error::Syntax) }
    }

    /// A name; the name of a function is none.
    fn name(&mut self) -> Parsed<String> {
        match self.peek() {
            Some(Token::Name(n)) if function(n).is_none() => {
                let name = n.clone();
                self.at += 1;
                Ok(name)
            }
            _ => Err(Error::Syntax),
        }
    }

    fn integer(&mut self) -> Parsed<i64> {
        match self.peek() {
            Some(Token::Int(i)) => {
                let i = *i;
                self.at += 1;
                Ok(i)
            }
            Some(Token::Big(_)) => Err(Error::Overflow),
            _ => Err(Error::Syntax),
        }
    }

    /// After a unary `-`: whether the literal 9223372036854775808 follows, which
    /// is then taken as the smallest INT.
    fn smallest(&mut self) -> bool {
        let found = self.peek() == Some(&Token::Big(true));
        self.at += found as usize;
        found
    }

    // Nesting

    /// Goes one construct deeper; `syntax` past the limit.
    fn enter(&mut self) -> Parsed<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH { Err(Error::Syntax) } else { Ok(()) }
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    /// An expression of this height is built; `syntax` when it is too high.
    fn built(&mut self, height: usize) -> Parsed<()> {
        if height > MAX_DEPTH {
            return Err(Error::Syntax);
        }
        self.height = height;
        self.seen = self.seen.max(height);
        Ok(())
    }

    /// Parses a nested construct; gives it with the greatest height of the
    /// expressions in it.
    fn nested<T>(&mut self, inner: impl FnOnce(&mut Parser) -> Parsed<T>) -> Parsed<(T, usize)> {
        self.enter()?;
        let outer = std::mem::replace(&mut self.seen, 0);
        let parsed = inner(self)?;
        let height = std::mem::replace(&mut self.seen, outer);
        self.leave();
        Ok((parsed, height))
    }

    /// A nested construct that is one level above what is in it.
    fn level<T>(&mut self, inner: impl FnOnce(&mut Parser) -> Parsed<T>) -> Parsed<T> {
        let (parsed, height) = self.nested(inner)?;
        self.built(height + 1)?;
        Ok(parsed)
    }

    /// One or more, separated by commas.
    fn list<T>(&mut self, mut one: impl FnMut(&mut Parser) -> Parsed<T>) -> Parsed<Vec<T>> {
        let mut out = vec![one(self)?];
        while self.sym(",") {
            out.push(one(self)?);
        }
        Ok(out)
    }

    /// `(name, ...)` if there is one.
    fn name_list(&mut self) -> Parsed<Option<Vec<String>>> {
        if !self.sym("(") {
            return Ok(None);
        }
        let names = self.list(Parser::name)?;
        self.need_sym(")")?;
        Ok(Some(names))
    }

    // Statements

    fn statement(&mut self) -> Parsed<Statement> {
        let key = match self.peek() {
            Some(Token::Key(k)) => *k,
            _ => return Err(Error::Syntax),
        };
        if key == "SELECT" || key == "WITH" {
            return Ok(Statement::Query(self.query()?));
        }
        self.at += 1;
        match key {
            "CREATE" if self.key("VIEW") => {
                let name = self.name()?;
                let columns = self.name_list()?;
                self.need_key("AS")?;
                Ok(Statement::CreateView { name, columns, query: Rc::new(self.query()?) })
            }
            "CREATE" if self.is_key("INDEX") || self.is_key("UNIQUE") => {
                let unique = self.key("UNIQUE");
                self.need_key("INDEX")?;
                let name = self.name()?;
                self.need_key("ON")?;
                let table = self.name()?;
                self.need_sym("(")?;
                let columns = self.list(Parser::name)?;
                self.need_sym(")")?;
                Ok(Statement::CreateIndex { name, table, columns, unique })
            }
            "CREATE" if self.key("ROLE") => Ok(Statement::CreateRole(self.name()?)),
            "CREATE" if self.key("USER") => {
                let name = self.name()?;
                let roles = if self.key("ROLE") { self.list(Parser::name)? } else { Vec::new() };
                Ok(Statement::CreateUser { name, roles })
            }
            "CREATE" if self.key("POLICY") => self.policy(),
            "CREATE" => {
                self.need_key("TABLE")?;
                let name = self.name()?;
                self.need_sym("(")?;
                let mut table = TableParts::default();
                self.list(|p| p.table_item(&mut table))?;
                self.need_sym(")")?;
                let TableParts { columns, checks, foreign } = table;
                if columns.is_empty() || columns.iter().filter(|c| c.primary).count() > 1 {
                    return Err(Error::Syntax);
                }
                Ok(Statement::CreateTable { name, columns, checks, foreign })
            }
            "DROP" if self.key("VIEW") => Ok(Statement::DropView(self.name()?)),
            "DROP" if self.key("INDEX") => Ok(Statement::DropIndex(self.name()?)),
            "DROP" if self.key("POLICY") => {
                let name = self.name()?;
                self.need_key("ON")?;
                Ok(Statement::DropPolicy { name, table: self.name()? })
            }
            "DROP" => {
                self.need_key("TABLE")?;
                Ok(Statement::DropTable(self.name()?))
            }
            "INSERT" => self.insert(),
            "UPDATE" => {
                let table = self.name()?;
                self.need_key("SET")?;
                let set = self.list(|p| {
                    let column = p.name()?;
                    p.need_sym("=")?;
                    Ok((column, p.expr()?))
                })?;
                Ok(Statement::Update { table, set, filter: self.condition("WHERE")? })
            }
            "DELETE" => {
                self.need_key("FROM")?;
                let table = self.name()?;
                Ok(Statement::Delete { table, filter: self.condition("WHERE")? })
            }
            "SET" => {
                self.need_key("USER")?;
                Ok(Statement::SetUser(self.name()?))
            }
            "SYNC" => match self.literal()? {
                Some(Value::Text(path)) => Ok(Statement::Sync(path.to_string())),
                _ => Err(Error::Syntax),
            },
            "VACUUM" => Ok(Statement::Vacuum),
            "BEGIN" => Ok(Statement::Begin),
            "COMMIT" => Ok(Statement::Commit),
            "ROLLBACK" => Ok(Statement::Rollback),
            _ => Err(Error::Syntax),
        }
    }

    /// A CREATE POLICY, after that. A subquery in the condition is an error that
    /// the binder gives.
    fn policy(&mut self) -> Parsed<Statement> {
        let name = self.name()?;
        self.need_key("ON")?;
        let table = self.name()?;
        let mut all = true;
        if self.key("FOR") {
            all = !self.key("SELECT");
            if all {
                self.need_key("ALL")?;
            }
        }
        self.need_key("TO")?;
        let roles = self.list(Parser::name)?;
        self.need_key("USING")?;
        self.need_sym("(")?;
        let cond = self.expr()?;
        self.need_sym(")")?;
        Ok(Statement::CreatePolicy { name, table, all, roles, cond })
    }

    /// An item of the list of CREATE TABLE: a column, or a CHECK or FOREIGN KEY of
    /// the table.
    fn table_item(&mut self, table: &mut TableParts) -> Parsed<()> {
        if self.key("CHECK") {
            let check = self.check()?;
            table.checks.push(check);
        } else if self.key("FOREIGN") {
            self.need_key("KEY")?;
            self.need_sym("(")?;
            let columns = self.list(Parser::name)?;
            self.need_sym(")")?;
            let key = self.references(columns)?;
            table.foreign.push(key);
        } else {
            let column = self.column_def(table)?;
            table.columns.push(column);
        }
        Ok(())
    }

    /// `(cond)` after CHECK.
    fn check(&mut self) -> Parsed<Expr> {
        self.need_sym("(")?;
        let cond = self.expr()?;
        self.need_sym(")")?;
        Ok(cond)
    }

    /// `REFERENCES parent [(p, ...)] [ON DELETE action] [ON UPDATE action]`, the
    /// child columns given.
    fn references(&mut self, columns: Vec<String>) -> Parsed<ForeignKey> {
        self.need_key("REFERENCES")?;
        let parent = self.name()?;
        let parent_columns = self.name_list()?;
        let mut key = ForeignKey {
            columns,
            parent,
            parent_columns,
            on_delete: Action::NoAction,
            on_update: Action::NoAction,
        };
        let (mut delete, mut update) = (false, false);
        while self.key("ON") {
            let on_delete = self.key("DELETE");
            if !on_delete {
                self.need_key("UPDATE")?;
            }
            let seen = if on_delete { &mut delete } else { &mut update };
            if std::mem::replace(seen, true) {
                return Err(Error::Syntax);
            }
            let action = self.action()?;
            if on_delete {
                key.on_delete = action;
            } else {
                key.on_update = action;
            }
        }
        Ok(key)
    }

    fn action(&mut self) -> Parsed<Action> {
        if self.key("NO") {
            self.need_key("ACTION")?;
            Ok(Action::NoAction)
        } else if self.key("RESTRICT") {
            Ok(Action::Restrict)
        } else if self.key("CASCADE") {
            Ok(Action::Cascade)
        } else {
            self.need_key("SET")?;
            self.need_key("NULL")?;
            Ok(Action::SetNull)
        }
    }

    fn column_def(&mut self, table: &mut TableParts) -> Parsed<ColumnDef> {
        let name = self.name()?;
        let ty = if self.key("INT") {
            Type::Int
        } else {
            self.need_key("TEXT")?;
            Type::Text
        };
        let mut def =
            ColumnDef { name, ty, primary: false, not_null: false, unique: false, default: None };
        loop {
            if self.key("PRIMARY") {
                self.need_key("KEY")?;
                def.primary = true;
                def.not_null = true;
                def.unique = true;
            } else if self.key("NOT") {
                self.need_key("NULL")?;
                def.not_null = true;
            } else if self.key("UNIQUE") {
                def.unique = true;
            } else if self.key("CHECK") {
                let check = self.check()?;
                table.checks.push(check);
            } else if self.is_key("REFERENCES") {
                let key = self.references(vec![def.name.clone()])?;
                table.foreign.push(key);
            } else if self.key("DEFAULT") {
                let minus = self.sym("-");
                def.default = Some(if minus && self.smallest() {
                    (Value::Int(i64::MIN), false)
                } else {
                    (self.literal()?.ok_or(Error::Syntax)?, minus)
                });
            } else {
                return Ok(def);
            }
        }
    }

    fn insert(&mut self) -> Parsed<Statement> {
        self.need_key("INTO")?;
        let table = self.name()?;
        let columns = self.name_list()?;
        let source = if self.key("VALUES") {
            InsertSource::Values(self.list(|p| {
                p.need_sym("(")?;
                let row = p.list(Parser::expr)?;
                p.need_sym(")")?;
                Ok(row)
            })?)
        } else {
            InsertSource::Query(Box::new(self.query()?))
        };
        Ok(Statement::Insert { table, columns, source })
    }

    fn condition(&mut self, key: &str) -> Parsed<Option<Expr>> {
        if self.key(key) { Ok(Some(self.expr()?)) } else { Ok(None) }
    }

    // Queries

    fn query(&mut self) -> Parsed<Query> {
        let mut recursive = false;
        let mut with = Vec::new();
        if self.key("WITH") {
            recursive = self.key("RECURSIVE");
            with = self.list(|p| {
                let name = p.name()?;
                let columns = p.name_list()?;
                p.need_key("AS")?;
                p.need_sym("(")?;
                let query = p.level(Parser::query)?;
                p.need_sym(")")?;
                Ok(With { name, columns, query })
            })?;
        }
        let first = self.select()?;
        let mut rest: Vec<(SetOp, Select)> = Vec::new();
        loop {
            let op = if self.key("UNION") {
                if self.key("ALL") { SetOp::UnionAll } else { SetOp::Union }
            } else if self.key("EXCEPT") {
                SetOp::Except
            } else if self.key("INTERSECT") {
                SetOp::Intersect
            } else {
                break;
            };
            // Each set operation is one level above the ones before it.
            if rest.len() + 1 > MAX_DEPTH {
                return Err(Error::Syntax);
            }
            rest.push((op, self.select()?));
        }
        self.built(self.seen + rest.len())?;
        let order = self.order_by()?;
        let (mut limit, mut offset) = (None, 0);
        if self.key("LIMIT") {
            limit = Some(self.integer()?);
            if self.key("OFFSET") {
                offset = self.integer()?;
            }
        }
        Ok(Query { recursive, with, first, rest, order, limit, offset })
    }

    fn order_by(&mut self) -> Parsed<Vec<OrderKey>> {
        if !self.key("ORDER") {
            return Ok(Vec::new());
        }
        self.need_key("BY")?;
        self.list(|p| {
            let expr = p.expr()?;
            let desc = p.key("DESC");
            if !desc {
                p.key("ASC");
            }
            Ok(OrderKey { expr, desc })
        })
    }

    fn select(&mut self) -> Parsed<Select> {
        self.need_key("SELECT")?;
        let distinct = self.key("DISTINCT");
        let items = self.list(Parser::item)?;
        let from = if self.key("FROM") { self.from()? } else { Vec::new() };
        let filter = self.condition("WHERE")?;
        let mut group = Vec::new();
        if self.key("GROUP") {
            self.need_key("BY")?;
            group = self.list(Parser::expr)?;
            // An aggregate here is an error of its own kind, which the binder gives.
            if group.iter().any(|e| !matches!(e, Expr::Column(..)) && !e.has_aggregate(true)) {
                return Err(Error::Syntax);
            }
        }
        let having = self.condition("HAVING")?;
        Ok(Select { distinct, items, from, filter, group, having })
    }

    fn item(&mut self) -> Parsed<Item> {
        if self.sym("*") {
            return Ok(Item::Star);
        }
        if self.is_sym_at(1, ".") && self.is_sym_at(2, "*") {
            let name = self.name()?;
            self.at += 2;
            return Ok(Item::TableStar(name));
        }
        let expr = self.expr()?;
        Ok(Item::Expr(expr, self.alias()?))
    }

    /// `[[AS] alias]`
    fn alias(&mut self) -> Parsed<Option<String>> {
        if self.key("AS") || matches!(self.peek(), Some(Token::Name(_))) {
            return Ok(Some(self.name()?));
        }
        Ok(None)
    }

    fn from(&mut self) -> Parsed<Vec<Join>> {
        let mut joins = vec![Join { left: false, source: self.source()?, on: None }];
        loop {
            let (left, with_on) = if self.sym(",") {
                (false, false)
            } else if self.key("CROSS") {
                self.need_key("JOIN")?;
                (false, false)
            } else if self.key("LEFT") {
                self.key("OUTER");
                self.need_key("JOIN")?;
                (true, true)
            } else if self.key("INNER") {
                self.need_key("JOIN")?;
                (false, true)
            } else if self.key("JOIN") {
                (false, true)
            } else {
                return Ok(joins);
            };
            let source = self.source()?;
            let on = if with_on {
                self.need_key("ON")?;
                Some(self.expr()?)
            } else {
                None
            };
            joins.push(Join { left, source, on });
        }
    }

    fn source(&mut self) -> Parsed<Source> {
        if self.sym("(") {
            let query = Box::new(self.level(Parser::query)?);
            self.need_sym(")")?;
            let alias = self.alias()?.ok_or(Error::Syntax)?;
            return Ok(Source::Query { query, alias });
        }
        let name = self.name()?;
        Ok(Source::Named { name, alias: self.alias()? })
    }

    // Expressions, lowest precedence first

    pub fn expr(&mut self) -> Parsed<Expr> {
        let mut left = self.conjunction()?;
        while self.key("OR") {
            let height = self.height;
            left = Expr::Or(Box::new(left), Box::new(self.conjunction()?));
            self.built(height.max(self.height) + 1)?;
        }
        Ok(left)
    }

    fn conjunction(&mut self) -> Parsed<Expr> {
        let mut left = self.negation()?;
        while self.key("AND") {
            let height = self.height;
            left = Expr::And(Box::new(left), Box::new(self.negation()?));
            self.built(height.max(self.height) + 1)?;
        }
        Ok(left)
    }

    fn negation(&mut self) -> Parsed<Expr> {
        if self.key("NOT") {
            self.enter()?;
            let inner = self.negation()?;
            self.leave();
            self.built(self.height + 1)?;
            return Ok(Expr::Not(Box::new(inner)));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Parsed<Expr> {
        let left = self.binary(0)?;
        let height = self.height;
        for (sym, op) in [
            ("=", BinOp::Eq),
            ("<>", BinOp::Ne),
            ("<", BinOp::Lt),
            ("<=", BinOp::Le),
            (">", BinOp::Gt),
            (">=", BinOp::Ge),
        ] {
            if self.sym(sym) {
                let right = self.binary(0)?;
                self.built(height.max(self.height) + 1)?;
                return Ok(Expr::Binary(op, Box::new(left), Box::new(right)));
            }
        }
        let left = Box::new(left);
        if self.key("IS") {
            let not = self.key("NOT");
            self.need_key("NULL")?;
            self.built(height + 1)?;
            return Ok(Expr::IsNull(left, not));
        }
        let not = self.key("NOT");
        if self.key("IN") {
            self.need_sym("(")?;
            let (expr, inner) = self.nested(|p| {
                Ok(if p.at_query() {
                    Expr::InQuery(left, Box::new(p.query()?), not)
                } else {
                    Expr::InList(left, p.list(Parser::expr)?, not)
                })
            })?;
            self.need_sym(")")?;
            self.built(height.max(inner) + 1)?;
            Ok(expr)
        } else if self.key("BETWEEN") {
            let low = Box::new(self.binary(0)?);
            let low_height = self.height;
            self.need_key("AND")?;
            let high = Box::new(self.binary(0)?);
            self.built(height.max(low_height).max(self.height) + 1)?;
            Ok(Expr::Between(left, low, high, not))
        } else if self.key("LIKE") {
            let pattern = Box::new(self.binary(0)?);
            self.built(height.max(self.height) + 1)?;
            Ok(Expr::Like(left, pattern, not))
        } else if not {
            Err(Error::Syntax)
        } else {
            Ok(*left)
        }
    }

    /// The left-associative operators on values: `+ -`, then `* / %`, then `||`.
    fn binary(&mut self, level: usize) -> Parsed<Expr> {
        const LEVELS: [&[(&str, BinOp)]; 3] = [
            &[("+", BinOp::Add), ("-", BinOp::Sub)],
            &[("*", BinOp::Mul), ("/", BinOp::Div), ("%", BinOp::Mod)],
            &[("||", BinOp::Concat)],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut left = self.binary(level + 1)?;
        while let Some((_, op)) = LEVELS[level].iter().find(|(s, _)| self.is_sym_at(0, s)) {
            self.at += 1;
            let height = self.height;
            left = Expr::Binary(*op, Box::new(left), Box::new(self.binary(level + 1)?));
            self.built(height.max(self.height) + 1)?;
        }
        Ok(left)
    }

    fn unary(&mut self) -> Parsed<Expr> {
        if self.sym("-") {
            if self.smallest() {
                self.built(0)?;
                return Ok(Expr::Literal(Value::Int(i64::MIN)));
            }
            self.enter()?;
            let inner = self.unary()?;
            self.leave();
            self.built(self.height + 1)?;
            return Ok(Expr::Neg(Box::new(inner)));
        }
        self.primary()
    }

    fn at_query(&self) -> bool {
        self.is_key("SELECT") || self.is_key("WITH")
    }

    /// A literal if one is next; `overflow` for an integer past the largest INT.
    fn literal(&mut self) -> Parsed<Option<Value>> {
        let value = match self.peek() {
            Some(Token::Int(i)) => Value::Int(*i),
            Some(Token::Text(t)) => Value::Text(t.clone()),
            Some(Token::Key("NULL")) => Value::Null,
            Some(Token::Big(_)) => return Err(Error::Overflow),
            _ => return Ok(None),
        };
        self.at += 1;
        Ok(Some(value))
    }

    fn primary(&mut self) -> Parsed<Expr> {
        if let Some(value) = self.literal()? {
            self.built(0)?;
            return Ok(Expr::Literal(value));
        }
        if self.sym("?") {
            self.built(0)?;
            let value = self.values.get(self.params).cloned().unwrap_or(Value::Null);
            self.params += 1;
            return Ok(Expr::Param(value));
        }
        if self.sym("(") {
            let inner = self.level(|p| {
                if p.at_query() { Ok(Expr::Scalar(Box::new(p.query()?))) } else { p.expr() }
            })?;
            self.need_sym(")")?;
            return Ok(inner);
        }
        if self.key("EXISTS") {
            self.need_sym("(")?;
            let query = Box::new(self.level(Parser::query)?);
            self.need_sym(")")?;
            return Ok(Expr::Exists(query));
        }
        if self.key("CURRENT_USER") {
            self.built(0)?;
            return Ok(Expr::CurrentUser);
        }
        if self.key("CASE") {
            return self.level(Parser::case);
        }
        if let Some(Token::Name(n)) = self.peek() {
            if let Some(f) = function(n) {
                self.at += 1;
                return self.level(|p| p.call(f));
            }
        }
        self.built(0)?;
        let name = self.name()?;
        if self.sym(".") {
            return Ok(Expr::Column(Some(name), self.name()?));
        }
        Ok(Expr::Column(None, name))
    }

    fn case(&mut self) -> Parsed<Expr> {
        let operand = if self.is_key("WHEN") { None } else { Some(Box::new(self.expr()?)) };
        let mut whens = Vec::new();
        while self.key("WHEN") {
            let when = self.expr()?;
            self.need_key("THEN")?;
            whens.push((when, self.expr()?));
        }
        if whens.is_empty() {
            return Err(Error::Syntax);
        }
        let other = self.condition("ELSE")?.map(Box::new);
        self.need_key("END")?;
        Ok(Expr::Case { operand, whens, other })
    }

    /// A call, after the name of the function.
    fn call(&mut self, function: Function) -> Parsed<Expr> {
        self.need_sym("(")?;
        let count = function == Function::Window(WinFunc::Agg(Agg::Count));
        let star = count && self.sym("*");
        let distinct = count && !star && self.key("DISTINCT");
        let args = if star || (self.is_sym_at(0, ")") && !distinct) {
            Vec::new()
        } else {
            self.list(Parser::expr)?
        };
        self.need_sym(")")?;
        let over = self.key("OVER");
        match function {
            Function::Scalar(func) if !over => Ok(Expr::Call(func, args)),
            Function::Window(WinFunc::Agg(func)) if !over => {
                Ok(Expr::Aggregate { func, args, star, distinct })
            }
            Function::Window(func) if over && !distinct => {
                let literal = match func {
                    WinFunc::Ntile => args.first().map(|a| (a, 1)),
                    WinFunc::Lag | WinFunc::Lead => args.get(1).map(|a| (a, 0)),
                    _ => None,
                };
                if let Some((arg, least)) = literal {
                    if !matches!(arg, Expr::Literal(Value::Int(n)) if *n >= least) {
                        return Err(Error::Syntax);
                    }
                }
                Ok(Expr::Window { func, args, star, over: Box::new(self.over()?) })
            }
            _ => Err(Error::Syntax),
        }
    }

    fn over(&mut self) -> Parsed<Over> {
        self.need_sym("(")?;
        let mut partition = Vec::new();
        if self.key("PARTITION") {
            self.need_key("BY")?;
            partition = self.list(Parser::expr)?;
        }
        let order = self.order_by()?;
        let mut frame = None;
        if self.key("ROWS") {
            self.need_key("BETWEEN")?;
            let start = self.bound()?;
            self.need_key("AND")?;
            frame = Some((start, self.bound()?));
        }
        self.need_sym(")")?;
        Ok(Over { partition, order, frame })
    }

    fn bound(&mut self) -> Parsed<Bound> {
        if self.key("CURRENT") {
            self.need_key("ROW")?;
            return Ok(Bound::CurrentRow);
        }
        let n = if self.key("UNBOUNDED") { None } else { Some(self.integer()?) };
        if self.key("PRECEDING") {
            return Ok(n.map_or(Bound::UnboundedPreceding, Bound::Preceding));
        }
        self.need_key("FOLLOWING")?;
        Ok(n.map_or(Bound::UnboundedFollowing, Bound::Following))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Function {
    Scalar(Func),
    /// The window functions; the aggregates are those that also work without OVER.
    Window(WinFunc),
}

fn function(name: &str) -> Option<Function> {
    Some(match name {
        "length" => Function::Scalar(Func::Length),
        "upper" => Function::Scalar(Func::Upper),
        "lower" => Function::Scalar(Func::Lower),
        "substr" => Function::Scalar(Func::Substr),
        "abs" => Function::Scalar(Func::Abs),
        "coalesce" => Function::Scalar(Func::Coalesce),
        "nullif" => Function::Scalar(Func::Nullif),
        "count" => Function::Window(WinFunc::Agg(Agg::Count)),
        "sum" => Function::Window(WinFunc::Agg(Agg::Sum)),
        "avg" => Function::Window(WinFunc::Agg(Agg::Avg)),
        "min" => Function::Window(WinFunc::Agg(Agg::Min)),
        "max" => Function::Window(WinFunc::Agg(Agg::Max)),
        "row_number" => Function::Window(WinFunc::RowNumber),
        "rank" => Function::Window(WinFunc::Rank),
        "dense_rank" => Function::Window(WinFunc::DenseRank),
        "ntile" => Function::Window(WinFunc::Ntile),
        "lag" => Function::Window(WinFunc::Lag),
        "lead" => Function::Window(WinFunc::Lead),
        "first_value" => Function::Window(WinFunc::FirstValue),
        "last_value" => Function::Window(WinFunc::LastValue),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "../tests/parser_test.rs"]
mod tests;
