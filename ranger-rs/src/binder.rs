//! `ast` to `plan`: names, types, grouping; every error found before running.
use ranger::prelude::*;
use std::rc::Rc;

use crate::ast::*;
use crate::catalog::{Catalog, Column, ForeignKey, Table, View};
use crate::plan::*;
use crate::value;
use crate::value::{Op, Ty, Value};

/// Above every level of a query.
const NO_LEVEL: int = 1000000;

/// A source as the names of a query see it; `at` is its first column in the row.
struct Named {
    name: string,
    cols: Vec<OutCol>,
    at: int,
}

/// What the expressions of one SELECT see. When `grouped`, only `keys` may be
/// used. `agg_ok` and `win_ok`: an aggregate or a window function may stand here.
struct Scope {
    sources: Vec<Named>,
    grouped: bool,
    keys: Vec<int>,
    agg_ok: bool,
    win_ok: bool,
    aggs: Vec<PAgg>,
    windows: Vec<PWindow>,
}

/// A WITH name. Without a plan it is the recursive one, read from place `work`.
struct CteDef {
    name: string,
    cols: Vec<OutCol>,
    plan: Option<Rc<PQuery>>,
    work: int,
}

struct Found {
    col: int,
    ty: Ty,
}

/// A checked SELECT with its output columns and sort keys (positions in `items`).
struct BoundSelect {
    select: PSelect,
    cols: Vec<OutCol>,
    order: Vec<int>,
}

/// A literal with its type; NULL is untyped.
fn literal(v: &Value) -> Typed {
    let ty = match v {
        Value::Null => Ty::Any,
        Value::Int(_) => Ty::Int,
        Value::Text(_) => Ty::Text,
    };
    typed(PExpr::Const(Constant { v: v.clone() }), ty)
}

/// The checked SELECTs of a query with its output columns and sort keys.
struct BoundParts {
    parts: Vec<PPart>,
    cols: Vec<OutCol>,
    order: Vec<int>,
}

/// `queries`, `sources` and `works` count the places a run needs. Scopes from
/// `base` and WITH names from `cte_base` are visible. `low` is the lowest level
/// whose columns the query being checked has used. `access` has the user whose
/// statement this is and what the policies let through; `values` are the
/// values of its parameters.
pub struct Binder {
    pub queries: int,
    pub sources: int,
    pub works: int,
    scopes: Vec<Scope>,
    base: usize,
    ctes: Vec<CteDef>,
    cte_base: usize,
    low: int,
    access: Rc<Access>,
    values: Vec<Value>,
}

fn exprs(list: Vec<Typed>) -> Vec<PExpr> {
    let mut out: Vec<PExpr> = Vec::new();
    for t in list {
        out.push(t.e);
    }
    out
}

fn copy_cols(cols: &Vec<OutCol>) -> Vec<OutCol> {
    let mut out: Vec<OutCol> = Vec::new();
    for c in cols.iter() {
        out.push(OutCol { name: c.name.clone(), ty: c.ty });
    }
    out
}

/// The columns with the names of a column list, when there is one.
fn rename(cols: &Vec<OutCol>, names: &Vec<string>) -> Result<Vec<OutCol>, string> {
    let mut out = copy_cols(cols);
    if names.len() > 0 {
        if names.len() != cols.len() {
            return Err(fail("arity"));
        }
        for i in 0..names.len() {
            out[i].name = names[i].clone();
        }
    }
    Ok(out)
}

/// The output column a sort key means, or -1 when it is an expression.
fn output_key(k: &OrderKey, cols: &Vec<OutCol>) -> Result<int, string> {
    if !k.bare {
        return Ok(-1);
    }
    let n = int_literal(&k.e);
    if n >= 0 {
        if n == 0 || n > cols.len() as int {
            return Err(fail("arity"));
        }
        return Ok(n - 1);
    }
    if let Expr::Column(c) = &k.e {
        for i in 0..cols.len() {
            if cols[i].name == c.name {
                return Ok(i as int);
            }
        }
    }
    Ok(-1)
}

/// Does a SELECT read the name in its own FROM?
fn reads(s: &Select, name: &str) -> bool {
    for src in s.sources.iter() {
        if src.query.is_none() && src.table == name {
            return true;
        }
    }
    false
}

fn is_recursive(c: &Cte) -> bool {
    let q = &c.query;
    for inner in q.with.iter() {
        if inner.name == c.name {
            return false;
        }
    }
    q.parts.len() == 2 && (q.parts[1].op == SetOp::Union || q.parts[1].op == SetOp::UnionAll) && reads(&q.parts[1].select, &c.name)
}

impl Binder {
    /// A binder for the statements of the owner, whom no policy limits.
    pub fn new() -> Binder {
        Binder::of(Rc::new(Access { user: "admin".to_string(), guards: vec![] }))
    }

