//! Name resolution, type and aggregate checks: AST to executable plan.

use crate::ast::{
    self, AggFn, BinOp, Expr, Func, Item, Key, RowsFrame, SetOp, SourceKind, WindowFn,
};
use crate::db::{Relation, Relations};
use crate::exec::{InSet, SourceData};
use crate::value::{Error, Map, Res, Row, Ty, Value};
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// A bound expression. Columns name their frame by distance (0 = own query).
pub enum E {
    Const(Value),
    Col { up: usize, src: usize, col: usize },
    Agg(usize),
    Window(usize),
    Neg(Box<E>),
    Not(Box<E>),
    Bin(BinOp, Box<E>, Box<E>),
    IsNull(Box<E>, bool),
    InList(Box<E>, Vec<E>, bool),
    InQuery(Box<E>, Box<Query>, bool),
    Between(Box<E>, Box<E>, Box<E>, bool),
    Like(Box<E>, Box<E>, bool),
    Case(Option<Box<E>>, Vec<(E, E)>, Option<Box<E>>),
    Scalar(Box<Query>),
    Exists(Box<Query>),
    Func(Func, Vec<E>),
}

pub struct Agg {
    pub f: AggFn,
    pub distinct: bool,
    /// None for COUNT(*).
    pub arg: Option<E>,
}

pub struct Window {
    pub f: WindowFn,
    pub arg: Option<E>,
    pub default: Option<E>,
    /// The PARTITION BY expressions, followed by those of ORDER BY.
    pub keys: Vec<E>,
    /// How many of the keys are of PARTITION BY.
    pub partition: usize,
    /// The order that sorts by all keys: position, and whether descending.
    pub order: Vec<(usize, bool)>,
    pub frame: Option<RowsFrame>,
}

/// The rows a recursive query's step sees under the query's own name.
pub type NewRows = Rc<RefCell<Rc<Vec<Row>>>>;

#[derive(Clone)]
pub enum Input {
    Table(Rc<Vec<Row>>),
    /// Shared by all uses of a WITH name or view, so that it runs once.
    Query(Rc<Query>),
    NewRows(NewRows),
}

pub struct Source {
    pub input: Input,
    pub left: bool,
    pub on: Vec<E>,
    /// WHERE conjuncts that can be decided once this source has its row.
    pub filter: Vec<E>,
    /// Own column that must equal an expression over earlier sources.
    pub probe: Option<(usize, E)>,
    pub null_row: Row,
    /// The rows, when they are the same for every run of the query.
    pub cache: OnceCell<Rc<SourceData>>,
}

pub struct Select {
    pub distinct: bool,
    pub sources: Vec<Source>,
    /// WHERE conjuncts that need no source.
    pub pre_filter: Vec<E>,
    pub grouped: bool,
    pub group: Vec<E>,
    pub aggs: Vec<Agg>,
    pub having: Option<E>,
    pub windows: Vec<Window>,
    /// Output columns, followed by hidden sort keys.
    pub items: Vec<E>,
}

pub struct Query {
    pub first: Select,
    pub rest: Vec<(SetOp, Select)>,
    /// Set when `rest` is the step of a recursive query, which reads this.
    pub new_rows: Option<NewRows>,
    /// Column of the (extended) row, and whether descending.
    pub order: Vec<(usize, bool)>,
    pub limit: Option<usize>,
    pub offset: usize,
    pub names: Vec<String>,
    pub types: Vec<Ty>,
    /// Whether it uses columns of an enclosing query.
    pub correlated: bool,
    pub cache: OnceCell<Rc<Vec<Row>>>,
    pub in_cache: OnceCell<InSet>,
}

type Columns = Vec<(String, Ty)>;

#[derive(Default)]
struct Scope {
    sources: Vec<(String, Columns)>,
    /// Columns usable while binding outside aggregates in a grouped query.
    grouped: Option<Vec<(usize, usize)>>,
    agg_allowed: bool,
    aggs: Vec<Agg>,
    window_allowed: bool,
    windows: Vec<Window>,
    /// 1 + the highest source used since this was last reset.
    used: usize,
}

