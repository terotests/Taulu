//! Evaluation of bound expressions and queries.

use crate::ast::{AggFn, BinOp, Func, SetOp, WindowFn};
use crate::bind::{Agg, Index, Input, NewRows, Query, Select, Source, Window, E};
use crate::value::{Error, Map, Res, Row, Set, Value};
use std::cell::{Cell, OnceCell};
use std::cmp::Ordering;
use std::collections::hash_map::Entry;
use std::collections::VecDeque;
use std::rc::Rc;

/// The current rows of one query level.
pub struct Frame<'a> {
    pub parent: Option<&'a Frame<'a>>,
    pub rows: Vec<Row>,
    aggs: Vec<Value>,
    windows: Vec<Value>,
}

impl<'a> Frame<'a> {
    pub fn new(parent: Option<&'a Frame<'a>>, rows: Vec<Row>) -> Self {
        Frame { parent, rows, aggs: Vec::new(), windows: Vec::new() }
    }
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
        E::Window(i) => fr.windows[*i].clone(),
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

/// Compares by columns, each with whether it is descending.
fn compare_by(order: &[(usize, bool)], a: &[Value], b: &[Value]) -> Ordering {
    for (i, desc) in order {
        let o = a[*i].cmp(&b[*i]);
        if o != Ordering::Equal {
            return if *desc { o.reverse() } else { o };
        }
    }
    Ordering::Equal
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
        rows.sort_by(|a, b| compare_by(&q.order, a, b));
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
    // With window functions, all rows are collected before any is put out.
    let mut frames = Vec::new();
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
            let fr = Frame { aggs, ..Frame::new(parent, rows) };
            if let Some(h) = &s.having {
                if eval(h, &fr)?.truth() != Some(true) {
                    continue;
                }
            }
            if s.windows.is_empty() {
                out.push(output(s, &fr)?);
            } else {
                frames.push(fr);
            }
        }
    } else {
        scan(s, parent, &mut |fr| {
            if s.windows.is_empty() {
                out.push(output(s, fr)?);
            } else {
                frames.push(Frame::new(parent, fr.rows.clone()));
            }
            Ok(false)
        })?;
    }
    for w in &s.windows {
        let values = run_window(w, &frames)?;
        for (fr, v) in frames.iter_mut().zip(values) {
            fr.windows.push(v);
        }
    }
    for fr in &frames {
        out.push(output(s, fr)?);
    }
    if s.distinct {
        dedup(&mut out);
    }
    Ok(out)
}