    /// A binder for the statements of a user.
    pub fn of(access: Rc<Access>) -> Binder {
        Binder { queries: 0, sources: 0, works: 0, scopes: vec![], base: 0, ctes: vec![], cte_base: 0, low: NO_LEVEL, access: access, values: vec![] }
    }

    /// A binder for a statement of a user whose parameters have these values:
    /// `?` number k stands for the literal of value k.
    pub fn given(access: Rc<Access>, values: &Vec<Value>) -> Binder {
        let mut b = Binder::of(access);
        for v in values.iter() {
            b.values.push(v.clone());
        }
        b
    }

    /// The level of the query being checked; the outermost one has 0.
    fn level(&self) -> int {
        self.scopes.len() as int - self.base as int
    }

    fn push_scope(&mut self) {
        self.scopes.push(Scope { sources: vec![], grouped: false, keys: vec![], agg_ok: false, win_ok: false, aggs: vec![], windows: vec![] });
    }

    // ---- queries

    pub fn query(&mut self, cat: &Catalog, q: &Query) -> Result<PQuery, string> {
        let level = self.level();
        let low = self.low;
        self.low = NO_LEVEL;
        let names = self.ctes.len();
        self.with(cat, q)?;
        let bound = self.parts(cat, q)?;
        let mut desc: Vec<bool> = Vec::new();
        for k in q.order.iter() {
            desc.push(k.desc);
        }
        self.ctes.truncate(names);
        let correlated = self.low < level;
        if !correlated || low < self.low {
            self.low = low;
        }
        self.queries += 1;
        Ok(PQuery { id: self.queries - 1, correlated: correlated, isolated: false, recursive: false, work: 0, cols: bound.cols, parts: bound.parts, order: bound.order, desc: desc, limit: q.limit, offset: q.offset })
    }

    /// The SELECTs of a query and the set operations between them. Nested
    /// queries recurse through `query`, `select` and `expr`, so each of them
    /// leaves its work to smaller functions like this one: a stack that is
    /// small by default (JavaScript's) must hold `parser::MAX_DEPTH` levels.
    fn parts(&mut self, cat: &Catalog, q: &Query) -> Result<BoundParts, string> {
        let mut parts: Vec<PPart> = Vec::new();
        let none: Vec<OrderKey> = vec![];
        let single = q.parts.len() == 1;
        let first = self.select(cat, &q.parts[0].select, if single { &q.order } else { &none })?;
        let mut cols = first.cols;
        let mut order = first.order;
        parts.push(PPart { op: SetOp::First, select: first.select });
        for i in 1..q.parts.len() {
            let next = self.select(cat, &q.parts[i].select, &none)?;
            self.combine(&mut cols, &next.cols)?;
            parts.push(PPart { op: q.parts[i].op, select: next.select });
        }
        if !single {
            for k in q.order.iter() {
                let i = output_key(k, &cols)?;
                if i < 0 {
                    return Err(fail("column"));
                }
                order.push(i);
            }
        }
        Ok(BoundParts { parts: parts, cols: cols, order: order })
    }

    /// The columns of a set operation so far take in those of the next SELECT.
    fn combine(&mut self, cols: &mut Vec<OutCol>, next: &Vec<OutCol>) -> Result<bool, string> {
        if cols.len() != next.len() {
            return Err(fail("arity"));
        }
        for i in 0..next.len() {
            let ty = unify(cols[i].ty, next[i].ty)?;
            cols[i].ty = ty;
        }
        Ok(true)
    }

    fn with(&mut self, cat: &Catalog, q: &Query) -> Result<bool, string> {
        for i in 0..q.with.len() {
            let c = &q.with[i];
            for j in 0..i {
                if q.with[j].name == c.name {
                    return Err(fail("table"));
                }
            }
            let base = self.base;
            self.base = self.scopes.len();
            let mut plan = if q.recursive && is_recursive(c) { self.recursive(cat, c)? } else { self.query(cat, &c.query)? };
            self.base = base;
            plan.isolated = true;
            let cols = rename(&plan.cols, &c.cols)?;
            self.ctes.push(CteDef { name: c.name.clone(), cols: cols, plan: Some(Rc::new(plan)), work: 0 });
        }
        Ok(true)
    }

