//! `ast` to `plan`: names, types, grouping; every error found before running.

use crate::ast::{self, Agg, BinOp, Func, SetOp, Type, WinFunc};
use crate::catalog::{Catalog, Column, Constraints, ForeignKey, Relation, View};
use crate::plan::*;
use crate::security;
use crate::value::{position, Error, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

type Bound<T> = Result<T, Error>;
/// An expression with its type.
type Typed = (Expr, Type);

/// A source as names see it.
struct Visible {
    name: String,
    columns: Vec<(String, Type)>,
}

/// The SELECT (or UPDATE, DELETE, VALUES) whose expressions are being bound.
#[derive(Default)]
struct Scope {
    sources: Vec<Visible>,
    /// Set while expressions see the groups instead of the rows.
    on_groups: bool,
    aggregates_allowed: bool,
    windows_allowed: bool,
    group: Vec<ColumnRef>,
    aggregates: Vec<Aggregate>,
    windows: Vec<Window>,
}

/// A query being bound; it began when there were `base` scopes.
struct Frame {
    base: usize,
    /// Columns used from outside: the scope's number instead of a depth.
    captures: Vec<ColumnRef>,
}

enum Named {
    Query(Rc<Common>),
    Working { names: Vec<String>, types: Vec<Type>, rows: Rc<RefCell<Rows>> },
}

pub struct Binder<'a> {
    catalog: &'a Catalog,
    scopes: Vec<Scope>,
    frames: Vec<Frame>,
    /// The WITH names that can be seen, the nearest last.
    commons: Vec<(String, Rc<Named>)>,
    views: HashMap<String, Rc<Common>>,
    /// Counts the subqueries so far that can fail with `cardinality`.
    fallible: usize,
}

fn rename(names: &mut Vec<String>, columns: &Option<Vec<String>>) -> Bound<()> {
    if let Some(columns) = columns {
        if columns.len() != names.len() {
            return Err(Error::Arity);
        }
        names.clone_from(columns);
    }
    Ok(())
}

fn column_ref(source: usize, column: usize) -> ColumnRef {
    ColumnRef { depth: 0, source, column }
}

pub fn bind_query(catalog: &Catalog, query: &ast::Query) -> Bound<Query> {
    Binder::new(catalog).query(query)
}

pub fn bind_view(catalog: &Catalog, view: &View) -> Bound<Common> {
    Binder::new(catalog).view(view)
}

/// Binds the condition of a policy on the table, checking all that a CREATE POLICY
/// says before it.
pub fn bind_policy(
    catalog: &Catalog,
    name: &str,
    table: &str,
    roles: &[String],
    cond: &ast::Expr,
) -> Bound<Expr> {
    if cond.has_query() {
        return Err(Error::Syntax);
    }
    let known = roles.iter().all(|role| catalog.has_role(role));
    if !known || catalog.writable(table)?.policies().iter().any(|p| p.name == name) {
        return Err(Error::Table);
    }
    let mut binder = Binder::new(catalog);
    let (_, visible) = binder.table(table)?;
    binder.scopes.push(Scope { sources: vec![visible], ..Scope::default() });
    binder.typed(cond, Type::Int)
}

pub fn bind_columns(columns: &[ast::ColumnDef]) -> Bound<Vec<Column>> {
    let mut seen = HashSet::new();
    columns
        .iter()
        .map(|c| {
            if !seen.insert(&c.name) {
                return Err(Error::Column);
            }
            let (ty, default) = match &c.default {
                None | Some((Value::Null, _)) => (Type::Any, Value::Null),
                Some((Value::Int(i), minus)) => (Type::Int, Value::Int(if *minus { -i } else { *i })),
                Some((Value::Text(_), true)) => return Err(Error::Type),
                Some((text, false)) => (Type::Text, text.clone()),
            };
            ty.expect(c.ty)?;
            Ok(Column {
                name: c.name.clone(),
                ty: c.ty,
                not_null: c.not_null,
                unique: c.unique,
                default,
            })
        })
        .collect()
}