/// The value of a window function for each row.
fn run_window(w: &Window, frames: &[Frame]) -> Res<Vec<Value>> {
    let eval_all = |fr| w.keys.iter().map(|e| eval(e, fr)).collect::<Res<Vec<_>>>();
    let keys = frames.iter().map(eval_all).collect::<Res<Vec<_>>>()?;
    let mut sorted: Vec<usize> = (0..frames.len()).collect();
    sorted.sort_by(|a, b| compare_by(&w.order, &keys[*a], &keys[*b]));
    let mut out = vec![Value::Null; frames.len()];
    for part in sorted.chunk_by(|a, b| keys[*a][..w.partition] == keys[*b][..w.partition]) {
        let args = match &w.arg {
            Some(e) => part.iter().map(|r| eval(e, &frames[*r])).collect::<Res<Vec<_>>>()?,
            None => Vec::new(),
        };
        let mut aggregate = match w.f {
            WindowFn::Agg(f) => Some(FrameAgg::new(f, &args)),
            _ => None,
        };
        let mut pos = 0;
        let peers = part.chunk_by(|a, b| keys[*a][w.partition..] == keys[*b][w.partition..]);
        for (group, peers) in peers.enumerate() {
            let (first_peer, end_peer) = (pos, pos + peers.len());
            for row in peers {
                let bound = |offset: i64, past: i64| {
                    let i = (pos as i64).saturating_add(offset).saturating_add(past);
                    i.clamp(0, part.len() as i64) as usize
                };
                let (start, end) = match w.frame {
                    Some((first, last)) => (bound(first, 0), bound(last, 1)),
                    None => (0, end_peer),
                };
                let in_frame = args.get(start..end).unwrap_or(&[]);
                out[*row] = match w.f {
                    WindowFn::RowNumber => Value::Int(pos as i64 + 1),
                    WindowFn::Rank => Value::Int(first_peer as i64 + 1),
                    WindowFn::DenseRank => Value::Int(group as i64 + 1),
                    WindowFn::Ntile(k) => Value::Int(ntile(pos as i64, part.len() as i64, k)),
                    WindowFn::Shift(n) => {
                        let other = usize::try_from((pos as i64).saturating_add(n)).ok();
                        match (other.and_then(|i| args.get(i)), &w.default) {
                            (Some(v), _) => v.clone(),
                            (None, Some(d)) => eval(d, &frames[*row])?,
                            (None, None) => Value::Null,
                        }
                    }
                    WindowFn::FirstValue => in_frame.first().cloned().unwrap_or(Value::Null),
                    WindowFn::LastValue => in_frame.last().cloned().unwrap_or(Value::Null),
                    WindowFn::Agg(_) => {
                        aggregate.as_mut().map_or(Value::Null, |a| a.over(start, end.max(start)))
                    }
                };
                pos += 1;
            }
        }
    }
    Ok(out)
}

/// The group, from 1, of the row at `pos` when `n` rows are cut into `k`.
fn ntile(pos: i64, n: i64, k: i64) -> i64 {
    let (size, larger) = (n / k, n % k);
    let in_larger = larger * (size + 1);
    1 + if pos < in_larger { pos / (size + 1) } else { larger + (pos - in_larger) / size }
}

/// An aggregate over frames whose start and end never move back.
struct FrameAgg<'v> {
    f: AggFn,
    values: &'v [Value],
    /// Count and sum of the values before each position.
    totals: Vec<(i64, i64)>,
    /// For MIN and MAX: where the values are that are better than all later ones.
    best: VecDeque<usize>,
    /// How many values have gone through `best`.
    taken: usize,
}

impl<'v> FrameAgg<'v> {
    fn new(f: AggFn, values: &'v [Value]) -> Self {
        let mut totals = vec![(0, 0)];
        let (mut count, mut sum) = (0, 0i64);
        for v in values {
            count += !v.is_null() as i64;
            if let Value::Int(i) = v {
                sum = sum.wrapping_add(*i);
            }
            totals.push((count, sum));
        }
        FrameAgg { f, values, totals, best: VecDeque::new(), taken: 0 }
    }

    fn over(&mut self, start: usize, end: usize) -> Value {
        if matches!(self.f, AggFn::Min | AggFn::Max) {
            for i in self.taken..end {
                let v = &self.values[i];
                if v.is_null() {
                    continue;
                }
                while self.best.back().is_some_and(|b| !better(self.f, &self.values[*b], v)) {
                    self.best.pop_back();
                }
                self.best.push_back(i);
            }
            self.taken = end;
            while self.best.front().is_some_and(|b| *b < start) {
                self.best.pop_front();
            }
        }
        let ((c0, s0), (c1, s1)) = (self.totals[start], self.totals[end]);
        let best = self.best.front().map(|b| self.values[*b].clone());
        AggState { count: c1 - c0, sum: s1.wrapping_sub(s0), best, ..AggState::default() }
            .finish(self.f)
    }
}

/// Whether MIN or MAX prefers `a` to `b`.
fn better(f: AggFn, a: &Value, b: &Value) -> bool {
    if f == AggFn::Min { a < b } else { a > b }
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
                if self.best.as_ref().is_none_or(|b| better(agg.f, &v, b)) {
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
    let mut fr = Frame::new(parent, Vec::new());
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