    fn recursive(&mut self, cat: &Catalog, c: &Cte) -> Result<PQuery, string> {
        let none: Vec<OrderKey> = vec![];
        let names = self.ctes.len();
        let low = self.low;
        self.with(cat, &c.query)?;
        let first = self.select(cat, &c.query.parts[0].select, &none)?;
        let mut cols = first.cols;
        let work = self.works;
        self.works += 1;
        let own = rename(&cols, &c.cols)?;
        self.ctes.push(CteDef { name: c.name.clone(), cols: own, plan: None, work: work });
        let step = self.select(cat, &c.query.parts[1].select, &none)?;
        self.combine(&mut cols, &step.cols)?;
        self.ctes.truncate(names);
        self.low = low;
        let parts = vec![PPart { op: SetOp::First, select: first.select }, PPart { op: c.query.parts[1].op, select: step.select }];
        self.queries += 1;
        Ok(PQuery { id: self.queries - 1, correlated: false, isolated: true, recursive: true, work: work, cols: cols, parts: parts, order: vec![], desc: vec![], limit: c.query.limit, offset: c.query.offset })
    }

    /// The query of a view, checked as if it stood alone; the columns get the view's names.
    pub fn view(&mut self, cat: &Catalog, names: &Vec<string>, q: &Query) -> Result<PQuery, string> {
        let base = self.base;
        let cte_base = self.cte_base;
        self.base = self.scopes.len();
        self.cte_base = self.ctes.len();
        let mut plan = self.query(cat, q)?;
        self.base = base;
        self.cte_base = cte_base;
        plan.isolated = true;
        plan.cols = rename(&plan.cols, names)?;
        Ok(plan)
    }

    // ---- sources

    fn new_source(&mut self, kind: SourceKind, number: int, query: Option<Rc<PQuery>>) -> PSource {
        self.sources += 1;
        PSource { id: self.sources - 1, kind: kind, number: number, query: query, at: 0, width: 0, left: false, filter: vec![], pairs: vec![], key: -1, key_pairs: vec![], on: vec![], after: vec![], fixed: false }
    }

    /// Adds a source to the SELECT and its name to `named`.
    fn source(&mut self, cat: &Catalog, s: &Source, sel: &mut PSelect, named: &mut Vec<Named>) -> Result<bool, string> {
        let mut cols: Vec<OutCol> = Vec::new();
        let mut src = if let Some(q) = &s.query {
            let plan = self.query(cat, q)?;
            cols = copy_cols(&plan.cols);
            self.new_source(SourceKind::Query, 0, Some(Rc::new(plan)))
        } else {
            self.named_source(cat, &s.table, &mut cols)?
        };
        src.at = sel.width;
        src.width = cols.len() as int;
        src.left = s.left;
        sel.width += src.width;
        named.push(Named { name: s.name.clone(), cols: cols, at: src.at });
        sel.sources.push(src);
        Ok(true)
    }

    /// A WITH name, a table or a view, in this order.
    fn named_source(&mut self, cat: &Catalog, name: &str, cols: &mut Vec<OutCol>) -> Result<PSource, string> {
        let mut i = self.ctes.len();
        while i > self.cte_base {
            i -= 1;
            if self.ctes[i].name == name {
                for c in self.ctes[i].cols.iter() {
                    cols.push(OutCol { name: c.name.clone(), ty: c.ty });
                }
                if let Some(p) = &self.ctes[i].plan {
                    let plan = Rc::clone(p);
                    return Ok(self.new_source(SourceKind::Query, 0, Some(plan)));
                }
                let work = self.ctes[i].work;
                return Ok(self.new_source(SourceKind::Work, work, None));
            }
        }
        let t = cat.table(name);
        if t >= 0 {
            for c in cat.tables[t as usize].cols.iter() {
                cols.push(OutCol { name: c.name.clone(), ty: c.ty });
            }
            let mut src = self.new_source(SourceKind::Table, t, None);
            // judged before every other condition: no other one sees a hidden row
            src.filter = guard_conditions(&self.access, t, false);
            return Ok(src);
        }
        let v = cat.view(name);
        if v < 0 {
            return Err(fail("table"));
        }
        let view: &View = &cat.views[v as usize];
        let plan = self.view(cat, &view.cols, &view.query)?;
        for c in plan.cols.iter() {
            cols.push(OutCol { name: c.name.clone(), ty: c.ty });
        }
        Ok(self.new_source(SourceKind::Query, 0, Some(Rc::new(plan))))
    }

    // ---- SELECT