/// Checks a CREATE TABLE and gives its columns and constraints: `table` when the
/// name is taken; then the errors of the CHECKs, as in a WHERE over the table (a
/// subquery is `syntax`); then those of the foreign keys, all of one kind before the
/// next: `table` for a parent that is none, `column` for columns that do not fit,
/// `type` for a child column of another type than its parent column, `constraint`
/// when the parent columns are not a key of the parent.
pub fn bind_table(
    catalog: &Catalog,
    name: &str,
    defs: &[ast::ColumnDef],
    checks: &[ast::Expr],
    foreign: &[ast::ForeignKey],
) -> Bound<(Vec<Column>, Constraints)> {
    if catalog.is_taken(name) {
        return Err(Error::Table);
    }
    let columns = bind_columns(defs)?;
    let primary = defs.iter().position(|c| c.primary);
    let mut constraints = Constraints { primary, checks: Vec::new(), foreign: Vec::new() };
    for check in checks {
        if check.has_query() {
            return Err(Error::Syntax);
        }
        let mut binder = Binder::new(catalog);
        let visible = columns.iter().map(|c| (c.name.clone(), c.ty)).collect();
        binder.scopes.push(Scope { sources: vec![Visible { name: name.to_string(), columns: visible }], ..Scope::default() });
        constraints.checks.push(Rc::new(binder.typed(check, Type::Int)?));
    }
    // The parent of each key: its columns and PRIMARY KEY, or the table being made.
    let mut parents = Vec::new();
    for key in foreign {
        parents.push(match catalog.relation(&key.parent) {
            _ if key.parent == name => None,
            Some(Relation::Table(_)) => Some(catalog.writable(&key.parent)?),
            _ => return Err(Error::Table),
        });
    }
    fn parent_columns<'t>(
        parent: Option<&'t crate::catalog::Table>,
        own: &'t [Column],
        primary: Option<usize>,
    ) -> (&'t [Column], Option<usize>) {
        match parent {
            Some(table) => (&table.columns[..], table.constraints.primary),
            None => (own, primary),
        }
    }
    for (key, parent) in foreign.iter().zip(&parents) {
        let (of_parent, parent_primary) = parent_columns(*parent, &columns, primary);
        let child = places(&columns, key.columns.iter())?;
        let referred = match &key.parent_columns {
            Some(names) => places(of_parent, names.iter())?,
            None => vec![parent_primary.ok_or(Error::Column)?],
        };
        if child.len() != referred.len() {
            return Err(Error::Column);
        }
        constraints.foreign.push(ForeignKey {
            columns: child,
            parent: key.parent.clone(),
            parent_columns: referred,
            on_delete: key.on_delete,
            on_update: key.on_update,
        });
    }
    for (key, parent) in constraints.foreign.iter().zip(&parents) {
        let (of_parent, _) = parent_columns(*parent, &columns, primary);
        if key.columns.iter().zip(&key.parent_columns).any(|(&c, &p)| columns[c].ty != of_parent[p].ty) {
            return Err(Error::Type);
        }
    }
    for (key, parent) in constraints.foreign.iter().zip(&parents) {
        let is_key = match parent {
            Some(table) => table.is_key(&key.parent_columns),
            None => key.parent_columns.len() == 1 && columns[key.parent_columns[0]].unique,
        };
        if !is_key {
            return Err(Error::Constraint);
        }
    }
    Ok((columns, constraints))
}

/// A CREATE TABLE of the database file, which was checked when it was committed: a
/// foreign key whose parent is not there as it was (gone, or made later) is left out
/// instead of failing.
pub fn bind_table_from_file(
    catalog: &Catalog,
    name: &str,
    defs: &[ast::ColumnDef],
    checks: &[ast::Expr],
    foreign: &[ast::ForeignKey],
) -> Bound<(Vec<Column>, Constraints)> {
    bind_table(catalog, name, defs, checks, foreign).or_else(|_| {
        let fits = |key: &&ast::ForeignKey| bind_table(catalog, name, defs, checks, std::slice::from_ref(*key)).is_ok();
        let kept: Vec<ast::ForeignKey> = foreign.iter().filter(fits).cloned().collect();
        bind_table(catalog, name, defs, checks, &kept)
    })
}

