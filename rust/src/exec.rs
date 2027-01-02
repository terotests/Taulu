//! Running a query: sources, joins, filter, groups and aggregates, set operations,
//! WITH, order and limit.

use crate::ast::{Agg, SetOp};
use crate::catalog::{Catalog, Table};
use crate::eval::{all_pass, eval, eval_all, passes, Env};
use crate::plan::*;
use crate::security::allows;
use crate::value::{Error, FastBuild, KeyTable, Row, Value};
use crate::window;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Gets each joined row (one row of each source); says whether to go on.
type Sink<'s> = dyn FnMut(&[Row]) -> Result<bool, Error> + 's;

/// Runs a query. At most `cap` rows are wanted when it is given.
pub fn run_query(
    query: &Query,
    outer: Option<&Env>,
    catalog: &Catalog,
    cap: Option<usize>,
) -> Result<Vec<Row>, Error> {
    let wanted = [query.limit, cap].into_iter().flatten().min();
    let alone = query.rest.is_empty() && query.order.is_empty();
    let first_cap = wanted.filter(|_| alone).map(|n| n.saturating_add(query.offset));
    let mut rows = run_select(&query.first, outer, catalog, first_cap)?;
    for (op, select) in &query.rest {
        rows = combine(*op, rows, run_select(select, outer, catalog, None)?);
    }
    if !query.order.is_empty() {
        rows.sort_by(|a, b| {
            let keys = query.order.iter().map(|&(c, desc)| directed(a[c].cmp(&b[c]), desc));
            keys.fold(Ordering::Equal, Ordering::then)
        });
    }
    if query.offset > 0 {
        rows.drain(..query.offset.min(rows.len()));
    }
    rows.truncate(wanted.unwrap_or(usize::MAX));
    let width = query.names.len();
    if query.first.output.len() > width {
        rows.iter_mut().for_each(|r| *r = Rc::from(&r[..width]));
    }
    Ok(rows)
}

pub fn directed(order: Ordering, desc: bool) -> Ordering {
    if desc { order.reverse() } else { order }
}

fn combine(op: SetOp, mut left: Vec<Row>, right: Vec<Row>) -> Vec<Row> {
    if op == SetOp::UnionAll {
        left.extend(right);
        return left;
    }
    let width = left.first().or(right.first()).map_or(0, |r| r.len());
    let mut seen = KeyTable::new(width);
    if op == SetOp::Union {
        left.extend(right);
        left.retain(|r| seen.insert(r).1);
        return left;
    }
    let mut other = KeyTable::new(width);
    right.iter().for_each(|r| {
        other.insert(r);
    });
    left.retain(|r| (other.find(r).is_some() == (op == SetOp::Intersect)) && seen.insert(r).1);
    left
}

/// Runs a SELECT; gives its rows with the hidden columns.
fn run_select(
    select: &Select,
    outer: Option<&Env>,
    catalog: &Catalog,
    cap: Option<usize>,
) -> Result<Vec<Row>, Error> {
    let mut out = Vec::new();
    let mut seen = select.distinct.then(|| KeyTable::new(select.output.len()));
    let mut project = |rows: &[Row]| {
        if cap.is_some_and(|n| out.len() >= n) {
            return Ok(false);
        }
        let env = Env { rows, outer, catalog };
        let row: Row = eval_all(&select.output, &env)?.into();
        if seen.as_mut().is_none_or(|s| s.insert(&row).1) {
            out.push(row);
        }
        Ok(cap.is_none_or(|n| out.len() < n))
    };
    if select.windows.is_empty() {
        match &select.grouping {
            // A recursive name alone with a LIMIT is made only as far as needed.
            None if cap.is_some() && select.sources.len() == 1 => match recursion_of(&select.sources[0]) {
                Some(recursion) => filtered(select, recursion, outer, catalog, &mut project)?,
                None => join(select, outer, catalog, &mut project)?,
            },
            None => join(select, outer, catalog, &mut project)?,
            Some(grouping) => {
                for row in groups(select, grouping, outer, catalog)? {
                    if !project(&[row])? {
                        break;
                    }
                }
            }
        }
        return Ok(out);
    }
    let mut rows: Vec<Vec<Row>> = Vec::new();
    match &select.grouping {
        None => join(select, outer, catalog, &mut |r| {
            rows.push(r.to_vec());
            Ok(true)
        })?,
        Some(grouping) => {
            rows = groups(select, grouping, outer, catalog)?.into_iter().map(|r| vec![r]).collect();
        }
    }
    window::add_windows(&select.windows, &mut rows, outer, catalog)?;
    for row in &rows {
        if !project(row)? {
            break;
        }
    }
    Ok(out)
}