    fn select(&mut self, cat: &Catalog, s: &Select, order: &Vec<OrderKey>) -> Result<BoundSelect, string> {
        let mut sel = empty_select();
        let mut named: Vec<Named> = Vec::new();
        // a query in FROM does not see this SELECT, so its scope comes after
        for src in s.sources.iter() {
            self.source(cat, src, &mut sel, &mut named)?;
        }
        self.push_scope();
        let top = self.scopes.len() - 1;
        let mut conds: Vec<Cond> = Vec::new();
        let mut i: usize = 0;
        for n in named {
            self.scopes[top].sources.push(n);
            if let Some(on) = &s.sources[i].on {
                self.conditions(cat, on, if s.sources[i].left { i as int } else { -1 }, &mut conds)?;
            }
            i += 1;
        }
        if let Some(c) = &s.cond {
            self.conditions(cat, c, -1, &mut conds)?;
        }
        arrange(cat, &mut sel, conds);
        let grouped = self.group(s, order, &mut sel)?;
        if let Some(h) = &s.having {
            let mut having: Vec<Cond> = Vec::new();
            self.scopes[top].agg_ok = true;
            self.conditions(cat, h, -1, &mut having)?;
            for c in having {
                sel.having.push(c.e);
            }
        }
        self.scopes[top].agg_ok = grouped;
        self.scopes[top].win_ok = true;
        let cols = self.items(cat, s, &mut sel)?;
        let keys = self.sort_keys(cat, s, order, &cols, &mut sel)?;
        sel.distinct = s.distinct;
        if let Some(scope) = self.scopes.pop() {
            sel.aggs = scope.aggs;
            sel.windows = scope.windows;
        }
        Ok(BoundSelect { select: sel, cols: cols, order: keys })
    }

    /// The items of a SELECT go to `sel`; their output columns.
    fn items(&mut self, cat: &Catalog, s: &Select, sel: &mut PSelect) -> Result<Vec<OutCol>, string> {
        let mut cols: Vec<OutCol> = Vec::new();
        for item in s.items.iter() {
            match item {
                Item::Star => {
                    if s.sources.len() == 0 {
                        return Err(fail("syntax"));
                    }
                    self.star("", sel, &mut cols)?;
                }
                Item::TableStar(t) => {
                    self.star(t, sel, &mut cols)?;
                }
                Item::Value(v) => {
                    let t = self.expr(cat, &v.e)?;
                    let mut name = v.alias.clone();
                    if name == "" {
                        name = match &v.e {
                            Expr::Column(c) => c.name.clone(),
                            _ => "?".to_string(),
                        };
                    }
                    cols.push(OutCol { name: name, ty: t.ty });
                    sel.items.push(t.e);
                }
            }
        }
        Ok(cols)
    }

    /// The sort keys as positions in the items; an expression is added behind them.
    fn sort_keys(&mut self, cat: &Catalog, s: &Select, order: &Vec<OrderKey>, cols: &Vec<OutCol>, sel: &mut PSelect) -> Result<Vec<int>, string> {
        let mut keys: Vec<int> = Vec::new();
        for k in order.iter() {
            let out = output_key(k, cols)?;
            if out >= 0 {
                keys.push(out);
            } else if s.distinct {
                return Err(fail("column"));
            } else {
                let t = self.expr(cat, &k.e)?;
                keys.push(sel.items.len() as int);
                sel.items.push(t.e);
            }
        }
        Ok(keys)
    }

    /// Decides whether the SELECT is grouped and by what; the scope follows.
    fn group(&mut self, s: &Select, order: &Vec<OrderKey>, sel: &mut PSelect) -> Result<bool, string> {
        let mut grouped = s.group.len() > 0 || s.having.is_some();
        for item in s.items.iter() {
            if let Item::Value(v) = item {
                grouped = grouped || has_aggregate(&v.e, false);
            }
        }
        for k in order.iter() {
            grouped = grouped || has_aggregate(&k.e, false);
        }
        let top = self.scopes.len() - 1;
        let mut keys: Vec<int> = Vec::new();
        for g in s.group.iter() {
            match g {
                Expr::Column(c) => {
                    let t = self.column(c)?;
                    // a column of an enclosing query is one value and groups nothing
                    if let PExpr::Col(i) = &t.e {
                        keys.push(*i);
                    }
                }
                _ => return Err(fail("aggregate")),
            }
        }
        for k in keys.iter() {
            sel.keys.push(*k);
        }
        sel.grouped = grouped;
        sel.one_group = s.group.len() == 0;
        self.scopes[top].keys = keys;
        self.scopes[top].grouped = grouped;
        Ok(grouped)
    }

    /// `*` for an empty `table`, else `table.*`.
    fn star(&mut self, table: &str, sel: &mut PSelect, cols: &mut Vec<OutCol>) -> Result<bool, string> {
        let scope = &self.scopes[self.scopes.len() - 1];
        let mut hit = false;
        for s in scope.sources.iter() {
            if table == "" || s.name == table {
                hit = true;
                for i in 0..s.cols.len() {
                    let col = own_column(scope, s.at + i as int)?;
                    sel.items.push(PExpr::Col(col));
                    cols.push(OutCol { name: s.cols[i].name.clone(), ty: s.cols[i].ty });
                }
            }
        }
        if hit {
            Ok(true)
        } else {
            Err(fail("table"))
        }
    }