pub fn bind_insert(
    catalog: &Catalog,
    table: &str,
    columns: &Option<Vec<String>>,
    source: &ast::InsertSource,
) -> Bound<Insert> {
    let guard = security::changing(catalog, table);
    let table = catalog.writable(table)?;
    let places = match columns {
        None => (0..table.columns.len()).collect(),
        Some(names) => places(&table.columns, names.iter())?,
    };
    let mut binder = Binder::new(catalog);
    let wanted: Vec<Type> = places.iter().map(|&p| table.columns[p].ty).collect();
    let source = match source {
        ast::InsertSource::Values(rows) => {
            binder.scopes.push(Scope::default());
            let rows = rows.iter().map(|row| {
                if row.len() != wanted.len() {
                    return Err(Error::Arity);
                }
                row.iter().zip(&wanted).map(|(e, ty)| binder.typed(e, *ty)).collect()
            });
            InsertSource::Values(rows.collect::<Bound<_>>()?)
        }
        ast::InsertSource::Query(query) => {
            let query = binder.query(query)?;
            Type::unify_all(&mut query.types.clone(), &wanted)?;
            InsertSource::Query(query)
        }
    };
    let columns = table.columns.iter().enumerate();
    let columns = columns
        .map(|(c, column)| places.iter().position(|p| *p == c).ok_or_else(|| column.default.clone()))
        .collect();
    Ok(Insert { source, columns, guard })
}

/// The places of different columns of a table.
fn places<'n>(columns: &[Column], names: impl Iterator<Item = &'n String>) -> Bound<Vec<usize>> {
    let mut places = Vec::new();
    for name in names {
        let place = columns.iter().position(|c| c.name == *name).ok_or(Error::Column)?;
        if places.contains(&place) {
            return Err(Error::Column);
        }
        places.push(place);
    }
    Ok(places)
}

/// Checks a CREATE INDEX and gives the places of its columns: `table` when the
/// name is taken or the table is none, `column` for a column that is not the
/// table's or is there twice.
pub fn bind_index(catalog: &Catalog, name: &str, table: &str, columns: &[String]) -> Bound<Vec<usize>> {
    if catalog.is_taken(name) {
        return Err(Error::Table);
    }
    places(&catalog.writable(table)?.columns, columns.iter())
}

/// Binds an UPDATE; a DELETE is one that sets nothing.
pub fn bind_update(
    catalog: &Catalog,
    name: &str,
    set: &[(String, ast::Expr)],
    filter: &Option<ast::Expr>,
) -> Bound<Update> {
    let table = catalog.writable(name)?;
    let places = places(&table.columns, set.iter().map(|(name, _)| name))?;
    let mut binder = Binder::new(catalog);
    let (source, visible) = binder.table(name)?;
    binder.scopes.push(Scope { sources: vec![visible], ..Scope::default() });
    let set = places
        .iter()
        .zip(set)
        .map(|(&p, (_, e))| Ok((p, binder.typed(e, table.columns[p].ty)?)))
        .collect::<Bound<_>>()?;
    let filter = filter.as_ref().map(|f| binder.typed(f, Type::Int)).transpose()?;
    let joins = plan_joins(&[source], vec![(false, Vec::new())], filter, catalog);
    Ok(Update { set, joins, guard: security::changing(catalog, name) })
}