/// A WITH name or a view, ready to be used in FROM.
pub struct Bound {
    input: Input,
    columns: Columns,
    /// Whether it can fail when run.
    fallible: bool,
    used: bool,
}

pub struct Binder<'a> {
    relations: &'a Relations,
    scopes: Vec<Scope>,
    /// The visible WITH names, innermost last.
    with: Vec<(String, Bound)>,
    /// The views used so far.
    views: HashMap<String, Bound>,
    /// Outermost scope used since this was last reset.
    outermost: usize,
    /// Number of subqueries bound so far that can fail when run.
    fallible: usize,
}

fn conjuncts<'e>(e: &'e Expr, out: &mut Vec<&'e Expr>) {
    if let Expr::Bin(BinOp::And, a, b) = e {
        conjuncts(a, out);
        conjuncts(b, out);
    } else {
        out.push(e);
    }
}

/// Copies an expression that uses only sources before `src` and no subquery.
fn copy_before(e: &E, src: usize) -> Option<E> {
    let sub = |e: &E| copy_before(e, src).map(Box::new);
    Some(match e {
        E::Const(v) => E::Const(v.clone()),
        E::Col { up, src: s, col } if *up > 0 || *s < src => E::Col { up: *up, src: *s, col: *col },
        E::Neg(a) => E::Neg(sub(a)?),
        E::Bin(op, a, b) => E::Bin(*op, sub(a)?, sub(b)?),
        E::Func(f, args) => {
            E::Func(*f, args.iter().map(|a| copy_before(a, src)).collect::<Option<_>>()?)
        }
        _ => return None,
    })
}

fn find_probe(conds: &[E], src: usize) -> Option<(usize, E)> {
    conds.iter().find_map(|c| {
        let E::Bin(BinOp::Eq, a, b) = c else { return None };
        [(a, b), (b, a)].into_iter().find_map(|(own, other)| match **own {
            E::Col { up: 0, src: s, col } if s == src => Some((col, copy_before(other, src)?)),
            _ => None,
        })
    })
}

/// The columns of a query used as a source, renamed by a column list.
fn named_columns(list: Option<&Vec<String>>, names: &[String], types: &[Ty]) -> Res<Columns> {
    let names = list.map_or(names, |l| l);
    arity(names.len() == types.len())?;
    Ok(names.iter().cloned().zip(types.iter().copied()).collect())
}

fn want(t: Ty, expected: Ty) -> Res<()> {
    t.unify(expected).map(|_| ())
}

/// The type of an aggregate over values of type `t`.
fn agg_type(f: AggFn, t: Ty) -> Res<Ty> {
    match f {
        AggFn::Count => Ok(Ty::Int),
        AggFn::Sum | AggFn::Avg => want(t, Ty::Int).map(|_| Ty::Int),
        AggFn::Min | AggFn::Max => Ok(t),
    }
}

fn arity(ok: bool) -> Res<()> {
    ok.then_some(()).ok_or(Error::Arity)
}

impl<'a> Binder<'a> {
    pub fn new(relations: &'a Relations) -> Self {
        Binder {
            relations,
            scopes: Vec::new(),
            with: Vec::new(),
            views: HashMap::new(),
            outermost: usize::MAX,
            fallible: 0,
        }
    }

    /// Opens the scope of UPDATE, DELETE (one source) or VALUES (none).
    pub fn open(&mut self, source: Option<(String, Columns)>) {
        self.scopes.push(Scope { sources: source.into_iter().collect(), ..Scope::default() });
    }

    fn scope(&mut self) -> &mut Scope {
        self.scopes.last_mut().expect("open scope")
    }

    pub fn condition(&mut self, e: &Expr) -> Res<E> {
        let (e, t) = self.expr(e)?;
        want(t, Ty::Int)?;
        Ok(e)
    }

