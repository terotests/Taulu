//! Evaluation of bound expressions and queries.

use crate::ast::{AggFn, BinOp, Func, SetOp};
use crate::bind::{Agg, Index, Input, NewRows, Query, Select, Source, E};
use crate::value::{Error, Map, Res, Row, Set, Value};
use std::cell::{Cell, OnceCell};
use std::cmp::Ordering;
use std::collections::hash_map::Entry;
use std::rc::Rc;

/// The current rows of one query level.
pub struct Frame<'a> {
    pub parent: Option<&'a Frame<'a>>,
    pub rows: Vec<Row>,
    pub aggs: Vec<Value>,
}

/// The rows of a source, with an index built when it is looked up repeatedly.
pub struct SourceData {
    rows: Rc<Vec<Row>>,
    probes: Cell<u32>,
    index: OnceCell<Index>,
}

/// The values of a subquery after IN.
pub struct InSet {
    values: Set<Value>,
    has_null: bool,
}

impl InSet {
    fn new(rows: &[Row]) -> InSet {
        let mut set = InSet { values: Set::default(), has_null: false };
        for r in rows {
            if r[0].is_null() {
                set.has_null = true;
            } else {
                set.values.insert(r[0].clone());
            }
        }
        set
    }
    fn contains(&self, x: &Value) -> Option<bool> {
        if self.values.is_empty() && !self.has_null {
            Some(false)
        } else if x.is_null() {
            None
        } else if self.values.contains(x) {
            Some(true)
        } else if self.has_null {
            None
        } else {
            Some(false)
        }
    }
}

fn logic(b: Option<bool>) -> Value {
    b.map_or(Value::Null, Value::bool)
}

fn compare(op: BinOp, a: &Value, b: &Value) -> Option<bool> {
    if a.is_null() || b.is_null() {
        return None;
    }
    let o = a.cmp(b);
    Some(match op {
        BinOp::Eq => o == Ordering::Equal,
        BinOp::Ne => o != Ordering::Equal,
        BinOp::Lt => o == Ordering::Less,
        BinOp::Le => o != Ordering::Greater,
        BinOp::Gt => o == Ordering::Greater,
        _ => o != Ordering::Less,
    })
}

fn and(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

fn arith(op: BinOp, a: &Value, b: &Value) -> Value {
    let (Value::Int(a), Value::Int(b)) = (a, b) else { return Value::Null };
    match op {
        BinOp::Add => Value::Int(a.wrapping_add(*b)),
        BinOp::Sub => Value::Int(a.wrapping_sub(*b)),
        BinOp::Mul => Value::Int(a.wrapping_mul(*b)),
        _ if *b == 0 => Value::Null,
        BinOp::Div => Value::Int(a.wrapping_div(*b)),
        _ => Value::Int(a.wrapping_rem(*b)),
    }
}

fn like(text: &[u8], pat: &[u8]) -> bool {
    let (mut t, mut p) = (0, 0);
    // Where to resume after the last `%`: pattern and text position.
    let mut retry: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pat.len() && pat[p] == b'%' {
            p += 1;
            retry = Some((p, t));
        } else if p < pat.len() && (pat[p] == b'_' || pat[p].eq_ignore_ascii_case(&text[t])) {
            p += 1;
            t += 1;
        } else if let Some((rp, rt)) = retry {
            p = rp;
            t = rt + 1;
            retry = Some((rp, t));
        } else {
            return false;
        }
    }
    pat[p..].iter().all(|c| *c == b'%')
}

fn call(f: Func, args: &[E], fr: &Frame) -> Res<Value> {
    if f == Func::Coalesce {
        for a in args {
            let v = eval(a, fr)?;
            if !v.is_null() {
                return Ok(v);
            }
        }
        return Ok(Value::Null);
    }
    let first = eval(&args[0], fr)?;
    Ok(match (f, first) {
        (Func::Nullif, v) => {
            let other = eval(&args[1], fr)?;
            if compare(BinOp::Eq, &v, &other) == Some(true) {
                Value::Null
            } else {
                v
            }
        }
        (Func::Abs, Value::Int(i)) => Value::Int(i.wrapping_abs()),
        (Func::Length, Value::Text(s)) => Value::Int(s.len() as i64),
        (Func::Upper, Value::Text(s)) => Value::text(&s.to_ascii_uppercase()),
        (Func::Lower, Value::Text(s)) => Value::text(&s.to_ascii_lowercase()),
        (Func::Substr, v) => {
            let start = eval(&args[1], fr)?;
            let len = eval(&args[2], fr)?;
            let (Value::Text(s), Value::Int(start), Value::Int(len)) = (v, start, len) else {
                return Ok(Value::Null);
            };
            let from = (start.max(1) - 1).min(s.len() as i64) as usize;
            let to = from + len.clamp(0, (s.len() - from) as i64) as usize;
            Value::text(s.get(from..to).unwrap_or(""))
        }
        _ => Value::Null,
    })
}