impl<'a> Binder<'a> {
    fn new(catalog: &'a Catalog) -> Binder<'a> {
        Binder {
            catalog,
            scopes: Vec::new(),
            frames: Vec::new(),
            commons: Vec::new(),
            views: HashMap::new(),
            fallible: 0,
        }
    }

    // Queries

    fn query(&mut self, query: &ast::Query) -> Bound<Query> {
        let commons = self.commons.len();
        let mut names = HashSet::new();
        for with in &query.with {
            if !names.insert(&with.name) {
                return Err(Error::Table);
            }
            let common = self.with(with, query.recursive)?;
            self.commons.push((with.name.clone(), Rc::new(Named::Query(Rc::new(common)))));
        }
        let bound = self.query_body(query);
        self.commons.truncate(commons);
        bound
    }

    fn query_body(&mut self, query: &ast::Query) -> Bound<Query> {
        let alone = query.rest.is_empty();
        let keys: &[ast::OrderKey] = if alone { &query.order } else { &[] };
        let (first, names, mut types, mut order) = self.select(&query.first, keys)?;
        let mut rest = Vec::new();
        for (op, select) in &query.rest {
            let (select, _, other, _) = self.select(select, &[])?;
            Type::unify_all(&mut types, &other)?;
            rest.push((*op, select));
        }
        if !alone {
            for key in &query.order {
                let place = output_place(&key.expr, &names)?.ok_or(Error::Column)?;
                order.push((place, key.desc));
            }
        }
        let limit = query.limit.map(position);
        Ok(Query { first, rest, order, limit, offset: position(query.offset), names, types })
    }

    /// Runs `bind` where no enclosing query can be seen.
    fn closed<T>(&mut self, bind: impl FnOnce(&mut Self) -> Bound<T>) -> Bound<T> {
        let scopes = std::mem::take(&mut self.scopes);
        let frames = std::mem::take(&mut self.frames);
        let bound = bind(self);
        self.scopes = scopes;
        self.frames = frames;
        bound
    }

    fn with(&mut self, with: &ast::With, recursive: bool) -> Bound<Common> {
        if recursive && reads_itself(with) {
            return self.closed(|b| b.recursive(with));
        }
        let query = self.closed(|b| b.query(&with.query))?;
        common(query, &with.columns)
    }

    fn recursive(&mut self, with: &ast::With) -> Bound<Common> {
        let (op, step) = &with.query.rest[0];
        let (first, mut names, types, _) = self.select(&with.query.first, &[])?;
        rename(&mut names, &with.columns)?;
        let working = Rc::new(RefCell::new(Rows::default()));
        let itself =
            Named::Working { names: names.clone(), types: types.clone(), rows: working.clone() };
        self.commons.push((with.name.clone(), Rc::new(itself)));
        let step = self.select(step, &[]);
        self.commons.pop();
        let (step, _, step_types, _) = step?;
        Type::unify_all(&mut types.clone(), &step_types)?;
        let body = CommonBody::Recursive(Recursion {
            first,
            step,
            all: *op == SetOp::UnionAll,
            working,
            limit: with.query.limit.map(position),
            offset: position(with.query.offset),
        });
        Ok(Common { names, types, body, cache: RefCell::new(None) })
    }

    fn view(&mut self, view: &View) -> Bound<Common> {
        let commons = std::mem::take(&mut self.commons);
        let query = self.closed(|b| b.query(&view.query));
        self.commons = commons;
        common(query?, &view.columns)
    }

    /// Binds a query inside another; gives the outer columns it uses, where
    /// depth 0 is the scope with the number `from`.
    fn inner_query(&mut self, query: &ast::Query) -> Bound<(Query, Vec<ColumnRef>)> {
        let base = self.scopes.len();
        self.frames.push(Frame { base, captures: Vec::new() });
        let bound = self.query(query);
        let frame = self.frames.pop();
        let mut captures = frame.map(|f| f.captures).unwrap_or_default();
        captures.iter_mut().for_each(|c| c.depth = base - 1 - c.depth);
        Ok((bound?, captures))
    }

    fn subquery(&mut self, query: &ast::Query, scalar: bool) -> Bound<(Box<Subquery>, Type)> {
        let before = self.fallible;
        let (query, captures) = self.inner_query(query)?;
        if scalar && !query.at_most_one_row() {
            self.fallible += 1;
        }
        let ty = query.types.first().copied().unwrap_or(Type::Any);
        let fallible = self.fallible > before;
        Ok((Box::new(Subquery { query, captures, fallible, cache: RefCell::new(None) }), ty))
    }

    /// A subquery with one column.
    fn column_query(&mut self, query: &ast::Query, scalar: bool) -> Bound<(Box<Subquery>, Type)> {
        let (sub, ty) = self.subquery(query, scalar)?;
        if sub.query.types.len() != 1 { Err(Error::Arity) } else { Ok((sub, ty)) }
    }

    /// A table as a source under its own name.
    fn table(&mut self, name: &str) -> Bound<(Source, Visible)> {
        self.source(&ast::Source::Named { name: name.to_string(), alias: None })
    }

    fn source(&mut self, source: &ast::Source) -> Bound<(Source, Visible)> {
        let (kind, name, names, types) = match source {
            ast::Source::Query { query, alias } => {
                let (query, captures) = self.inner_query(query)?;
                let (names, types) = (query.names.clone(), query.types.clone());
                let kind = SourceKind::Query {
                    query: Box::new(query),
                    correlated: !captures.is_empty(),
                    cache: RefCell::new(None),
                };
                (kind, alias, names, types)
            }
            ast::Source::Named { name, alias } => {
                let (kind, names, types) = self.named_source(name)?;
                (kind, alias.as_ref().unwrap_or(name), names, types)
            }
        };
        let width = types.len();
        let columns = names.into_iter().zip(types).collect();
        let guard = match &kind {
            SourceKind::Table(table) => security::reading(self.catalog, table),
            _ => None,
        };
        Ok((Source { kind, guard, width }, Visible { name: name.clone(), columns }))
    }

    fn named_source(&mut self, name: &str) -> Bound<(SourceKind, Vec<String>, Vec<Type>)> {
        if let Some((_, common)) = self.commons.iter().rev().find(|(n, _)| n == name) {
            return Ok(match &**common {
                Named::Query(c) => {
                    (SourceKind::Common(c.clone()), c.names.clone(), c.types.clone())
                }
                Named::Working { names, types, rows } => {
                    (SourceKind::Working(rows.clone()), names.clone(), types.clone())
                }
            });
        }
        match self.catalog.relation(name).ok_or(Error::Table)? {
            Relation::Table(table) => Ok((
                SourceKind::Table(name.to_string()),
                table.columns.iter().map(|c| c.name.clone()).collect(),
                table.columns.iter().map(|c| c.ty).collect(),
            )),
            Relation::View(view) => {
                let common = match self.views.get(name) {
                    Some(common) => common.clone(),
                    None => {
                        let common = Rc::new(self.view(view)?);
                        self.views.insert(name.to_string(), common.clone());
                        common
                    }
                };
                Ok((SourceKind::Common(common.clone()), common.names.clone(), common.types.clone()))
            }
        }
    }

    /// Gives the plan, the names and types of its columns, and the order.
    #[allow(clippy::type_complexity)]
    fn select(
        &mut self,
        select: &ast::Select,
        order: &[ast::OrderKey],
    ) -> Bound<(Select, Vec<String>, Vec<Type>, Vec<(usize, bool)>)> {
        let mut sources = Vec::new();
        let mut visible = Vec::new();
        for join in &select.from {
            let (source, names) = self.source(&join.source)?;
            sources.push(source);
            visible.push(names);
        }
        self.scopes.push(Scope::default());
        // An ON sees only the sources so far.
        let mut joins = Vec::new();
        for (join, names) in select.from.iter().zip(visible) {
            self.scope().sources.push(names);
            let mut on = Vec::new();
            if let Some(cond) = &join.on {
                split(self.typed(cond, Type::Int)?, &mut on);
            }
            joins.push((join.left, on));
        }
        let filter = select.filter.as_ref().map(|f| self.typed(f, Type::Int)).transpose()?;
        let mut keys = Vec::new();
        for column in &select.group {
            let (key, _) = self.expr(column)?;
            if let Expr::Column(c) = &key {
                self.scope().group.push(*c);
            }
            keys.push(key);
        }

        let items = select.items.iter().filter_map(|i| match i {
            ast::Item::Expr(e, _) => Some(e),
            _ => None,
        });
        let grouped = !keys.is_empty()
            || select.having.is_some()
            || items.chain(order.iter().map(|k| &k.expr)).any(|e| e.has_aggregate(false));
        self.scope().on_groups = grouped;
        self.scope().aggregates_allowed = grouped;
        let having = select.having.as_ref().map(|h| self.typed(h, Type::Int)).transpose()?;
        self.scope().windows_allowed = true;
        let (mut output, names, types) = self.items(&select.items)?;
        let mut order_columns = Vec::new();
        for key in order {
            let place = match output_place(&key.expr, &names)? {
                Some(place) => place,
                None if select.distinct => return Err(Error::Column),
                None => {
                    output.push(self.expr(&key.expr)?.0);
                    output.len() - 1
                }
            };
            order_columns.push((place, key.desc));
        }

        let scope = self.scopes.pop().unwrap_or_default();
        let single = keys.is_empty();
        let grouping = grouped
            .then_some(Grouping { keys, single, aggregates: scope.aggregates, having });
        let joins = plan_joins(&sources, joins, filter, self.catalog);
        let distinct = select.distinct;
        let plan = Select { distinct, sources, joins, grouping, windows: scope.windows, output };
        Ok((plan, names, types, order_columns))
    }

    fn items(&mut self, items: &[ast::Item]) -> Bound<(Vec<Expr>, Vec<String>, Vec<Type>)> {
        let (mut output, mut names, mut types) = (Vec::new(), Vec::new(), Vec::new());
        for item in items {
            let wanted = match item {
                ast::Item::Expr(expr, alias) => {
                    let (bound, ty) = self.expr(expr)?;
                    output.push(bound);
                    types.push(ty);
                    names.push(match (alias, expr) {
                        (Some(name), _) | (None, ast::Expr::Column(_, name)) => name.clone(),
                        _ => "?".to_string(),
                    });
                    continue;
                }
                ast::Item::Star => None,
                ast::Item::TableStar(name) => Some(name),
            };
            let scope = self.scopes.len() - 1;
            let mut found = wanted.is_none();
            for s in 0..self.scopes[scope].sources.len() {
                let source = &self.scopes[scope].sources[s];
                if wanted.is_some_and(|name| *name != source.name) {
                    continue;
                }
                found = true;
                for (c, (name, ty)) in source.columns.clone().into_iter().enumerate() {
                    output.push(Expr::Column(self.use_column(scope, s, c)?));
                    names.push(name);
                    types.push(ty);
                }
            }
            if !found {
                return Err(Error::Table);
            }
        }
        Ok((output, names, types))
    }

    // Names

    fn scope(&mut self) -> &mut Scope {
        let last = self.scopes.len() - 1;
        &mut self.scopes[last]
    }

    fn column(&mut self, table: &Option<String>, name: &str) -> Bound<Typed> {
        for number in (0..self.scopes.len()).rev() {
            let mut found = None;
            for (s, source) in self.scopes[number].sources.iter().enumerate() {
                if table.as_ref().is_some_and(|t| *t != source.name) {
                    continue;
                }
                match source.columns.iter().position(|(n, _)| n == name) {
                    Some(_) if found.is_some() => return Err(Error::Column),
                    Some(c) => found = Some((s, c, source.columns[c].1)),
                    None => {}
                }
            }
            if let Some((s, c, ty)) = found {
                return Ok((Expr::Column(self.use_column(number, s, c)?), ty));
            }
            // A nearer source hides an outer one of the same name.
            if let Some(t) = table {
                if self.scopes[number].sources.iter().any(|s| s.name == *t) {
                    return Err(Error::Column);
                }
            }
        }
        Err(if table.is_some() { Error::Table } else { Error::Column })
    }

    /// Where the value of a column of the scope is at run time.
    fn use_column(&mut self, scope: usize, source: usize, column: usize) -> Bound<ColumnRef> {
        let mut at = column_ref(source, column);
        if self.scopes[scope].on_groups {
            let key = self.scopes[scope].group.iter().position(|g| *g == at);
            at = column_ref(0, key.ok_or(Error::Aggregate)?);
        }
        for frame in self.frames.iter_mut().filter(|f| f.base > scope) {
            let capture = ColumnRef { depth: scope, ..at };
            if !frame.captures.contains(&capture) {
                frame.captures.push(capture);
            }
        }
        at.depth = self.scopes.len() - 1 - scope;
        Ok(at)
    }

    // Expressions

    /// Binds an expression that must have the type.
    fn typed(&mut self, expr: &ast::Expr, wanted: Type) -> Bound<Expr> {
        let (bound, ty) = self.expr(expr)?;
        ty.expect(wanted)?;
        Ok(bound)
    }

    fn boxed(&mut self, expr: &ast::Expr, wanted: Type) -> Bound<Box<Expr>> {
        Ok(Box::new(self.typed(expr, wanted)?))
    }

    /// Binds expressions that must have one type, which may be known in part.
    fn same<'e>(
        &mut self,
        ty: &mut Type,
        exprs: impl IntoIterator<Item = &'e ast::Expr>,
    ) -> Bound<Vec<Expr>> {
        let mut out = Vec::new();
        for expr in exprs {
            let (bound, other) = self.expr(expr)?;
            *ty = ty.unify(other)?;
            out.push(bound);
        }
        Ok(out)
    }