    /// Binds the query of a WITH entry or a view. It sees no enclosing columns.
    pub fn named(&mut self, n: &ast::Named, recursive: bool) -> Res<Bound> {
        let scopes = std::mem::take(&mut self.scopes);
        let (outermost, fallible) = (self.outermost, self.fallible);
        let q = self.query_as(&n.query, recursive.then_some(n))?;
        let columns = named_columns(n.columns.as_ref(), &q.names, &q.types)?;
        let can_fail = self.fallible > fallible;
        self.scopes = scopes;
        self.outermost = outermost;
        // Each use counts, not the definition.
        self.fallible = fallible;
        Ok(Bound { input: Input::Query(Rc::new(q)), columns, fallible: can_fail, used: false })
    }

    /// The source that a name in FROM stands for.
    fn relation(&mut self, name: &str) -> Res<(Input, Columns)> {
        let bound = match self.with.iter().rposition(|(n, _)| n == name) {
            Some(i) => &mut self.with[i].1,
            None => match self.relations.get(name).ok_or(Error::Table)? {
                Relation::Table(t) => return Ok((Input::Table(t.rows.clone()), t.columns())),
                Relation::View(v) => {
                    if !self.views.contains_key(name) {
                        let with = std::mem::take(&mut self.with);
                        let bound = self.named(v, false)?;
                        self.with = with;
                        self.views.insert(name.to_string(), bound);
                    }
                    self.views.get_mut(name).ok_or(Error::Table)?
                }
            },
        };
        bound.used = true;
        self.fallible += bound.fallible as usize;
        Ok((bound.input.clone(), bound.columns.clone()))
    }

    pub fn query(&mut self, q: &ast::Query) -> Res<Query> {
        self.query_as(q, None)
    }

    /// Binds a query; `own` is its entry when it may read its own name.
    fn query_as(&mut self, q: &ast::Query, own: Option<&ast::Named>) -> Res<Query> {
        let outer_names = self.with.len();
        let mut listed = HashSet::new();
        if !q.with.iter().all(|n| listed.insert(&n.name)) {
            return Err(Error::Table);
        }
        for n in &q.with {
            let bound = self.named(n, q.recursive)?;
            self.with.push((n.name.clone(), bound));
        }
        let height = self.scopes.len();
        let saved = std::mem::replace(&mut self.outermost, usize::MAX);
        let simple = q.rest.is_empty();
        let mut order = Vec::new();
        let (first, names, mut types) =
            self.select(&q.first, if simple { Some((&q.order, &mut order)) } else { None })?;
        // Only `first UNION [ALL] step` can read its own name, and only in the step.
        let own = own.filter(|n| {
            matches!(q.rest[..], [(SetOp::Union | SetOp::UnionAll, _)])
                && q.order.is_empty()
                && q.limit.is_none()
                && !listed.contains(&n.name)
        });
        let mut new_rows = None;
        if let Some(n) = own {
            let rows = NewRows::default();
            let bound = Bound {
                input: Input::NewRows(rows.clone()),
                columns: named_columns(n.columns.as_ref(), &names, &types)?,
                fallible: false,
                used: false,
            };
            self.with.push((n.name.clone(), bound));
            new_rows = Some(rows);
        }
        let mut rest = Vec::new();
        for (op, s) in &q.rest {
            let (s, _, ts) = self.select(s, None)?;
            arity(ts.len() == types.len())?;
            for (t, u) in types.iter_mut().zip(ts) {
                *t = t.unify(u)?;
            }
            rest.push((*op, s));
        }
        if own.is_some() && self.with.last().is_some_and(|(_, b)| !b.used) {
            new_rows = None;
        }
        self.with.truncate(outer_names);
        if !simple {
            for (key, desc) in &q.order {
                let i = output_key(key, &names)?.ok_or(match key {
                    Key::Expr(e) if e.has_agg() => Error::Aggregate,
                    _ => Error::Column,
                })?;
                order.push((i, *desc));
            }
        }
        let correlated = self.outermost < height;
        self.outermost = self.outermost.min(saved);
        Ok(Query {
            first,
            rest,
            new_rows,
            order,
            limit: q.limit,
            offset: q.offset,
            names,
            types,
            correlated,
            cache: OnceCell::new(),
            in_cache: OnceCell::new(),
        })
    }