pub fn eval(e: &E, fr: &Frame) -> Res<Value> {
    Ok(match e {
        E::Const(v) => v.clone(),
        E::Col { up, src, col } => {
            let mut f = fr;
            for _ in 0..*up {
                f = f.parent.expect("enclosing frame");
            }
            f.rows[*src][*col].clone()
        }
        E::Agg(i) => fr.aggs[*i].clone(),
        E::Neg(a) => match eval(a, fr)? {
            Value::Int(i) => Value::Int(i.wrapping_neg()),
            _ => Value::Null,
        },
        E::Not(a) => logic(eval(a, fr)?.truth().map(|b| !b)),
        E::Bin(BinOp::And, a, b) => {
            let l = eval(a, fr)?.truth();
            if l == Some(false) {
                return Ok(Value::Int(0));
            }
            logic(and(l, eval(b, fr)?.truth()))
        }
        E::Bin(BinOp::Or, a, b) => {
            let l = eval(a, fr)?.truth();
            if l == Some(true) {
                return Ok(Value::Int(1));
            }
            let r = eval(b, fr)?.truth();
            logic(and(l.map(|x| !x), r.map(|x| !x)).map(|x| !x))
        }
        E::Bin(op, a, b) => {
            let l = eval(a, fr)?;
            let r = eval(b, fr)?;
            match op {
                BinOp::Concat => {
                    if l.is_null() || r.is_null() {
                        return Ok(Value::Null);
                    }
                    let mut s = String::new();
                    l.push_to(&mut s);
                    r.push_to(&mut s);
                    Value::Text(Rc::from(s))
                }
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                    arith(*op, &l, &r)
                }
                _ => logic(compare(*op, &l, &r)),
            }
        }
        E::IsNull(a, not) => Value::bool(eval(a, fr)?.is_null() != *not),
        E::InList(x, list, not) => {
            let x = eval(x, fr)?;
            let mut res = Some(false);
            for m in list {
                match compare(BinOp::Eq, &x, &eval(m, fr)?) {
                    Some(true) => {
                        res = Some(true);
                        break;
                    }
                    None => res = None,
                    Some(false) => {}
                }
            }
            logic(res.map(|b| b != *not))
        }
        E::InQuery(x, q, not) => {
            let x = eval(x, fr)?;
            let res = if q.correlated {
                InSet::new(&run_query(q, Some(fr))?).contains(&x)
            } else {
                if q.in_cache.get().is_none() {
                    let set = InSet::new(&run_query(q, Some(fr))?);
                    let _ = q.in_cache.set(set);
                }
                q.in_cache.get().and_then(|s| s.contains(&x))
            };
            logic(res.map(|b| b != *not))
        }
        E::Between(x, lo, hi, not) => {
            let x = eval(x, fr)?;
            let lo = eval(lo, fr)?;
            let hi = eval(hi, fr)?;
            let res = and(compare(BinOp::Ge, &x, &lo), compare(BinOp::Le, &x, &hi));
            logic(res.map(|b| b != *not))
        }
        E::Like(a, b, not) => match (eval(a, fr)?, eval(b, fr)?) {
            (Value::Text(t), Value::Text(p)) => {
                Value::bool(like(t.as_bytes(), p.as_bytes()) != *not)
            }
            _ => Value::Null,
        },
        E::Case(subject, whens, other) => {
            let subject = subject.as_ref().map(|x| eval(x, fr)).transpose()?;
            for (c, r) in whens {
                let c = eval(c, fr)?;
                let hit = match &subject {
                    Some(x) => compare(BinOp::Eq, x, &c),
                    None => c.truth(),
                };
                if hit == Some(true) {
                    return eval(r, fr);
                }
            }
            match other {
                Some(r) => eval(r, fr)?,
                None => Value::Null,
            }
        }
        E::Scalar(q) => {
            let rows = run_query(q, Some(fr))?;
            match &rows[..] {
                [] => Value::Null,
                [r] => r[0].clone(),
                _ => return Err(Error::Cardinality),
            }
        }
        E::Exists(q) => Value::bool(exists(q, fr)?),
        E::Func(f, args) => call(*f, args, fr)?,
    })
}