    fn expr(&mut self, expr: &ast::Expr) -> Bound<Typed> {
        use ast::Expr as E;
        let bound = match expr {
            E::Literal(value) | E::Param(value) => {
                let ty = match value {
                    Value::Null => Type::Any,
                    Value::Int(_) => Type::Int,
                    Value::Text(_) => Type::Text,
                };
                return Ok((Expr::Const(value.clone()), ty));
            }
            E::CurrentUser => return Ok((Expr::CurrentUser, Type::Text)),
            E::Column(table, name) => return self.column(table, name),
            E::Neg(a) => Expr::Neg(self.boxed(a, Type::Int)?),
            E::Not(a) => Expr::Not(self.boxed(a, Type::Int)?),
            E::And(a, b) => Expr::And(self.boxed(a, Type::Int)?, self.boxed(b, Type::Int)?),
            E::Or(a, b) => Expr::Or(self.boxed(a, Type::Int)?, self.boxed(b, Type::Int)?),
            E::Binary(op, a, b) => return self.binary(*op, a, b),
            E::IsNull(a, not) => Expr::IsNull(Box::new(self.expr(a)?.0), *not),
            E::InList(a, list, not) => {
                let (a, mut ty) = self.expr(a)?;
                Expr::InList(Box::new(a), self.same(&mut ty, list)?, *not)
            }
            E::InQuery(a, query, not) => {
                let (a, ty) = self.expr(a)?;
                let (sub, other) = self.column_query(query, false)?;
                ty.unify(other)?;
                Expr::InQuery(Box::new(a), sub, *not)
            }
            E::Between(a, low, high, not) => {
                let (a, mut ty) = self.expr(a)?;
                let (low, low_ty) = self.expr(low)?;
                ty = ty.unify(low_ty)?;
                Expr::Between(Box::new(a), Box::new(low), self.boxed(high, ty)?, *not)
            }
            E::Like(a, pattern, not) => {
                Expr::Like(self.boxed(a, Type::Text)?, self.boxed(pattern, Type::Text)?, *not)
            }
            E::Case { operand, whens, other } => return self.case(operand, whens, other),
            E::Scalar(query) => {
                let (sub, ty) = self.column_query(query, true)?;
                return Ok((Expr::Scalar(sub), ty));
            }
            E::Exists(query) => Expr::Exists(self.subquery(query, false)?.0),
            E::Call(func, args) => return self.call(*func, args),
            E::Aggregate { func, args, star, distinct } => {
                return self.aggregate(*func, args, *star, *distinct)
            }
            E::Window { func, args, star, over } => return self.window(*func, args, *star, over),
        };
        Ok((bound, Type::Int))
    }