    /// The parts of a condition joined by AND, each of them an INT.
    fn conditions(&mut self, cat: &Catalog, e: &Expr, join: int, out: &mut Vec<Cond>) -> Result<bool, string> {
        if let Expr::Call(c) = e {
            if c.op == Op::And {
                for a in c.args.iter() {
                    self.conditions(cat, a, join, out)?;
                }
                return Ok(true);
            }
        }
        let t = self.expr(cat, e)?;
        unify(t.ty, Ty::Int)?;
        out.push(Cond { e: t.e, join: join });
        Ok(true)
    }

    // ---- names

    /// The innermost query that knows the name has the column.
    fn column(&mut self, c: &ColumnRef) -> Result<Typed, string> {
        let mut k = self.scopes.len();
        while k > self.base {
            k -= 1;
            let found = find_column(&self.scopes[k], c)?;
            if found.col >= 0 {
                let col = own_column(&self.scopes[k], found.col)?;
                if k == self.scopes.len() - 1 {
                    return Ok(typed(PExpr::Col(col), found.ty));
                }
                let level = k as int - self.base as int;
                if level < self.low {
                    self.low = level;
                }
                return Ok(typed(PExpr::Outer(OuterCol { level: level, col: col }), found.ty));
            }
        }
        Err(fail(if c.table == "" { "column" } else { "table" }))
    }

    // ---- expressions

    /// Only dispatches, see `parts`.
    pub fn expr(&mut self, cat: &Catalog, e: &Expr) -> Result<Typed, string> {
        match e {
            Expr::Lit(l) => Ok(literal(&l.v)),
            Expr::Column(c) => self.column(c),
            Expr::Param(k) => self.param(*k),
            Expr::User => Ok(typed(PExpr::Const(Constant { v: value::text(&self.access.user) }), Ty::Text)),
            Expr::Call(c) => self.call(cat, c),
            Expr::Chain(c) => self.chain(cat, c),
            Expr::Scalar(q) => self.scalar(cat, q),
            Expr::Exists(q) => self.exists(cat, q),
            Expr::InQuery(q) => self.in_query(cat, q),
            Expr::Agg(a) => self.aggregate(cat, a),
            Expr::Window(w) => self.window(cat, w),
        }
    }

    /// `parameter` when the statement has no value for it.
    fn param(&self, k: int) -> Result<Typed, string> {
        if k < 1 || k > self.values.len() as int {
            return Err(fail("parameter"));
        }
        Ok(literal(&self.values[(k - 1) as usize]))
    }

    fn call(&mut self, cat: &Catalog, c: &Call) -> Result<Typed, string> {
        let args = self.expr_list(cat, &c.args)?;
        let ty = call_type(c.op, &args)?;
        Ok(typed(PExpr::Call(PCall { op: c.op, args: exprs(args) }), ty))
    }

    fn chain(&mut self, cat: &Catalog, c: &Chain) -> Result<Typed, string> {
        let first = self.expr(cat, &c.first)?;
        unify(first.ty, Ty::Int)?;
        let mut steps: Vec<PStep> = Vec::new();
        for s in c.steps.iter() {
            let t = self.expr(cat, &s.e)?;
            unify(t.ty, Ty::Int)?;
            steps.push(PStep { op: s.op, e: t.e });
        }
        Ok(typed(PExpr::Chain(PChain { first: Box::new(first.e), steps: steps }), Ty::Int))
    }

    fn scalar(&mut self, cat: &Catalog, q: &Query) -> Result<Typed, string> {
        let plan = self.query(cat, q)?;
        if plan.cols.len() != 1 {
            return Err(fail("arity"));
        }
        let ty = plan.cols[0].ty;
        Ok(typed(PExpr::Scalar(Box::new(plan)), ty))
    }

    fn exists(&mut self, cat: &Catalog, q: &Query) -> Result<Typed, string> {
        let plan = self.query(cat, q)?;
        Ok(typed(PExpr::Exists(Box::new(plan)), Ty::Int))
    }

    fn in_query(&mut self, cat: &Catalog, q: &InQuery) -> Result<Typed, string> {
        let x = self.expr(cat, &q.x)?;
        let plan = self.query(cat, &q.query)?;
        if plan.cols.len() != 1 {
            return Err(fail("arity"));
        }
        unify(x.ty, plan.cols[0].ty)?;
        Ok(typed(PExpr::InQuery(PInQuery { x: Box::new(x.e), query: Box::new(plan) }), Ty::Int))
    }

    fn expr_list(&mut self, cat: &Catalog, list: &Vec<Expr>) -> Result<Vec<Typed>, string> {
        let mut out: Vec<Typed> = Vec::new();
        for e in list.iter() {
            let t = self.expr(cat, e)?;
            out.push(t);
        }
        Ok(out)
    }

