//! The types of a checked query, ready to run, and the order in which the
//! sources of a SELECT are joined.

use crate::ast::{Agg, BinOp, Bound, Func, SetOp, Type, WinFunc};
use crate::catalog::{Catalog, Relation};
use crate::value::{KeyTable, Row, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

pub type Rows = Rc<Vec<Row>>;

/// A column of a row at run time: `depth` queries outwards, the row of `source`
/// there, and the place in that row. In a grouped query source 0 is the row of
/// the group: its keys, then its aggregates. The values of window functions are
/// one more source after the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnRef {
    pub depth: usize,
    pub source: usize,
    pub column: usize,
}

pub enum Expr {
    Const(Value),
    /// The name of the user the catalog is used as.
    CurrentUser,
    Column(ColumnRef),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    IsNull(Box<Expr>, bool),
    InList(Box<Expr>, Vec<Expr>, bool),
    InQuery(Box<Expr>, Box<Subquery>, bool),
    Between(Box<Expr>, Box<Expr>, Box<Expr>, bool),
    Like(Box<Expr>, Box<Expr>, bool),
    Case { operand: Option<Box<Expr>>, whens: Vec<(Expr, Expr)>, other: Option<Box<Expr>> },
    Scalar(Box<Subquery>),
    Exists(Box<Subquery>),
    Call(Func, Vec<Expr>),
}

pub struct Subquery {
    pub query: Query,
    /// The columns of enclosing queries it uses; depth 0 is the query it stands in.
    pub captures: Vec<ColumnRef>,
    /// Whether running it can fail with `cardinality`.
    pub fallible: bool,
    /// The last result with the values of `captures` it was computed for.
    pub cache: RefCell<Option<(Vec<Value>, SubResult)>>,
}

#[derive(Clone)]
pub enum SubResult {
    Value(Value),
    Exists(bool),
    Set(Rc<ValueSet>),
}

/// The values of an IN query.
pub struct ValueSet {
    pub keys: KeyTable,
    pub has_null: bool,
}

pub struct Query {
    pub first: Select,
    pub rest: Vec<(SetOp, Select)>,
    /// Columns of the result, hidden ones included, and whether descending.
    pub order: Vec<(usize, bool)>,
    pub limit: Option<usize>,
    pub offset: usize,
    pub names: Vec<String>,
    pub types: Vec<Type>,
}

pub struct Select {
    pub distinct: bool,
    pub sources: Vec<Source>,
    pub joins: Joins,
    pub grouping: Option<Grouping>,
    pub windows: Vec<Window>,
    /// The items, then hidden columns that are only for ORDER BY.
    pub output: Vec<Expr>,
}

pub struct Grouping {
    pub keys: Vec<Expr>,
    /// Without GROUP BY there is one group even when there are no rows.
    pub single: bool,
    pub aggregates: Vec<Aggregate>,
    pub having: Option<Expr>,
}

pub struct Aggregate {
    pub func: Agg,
    /// None is `COUNT(*)`.
    pub arg: Option<Expr>,
    pub distinct: bool,
}

pub struct Window {
    pub func: WinFunc,
    pub args: Vec<Expr>,
    pub partition: Vec<Expr>,
    pub order: Vec<(Expr, bool)>,
    pub frame: Option<(Bound, Bound)>,
}

/// The conditions of the policies that limit a user on a table: a row passes when
/// one of them is true for it. None when nothing limits the user.
pub type Guard = Option<Vec<Rc<Expr>>>;

pub struct Source {
    pub kind: SourceKind,
    /// On the rows of a table: those that the user may read.
    pub guard: Guard,
    pub width: usize,
}

pub enum SourceKind {
    Table(String),
    /// A query in FROM. Its rows are kept when it uses no outer column.
    Query { query: Box<Query>, correlated: bool, cache: RefCell<Option<Rows>> },
    /// A WITH name or a view.
    Common(Rc<Common>),
    /// The name of a recursive query in its own step: only the new rows.
    Working(Rc<RefCell<Rows>>),
}

