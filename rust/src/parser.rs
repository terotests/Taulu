use crate::ast::*;
use crate::lexer::Tok;
use crate::value::{Error, Res, Ty, Value};

pub struct Parser<'a> {
    toks: &'a [Tok],
    pos: usize,
}

/// Parses one statement from its tokens, without the `;`.
pub fn parse(toks: &[Tok]) -> Res<Stmt> {
    let mut p = Parser { toks, pos: 0 };
    let stmt = p.stmt()?;
    if p.pos == toks.len() {
        Ok(stmt)
    } else {
        Err(Error::Syntax)
    }
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn is_kw_at(&self, n: usize, kw: &str) -> bool {
        matches!(self.toks.get(self.pos + n), Some(Tok::Kw(k)) if *k == kw)
    }
    fn is_sym_at(&self, n: usize, sym: &str) -> bool {
        matches!(self.toks.get(self.pos + n), Some(Tok::Sym(s)) if *s == sym)
    }
    fn kw(&mut self, kw: &str) -> bool {
        let hit = self.is_kw_at(0, kw);
        self.pos += hit as usize;
        hit
    }
    fn sym(&mut self, sym: &str) -> bool {
        let hit = self.is_sym_at(0, sym);
        self.pos += hit as usize;
        hit
    }
    fn need_kw(&mut self, kw: &str) -> Res<()> {
        self.kw(kw).then_some(()).ok_or(Error::Syntax)
    }
    fn need_sym(&mut self, sym: &str) -> Res<()> {
        self.sym(sym).then_some(()).ok_or(Error::Syntax)
    }
    fn opt_name(&mut self) -> Option<String> {
        if let Some(Tok::Name(n)) = self.peek() {
            let n = n.clone();
            self.pos += 1;
            return Some(n);
        }
        None
    }
    fn name(&mut self) -> Res<String> {
        self.opt_name().ok_or(Error::Syntax)
    }
    fn int(&mut self) -> Res<i64> {
        if let Some(Tok::Int(i)) = self.peek() {
            let i = *i;
            self.pos += 1;
            return Ok(i);
        }
        Err(Error::Syntax)
    }
    fn list<T>(&mut self, mut f: impl FnMut(&mut Self) -> Res<T>) -> Res<Vec<T>> {
        let mut out = vec![f(self)?];
        while self.sym(",") {
            out.push(f(self)?);
        }
        Ok(out)
    }

    fn stmt(&mut self) -> Res<Stmt> {
        if self.at_query() {
            return Ok(Stmt::Query(self.query()?));
        }
        if self.kw("create") {
            if self.kw("view") {
                let name = self.name()?;
                let columns = self.opt_names()?;
                self.need_kw("as")?;
                return Ok(Stmt::CreateView(Named { name, columns, query: self.query()? }));
            }
            self.need_kw("table")?;
            let name = self.name()?;
            self.need_sym("(")?;
            let mut keys = 0;
            let cols = self.list(|p| p.column_def(&mut keys))?;
            self.need_sym(")")?;
            if keys > 1 {
                return Err(Error::Syntax);
            }
            return Ok(Stmt::Create(name, cols));
        }
        if self.kw("drop") {
            if self.kw("view") {
                return Ok(Stmt::DropView(self.name()?));
            }
            self.need_kw("table")?;
            return Ok(Stmt::Drop(self.name()?));
        }
        if self.kw("insert") {
            self.need_kw("into")?;
            let name = self.name()?;
            let cols = self.opt_names()?;
            let source = if self.kw("values") {
                InsertSource::Values(self.list(|p| {
                    p.need_sym("(")?;
                    let row = p.list(Self::expr)?;
                    p.need_sym(")")?;
                    Ok(row)
                })?)
            } else {
                InsertSource::Query(self.query()?)
            };
            return Ok(Stmt::Insert(name, cols, source));
        }
        if self.kw("update") {
            let name = self.name()?;
            self.need_kw("set")?;
            let sets = self.list(|p| {
                let col = p.name()?;
                p.need_sym("=")?;
                Ok((col, p.expr()?))
            })?;
            return Ok(Stmt::Update(name, sets, self.opt_where()?));
        }
        if self.kw("delete") {
            self.need_kw("from")?;
            let name = self.name()?;
            return Ok(Stmt::Delete(name, self.opt_where()?));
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
        Err(Error::Syntax)
    }

    /// An optional column list: `(c, ...)`.
    fn opt_names(&mut self) -> Res<Option<Vec<String>>> {
        if !self.sym("(") {
            return Ok(None);
        }
        let names = self.list(Self::name)?;
        self.need_sym(")")?;
        Ok(Some(names))
    }

    fn opt_where(&mut self) -> Res<Option<Expr>> {
        if self.kw("where") {
            Ok(Some(self.expr()?))
        } else {
            Ok(None)
        }
    }

    fn column_def(&mut self, keys: &mut usize) -> Res<ColumnDef> {
        let name = self.name()?;
        let ty = if self.kw("int") {
            Ty::Int
        } else {
            self.need_kw("text")?;
            Ty::Text
        };
        let mut def = ColumnDef { name, ty, not_null: false, unique: false, default: Value::Null };
        loop {
            if self.kw("primary") {
                self.need_kw("key")?;
                def.not_null = true;
                def.unique = true;
                *keys += 1;
            } else if self.kw("not") {
                self.need_kw("null")?;
                def.not_null = true;
            } else if self.kw("unique") {
                def.unique = true;
            } else if self.kw("default") {
                let minus = self.sym("-");
                let lit = self.literal().ok_or(Error::Syntax)?;
                def.default = match lit {
                    Value::Int(i) if minus => Value::Int(-i),
                    Value::Text(_) if minus => return Err(Error::Type),
                    v => v,
                };
            } else {
                return Ok(def);
            }
        }
    }

    fn literal(&mut self) -> Option<Value> {
        let v = match self.peek()? {
            Tok::Int(i) => Value::Int(*i),
            Tok::Str(s) => Value::text(s),
            Tok::Kw("null") => Value::Null,
            _ => return None,
        };
        self.pos += 1;
        Some(v)
    }

    /// Whether a query starts here.
    fn at_query(&self) -> bool {
        self.is_kw_at(0, "select") || self.is_kw_at(0, "with")
    }

    fn with_entry(&mut self) -> Res<Named> {
        let name = self.name()?;
        let columns = self.opt_names()?;
        self.need_kw("as")?;
        self.need_sym("(")?;
        let query = self.query()?;
        self.need_sym(")")?;
        Ok(Named { name, columns, query })
    }

    fn query(&mut self) -> Res<Query> {
        let mut with = Vec::new();
        let mut recursive = false;
        if self.kw("with") {
            recursive = self.kw("recursive");
            with = self.list(Self::with_entry)?;
        }
        let first = self.select()?;
        let mut rest = Vec::new();
        loop {
            let op = if self.kw("union") {
                if self.kw("all") {
                    SetOp::UnionAll
                } else {
                    SetOp::Union
                }
            } else if self.kw("except") {
                SetOp::Except
            } else if self.kw("intersect") {
                SetOp::Intersect
            } else {
                break;
            };
            rest.push((op, self.select()?));
        }
        let mut order = Vec::new();
        if self.kw("order") {
            self.need_kw("by")?;
            order = self.list(Self::order_key)?;
        }
        let mut limit = None;
        let mut offset = 0;
        if self.kw("limit") {
            limit = Some(self.int()? as usize);
            if self.kw("offset") {
                offset = self.int()? as usize;
            }
        }
        Ok(Query { with, recursive, first, rest, order, limit, offset })
    }

    fn order_key(&mut self) -> Res<(Key, bool)> {
        let start = self.pos;
        let e = self.expr()?;
        let single = self.pos == start + 1;
        let key = match e {
            Expr::Lit(Value::Int(i)) if single => Key::Pos(i),
            Expr::Col(None, n) if single => Key::Name(n),
            e => Key::Expr(e),
        };
        Ok((key, self.descending()))
    }

    /// An optional ASC or DESC.
    fn descending(&mut self) -> bool {
        !self.kw("asc") && self.kw("desc")
    }

    fn select(&mut self) -> Res<Select> {
        self.need_kw("select")?;
        let distinct = self.kw("distinct");
        let items = self.list(Self::item)?;
        let mut from = Vec::new();
        if self.kw("from") {
            from.push(self.source()?);
            loop {
                let (left, on) = if self.sym(",") {
                    (false, false)
                } else if self.kw("cross") {
                    self.need_kw("join")?;
                    (false, false)
                } else if self.kw("inner") {
                    self.need_kw("join")?;
                    (false, true)
                } else if self.kw("join") {
                    (false, true)
                } else if self.kw("left") {
                    self.kw("outer");
                    self.need_kw("join")?;
                    (true, true)
                } else {
                    break;
                };
                let mut src = self.source()?;
                src.left = left;
                if on {
                    self.need_kw("on")?;
                    src.on = Some(self.expr()?);
                }
                from.push(src);
            }
        } else if items.iter().any(|i| matches!(i, Item::Star)) {
            return Err(Error::Syntax);
        }
        let filter = self.opt_where()?;
        let mut group = Vec::new();
        if self.kw("group") {
            self.need_kw("by")?;
            group = self.list(Self::expr)?;
            // Only columns are in the grammar; aggregates and window functions
            // have their own error.
            let known = |e: &Expr| matches!(e, Expr::Col(..)) || e.has_agg() || e.has_window();
            if !group.iter().all(known) {
                return Err(Error::Syntax);
            }
        }
        let having = if self.kw("having") { Some(self.expr()?) } else { None };
        Ok(Select { distinct, items, from, filter, group, having })
    }

    fn item(&mut self) -> Res<Item> {
        if self.sym("*") {
            return Ok(Item::Star);
        }
        if self.is_sym_at(1, ".") && self.is_sym_at(2, "*") {
            let name = self.name()?;
            self.pos += 2;
            return Ok(Item::TableStar(name));
        }
        let e = self.expr()?;
        let alias = self.alias()?;
        Ok(Item::Expr(e, alias))
    }

    fn alias(&mut self) -> Res<Option<String>> {
        if self.kw("as") {
            self.name().map(Some)
        } else {
            Ok(self.opt_name())
        }
    }

    fn source(&mut self) -> Res<Source> {
        if self.sym("(") {
            let q = self.query()?;
            self.need_sym(")")?;
            let name = self.alias()?.ok_or(Error::Syntax)?;
            return Ok(Source { kind: SourceKind::Query(q), name, left: false, on: None });
        }
        let table = self.name()?;
        let name = self.alias()?.unwrap_or_else(|| table.clone());
        Ok(Source { kind: SourceKind::Table(table), name, left: false, on: None })
    }

    fn expr(&mut self) -> Res<Expr> {
        let mut l = self.and_expr()?;
        while self.kw("or") {
            l = Expr::Bin(BinOp::Or, Box::new(l), Box::new(self.and_expr()?));
        }
        Ok(l)
    }

    fn and_expr(&mut self) -> Res<Expr> {
        let mut l = self.not_expr()?;
        while self.kw("and") {
            l = Expr::Bin(BinOp::And, Box::new(l), Box::new(self.not_expr()?));
        }
        Ok(l)
    }

    fn not_expr(&mut self) -> Res<Expr> {
        if self.kw("not") {
            return Ok(Expr::Not(Box::new(self.not_expr()?)));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Res<Expr> {
        const OPS: [(&str, BinOp); 7] = [
            ("=", BinOp::Eq),
            ("<>", BinOp::Ne),
            ("!=", BinOp::Ne),
            ("<", BinOp::Lt),
            ("<=", BinOp::Le),
            (">", BinOp::Gt),
            (">=", BinOp::Ge),
        ];
        let l = Box::new(self.additive()?);
        for (sym, op) in OPS {
            if self.sym(sym) {
                return Ok(Expr::Bin(op, l, Box::new(self.additive()?)));
            }
        }
        if self.kw("is") {
            let not = self.kw("not");
            self.need_kw("null")?;
            return Ok(Expr::IsNull(l, not));
        }
        let not = self.kw("not");
        if self.kw("in") {
            self.need_sym("(")?;
            let e = if self.at_query() {
                Expr::InQuery(l, Box::new(self.query()?), not)
            } else {
                Expr::InList(l, self.list(Self::expr)?, not)
            };
            self.need_sym(")")?;
            return Ok(e);
        }
        if self.kw("between") {
            let lo = self.additive()?;
            self.need_kw("and")?;
            let hi = self.additive()?;
            return Ok(Expr::Between(l, Box::new(lo), Box::new(hi), not));
        }
        if self.kw("like") {
            return Ok(Expr::Like(l, Box::new(self.additive()?), not));
        }
        if not {
            return Err(Error::Syntax);
        }
        Ok(*l)
    }

    fn additive(&mut self) -> Res<Expr> {
        let mut l = self.multiplicative()?;
        loop {
            let op = if self.sym("+") {
                BinOp::Add
            } else if self.sym("-") {
                BinOp::Sub
            } else {
                return Ok(l);
            };
            l = Expr::Bin(op, Box::new(l), Box::new(self.multiplicative()?));
        }
    }

    fn multiplicative(&mut self) -> Res<Expr> {
        let mut l = self.concat()?;
        loop {
            let op = if self.sym("*") {
                BinOp::Mul
            } else if self.sym("/") {
                BinOp::Div
            } else if self.sym("%") {
                BinOp::Rem
            } else {
                return Ok(l);
            };
            l = Expr::Bin(op, Box::new(l), Box::new(self.concat()?));
        }
    }

    fn concat(&mut self) -> Res<Expr> {
        let mut l = self.unary()?;
        while self.sym("||") {
            l = Expr::Bin(BinOp::Concat, Box::new(l), Box::new(self.unary()?));
        }
        Ok(l)
    }

    fn unary(&mut self) -> Res<Expr> {
        if self.sym("-") {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Res<Expr> {
        if let Some(v) = self.literal() {
            return Ok(Expr::Lit(v));
        }
        if self.sym("(") {
            let e = if self.at_query() {
                Expr::Scalar(Box::new(self.query()?))
            } else {
                self.expr()?
            };
            self.need_sym(")")?;
            return Ok(e);
        }
        if self.kw("exists") {
            self.need_sym("(")?;
            let q = self.query()?;
            self.need_sym(")")?;
            return Ok(Expr::Exists(Box::new(q)));
        }
        if self.kw("case") {
            return self.case();
        }
        let name = self.name()?;
        if self.sym("(") {
            return self.call(&name);
        }
        if self.sym(".") {
            return Ok(Expr::Col(Some(name), self.name()?));
        }
        Ok(Expr::Col(None, name))
    }

    fn case(&mut self) -> Res<Expr> {
        let subject = if self.is_kw_at(0, "when") { None } else { Some(Box::new(self.expr()?)) };
        let mut whens = Vec::new();
        while self.kw("when") {
            let c = self.expr()?;
            self.need_kw("then")?;
            whens.push((c, self.expr()?));
        }
        if whens.is_empty() {
            return Err(Error::Syntax);
        }
        let other = if self.kw("else") { Some(Box::new(self.expr()?)) } else { None };
        self.need_kw("end")?;
        Ok(Expr::Case(subject, whens, other))
    }

    /// The rest of a call, after `name(`.
    fn call(&mut self, name: &str) -> Res<Expr> {
        let agg = match name {
            "count" => Some(AggFn::Count),
            "sum" => Some(AggFn::Sum),
            "avg" => Some(AggFn::Avg),
            "min" => Some(AggFn::Min),
            "max" => Some(AggFn::Max),
            _ => None,
        };
        let mut distinct = false;
        if agg == Some(AggFn::Count) {
            if self.sym("*") {
                self.need_sym(")")?;
                if self.kw("over") {
                    let one = Expr::Lit(Value::Int(1));
                    return self.over(WindowFn::Agg(AggFn::Count), Some(one), None);
                }
                return Ok(Expr::CountStar);
            }
            distinct = self.kw("distinct");
        }
        let args = if !distinct && self.is_sym_at(0, ")") {
            Vec::new()
        } else {
            self.list(Self::expr)?
        };
        self.need_sym(")")?;
        if let Some(f) = agg {
            if !distinct && self.kw("over") {
                return self.window(name, Some(f), args);
            }
            return Ok(Expr::Agg(f, distinct, args));
        }
        let f = match name {
            "length" => Func::Length,
            "upper" => Func::Upper,
            "lower" => Func::Lower,
            "substr" => Func::Substr,
            "abs" => Func::Abs,
            "coalesce" => Func::Coalesce,
            "nullif" => Func::Nullif,
            _ => {
                self.need_kw("over")?;
                return self.window(name, None, args);
            }
        };
        Ok(Expr::Func(f, args))
    }

    /// The rest of a window function, after OVER.
    fn window(&mut self, name: &str, agg: Option<AggFn>, args: Vec<Expr>) -> Res<Expr> {
        let (min, max) = match name {
            "row_number" | "rank" | "dense_rank" => (0, 0),
            "lag" | "lead" => (1, 3),
            _ => (1, 1),
        };
        let fits = (min..=max).contains(&args.len());
        let mut args = args.into_iter();
        let arg = args.next();
        let f = match (agg, name) {
            (Some(f), _) => WindowFn::Agg(f),
            (_, "row_number") => WindowFn::RowNumber,
            (_, "rank") => WindowFn::Rank,
            (_, "dense_rank") => WindowFn::DenseRank,
            (_, "first_value") => WindowFn::FirstValue,
            (_, "last_value") => WindowFn::LastValue,
            (_, "ntile") => match arg {
                Some(Expr::Lit(Value::Int(k))) if k >= 1 => WindowFn::Ntile(k),
                None => WindowFn::Ntile(1),
                _ => return Err(Error::Syntax),
            },
            (_, "lag" | "lead") => match args.next() {
                Some(Expr::Lit(Value::Int(n))) => WindowFn::Shift(if name == "lag" { -n } else { n }),
                None => WindowFn::Shift(if name == "lag" { -1 } else { 1 }),
                _ => return Err(Error::Syntax),
            },
            _ => return Err(Error::Syntax),
        };
        if !fits {
            return Err(Error::Arity);
        }
        let arg = arg.filter(|_| !matches!(f, WindowFn::Ntile(_)));
        self.over(f, arg, args.next())
    }

    /// The parenthesised part after OVER.
    fn over(&mut self, f: WindowFn, arg: Option<Expr>, default: Option<Expr>) -> Res<Expr> {
        self.need_sym("(")?;
        let mut partition = Vec::new();
        if self.kw("partition") {
            self.need_kw("by")?;
            partition = self.list(Self::expr)?;
        }
        let mut order = Vec::new();
        if self.kw("order") {
            self.need_kw("by")?;
            order = self.list(|p| Ok((p.expr()?, p.descending())))?;
        }
        let mut frame = None;
        if self.kw("rows") {
            self.need_kw("between")?;
            let first = self.frame_bound()?;
            self.need_kw("and")?;
            frame = Some((first, self.frame_bound()?));
        }
        self.need_sym(")")?;
        Ok(Expr::Window(Box::new(Window { f, arg, default, partition, order, frame })))
    }

    fn frame_bound(&mut self) -> Res<i64> {
        if self.kw("current") {
            self.need_kw("row")?;
            return Ok(0);
        }
        let n = if self.kw("unbounded") { None } else { Some(self.int()?) };
        if self.kw("preceding") {
            return Ok(n.map_or(i64::MIN, |n| -n));
        }
        self.need_kw("following")?;
        Ok(n.unwrap_or(i64::MAX))
    }
}