    /// The argument of an aggregate sees the rows before grouping.
    fn aggregate(&mut self, cat: &Catalog, a: &AggCall) -> Result<Typed, string> {
        let top = self.scopes.len() - 1;
        if !self.scopes[top].agg_ok {
            return Err(fail("aggregate"));
        }
        if a.args.len() != (if a.star { 0 } else { 1 }) {
            return Err(fail("arity"));
        }
        let win_ok = self.scopes[top].win_ok;
        self.scopes[top].agg_ok = false;
        self.scopes[top].win_ok = false;
        self.scopes[top].grouped = false;
        let args = self.expr_list(cat, &a.args)?;
        self.scopes[top].agg_ok = true;
        self.scopes[top].win_ok = win_ok;
        self.scopes[top].grouped = true;
        let ty = function_type(a.fun, &args)?;
        let col = self.scopes[top].keys.len() + self.scopes[top].aggs.len();
        self.scopes[top].aggs.push(PAgg { fun: a.fun, distinct: a.distinct, args: exprs(args) });
        Ok(typed(PExpr::Col(col as int), ty))
    }

    fn window(&mut self, cat: &Catalog, w: &WinCall) -> Result<Typed, string> {
        let top = self.scopes.len() - 1;
        if !self.scopes[top].win_ok {
            return Err(fail("aggregate"));
        }
        if w.extra {
            return Err(fail("arity"));
        }
        self.scopes[top].win_ok = false;
        let args = self.expr_list(cat, &w.args)?;
        let partition = self.expr_list(cat, &w.partition)?;
        let mut order: Vec<PExpr> = Vec::new();
        let mut desc: Vec<bool> = Vec::new();
        for k in w.order.iter() {
            let t = self.expr(cat, &k.e)?;
            order.push(t.e);
            desc.push(k.desc);
        }
        self.scopes[top].win_ok = true;
        let ty = function_type(w.fun, &args)?;
        let mut end = w.end;
        if !w.framed && order.len() == 0 {
            end = Bound { side: 1, offset: 0 };
        }
        let peers = !w.framed && order.len() > 0;
        let i = self.scopes[top].windows.len() as int;
        self.scopes[top].windows.push(PWindow { fun: w.fun, args: exprs(args), n: w.n, partition: exprs(partition), order: order, desc: desc, start: w.start, end: end, peers: peers });
        Ok(typed(PExpr::Win(i), ty))
    }

    // ---- statements that change data

    /// The columns of a CREATE TABLE.
    pub fn table_columns(&mut self, c: &CreateTable) -> Result<Vec<Column>, string> {
        let mut cols: Vec<Column> = Vec::new();
        for d in c.cols.iter() {
            for other in cols.iter() {
                if other.name == d.name {
                    return Err(fail("column"));
                }
            }
            let ty = match &d.default {
                Value::Null => Ty::Any,
                Value::Int(_) => Ty::Int,
                Value::Text(_) => Ty::Text,
            };
            if d.negative_text {
                return Err(fail("type"));
            }
            unify(ty, d.ty)?;
            cols.push(Column { name: d.name.clone(), ty: d.ty, not_null: d.not_null, unique: d.unique, default: d.default.clone() });
        }
        Ok(cols)
    }

    pub fn insert(&mut self, cat: &Catalog, s: &Insert) -> Result<PInsert, string> {
        let table = cat.own_table(&s.table);
        if table < 0 {
            return Err(fail("table"));
        }
        let t = &cat.tables[table as usize];
        let mut map: Vec<int> = Vec::new();
        for name in s.cols.iter() {
            let col = t.column(name);
            if col < 0 || map.contains(&col) {
                return Err(fail("column"));
            }
            map.push(col);
        }
        if s.cols.len() == 0 {
            for i in 0..t.cols.len() {
                map.push(i as int);
            }
        }
        let mut query: Option<PQuery> = None;
        if let Some(q) = &s.query {
            let plan = self.query(cat, q)?;
            if plan.cols.len() != map.len() {
                return Err(fail("arity"));
            }
            for i in 0..map.len() {
                unify(plan.cols[i].ty, t.cols[map[i] as usize].ty)?;
            }
            query = Some(plan);
        }
        self.push_scope();
        let mut rows: Vec<PValues> = Vec::new();
        for r in s.rows.iter() {
            if r.items.len() != map.len() {
                return Err(fail("arity"));
            }
            let items = self.expr_list(cat, &r.items)?;
            for i in 0..map.len() {
                unify(items[i].ty, t.cols[map[i] as usize].ty)?;
            }
            rows.push(PValues { items: exprs(items) });
        }
        self.scopes.pop();
        Ok(PInsert { table: table, map: map, rows: rows, query: query, check: guard_conditions(&self.access, table, true) })
    }