    /// Binds a SELECT; `order` is given when ORDER BY belongs to it alone.
    fn select(
        &mut self,
        s: &ast::Select,
        order: Option<(&Vec<(Key, bool)>, &mut Vec<(usize, bool)>)>,
    ) -> Res<(Select, Vec<String>, Vec<Ty>)> {
        // Subqueries in FROM do not see this query's scope.
        let mut inputs = Vec::new();
        for src in &s.from {
            inputs.push(match &src.kind {
                SourceKind::Table(t) => self.relation(t)?,
                SourceKind::Query(q) => {
                    let q = self.query(q)?;
                    let cols = named_columns(None, &q.names, &q.types)?;
                    (Input::Query(Rc::new(q)), cols)
                }
            });
        }
        self.scopes.push(Scope::default());
        let mut sources = Vec::new();
        for (i, (src, (input, cols))) in s.from.iter().zip(inputs).enumerate() {
            let null_row = Rc::new(vec![Value::Null; cols.len()]);
            self.scope().sources.push((src.name.clone(), cols));
            let mut on = Vec::new();
            if let Some(e) = &src.on {
                let mut parts = Vec::new();
                conjuncts(e, &mut parts);
                for p in parts {
                    on.push(self.condition(p)?);
                }
            }
            sources.push(Source {
                input,
                left: src.left,
                probe: find_probe(&on, i),
                on,
                filter: Vec::new(),
                null_row,
                cache: OnceCell::new(),
            });
        }

        let mut pre_filter = Vec::new();
        if let Some(e) = &s.filter {
            let mut parts = Vec::new();
            conjuncts(e, &mut parts);
            let fallible = self.fallible;
            for p in parts {
                self.scope().used = 0;
                let e = self.condition(p)?;
                // From the first condition that can fail on, keep the order.
                let level =
                    if self.fallible > fallible { sources.len() } else { self.scope().used };
                match level {
                    0 => pre_filter.push(e),
                    n => sources[n - 1].filter.push(e),
                }
            }
            for (i, src) in sources.iter_mut().enumerate() {
                if !src.left && src.probe.is_none() {
                    src.probe = find_probe(&src.filter, i);
                }
            }
        }

        let mut group = Vec::new();
        let mut grouped_cols = Vec::new();
        for g in &s.group {
            let (e, _) = self.expr(g)?;
            if let E::Col { up: 0, src, col } = e {
                grouped_cols.push((src, col));
            }
            group.push(e);
        }
        let is_agg = |e: &Expr| e.has_agg();
        let grouped = !s.group.is_empty()
            || s.having.is_some()
            || s.items.iter().any(|i| matches!(i, Item::Expr(e, _) if is_agg(e)))
            || order.as_ref().is_some_and(|(keys, _)| {
                keys.iter().any(|(k, _)| matches!(k, Key::Expr(e) if is_agg(e)))
            });
        if grouped {
            self.scope().grouped = Some(grouped_cols);
            self.scope().agg_allowed = true;
        }
        let having = s.having.as_ref().map(|e| self.condition(e)).transpose()?;
        self.scope().window_allowed = true;

        let mut items = Vec::new();
        let mut names = Vec::new();
        let mut types = Vec::new();
        for item in &s.items {
            match item {
                Item::Expr(e, alias) => {
                    let (b, t) = self.expr(e)?;
                    items.push(b);
                    types.push(t);
                    names.push(match (alias, e) {
                        (Some(a), _) => a.clone(),
                        (None, Expr::Col(_, c)) => c.clone(),
                        _ => "?".to_string(),
                    });
                }
                Item::Star | Item::TableStar(_) => {
                    let mut found = false;
                    for src in 0..self.scope().sources.len() {
                        if let Item::TableStar(n) = item {
                            if self.scope().sources[src].0 != *n {
                                continue;
                            }
                        }
                        found = true;
                        for col in 0..self.scope().sources[src].1.len() {
                            let depth = self.scopes.len() - 1;
                            let (b, t) = self.column_ref(depth, src, col)?;
                            items.push(b);
                            types.push(t);
                            names.push(self.scope().sources[src].1[col].0.clone());
                        }
                    }
                    if !found {
                        return Err(Error::Table);
                    }
                }
            }
        }
        if let Some((keys, out)) = order {
            for (key, desc) in keys {
                let i = match output_key(key, &names)? {
                    Some(i) => i,
                    None if s.distinct => return Err(Error::Column),
                    None => {
                        let e = match key {
                            Key::Name(n) => self.column(None, n)?.0,
                            Key::Expr(e) => self.expr(e)?.0,
                            Key::Pos(_) => return Err(Error::Arity),
                        };
                        items.push(e);
                        items.len() - 1
                    }
                };
                out.push((i, *desc));
            }
        }
        let scope = self.scopes.pop().expect("open scope");
        let select = Select {
            distinct: s.distinct,
            sources,
            pre_filter,
            grouped,
            group,
            aggs: scope.aggs,
            having,
            windows: scope.windows,
            items,
        };
        Ok((select, names, types))
    }