/// The query of a WITH name or a view; it runs once per statement.
pub struct Common {
    pub names: Vec<String>,
    pub types: Vec<Type>,
    pub body: CommonBody,
    pub cache: RefCell<Option<Rows>>,
}

pub enum CommonBody {
    Plain(Query),
    Recursive(Recursion),
}

/// `first UNION [ALL] step [LIMIT n [OFFSET m]]` of a name that reads itself.
pub struct Recursion {
    pub first: Select,
    pub step: Select,
    pub all: bool,
    /// The rows the name stands for in `step`: the new ones.
    pub working: Rc<RefCell<Rows>>,
    pub limit: Option<usize>,
    pub offset: usize,
}

/// How the rows of the sources are put together and filtered.
pub struct Joins {
    /// Conditions without columns of this query.
    pub before: Vec<Expr>,
    pub steps: Vec<Step>,
    /// Conditions that may fail; they see only rows that passed all others.
    pub last: Vec<Expr>,
}

/// Adds the row of one source to the rows of the steps before.
pub struct Step {
    pub source: usize,
    pub left: bool,
    /// On the rows before alone; when it fails no row of a LEFT JOIN matches.
    pub gate: Vec<Expr>,
    /// Equalities: a value from the rows before, and one from this source.
    pub keys: Vec<(Expr, Expr)>,
    /// How the keys find the rows in a table without reading the others.
    pub lookup: Option<Lookup>,
    /// On this source alone.
    pub filter: Vec<Expr>,
    /// The rest of the ON of a LEFT JOIN.
    pub on: Vec<Expr>,
    /// Checked on the joined row.
    pub after: Vec<Expr>,
    /// The index on `keys` over the filtered rows, when they do not change.
    pub index: RefCell<Option<Rc<JoinIndex>>>,
    pub runs: Cell<usize>,
}

/// How the keys of a step find rows of a table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup {
    /// By a UNIQUE column: the place of its key in the keys, and the column.
    Unique(usize, usize),
    /// By an index of the table, at this place among its indexes, with the place
    /// in the keys of the key of each of its columns.
    Index { index: usize, keys: Vec<usize>, unique: bool },
}

impl Lookup {
    /// Whether it finds at most one row.
    pub fn one_row(&self) -> bool {
        match self {
            Lookup::Unique(..) => true,
            Lookup::Index { unique, .. } => *unique,
        }
    }
}

pub struct JoinIndex {
    pub keys: KeyTable,
    /// For each key the place of its first row; for each row the next with its key.
    pub heads: Vec<u32>,
    pub next: Vec<u32>,
    pub rows: Vec<Row>,
}

pub enum InsertSource {
    Values(Vec<Vec<Expr>>),
    Query(Query),
}

pub struct Insert {
    pub source: InsertSource,
    /// For each column of the table its place in the source, or its default.
    pub columns: Vec<Result<usize, Value>>,
    /// What the new rows must pass.
    pub guard: Guard,
}

pub struct Update {
    pub set: Vec<(usize, Expr)>,
    pub joins: Joins,
    /// On the rows it may change, and what it makes of them.
    pub guard: Guard,
}

/// What an expression uses.
#[derive(Default)]
struct Uses {
    sources: BTreeSet<usize>,
    outer: bool,
    fallible: bool,
}

impl Uses {
    fn of(expr: &Expr) -> Uses {
        let mut uses = Uses::default();
        uses.add(expr);
        uses
    }

    fn column(&mut self, c: &ColumnRef) {
        if c.depth == 0 {
            self.sources.insert(c.source);
        } else {
            self.outer = true;
        }
    }

    fn subquery(&mut self, sub: &Subquery) {
        sub.captures.iter().for_each(|c| self.column(c));
        self.fallible |= sub.fallible;
    }