/// The rows of a recursive name that pass the conditions of a SELECT that reads it
/// alone, as they are made.
fn filtered(
    select: &Select,
    recursion: &Recursion,
    outer: Option<&Env>,
    catalog: &Catalog,
    sink: &mut Sink,
) -> Result<(), Error> {
    let joins = &select.joins;
    if !all_pass(&joins.before, &Env { rows: &[], outer, catalog })? {
        return Ok(());
    }
    let step = &joins.steps[0];
    recurse(recursion, catalog, &mut |row| {
        let rows = std::slice::from_ref(row);
        let env = Env { rows, outer, catalog };
        let passes = all_pass(&step.gate, &env)?
            && own_conditions(step, &env)?
            && all_pass(&step.on, &env)?
            && all_pass(&step.after, &env)?
            && all_pass(&joins.last, &env)?;
        if passes { sink(rows) } else { Ok(true) }
    })
}

// Sources

/// The rows of a source other than a table.
fn source_rows(source: &Source, outer: Option<&Env>, catalog: &Catalog) -> Result<Rows, Error> {
    match &source.kind {
        SourceKind::Table(name) => {
            let rows = catalog.table(name)?.rows().map(|(_, r)| r);
            Ok(Rc::new(rows.filter(|r| allows(&source.guard, r, catalog)).cloned().collect()))
        }
        SourceKind::Working(rows) => Ok(rows.borrow().clone()),
        SourceKind::Common(common) => common_rows(common, catalog),
        SourceKind::Query { query, correlated, cache } => {
            if let Some(rows) = &*cache.borrow() {
                return Ok(rows.clone());
            }
            let rows = Rc::new(run_query(query, outer, catalog, None)?);
            if !correlated {
                *cache.borrow_mut() = Some(rows.clone());
            }
            Ok(rows)
        }
    }
}

/// Whether the rows of a source stay the same during a statement.
fn is_stable(source: &Source) -> bool {
    !matches!(source.kind, SourceKind::Working(_) | SourceKind::Query { correlated: true, .. })
}

fn common_rows(common: &Common, catalog: &Catalog) -> Result<Rows, Error> {
    if let Some(rows) = &*common.cache.borrow() {
        return Ok(rows.clone());
    }
    let rows = Rc::new(match &common.body {
        CommonBody::Plain(query) => run_query(query, None, catalog, None)?,
        CommonBody::Recursive(recursion) => {
            let mut rows = Vec::new();
            recurse(recursion, catalog, &mut |row| {
                rows.push(row.clone());
                Ok(true)
            })?;
            rows
        }
    });
    *common.cache.borrow_mut() = Some(rows.clone());
    Ok(rows)
}

/// The recursive query of a source that may be read only as far as needed.
fn recursion_of(source: &Source) -> Option<&Recursion> {
    match &source.kind {
        SourceKind::Common(common) if common.cache.borrow().is_none() => match &common.body {
            CommonBody::Recursive(recursion) => Some(recursion),
            CommonBody::Plain(_) => None,
        },
        _ => None,
    }
}