    fn column(&mut self, qualifier: Option<&str>, name: &str) -> Res<(E, Ty)> {
        for depth in (0..self.scopes.len()).rev() {
            let mut hits = Vec::new();
            let mut known = false;
            for (si, (sname, cols)) in self.scopes[depth].sources.iter().enumerate() {
                if qualifier.is_some_and(|q| q != sname) {
                    continue;
                }
                known = true;
                for (ci, (cname, _)) in cols.iter().enumerate() {
                    if cname == name {
                        hits.push((si, ci));
                    }
                }
            }
            match hits[..] {
                [(src, col)] => return self.column_ref(depth, src, col),
                [] if qualifier.is_none() || !known => {}
                _ => return Err(Error::Column),
            }
        }
        Err(if qualifier.is_some() { Error::Table } else { Error::Column })
    }

    fn column_ref(&mut self, depth: usize, src: usize, col: usize) -> Res<(E, Ty)> {
        let up = self.scopes.len() - 1 - depth;
        let scope = &mut self.scopes[depth];
        if scope.grouped.as_ref().is_some_and(|g| !g.contains(&(src, col))) {
            return Err(Error::Aggregate);
        }
        scope.used = scope.used.max(src + 1);
        self.outermost = self.outermost.min(depth);
        Ok((E::Col { up, src, col }, scope.sources[src].1[col].1))
    }

    fn boxed(&mut self, e: &Expr) -> Res<(Box<E>, Ty)> {
        let (e, t) = self.expr(e)?;
        Ok((Box::new(e), t))
    }

    fn typed(&mut self, e: &Expr, expected: Ty) -> Res<Box<E>> {
        let (e, t) = self.boxed(e)?;
        want(t, expected)?;
        Ok(e)
    }

    fn aggregate(&mut self, f: AggFn, distinct: bool, arg: Option<&Expr>) -> Res<(E, Ty)> {
        if !self.scope().agg_allowed {
            return Err(Error::Aggregate);
        }
        let mut ty = Ty::Int;
        let mut bound = None;
        if let Some(arg) = arg {
            // Inside an aggregate every column may be used, but no aggregate.
            let grouped = self.scope().grouped.take();
            self.scope().agg_allowed = false;
            let window_allowed = std::mem::replace(&mut self.scope().window_allowed, false);
            let (e, t) = self.expr(arg)?;
            self.scope().grouped = grouped;
            self.scope().agg_allowed = true;
            self.scope().window_allowed = window_allowed;
            ty = agg_type(f, t)?;
            bound = Some(e);
        }
        let aggs = &mut self.scope().aggs;
        aggs.push(Agg { f, distinct, arg: bound });
        Ok((E::Agg(aggs.len() - 1), ty))
    }