    fn add(&mut self, expr: &Expr) {
        match expr {
            Expr::Const(_) | Expr::CurrentUser => {}
            Expr::Column(c) => self.column(c),
            Expr::Neg(a) | Expr::Not(a) | Expr::IsNull(a, _) => self.add(a),
            Expr::And(a, b) | Expr::Or(a, b) | Expr::Binary(_, a, b) | Expr::Like(a, b, _) => {
                self.add(a);
                self.add(b);
            }
            Expr::InList(a, list, _) => {
                self.add(a);
                list.iter().for_each(|e| self.add(e));
            }
            Expr::InQuery(a, sub, _) => {
                self.add(a);
                self.subquery(sub);
            }
            Expr::Between(a, b, c, _) => [a, b, c].iter().for_each(|e| self.add(e)),
            Expr::Case { operand, whens, other } => {
                operand.iter().chain(other).for_each(|e| self.add(e));
                for (when, then) in whens {
                    self.add(when);
                    self.add(then);
                }
            }
            Expr::Scalar(sub) | Expr::Exists(sub) => self.subquery(sub),
            Expr::Call(_, args) => args.iter().for_each(|e| self.add(e)),
        }
    }

    fn within(&self, sources: &BTreeSet<usize>) -> bool {
        self.sources.is_subset(sources)
    }

    fn only(&self, source: usize) -> bool {
        !self.outer && self.sources.len() == 1 && self.sources.contains(&source)
    }
}

/// Splits `a AND b AND c` into its parts.
pub fn split(expr: Expr, out: &mut Vec<Expr>) {
    match expr {
        Expr::And(a, b) => {
            split(*a, out);
            split(*b, out);
        }
        other => out.push(other),
    }
}

/// Whether the condition is an equality that can find rows of `source` from the
/// rows of `placed`, and if the side of `source` is the left one.
fn key_side(cond: &Expr, source: usize, placed: &BTreeSet<usize>) -> Option<bool> {
    let Expr::Binary(BinOp::Eq, l, r) = cond else { return None };
    let (l, r) = (Uses::of(l), Uses::of(r));
    if l.fallible || r.fallible {
        None
    } else if l.only(source) && r.within(placed) {
        Some(true)
    } else if r.only(source) && l.within(placed) {
        Some(false)
    } else {
        None
    }
}

/// How keys whose sides of the source are `own` can find the rows of its table:
/// by a UNIQUE column, else by a UNIQUE index, else by another index all of whose
/// columns have a key.
fn lookup(own: &[&Expr], source: &Source, catalog: &Catalog) -> Option<Lookup> {
    let SourceKind::Table(name) = &source.kind else { return None };
    let Some(Relation::Table(table)) = catalog.relation(name) else { return None };
    let columns: Vec<Option<usize>> = own
        .iter()
        .map(|e| match e {
            Expr::Column(c) if c.depth == 0 => Some(c.column),
            _ => None,
        })
        .collect();
    let unique = columns.iter().enumerate().find_map(|(i, c)| {
        c.filter(|&c| table.columns[c].unique).map(|c| Lookup::Unique(i, c))
    });
    if unique.is_some() {
        return unique;
    }
    let mut best: Option<Lookup> = None;
    for (place, index) in table.indexes().iter().enumerate() {
        let keys = index.columns.iter().map(|ic| columns.iter().position(|c| *c == Some(*ic)));
        let Some(keys) = keys.collect::<Option<Vec<usize>>>() else { continue };
        if best.as_ref().is_none_or(|b| index.unique && !b.one_row()) {
            best = Some(Lookup::Index { index: place, keys, unique: index.unique });
        }
    }
    best
}

/// How promising a source is as the next one to join.
fn rank(
    s: usize,
    placed: &BTreeSet<usize>,
    pool: &[Expr],
    sources: &[Source],
    catalog: &Catalog,
) -> u8 {
    let mut own = Vec::new();
    for cond in pool {
        let Some(left) = key_side(cond, s, placed) else { continue };
        let Expr::Binary(_, l, r) = cond else { continue };
        own.push(if left { &**l } else { &**r });
    }
    let mut best = match lookup(&own, &sources[s], catalog) {
        Some(found) if found.one_row() => 3,
        Some(_) => 2,
        None => !own.is_empty() as u8,
    };
    if placed.is_empty() && matches!(sources[s].kind, SourceKind::Working(_)) {
        best = best.max(2);
    }
    best
}