/// Makes the rows of a recursive name in the order they are made and gives each
/// to `each` (after its OFFSET, up to its LIMIT), until `each` says to stop.
pub fn recurse(
    recursion: &Recursion,
    catalog: &Catalog,
    each: &mut dyn FnMut(&Row) -> Result<bool, Error>,
) -> Result<(), Error> {
    let (mut skip, mut left) = (recursion.offset, recursion.limit.unwrap_or(usize::MAX));
    if left == 0 {
        return Ok(());
    }
    let mut seen = (!recursion.all).then(|| KeyTable::new(recursion.first.output.len()));
    let mut new = run_select(&recursion.first, None, catalog, None)?;
    loop {
        if let Some(seen) = &mut seen {
            new.retain(|r| seen.insert(r).1);
        }
        for row in &new {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            left -= 1;
            if !each(row)? || left == 0 {
                return Ok(());
            }
        }
        if new.is_empty() {
            return Ok(());
        }
        new = step_rows(recursion, new, catalog)?;
    }
}

/// What the step makes from the new rows: the rows of each new row together, in
/// the order of the new rows.
fn step_rows(recursion: &Recursion, new: Vec<Row>, catalog: &Catalog) -> Result<Vec<Row>, Error> {
    let step = &recursion.step;
    let set = |rows: Vec<Row>| *recursion.working.borrow_mut() = Rc::new(rows);
    if !step.windows.is_empty() {
        let mut made = Vec::new();
        for row in new {
            set(vec![row]);
            made.extend(run_select(step, None, catalog, None)?);
        }
        return Ok(made);
    }
    let working = step.sources.iter().position(|s| matches!(s.kind, SourceKind::Working(_)));
    let outermost = step.joins.steps.first().map(|s| s.source);
    if working == outermost {
        set(new);
        return run_select(step, None, catalog, None);
    }
    let places: HashMap<*const Value, usize, FastBuild> =
        new.iter().enumerate().map(|(i, r)| (r.as_ptr(), i)).collect();
    set(new);
    let working = working.unwrap_or(0);
    let mut made: Vec<(usize, Row)> = Vec::new();
    join(step, None, catalog, &mut |rows| {
        let parent = places.get(&rows[working].as_ptr()).copied().unwrap_or(usize::MAX);
        let env = Env { rows, outer: None, catalog };
        made.push((parent, eval_all(&step.output, &env)?.into()));
        Ok(true)
    })?;
    made.sort_by_key(|(parent, _)| *parent);
    Ok(made.into_iter().map(|(_, row)| row).collect())
}

// Joins

/// How the rows of a step are found.
#[derive(Clone)]
enum Access<'a> {
    /// By a UNIQUE column or an index of the table.
    Lookup(&'a Table),
    Index(Rc<JoinIndex>),
    Table(&'a Table),
    Rows(Rows),
}

struct Joiner<'a> {
    select: &'a Select,
    outer: Option<&'a Env<'a>>,
    catalog: &'a Catalog,
    /// Filled when a step is first reached.
    access: Vec<Option<Access<'a>>>,
    rows: Vec<Row>,
}

fn join(
    select: &Select,
    outer: Option<&Env>,
    catalog: &Catalog,
    sink: &mut Sink,
) -> Result<(), Error> {
    let joins = &select.joins;
    let none: Row = Rc::from([]);
    let count = select.sources.len();
    if !all_pass(&joins.before, &Env { rows: &[], outer, catalog })? {
        return Ok(());
    }
    let mut joiner =
        Joiner { select, outer, catalog, access: vec![None; count], rows: vec![none; count] };
    joiner.step(0, sink)?;
    Ok(())
}