    fn window(&mut self, w: &ast::Window) -> Res<(E, Ty)> {
        if !self.scope().window_allowed {
            return Err(Error::Aggregate);
        }
        self.scope().window_allowed = false;
        let (arg, ta) = w.arg.as_ref().map(|e| self.expr(e)).transpose()?.unzip();
        let (default, td) = w.default.as_ref().map(|e| self.expr(e)).transpose()?.unzip();
        let mut keys = Vec::new();
        let mut order = Vec::new();
        let partition = w.partition.iter().map(|e| (e, false));
        for (e, desc) in partition.chain(w.order.iter().map(|(e, desc)| (e, *desc))) {
            order.push((keys.len(), desc));
            keys.push(self.expr(e)?.0);
        }
        self.scope().window_allowed = true;
        let ta = ta.unwrap_or(Ty::Untyped);
        let ty = match w.f {
            WindowFn::RowNumber | WindowFn::Rank | WindowFn::DenseRank | WindowFn::Ntile(_) => {
                Ty::Int
            }
            WindowFn::Shift(_) => ta.unify(td.unwrap_or(Ty::Untyped))?,
            WindowFn::FirstValue | WindowFn::LastValue => ta,
            WindowFn::Agg(f) => agg_type(f, ta)?,
        };
        let windows = &mut self.scope().windows;
        windows.push(Window {
            f: w.f,
            arg,
            default,
            keys,
            partition: w.partition.len(),
            order,
            frame: w.frame,
        });
        Ok((E::Window(windows.len() - 1), ty))
    }