    /// A CREATE INDEX: the name is free, the table is a table, and the columns
    /// are its columns, each once.
    pub fn index(&mut self, cat: &Catalog, c: &CreateIndex) -> Result<PIndex, string> {
        if cat.exists(&c.name) {
            return Err(fail("table"));
        }
        let table = cat.own_table(&c.table);
        if table < 0 {
            return Err(fail("table"));
        }
        let mut cols: Vec<int> = Vec::new();
        for name in c.cols.iter() {
            let col = cat.tables[table as usize].column(name);
            if col < 0 || cols.contains(&col) {
                return Err(fail("column"));
            }
            cols.push(col);
        }
        Ok(PIndex { table: table, cols: cols })
    }

    /// A DROP INDEX: the number of the index.
    pub fn drop_index(&mut self, cat: &Catalog, name: &str) -> Result<int, string> {
        let index = cat.index(name);
        if index < 0 {
            return Err(fail("table"));
        }
        Ok(index)
    }

    // ---- policies

    /// The condition of a policy over a row of its table.
    pub fn policy(&mut self, cat: &Catalog, table: &str, cond: &Expr) -> Result<PExpr, string> {
        let t = cat.own_table(table);
        if t < 0 {
            return Err(fail("table"));
        }
        self.row_condition(cat, t, cond)
    }

    /// An INT condition over a row of table number `t`, without subqueries,
    /// aggregates and window functions.
    fn row_condition(&mut self, cat: &Catalog, t: int, cond: &Expr) -> Result<PExpr, string> {
        if has_query(cond) {
            return Err(fail("syntax"));
        }
        let table = &cat.tables[t as usize];
        let mut cols: Vec<OutCol> = Vec::new();
        for c in table.cols.iter() {
            cols.push(OutCol { name: c.name.clone(), ty: c.ty });
        }
        self.push_scope();
        let top = self.scopes.len() - 1;
        self.scopes[top].sources.push(Named { name: table.name.clone(), cols: cols, at: 0 });
        let bound = self.expr(cat, cond)?;
        unify(bound.ty, Ty::Int)?;
        self.scopes.pop();
        Ok(bound.e)
    }

    // ---- CHECK and foreign keys

    /// The CHECK conditions of table number `t`.
    pub fn checks(&mut self, cat: &Catalog, t: int) -> Result<Vec<PExpr>, string> {
        let mut out: Vec<PExpr> = Vec::new();
        for c in cat.tables[t as usize].checks.iter() {
            let e = self.row_condition(cat, t, c)?;
            out.push(e);
        }
        Ok(out)
    }

    /// The CHECK conditions of every table, by its number.
    pub fn all_checks(&mut self, cat: &Catalog) -> Vec<Vec<PExpr>> {
        let mut out: Vec<Vec<PExpr>> = Vec::new();
        for t in 0..cat.tables.len() {
            // checked when the table was made
            let checks = match self.checks(cat, t as int) {
                Ok(list) => list,
                Err(_) => vec![],
            };
            out.push(checks);
        }
        out
    }

    /// The constraints of a table that has just been made as number `t`: its
    /// CHECK conditions are checked, and its foreign keys checked and returned.
    /// The errors of the foreign keys come by kind: `table`, `column`, `type`,
    /// then `constraint`.
    pub fn constraints(&mut self, cat: &Catalog, t: int, c: &CreateTable) -> Result<Vec<ForeignKey>, string> {
        for cond in c.checks.iter() {
            self.row_condition(cat, t, cond)?;
        }
        let mut parents: Vec<int> = Vec::new();
        for f in c.foreign.iter() {
            let p = cat.own_table(&f.parent);
            if p < 0 {
                return Err(fail("table"));
            }
            parents.push(p);
        }
        let mut own: Vec<Vec<int>> = Vec::new();
        let mut theirs: Vec<Vec<int>> = Vec::new();
        for i in 0..c.foreign.len() {
            let f = &c.foreign[i];
            let parent = &cat.tables[parents[i] as usize];
            let cols = columns_named(&cat.tables[t as usize], &f.cols)?;
            let mut refers: Vec<int> = Vec::new();
            if f.parent_cols.len() == 0 {
                if parent.primary < 0 {
                    return Err(fail("column"));
                }
                refers.push(parent.primary);
            } else {
                refers = columns_named(parent, &f.parent_cols)?;
            }
            if cols.len() != refers.len() {
                return Err(fail("column"));
            }
            own.push(cols);
            theirs.push(refers);
        }
        for i in 0..own.len() {
            let parent = &cat.tables[parents[i] as usize];
            for j in 0..own[i].len() {
                if cat.tables[t as usize].cols[own[i][j] as usize].ty != parent.cols[theirs[i][j] as usize].ty {
                    return Err(fail("type"));
                }
            }
        }
        let mut out: Vec<ForeignKey> = Vec::new();
        for i in 0..own.len() {
            let parent = &cat.tables[parents[i] as usize];
            let key = parent.unique_on(&theirs[i]);
            if key < 0 {
                return Err(fail("constraint"));
            }
            // the child columns in the order of the parent's key
            let mut cols: Vec<int> = Vec::new();
            for k in parent.keys[key as usize].cols.iter() {
                for j in 0..theirs[i].len() {
                    if theirs[i][j] == *k {
                        cols.push(own[i][j]);
                    }
                }
            }
            let f = &c.foreign[i];
            out.push(ForeignKey { cols: cols, parent: parents[i], key: key, on_delete: f.on_delete, on_update: f.on_update });
        }
        Ok(out)
    }