    fn binary(&mut self, op: BinOp, a: &ast::Expr, b: &ast::Expr) -> Bound<Typed> {
        let ((a, a_ty), (b, b_ty)) = (self.expr(a)?, self.expr(b)?);
        let ty = match op {
            BinOp::Concat => Type::Text,
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                a_ty.expect(Type::Int)?;
                b_ty.expect(Type::Int)?;
                Type::Int
            }
            _ => {
                a_ty.unify(b_ty)?;
                Type::Int
            }
        };
        Ok((Expr::Binary(op, Box::new(a), Box::new(b)), ty))
    }

    fn case(
        &mut self,
        operand: &Option<Box<ast::Expr>>,
        whens: &[(ast::Expr, ast::Expr)],
        other: &Option<Box<ast::Expr>>,
    ) -> Bound<Typed> {
        // Without an operand every WHEN is a condition.
        let (operand, mut when_ty) = match operand {
            None => (None, Type::Int),
            Some(e) => {
                let (e, ty) = self.expr(e)?;
                (Some(Box::new(e)), ty)
            }
        };
        let mut ty = Type::Any;
        let conditions = self.same(&mut when_ty, whens.iter().map(|(w, _)| w))?;
        let results = self.same(&mut ty, whens.iter().map(|(_, t)| t))?;
        let other = self.same(&mut ty, other.iter().map(|e| &**e))?.pop().map(Box::new);
        let whens = conditions.into_iter().zip(results).collect();
        Ok((Expr::Case { operand, whens, other }, ty))
    }

    fn call(&mut self, func: Func, args: &[ast::Expr]) -> Bound<Typed> {
        if !func.takes(args.len()) {
            return Err(Error::Arity);
        }
        let mut bound = Vec::new();
        let mut types = Vec::new();
        for arg in args {
            let (arg, ty) = self.expr(arg)?;
            bound.push(arg);
            types.push(ty);
        }
        let ty = func.result(&types)?;
        Ok((Expr::Call(func, bound), ty))
    }

    fn aggregate(
        &mut self,
        func: Agg,
        args: &[ast::Expr],
        star: bool,
        distinct: bool,
    ) -> Bound<Typed> {
        let windows_allowed = self.scope().windows_allowed;
        if !self.scope().aggregates_allowed {
            return Err(Error::Aggregate);
        }
        if args.len() != !star as usize {
            return Err(Error::Arity);
        }
        // The argument sees the rows, not the groups.
        let scope = self.scope();
        scope.on_groups = false;
        scope.aggregates_allowed = false;
        scope.windows_allowed = false;
        let arg = args.first().map(|a| self.expr(a)).transpose()?;
        let scope = self.scope();
        scope.on_groups = true;
        scope.aggregates_allowed = true;
        scope.windows_allowed = windows_allowed;
        let (arg, ty) = arg.map_or((None, Type::Any), |(a, ty)| (Some(a), ty));
        let ty = func.result(ty)?;
        let place = scope.group.len() + scope.aggregates.len();
        scope.aggregates.push(Aggregate { func, arg, distinct });
        Ok((Expr::Column(column_ref(0, place)), ty))
    }

    fn window(
        &mut self,
        func: WinFunc,
        args: &[ast::Expr],
        star: bool,
        over: &ast::Over,
    ) -> Bound<Typed> {
        if !self.scope().windows_allowed {
            return Err(Error::Aggregate);
        }
        if !func.takes(args.len(), star) {
            return Err(Error::Arity);
        }
        self.scope().windows_allowed = false;
        let mut bound = Vec::new();
        let mut types = Vec::new();
        for arg in args {
            let (arg, ty) = self.expr(arg)?;
            bound.push(arg);
            types.push(ty);
        }
        let ty = func.result(&types)?;
        let partition = self.any_types(over.partition.iter())?;
        let order = self.any_types(over.order.iter().map(|k| &k.expr))?;
        let order = order.into_iter().zip(over.order.iter().map(|k| k.desc)).collect();
        let scope = self.scope();
        scope.windows_allowed = true;
        scope.windows.push(Window { func, args: bound, partition, order, frame: over.frame });
        let source = if scope.on_groups { 1 } else { scope.sources.len() };
        Ok((Expr::Column(column_ref(source, scope.windows.len() - 1)), ty))
    }

    /// Binds expressions of any types.
    fn any_types<'e>(
        &mut self,
        exprs: impl Iterator<Item = &'e ast::Expr>,
    ) -> Bound<Vec<Expr>> {
        exprs.map(|e| self.expr(e).map(|(e, _)| e)).collect()
    }
}