pub fn passes(conds: &[E], fr: &Frame) -> Res<bool> {
    for c in conds {
        if eval(c, fr)?.truth() != Some(true) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn exists(q: &Query, fr: &Frame) -> Res<bool> {
    if q.correlated && q.rest.is_empty() && !q.first.grouped && q.limit.is_none() {
        // One row is enough, whatever its values.
        return scan(&q.first, Some(fr), &mut |_| Ok(true));
    }
    Ok(!run_query(q, Some(fr))?.is_empty())
}

pub fn run_query(q: &Query, parent: Option<&Frame>) -> Res<Rc<Vec<Row>>> {
    if let Some(rows) = q.cache.get() {
        return Ok(rows.clone());
    }
    let first = run_select(&q.first, parent)?;
    let (mut rows, rest) = match (&q.new_rows, &q.rest[..]) {
        (Some(new_rows), [(op, step)]) => {
            (run_recursive(first, *op, step, new_rows, parent)?, &[][..])
        }
        (_, rest) => (first, rest),
    };
    for (op, s) in rest {
        let right = run_select(s, parent)?;
        match op {
            SetOp::UnionAll => rows.extend(right),
            SetOp::Union => {
                rows.extend(right);
                dedup(&mut rows);
            }
            SetOp::Except | SetOp::Intersect => {
                let right: Set<Row> = right.into_iter().collect();
                rows.retain(|r| right.contains(r) == (*op == SetOp::Intersect));
                dedup(&mut rows);
            }
        }
    }
    if !q.order.is_empty() {
        rows.sort_by(|a, b| {
            for (i, desc) in &q.order {
                let o = a[*i].cmp(&b[*i]);
                if o != Ordering::Equal {
                    return if *desc { o.reverse() } else { o };
                }
            }
            Ordering::Equal
        });
    }
    if q.offset > 0 {
        rows.drain(..q.offset.min(rows.len()));
    }
    if let Some(n) = q.limit {
        rows.truncate(n);
    }
    let width = q.names.len();
    if q.first.items.len() > width {
        for r in &mut rows {
            Rc::make_mut(r).truncate(width);
        }
    }
    let rows = Rc::new(rows);
    if !q.correlated {
        let _ = q.cache.set(rows.clone());
    }
    Ok(rows)
}

/// The result of a recursive query, from the rows of its first SELECT.
fn run_recursive(
    mut new: Vec<Row>,
    op: SetOp,
    step: &Select,
    new_rows: &NewRows,
    parent: Option<&Frame>,
) -> Res<Vec<Row>> {
    let mut all = Vec::new();
    let mut seen: Set<Row> = Set::default();
    loop {
        if op == SetOp::Union {
            new.retain(|r| seen.insert(r.clone()));
        }
        if new.is_empty() {
            return Ok(all);
        }
        all.extend(new.iter().cloned());
        new_rows.replace(Rc::new(new));
        new = run_select(step, parent)?;
    }
}

fn dedup(rows: &mut Vec<Row>) {
    let mut seen: Set<Row> = Set::default();
    rows.retain(|r| seen.insert(r.clone()));
}

fn output(s: &Select, fr: &Frame) -> Res<Row> {
    s.items.iter().map(|e| eval(e, fr)).collect::<Res<Vec<_>>>().map(Rc::new)
}

fn run_select(s: &Select, parent: Option<&Frame>) -> Res<Vec<Row>> {
    let mut out = Vec::new();
    if s.grouped {
        let mut groups: Map<Vec<Value>, usize> = Map::default();
        let mut states: Vec<(Vec<Row>, Vec<AggState>)> = Vec::new();
        let fresh = || s.aggs.iter().map(|_| AggState::default()).collect::<Vec<_>>();
        if s.group.is_empty() {
            states.push((Vec::new(), fresh()));
        }
        scan(s, parent, &mut |fr| {
            let g = if s.group.is_empty() {
                0
            } else {
                let key = s.group.iter().map(|e| eval(e, fr)).collect::<Res<Vec<_>>>()?;
                match groups.entry(key) {
                    Entry::Occupied(e) => *e.get(),
                    Entry::Vacant(e) => {
                        states.push((fr.rows.clone(), fresh()));
                        *e.insert(states.len() - 1)
                    }
                }
            };
            for (agg, st) in s.aggs.iter().zip(&mut states[g].1) {
                st.add(agg, fr)?;
            }
            Ok(false)
        })?;
        for (rows, sts) in states {
            let aggs = s.aggs.iter().zip(sts).map(|(a, st)| st.finish(a.f)).collect();
            let fr = Frame { parent, rows, aggs };
            if let Some(h) = &s.having {
                if eval(h, &fr)?.truth() != Some(true) {
                    continue;
                }
            }
            out.push(output(s, &fr)?);
        }
    } else {
        scan(s, parent, &mut |fr| {
            out.push(output(s, fr)?);
            Ok(false)
        })?;
    }
    if s.distinct {
        dedup(&mut out);
    }
    Ok(out)
}

#[derive(Default)]
struct AggState {
    count: i64,
    sum: i64,
    best: Option<Value>,
    seen: Set<Value>,
}

impl AggState {
    fn add(&mut self, agg: &Agg, fr: &Frame) -> Res<()> {
        let Some(arg) = &agg.arg else {
            self.count += 1;
            return Ok(());
        };
        let v = eval(arg, fr)?;
        if v.is_null() || agg.distinct && !self.seen.insert(v.clone()) {
            return Ok(());
        }
        self.count += 1;
        match agg.f {
            AggFn::Count => {}
            AggFn::Sum | AggFn::Avg => {
                if let Value::Int(i) = v {
                    self.sum = self.sum.wrapping_add(i);
                }
            }
            AggFn::Min | AggFn::Max => {
                let better = match &self.best {
                    None => true,
                    Some(b) if agg.f == AggFn::Min => v < *b,
                    Some(b) => v > *b,
                };
                if better {
                    self.best = Some(v);
                }
            }
        }
        Ok(())
    }

    fn finish(self, f: AggFn) -> Value {
        match f {
            AggFn::Count => Value::Int(self.count),
            AggFn::Min | AggFn::Max => self.best.unwrap_or(Value::Null),
            _ if self.count == 0 => Value::Null,
            AggFn::Sum => Value::Int(self.sum),
            AggFn::Avg => Value::Int(self.sum / self.count),
        }
    }
}

/// Receives each joined row; returns true to stop.
type Sink<'s> = &'s mut dyn FnMut(&Frame) -> Res<bool>;

fn source_data(s: &Source, parent: Option<&Frame>) -> Res<Rc<SourceData>> {
    if let Some(d) = s.cache.get() {
        return Ok(d.clone());
    }
    let (rows, keep) = match &s.input {
        Input::Table(rows) => (rows.clone(), true),
        Input::Query(q) => (run_query(q, parent)?, !q.correlated),
        Input::NewRows(rows) => (rows.borrow().clone(), false),
    };
    let data = Rc::new(SourceData { rows, probes: Cell::new(0), index: OnceCell::new() });
    if keep {
        let _ = s.cache.set(data.clone());
    }
    Ok(data)
}

/// Runs FROM and WHERE. Returns whether the sink stopped it.
fn scan(s: &Select, parent: Option<&Frame>, sink: Sink) -> Res<bool> {
    let mut fr = Frame { parent, rows: Vec::new(), aggs: Vec::new() };
    if !passes(&s.pre_filter, &fr)? {
        return Ok(false);
    }
    let data = s.sources.iter().map(|x| source_data(x, parent)).collect::<Res<Vec<_>>>()?;
    fr.rows = s.sources.iter().map(|x| x.null_row.clone()).collect();
    join(&s.sources, &data, 0, &mut fr, sink)
}

fn join(
    sources: &[Source],
    data: &[Rc<SourceData>],
    level: usize,
    fr: &mut Frame,
    sink: Sink,
) -> Res<bool> {
    let Some(src) = sources.get(level) else { return sink(fr) };
    let d = &data[level];
    let mut matched = false;
    let mut visit = |row: &Row, fr: &mut Frame| -> Res<bool> {
        fr.rows[level] = row.clone();
        if !passes(&src.on, fr)? {
            return Ok(false);
        }
        matched = true;
        Ok(passes(&src.filter, fr)? && join(sources, data, level + 1, fr, sink)?)
    };
    let mut full = true;
    if let Some((col, key)) = &src.probe {
        let n = d.probes.get();
        d.probes.set(n.saturating_add(1));
        // A single lookup is cheaper as a plain scan.
        if n > 0 {
            full = false;
            let index = d.index.get_or_init(|| {
                let mut index = Index::default();
                for (i, r) in d.rows.iter().enumerate() {
                    if !r[*col].is_null() {
                        index.entry(r[*col].clone()).or_default().push(i as u32);
                    }
                }
                index
            });
            for i in index.get(&eval(key, fr)?).into_iter().flatten() {
                if visit(&d.rows[*i as usize], fr)? {
                    return Ok(true);
                }
            }
        }
    }
    if full {
        for row in d.rows.iter() {
            if visit(row, fr)? {
                return Ok(true);
            }
        }
    }
    if src.left && !matched {
        fr.rows[level] = src.null_row.clone();
        return Ok(passes(&src.filter, fr)? && join(sources, data, level + 1, fr, sink)?);
    }
    Ok(false)
}