impl<'a> Joiner<'a> {
    fn env(&self) -> Env<'_> {
        Env { rows: &self.rows, outer: self.outer, catalog: self.catalog }
    }

    /// Joins the sources from step `n` on to the rows placed so far.
    fn step(&mut self, n: usize, sink: &mut Sink) -> Result<bool, Error> {
        let select = self.select;
        let Some(step) = select.joins.steps.get(n) else {
            if !all_pass(&select.joins.last, &self.env())? {
                return Ok(true);
            }
            return sink(&self.rows);
        };
        let mut matched = false;
        if all_pass(&step.gate, &self.env())? {
            let access = match &self.access[n] {
                Some(access) => access.clone(),
                None => {
                    let access = self.access(n, step)?;
                    self.access[n] = Some(access.clone());
                    access
                }
            };
            let (guard, catalog) = (&select.sources[step.source].guard, self.catalog);
            let go_on = match access {
                Access::Lookup(table) => {
                    let found = looked_up(table, step, &self.env())?;
                    let rows = found.into_iter().map(|(_, r)| r);
                    let rows: Vec<Row> = rows.filter(|r| allows(guard, r, catalog)).cloned().collect();
                    self.scan(n, step, rows.iter(), true, &mut matched, sink)?
                }
                Access::Index(index) => self.indexed(n, step, &index, &mut matched, sink)?,
                Access::Table(table) => {
                    let rows = table.rows().map(|(_, r)| r).filter(|r| allows(guard, r, catalog));
                    self.scan(n, step, rows, true, &mut matched, sink)?
                }
                Access::Rows(rows) => self.scan(n, step, rows.iter(), false, &mut matched, sink)?,
            };
            if !go_on {
                return Ok(false);
            }
        }
        if step.left && !matched {
            self.rows[step.source] = vec![Value::Null; select.sources[step.source].width].into();
            if all_pass(&step.after, &self.env())? {
                return self.step(n + 1, sink);
            }
        }
        Ok(true)
    }

    /// Chooses how to find the rows of a step.
    fn access(&self, n: usize, step: &Step) -> Result<Access<'a>, Error> {
        let source = &self.select.sources[step.source];
        let table = match &source.kind {
            SourceKind::Table(name) => Some(self.catalog.table(name)?),
            _ => None,
        };
        if let (Some(table), Some(_)) = (table, &step.lookup) {
            return Ok(Access::Lookup(table));
        }
        if let Some(index) = &*step.index.borrow() {
            return Ok(Access::Index(index.clone()));
        }
        let stable = is_stable(source);
        step.runs.set(step.runs.get() + 1);
        // The first step looks its keys up once per run, so an index pays only
        // for a subquery that runs again.
        let index = !step.keys.is_empty() && (n > 0 || (stable && step.runs.get() > 1));
        // A table that is read again for each row before it is filtered once.
        let plain = n == 0 || (step.filter.is_empty() && source.guard.is_none());
        if let (Some(table), false, true) = (table, index, plain) {
            return Ok(Access::Table(table));
        }
        let rows = source_rows(source, self.outer, self.catalog)?;
        if !index {
            if step.filter.is_empty() {
                return Ok(Access::Rows(rows));
            }
            let mut kept = Vec::new();
            self.each_filtered(step, &rows, |_, row| {
                kept.push(row.clone());
                Ok(())
            })?;
            return Ok(Access::Rows(Rc::new(kept)));
        }
        let index = Rc::new(self.build_index(step, &rows)?);
        if stable {
            *step.index.borrow_mut() = Some(index.clone());
        }
        Ok(Access::Index(index))
    }

    /// Calls `each` for the rows that pass the filter of the step alone.
    fn each_filtered(
        &self,
        step: &Step,
        rows: &[Row],
        mut each: impl FnMut(&Env, &Row) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut placed = self.rows.clone();
        for row in rows {
            placed[step.source] = row.clone();
            let env = Env { rows: &placed, outer: self.outer, catalog: self.catalog };
            if all_pass(&step.filter, &env)? {
                each(&env, row)?;
            }
        }
        Ok(())
    }

    fn build_index(&self, step: &Step, rows: &[Row]) -> Result<JoinIndex, Error> {
        let mut index = JoinIndex {
            keys: KeyTable::new(step.keys.len()),
            heads: Vec::new(),
            next: Vec::new(),
            rows: Vec::new(),
        };
        let mut key = Vec::new();
        let mut tails: Vec<u32> = Vec::new();
        self.each_filtered(step, rows, |env, row| {
            key.clear();
            for (_, own) in &step.keys {
                key.push(eval(own, env)?);
            }
            if key.iter().any(Value::is_null) {
                return Ok(());
            }
            // The rows of a key are chained in the order of the source.
            let place = index.rows.len() as u32;
            index.rows.push(row.clone());
            index.next.push(u32::MAX);
            let (id, new) = index.keys.insert(&key);
            if new {
                index.heads.push(place);
                tails.push(place);
            } else {
                index.next[tails[id] as usize] = place;
                tails[id] = place;
            }
            Ok(())
        })?;
        Ok(index)
    }

    fn indexed(
        &mut self,
        n: usize,
        step: &Step,
        index: &JoinIndex,
        matched: &mut bool,
        sink: &mut Sink,
    ) -> Result<bool, Error> {
        let mut key = Vec::with_capacity(step.keys.len());
        for (probe, _) in &step.keys {
            key.push(eval(probe, &self.env())?);
        }
        let mut place = index.keys.find(&key).map_or(u32::MAX, |id| index.heads[id]);
        while place != u32::MAX {
            if !self.candidate(n, step, &index.rows[place as usize], false, matched, sink)? {
                return Ok(false);
            }
            place = index.next[place as usize];
        }
        Ok(true)
    }

    /// Tries all rows; the keys are compared one by one.
    fn scan<'r>(
        &mut self,
        n: usize,
        step: &Step,
        rows: impl Iterator<Item = &'r Row>,
        unfiltered: bool,
        matched: &mut bool,
        sink: &mut Sink,
    ) -> Result<bool, Error> {
        let check = unfiltered || !step.keys.is_empty();
        for row in rows {
            if !self.candidate(n, step, row, check, matched, sink)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Joins one row if its conditions hold; `check` when its keys and filter
    /// have not been looked at.
    fn candidate(
        &mut self,
        n: usize,
        step: &Step,
        row: &Row,
        check: bool,
        matched: &mut bool,
        sink: &mut Sink,
    ) -> Result<bool, Error> {
        self.rows[step.source] = row.clone();
        let env = self.env();
        if (check && !own_conditions(step, &env)?) || !all_pass(&step.on, &env)? {
            return Ok(true);
        }
        *matched = true;
        if !all_pass(&step.after, &env)? {
            return Ok(true);
        }
        self.step(n + 1, sink)
    }
}

/// The rows of a table, with their places, that the lookup of a step finds by the
/// values its keys have in `env`; none for a NULL.
fn looked_up<'t>(table: &'t Table, step: &Step, env: &Env) -> Result<Vec<(u32, &'t Row)>, Error> {
    match &step.lookup {
        None => Ok(Vec::new()),
        Some(Lookup::Unique(key, column)) => {
            let value = eval(&step.keys[*key].0, env)?;
            Ok(table.lookup(*column, &value).into_iter().collect())
        }
        Some(Lookup::Index { index, keys, .. }) => {
            let mut key = Vec::with_capacity(keys.len());
            for k in keys {
                key.push(eval(&step.keys[*k].0, env)?);
            }
            if key.iter().any(Value::is_null) {
                return Ok(Vec::new());
            }
            Ok(table.find(*index, &key))
        }
    }
}