    pub fn expr(&mut self, e: &Expr) -> Res<(E, Ty)> {
        Ok(match e {
            Expr::Lit(v) => {
                let t = match v {
                    Value::Null => Ty::Untyped,
                    Value::Int(_) => Ty::Int,
                    Value::Text(_) => Ty::Text,
                };
                (E::Const(v.clone()), t)
            }
            Expr::Col(q, n) => self.column(q.as_deref(), n)?,
            Expr::Neg(a) => (E::Neg(self.typed(a, Ty::Int)?), Ty::Int),
            Expr::Not(a) => (E::Not(self.typed(a, Ty::Int)?), Ty::Int),
            Expr::Bin(op, a, b) => {
                let (a, ta) = self.boxed(a)?;
                let (b, tb) = self.boxed(b)?;
                let t = match op {
                    BinOp::Concat => Ty::Text,
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        ta.unify(tb)?;
                        Ty::Int
                    }
                    _ => {
                        want(ta, Ty::Int)?;
                        want(tb, Ty::Int)?;
                        Ty::Int
                    }
                };
                (E::Bin(*op, a, b), t)
            }
            Expr::IsNull(a, not) => (E::IsNull(self.boxed(a)?.0, *not), Ty::Int),
            Expr::InList(x, list, not) => {
                let (x, mut t) = self.boxed(x)?;
                let mut members = Vec::new();
                for m in list {
                    let (m, tm) = self.expr(m)?;
                    t = t.unify(tm)?;
                    members.push(m);
                }
                (E::InList(x, members, *not), Ty::Int)
            }
            Expr::InQuery(x, q, not) => {
                let (x, t) = self.boxed(x)?;
                let q = self.query(q)?;
                arity(q.types.len() == 1)?;
                t.unify(q.types[0])?;
                (E::InQuery(x, Box::new(q), *not), Ty::Int)
            }
            Expr::Between(x, lo, hi, not) => {
                let (x, t) = self.boxed(x)?;
                let (lo, tl) = self.boxed(lo)?;
                let (hi, th) = self.boxed(hi)?;
                t.unify(tl)?.unify(th)?;
                (E::Between(x, lo, hi, *not), Ty::Int)
            }
            Expr::Like(a, b, not) => {
                (E::Like(self.typed(a, Ty::Text)?, self.typed(b, Ty::Text)?, *not), Ty::Int)
            }
            Expr::Case(subject, whens, other) => {
                let mut ts = Ty::Int;
                let mut tr = Ty::Untyped;
                let subject = match subject {
                    Some(x) => {
                        let (x, t) = self.boxed(x)?;
                        ts = t;
                        Some(x)
                    }
                    None => None,
                };
                let mut bound = Vec::new();
                for (c, r) in whens {
                    let (c, tc) = self.expr(c)?;
                    ts = ts.unify(tc)?;
                    let (r, t) = self.expr(r)?;
                    tr = tr.unify(t)?;
                    bound.push((c, r));
                }
                let other = match other {
                    Some(r) => {
                        let (r, t) = self.boxed(r)?;
                        tr = tr.unify(t)?;
                        Some(r)
                    }
                    None => None,
                };
                (E::Case(subject, bound, other), tr)
            }
            Expr::Scalar(q) => {
                let q = self.query(q)?;
                arity(q.types.len() == 1)?;
                let one_row = q.rest.is_empty() && q.first.grouped && q.first.group.is_empty();
                if !one_row && q.limit.is_none_or(|n| n > 1) {
                    self.fallible += 1;
                }
                let t = q.types[0];
                (E::Scalar(Box::new(q)), t)
            }
            Expr::Exists(q) => (E::Exists(Box::new(self.query(q)?)), Ty::Int),
            Expr::CountStar => self.aggregate(AggFn::Count, false, None)?,
            Expr::Agg(f, distinct, args) => {
                arity(args.len() == 1)?;
                self.aggregate(*f, *distinct, Some(&args[0]))?
            }
            Expr::Window(w) => self.window(w)?,
            Expr::Func(f, args) => {
                arity(match f {
                    Func::Coalesce => args.len() >= 2,
                    Func::Nullif => args.len() == 2,
                    Func::Substr => args.len() == 3,
                    _ => args.len() == 1,
                })?;
                let mut bound = Vec::new();
                let mut ts = Vec::new();
                for a in args {
                    let (a, t) = self.expr(a)?;
                    bound.push(a);
                    ts.push(t);
                }
                let t = match f {
                    Func::Length | Func::Upper | Func::Lower => {
                        want(ts[0], Ty::Text)?;
                        if *f == Func::Length { Ty::Int } else { Ty::Text }
                    }
                    Func::Substr => {
                        want(ts[0], Ty::Text)?;
                        want(ts[1], Ty::Int)?;
                        want(ts[2], Ty::Int)?;
                        Ty::Text
                    }
                    Func::Abs => {
                        want(ts[0], Ty::Int)?;
                        Ty::Int
                    }
                    Func::Coalesce => ts.iter().try_fold(Ty::Untyped, |a, b| a.unify(*b))?,
                    Func::Nullif => {
                        ts[0].unify(ts[1])?;
                        ts[0]
                    }
                };
                (E::Func(*f, bound), t)
            }
        })
    }
}

/// The output column an ORDER BY key means, if it is of that form.
fn output_key(key: &Key, names: &[String]) -> Res<Option<usize>> {
    match key {
        Key::Pos(i) => {
            arity(*i >= 1 && *i <= names.len() as i64)?;
            Ok(Some(*i as usize - 1))
        }
        Key::Name(n) => Ok(names.iter().position(|m| m == n)),
        Key::Expr(_) => Ok(None),
    }
}

/// Index from a column's value to row positions.
pub type Index = Map<Value, Vec<u32>>;