    /// The access of this binder's user, given the policies that are for the
    /// user's roles.
    pub fn access(&mut self, cat: &Catalog, mine: &Vec<int>) -> Access {
        let mut guards: Vec<Guard> = Vec::new();
        for _ in 0..cat.tables.len() {
            guards.push(Guard { secured: false, read: vec![], change: vec![] });
        }
        for i in 0..cat.policies.len() {
            if cat.is_policy(i as int) {
                guards[cat.policies[i].table as usize].secured = true;
            }
        }
        for i in mine.iter() {
            let p = &cat.policies[*i as usize];
            // checked when it was made; otherwise it lets nothing through
            let e = match self.policy(cat, &p.on, &p.cond) {
                Ok(bound) => bound,
                Err(_) => PExpr::Const(Constant { v: Value::Int(0) }),
            };
            let t = p.table as usize;
            if p.all {
                guards[t].change.push(moved(&e, 0));
            }
            guards[t].read.push(e);
        }
        Access { user: self.access.user.clone(), guards: guards }
    }

    /// An UPDATE, or a DELETE when there are no `sets`.
    pub fn change(&mut self, cat: &Catalog, name: &str, cond: &Option<Expr>, sets: &Vec<Assign>) -> Result<PChange, string> {
        let table = cat.own_table(name);
        if table < 0 {
            return Err(fail("table"));
        }
        let mut sel = empty_select();
        let mut named: Vec<Named> = Vec::new();
        let source = Source { table: name.to_string(), query: None, name: name.to_string(), left: false, on: None };
        self.source(cat, &source, &mut sel, &mut named)?;
        // only rows that the user may change, which are also rows to be read
        sel.sources[0].filter = guard_conditions(&self.access, table, true);
        self.push_scope();
        let top = self.scopes.len() - 1;
        self.scopes[top].sources = named;
        let mut conds: Vec<Cond> = Vec::new();
        if let Some(c) = cond {
            self.conditions(cat, c, -1, &mut conds)?;
        }
        arrange(cat, &mut sel, conds);
        let mut out: Vec<PAssign> = Vec::new();
        for s in sets.iter() {
            let col = cat.tables[table as usize].column(&s.col);
            if col < 0 {
                return Err(fail("column"));
            }
            for other in out.iter() {
                if other.col == col {
                    return Err(fail("column"));
                }
            }
            let t = self.expr(cat, &s.e)?;
            unify(t.ty, cat.tables[table as usize].cols[col as usize].ty)?;
            out.push(PAssign { col: col, e: t.e });
        }
        self.scopes.pop();
        Ok(PChange { table: table, select: sel, sets: out, check: guard_conditions(&self.access, table, true) })
    }
}

/// The numbers of the columns of a table with these names; `column` for a
/// name the table does not have or one given twice.
fn columns_named(t: &Table, names: &Vec<string>) -> Result<Vec<int>, string> {
    let mut out: Vec<int> = Vec::new();
    for n in names.iter() {
        let col = t.column(n);
        if col < 0 || out.contains(&col) {
            return Err(fail("column"));
        }
        out.push(col);
    }
    Ok(out)
}

/// The place of an input column in the row: after grouping, among the keys.
fn own_column(s: &Scope, col: int) -> Result<int, string> {
    if !s.grouped {
        return Ok(col);
    }
    for i in 0..s.keys.len() {
        if s.keys[i] == col {
            return Ok(i as int);
        }
    }
    Err(fail("aggregate"))
}

/// The input column of that name in one SELECT; `col` is -1 when there is none.
fn find_column(s: &Scope, c: &ColumnRef) -> Result<Found, string> {
    let mut found = Found { col: -1, ty: Ty::Any };
    let mut table_known = false;
    for src in s.sources.iter() {
        if c.table == "" || src.name == c.table {
            table_known = true;
            for i in 0..src.cols.len() {
                if src.cols[i].name == c.name {
                    if found.col >= 0 {
                        return Err(fail("column"));
                    }
                    found = Found { col: src.at + i as int, ty: src.cols[i].ty };
                    break;
                }
            }
        }
    }
    if found.col < 0 && table_known && c.table != "" {
        return Err(fail("column"));
    }
    Ok(found)
}