/// The keys and the filter of a step, for a placed row.
fn own_conditions(step: &Step, env: &Env) -> Result<bool, Error> {
    for (probe, own) in &step.keys {
        let own = eval(own, env)?;
        if own.is_null() || own != eval(probe, env)? {
            return Ok(false);
        }
    }
    all_pass(&step.filter, env)
}

/// The rows of a table that an UPDATE or DELETE is about, with their places.
pub fn matching(name: &str, plan: &Update, catalog: &Catalog) -> Result<Vec<(u32, Row)>, Error> {
    let (table, joins) = (catalog.table(name)?, &plan.joins);
    let step = &joins.steps[0];
    let mut found = Vec::new();
    let nothing = Env { rows: &[], outer: None, catalog };
    if !all_pass(&joins.before, &nothing)? {
        return Ok(found);
    }
    let mut check = |place: u32, row: &Row| {
        let env = Env { rows: std::slice::from_ref(row), outer: None, catalog };
        if allows(&plan.guard, row, catalog)
            && own_conditions(step, &env)?
            && all_pass(&step.after, &env)?
            && all_pass(&joins.last, &env)?
        {
            found.push((place, row.clone()));
        }
        Ok(())
    };
    if step.lookup.is_some() {
        for (place, row) in looked_up(table, step, &nothing)? {
            check(place, row)?;
        }
    } else {
        for (place, row) in table.rows() {
            check(place, row)?;
        }
    }
    Ok(found)
}