/// Plans the joins. `joins` has for each source whether it is LEFT joined, and
/// the parts of its ON; `filter` is the WHERE.
pub fn plan_joins(
    sources: &[Source],
    joins: Vec<(bool, Vec<Expr>)>,
    filter: Option<Expr>,
    catalog: &Catalog,
) -> Joins {
    // Conditions of inner joins are like those of WHERE. Each is checked as soon
    // as the sources it uses are there.
    let mut pool = Vec::new();
    let mut lefts = Vec::new();
    for (left, on) in joins {
        if left {
            lefts.push(Some(on));
        } else {
            lefts.push(None);
            pool.extend(on);
        }
    }
    if let Some(filter) = filter {
        split(filter, &mut pool);
    }
    let (last, pool): (Vec<_>, Vec<_>) = pool.into_iter().partition(|e| Uses::of(e).fallible);
    let (before, mut pool): (Vec<_>, Vec<_>) =
        pool.into_iter().partition(|e| Uses::of(e).sources.is_empty());

    // The sources before the first LEFT JOIN may go in any order.
    let inner = lefts.iter().position(|l| l.is_some()).unwrap_or(sources.len());
    let mut waiting: Vec<usize> = (0..inner).collect();
    let mut placed = BTreeSet::new();
    let mut steps = Vec::new();
    for position in 0..sources.len() {
        let source = if position < inner {
            let mut best = (0, 0);
            if waiting.len() > 1 {
                for (i, &s) in waiting.iter().enumerate() {
                    let rank = rank(s, &placed, &pool, sources, catalog);
                    if rank > best.0 {
                        best = (rank, i);
                    }
                }
            }
            waiting.remove(best.1)
        } else {
            position
        };
        let mut step = Step {
            source,
            left: false,
            gate: Vec::new(),
            keys: Vec::new(),
            lookup: None,
            filter: Vec::new(),
            on: Vec::new(),
            after: Vec::new(),
            index: RefCell::new(None),
            runs: Cell::new(0),
        };
        let left_on = lefts[source].take();
        step.left = left_on.is_some();
        for cond in left_on.into_iter().flatten() {
            let uses = Uses::of(&cond);
            if uses.fallible {
                step.on.push(cond);
            } else if uses.within(&placed) {
                step.gate.push(cond);
            } else if let Err(cond) = step.take(cond, &uses, &placed) {
                step.on.push(cond);
            }
        }
        let before_it = placed.clone();
        placed.insert(source);
        for cond in std::mem::take(&mut pool) {
            let uses = Uses::of(&cond);
            if !uses.within(&placed) {
                pool.push(cond);
            } else if step.left {
                step.after.push(cond);
            } else if let Err(cond) = step.take(cond, &uses, &before_it) {
                step.after.push(cond);
            }
        }
        let own: Vec<&Expr> = step.keys.iter().map(|(_, own)| own).collect();
        step.lookup = lookup(&own, &sources[source], catalog);
        steps.push(step);
    }
    Joins { before, steps, last }
}

impl Step {
    /// Takes a condition as a key or a filter; gives it back if it is neither.
    fn take(&mut self, cond: Expr, uses: &Uses, placed: &BTreeSet<usize>) -> Result<(), Expr> {
        if uses.only(self.source) {
            // `id = 5` is a key: an index may find it.
            if key_side(&cond, self.source, placed).is_none() {
                self.filter.push(cond);
                return Ok(());
            }
        }
        match (key_side(&cond, self.source, placed), cond) {
            (Some(true), Expr::Binary(_, own, probe)) => self.keys.push((*probe, *own)),
            (Some(false), Expr::Binary(_, probe, own)) => self.keys.push((*probe, *own)),
            (_, cond) => return Err(cond),
        }
        Ok(())
    }
}

impl Query {
    /// Whether the query cannot give more than one row.
    pub fn at_most_one_row(&self) -> bool {
        self.limit.is_some_and(|n| n <= 1)
            || self.rest.is_empty()
                && match &self.first.grouping {
                    Some(g) if g.single => true,
                    _ => self.first.joins.steps.iter().all(|s| s.lookup.as_ref().is_some_and(Lookup::one_row)),
                }
    }
}