/// The output column an ORDER BY key means, if it is an integer or a name of one.
fn output_place(key: &ast::Expr, names: &[String]) -> Bound<Option<usize>> {
    match key {
        // A negative literal (the smallest INT) is a value, as `-1` is.
        ast::Expr::Literal(Value::Int(n)) if *n < 0 => Ok(None),
        ast::Expr::Literal(Value::Int(n)) => {
            if *n >= 1 && position(*n) <= names.len() {
                Ok(Some(position(*n) - 1))
            } else {
                Err(Error::Arity)
            }
        }
        ast::Expr::Column(None, name) => Ok(names.iter().position(|n| n == name)),
        _ => Ok(None),
    }
}

fn common(query: Query, columns: &Option<Vec<String>>) -> Bound<Common> {
    let (mut names, types) = (query.names.clone(), query.types.clone());
    rename(&mut names, columns)?;
    Ok(Common { names, types, body: CommonBody::Plain(query), cache: RefCell::new(None) })
}

/// Whether a query of WITH RECURSIVE is `first UNION [ALL] step` with a step that
/// reads the name.
fn reads_itself(with: &ast::With) -> bool {
    let query = &with.query;
    let [(SetOp::Union | SetOp::UnionAll, step)] = &query.rest[..] else { return false };
    query.with.is_empty()
        && step.from.iter().any(|join| {
            matches!(&join.source, ast::Source::Named { name, .. } if *name == with.name)
        })
}

#[cfg(test)]
#[path = "../tests/binder_test.rs"]
mod tests;