// Groups

#[derive(Clone, Default)]
struct State {
    count: i64,
    /// Exact: only the total must fit in an INT.
    sum: i128,
    best: Option<Value>,
    distinct: Option<HashSet<Value, FastBuild>>,
}

impl State {
    fn add(&mut self, aggregate: &Aggregate, value: Value) {
        if value.is_null() {
            return;
        }
        if aggregate.distinct {
            if !self.distinct.get_or_insert_with(HashSet::default).insert(value) {
                return;
            }
            self.count += 1;
            return;
        }
        self.count += 1;
        match aggregate.func {
            Agg::Count => {}
            Agg::Sum | Agg::Avg => {
                if let Value::Int(i) = value {
                    self.sum += i as i128;
                }
            }
            Agg::Min | Agg::Max => {
                let better = if aggregate.func == Agg::Min { Ordering::Less } else { Ordering::Greater };
                if self.best.as_ref().is_none_or(|b| value.cmp(b) == better) {
                    self.best = Some(value);
                }
            }
        }
    }

    /// The value of the aggregate; `overflow` when a SUM or AVG adds up to more
    /// than an INT holds.
    fn finish(self, func: Agg) -> Result<Value, Error> {
        Ok(match func {
            Agg::Count => Value::Int(self.count),
            Agg::Min | Agg::Max => self.best.unwrap_or(Value::Null),
            _ if self.count == 0 => Value::Null,
            Agg::Sum => Value::Int(total(self.sum)?),
            Agg::Avg => Value::Int(total(self.sum)? / self.count),
        })
    }
}

/// An exact sum as an INT.
pub fn total(sum: i128) -> Result<i64, Error> {
    i64::try_from(sum).map_err(|_| Error::Overflow)
}

/// The rows of the groups that pass HAVING: the keys, then the aggregates.
fn groups(
    select: &Select,
    grouping: &Grouping,
    outer: Option<&Env>,
    catalog: &Catalog,
) -> Result<Vec<Row>, Error> {
    let width = grouping.aggregates.len();
    let mut keys = KeyTable::new(grouping.keys.len());
    let mut states: Vec<State> = Vec::new();
    if grouping.single {
        keys.insert(&[]);
        states.resize(width, State::default());
    }
    let mut key = Vec::new();
    join(select, outer, catalog, &mut |rows| {
        let env = Env { rows, outer, catalog };
        key.clear();
        for expr in &grouping.keys {
            key.push(eval(expr, &env)?);
        }
        let (id, new) = keys.insert(&key);
        if new {
            states.resize(states.len() + width, State::default());
        }
        for (aggregate, state) in grouping.aggregates.iter().zip(&mut states[id * width..]) {
            match &aggregate.arg {
                None => state.count += 1,
                Some(arg) => state.add(aggregate, eval(arg, &env)?),
            }
        }
        Ok(true)
    })?;
    let mut out = Vec::with_capacity(keys.len());
    let mut states = states.into_iter();
    for id in 0..keys.len() {
        let mut row = keys.key(id).to_vec();
        for aggregate in &grouping.aggregates {
            row.push(states.next().unwrap_or_default().finish(aggregate.func)?);
        }
        let row = [Row::from(row)];
        let env = Env { rows: &row, outer, catalog };
        if grouping.having.as_ref().map_or(Ok(true), |h| passes(h, &env))? {
            out.extend(row);
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "../tests/exec_test.rs"]
pub mod tests;
