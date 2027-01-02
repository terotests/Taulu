//! Running a query: sources, joins, filter, groups and aggregates, set
//! operations, WITH, order and limit.
use ranger::prelude::*;
use std::rc::Rc;

use crate::ast::{Fun, SetOp};
use crate::catalog::Catalog;
use crate::evaluate::Ctx;
use crate::functions;
use crate::plan::*;
use crate::value;
use crate::value::{KeyTable, Op, Row, Rows, Value};
use crate::window;

/// The rows of a source, and the numbers of those with the same key in `keys`:
/// `first` by key, then `next` by row, -1 at the end.
pub struct JoinTable {
    ready: bool,
    rows: Vec<Row>,
    keys: KeyTable,
    first: Vec<int>,
    next: Vec<int>,
}

pub fn no_join_table() -> JoinTable {
    JoinTable { ready: false, rows: vec![], keys: KeyTable::new(), first: vec![], next: vec![] }
}

// ---- a whole query

/// The result of a query. At most `want` rows are needed when that is not -1.
pub fn run(ctx: &mut Ctx, cat: &Catalog, q: &PQuery, want: int) -> Rc<Rows> {
    let base = ctx.base;
    if q.isolated {
        ctx.base = ctx.stack.len();
    }
    let rows = if q.recursive { recursive(ctx, cat, q) } else { parts(ctx, cat, q, want) };
    ctx.base = base;
    Rc::new(Rows { list: rows })
}

fn parts(ctx: &mut Ctx, cat: &Catalog, q: &PQuery, want: int) -> Vec<Row> {
    let mut need = want;
    if q.limit >= 0 && (want < 0 || q.limit < want) {
        need = q.limit;
    }
    let all = q.parts.len() > 1 || q.order.len() > 0;
    let cap = if all || need < 0 { -1 } else { need + q.offset };
    let mut rows = select(ctx, cat, &q.parts[0].select, cap);
    for i in 1..q.parts.len() {
        let more = select(ctx, cat, &q.parts[i].select, -1);
        rows = combine(q.parts[i].op, rows, more);
    }
    if q.order.len() > 0 {
        rows = sorted(q, rows);
    }
    if need < 0 && q.offset == 0 {
        return rows;
    }
    let mut out: Vec<Row> = Vec::new();
    let mut i = q.offset as usize;
    while i < rows.len() && (need < 0 || (out.len() as int) < need) {
        out.push(Rc::clone(&rows[i]));
        i += 1;
    }
    out
}

fn sorted(q: &PQuery, rows: Vec<Row>) -> Vec<Row> {
    let mut keys: Vec<Row> = Vec::with_capacity(rows.len());
    for r in rows.iter() {
        let mut key: Vec<Value> = Vec::with_capacity(q.order.len());
        for i in q.order.iter() {
            key.push(r.v[*i as usize].clone());
        }
        keys.push(value::row(key));
    }
    let width = q.cols.len();
    let mut out: Vec<Row> = Vec::with_capacity(rows.len());
    for i in value::sort_order(&keys, &q.desc) {
        let r = &rows[i as usize];
        if r.v.len() == width {
            out.push(Rc::clone(r));
        } else {
            // behind the output columns are the sort keys that are not among them
            let mut v: Vec<Value> = Vec::with_capacity(width);
            for c in 0..width {
                v.push(r.v[c].clone());
            }
            out.push(value::row(v));
        }
    }
    out
}

fn distinct(rows: &Vec<Row>) -> KeyTable {
    let mut t = KeyTable::new();
    for r in rows.iter() {
        t.add(r);
    }
    t
}

/// A set operation on two results.
pub fn combine(op: SetOp, a: Vec<Row>, b: Vec<Row>) -> Vec<Row> {
    if op == SetOp::UnionAll {
        let mut rows = a;
        for r in b {
            rows.push(r);
        }
        return rows;
    }
    let mut left = distinct(&a);
    if op == SetOp::Union {
        for r in b.iter() {
            left.add(r);
        }
        return left.keys;
    }
    let right = distinct(&b);
    let mut out: Vec<Row> = Vec::new();
    for r in left.keys.iter() {
        if (right.find(r) >= 0) == (op == SetOp::Intersect) {
            out.push(Rc::clone(r));
        }
    }
    out
}

/// The rows of a recursive query. Without LIMIT they may come in any order:
/// the first rows are new, and the step runs on all new rows at once until it
/// gives none.
fn recursive(ctx: &mut Ctx, cat: &Catalog, q: &PQuery) -> Vec<Row> {
    if q.limit >= 0 {
        let none: Vec<PExpr> = vec![];
        return made(ctx, cat, q, &none, &none, -1);
    }
    let work = q.work as usize;
    let union = q.parts[1].op == SetOp::Union;
    let mut seen = KeyTable::new();
    let mut all: Vec<Row> = Vec::new();
    let mut result = select(ctx, cat, &q.parts[0].select, -1);
    while result.len() > 0 && !ctx.failed() {
        let mut new: Vec<Row> = Vec::new();
        for r in result.iter() {
            if !union || seen.insert(r) {
                new.push(Rc::clone(r));
                all.push(Rc::clone(r));
            }
        }
        if new.len() == 0 {
            break;
        }
        ctx.work[work] = Rc::new(Rows { list: new });
        result = select(ctx, cat, &q.parts[1].select, -1);
    }
    ctx.work[work] = value::no_rows();
    all
}

/// The rows of a recursive query in the order they are made: the rows of the
/// first part, then what the step makes from each new row on its own, in
/// order. With the query's LIMIT the first `offset` made rows are skipped and
/// making stops after `offset + limit`. Of the rows of the name, those that
/// pass `filter` and `more` (conditions of the query that reads it) are kept;
/// making also stops when `want` are kept, if `want` is not -1.
pub fn made(ctx: &mut Ctx, cat: &Catalog, q: &PQuery, filter: &Vec<PExpr>, more: &Vec<PExpr>, want: int) -> Vec<Row> {
    let mut kept: Vec<Row> = Vec::new();
    let end = if q.limit >= 0 { q.offset + q.limit } else { -1 };
    if end == 0 || want == 0 {
        return kept;
    }
    let outer = ctx.base;
    let inner = ctx.stack.len();
    let work = q.work as usize;
    let union = q.parts[1].op == SetOp::Union;
    let mut seen = KeyTable::new();
    let mut all: Vec<Row> = Vec::new();
    let mut next: usize = 0;
    let mut enough = false;
    ctx.base = inner;
    let mut result = select(ctx, cat, &q.parts[0].select, -1);
    loop {
        for r in result.iter() {
            if enough || (union && !seen.insert(r)) {
                continue;
            }
            all.push(Rc::clone(r));
            if all.len() as int > q.offset {
                ctx.base = outer;
                if ctx.passes(cat, filter, r) && ctx.passes(cat, more, r) {
                    kept.push(Rc::clone(r));
                }
                ctx.base = inner;
            }
            enough = (end >= 0 && all.len() as int >= end) || (want >= 0 && kept.len() as int >= want);
        }
        if enough || ctx.failed() || next >= all.len() {
            break;
        }
        ctx.work[work] = Rc::new(Rows { list: vec![Rc::clone(&all[next])] });
        next += 1;
        result = select(ctx, cat, &q.parts[1].select, -1);
    }
    ctx.work[work] = value::no_rows();
    ctx.base = outer;
    kept
}

// ---- one SELECT

fn select(ctx: &mut Ctx, cat: &Catalog, s: &PSelect, cap: int) -> Vec<Row> {
    let simple = !s.grouped && !s.distinct && s.windows.len() == 0;
    let mut rows = joined(ctx, cat, s, if simple { cap } else { -1 });
    if s.grouped {
        rows = grouped(ctx, cat, s, &rows);
        if s.having.len() > 0 {
            let mut kept: Vec<Row> = Vec::new();
            for r in rows {
                if ctx.passes(cat, &s.having, &r) {
                    kept.push(r);
                }
            }
            rows = kept;
        }
    }
    if s.windows.len() > 0 {
        rows = window::extend(ctx, cat, &s.windows, &rows);
    }
    let mut out: Vec<Row> = Vec::with_capacity(rows.len());
    for r in rows.iter() {
        out.push(ctx.eval_row(cat, &s.items, r));
    }
    if s.distinct {
        return distinct(&out).keys;
    }
    out
}

// ---- sources and joins

/// The joined rows that pass WHERE.
fn joined(ctx: &mut Ctx, cat: &Catalog, s: &PSelect, cap: int) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let n = s.sequence.len();
    if n == 0 {
        let empty = value::row(vec![]);
        if ctx.passes(cat, &s.filter, &empty) {
            rows.push(empty);
        }
        return rows;
    }
    let mut nulls: Vec<Value> = Vec::new();
    for _ in 0..s.width {
        nulls.push(Value::Null);
    }
    rows.push(value::row(nulls));
    for i in 0..n {
        if ctx.failed() {
            break;
        }
        let last = i + 1 == n;
        rows = join(ctx, cat, s, &s.sources[s.sequence[i] as usize], &rows, last, if last { cap } else { -1 });
    }
    rows
}

/// `left` with the columns of the source filled in.
fn filled(src: &PSource, left: &Row, own: &Row) -> Row {
    let width = left.v.len();
    let at = src.at as usize;
    let end = at + own.v.len();
    if at == 0 && end == width {
        return Rc::clone(own);
    }
    let mut v: Vec<Value> = Vec::with_capacity(width);
    for i in 0..at {
        v.push(left.v[i].clone());
    }
    for x in own.v.iter() {
        v.push(x.clone());
    }
    for i in end..width {
        v.push(left.v[i].clone());
    }
    value::row(v)
}

/// Joins a source to the rows so far. `last`: WHERE can be judged completely.
fn join(ctx: &mut Ctx, cat: &Catalog, s: &PSelect, src: &PSource, left: &Vec<Row>, last: bool, cap: int) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    let by_key = src.key >= 0;
    let hashed = !by_key && src.pairs.len() > 0;
    if left.len() == 0 {
        return out;
    }
    if !by_key && !hashed && !src.left && left.len() == 1 && s.sequence.len() == 1 {
        return scan(ctx, cat, src, &s.filter, cap);
    }
    let table = if by_key { Rc::new(no_join_table()) } else { join_table(ctx, cat, src) };
    for l in left.iter() {
        let mut matched = false;
        let mut r: int = 0;
        let mut found: Vec<int> = vec![];
        let mut at: usize = 0;
        if by_key {
            found = find_by_key(ctx, cat, src, l);
            r = if found.len() > 0 { found[0] } else { -1 };
        } else if hashed {
            let mut key: Vec<Value> = Vec::with_capacity(src.pairs.len());
            for p in src.pairs.iter() {
                let v = ctx.eval(cat, &p.left, l);
                key.push(v);
            }
            let e = table.keys.find(&value::row(key));
            r = if e >= 0 { table.first[e as usize] } else { -1 };
        } else if table.rows.len() == 0 {
            r = -1;
        }
        while r >= 0 {
            let i = r as usize;
            let row = if by_key { filled(src, l, &cat.tables[src.number as usize].rows[i]) } else { filled(src, l, &table.rows[i]) };
            if by_key {
                at += 1;
            }
            r = if by_key && at < found.len() {
                found[at]
            } else if by_key {
                -1
            } else if hashed {
                table.next[i]
            } else if i + 1 < table.rows.len() {
                r + 1
            } else {
                -1
            };
            if ctx.passes(cat, &src.on, &row) {
                matched = true;
                if accepted(ctx, cat, s, src, &row, last) {
                    out.push(row);
                    if cap >= 0 && out.len() as int >= cap {
                        return out;
                    }
                }
            }
        }
        if src.left && !matched && accepted(ctx, cat, s, src, l, last) {
            out.push(Rc::clone(l));
        }
        if ctx.failed() {
            return out;
        }
    }
    out
}

fn accepted(ctx: &mut Ctx, cat: &Catalog, s: &PSelect, src: &PSource, row: &Row, last: bool) -> bool {
    ctx.passes(cat, &src.after, row) && (!last || ctx.passes(cat, &s.filter, row))
}

/// The slots of the rows that the key index of the source finds for `left`
/// and that fit all pairs and the filter of the source. Only those rows are read.
fn find_by_key(ctx: &mut Ctx, cat: &Catalog, src: &PSource, left: &Row) -> Vec<int> {
    let t = &cat.tables[src.number as usize];
    let mut vals: Vec<Value> = Vec::with_capacity(src.key_pairs.len());
    for p in src.key_pairs.iter() {
        let v = ctx.eval(cat, &src.pairs[*p as usize].left, left);
        vals.push(v);
    }
    let mut out: Vec<int> = Vec::new();
    for slot in t.lookup(src.key, &vals, -1) {
        ctx.read += 1;
        let row = Rc::clone(&t.rows[slot as usize]);
        let mut fits = true;
        if src.pairs.len() > src.key_pairs.len() {
            for p in src.pairs.iter() {
                let a = ctx.eval(cat, &p.left, left);
                let b = ctx.eval(cat, &p.right, &row);
                if !value::is_true(&functions::comparison(Op::Eq, &a, &b)) {
                    fits = false;
                }
            }
        }
        if fits && ctx.passes(cat, &src.filter, &row) {
            out.push(slot);
        }
    }
    out
}

/// The rows of a source that pass its filter and `more`, at most `cap` if not -1.
fn scan(ctx: &mut Ctx, cat: &Catalog, src: &PSource, more: &Vec<PExpr>, cap: int) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    let table = src.kind == SourceKind::Table;
    let rows = if let Some(q) = &src.query {
        if q.recursive && cap >= 0 {
            // LIMIT of the query that reads a recursive name alone stops it
            return made(ctx, cat, q, &src.filter, more, cap);
        }
        ctx.rows_of(cat, q, -1)
    } else if table {
        value::no_rows()
    } else {
        Rc::clone(&ctx.work[src.number as usize])
    };
    let n = if table { cat.tables[src.number as usize].rows.len() } else { rows.list.len() };
    let mut i: usize = 0;
    while i < n && (cap < 0 || (out.len() as int) < cap) && !ctx.failed() {
        if table {
            let t = &cat.tables[src.number as usize];
            if t.alive[i] {
                ctx.read += 1;
            }
            if t.alive[i] && ctx.passes(cat, &src.filter, &t.rows[i]) && ctx.passes(cat, more, &t.rows[i]) {
                out.push(Rc::clone(&t.rows[i]));
            }
        } else if ctx.passes(cat, &src.filter, &rows.list[i]) && ctx.passes(cat, more, &rows.list[i]) {
            out.push(Rc::clone(&rows.list[i]));
        }
        i += 1;
    }
    out
}

/// The rows of a source, hashed when it has pairs; once per statement if it is fixed.
fn join_table(ctx: &mut Ctx, cat: &Catalog, src: &PSource) -> Rc<JoinTable> {
    let id = src.id as usize;
    if src.fixed && ctx.joins[id].ready {
        return Rc::clone(&ctx.joins[id]);
    }
    let none: Vec<PExpr> = vec![];
    let mut t = no_join_table();
    t.ready = true;
    t.rows = scan(ctx, cat, src, &none, -1);
    if src.pairs.len() > 0 {
        let mut ends: Vec<int> = Vec::new();
        for i in 0..t.rows.len() {
            t.next.push(-1);
            let mut key: Vec<Value> = Vec::with_capacity(src.pairs.len());
            for p in src.pairs.iter() {
                let v = ctx.eval(cat, &p.right, &t.rows[i]);
                key.push(v);
            }
            let row = value::row(key);
            // NULL equals nothing
            if !value::has_null(&row) {
                let e = t.keys.add(&row) as usize;
                if e == t.first.len() {
                    t.first.push(i as int);
                    ends.push(i as int);
                } else {
                    t.next[ends[e] as usize] = i as int;
                    ends[e] = i as int;
                }
            }
        }
    }
    let shared = Rc::new(t);
    if src.fixed {
        ctx.joins[id] = Rc::clone(&shared);
    }
    shared
}

/// The slots of the rows an UPDATE or DELETE is about.
pub fn matching_slots(ctx: &mut Ctx, cat: &Catalog, s: &PSelect) -> Vec<int> {
    let src = &s.sources[0];
    let t = &cat.tables[src.number as usize];
    let mut out: Vec<int> = Vec::new();
    if src.key >= 0 {
        for slot in find_by_key(ctx, cat, src, &value::row(vec![])) {
            if ctx.passes(cat, &s.filter, &t.rows[slot as usize]) {
                out.push(slot);
            }
        }
        return out;
    }
    for i in 0..t.rows.len() {
        if t.alive[i] {
            ctx.read += 1;
        }
        if t.alive[i] && ctx.passes(cat, &src.filter, &t.rows[i]) && ctx.passes(cat, &s.filter, &t.rows[i]) {
            out.push(i as int);
        }
    }
    out
}

// ---- groups

/// What an aggregate has seen: the number of values, their sum, and the
/// smallest or largest.
pub struct Acc {
    pub count: int,
    pub sum: long,
    pub best: Value,
}

pub fn new_acc() -> Acc {
    Acc { count: 0, sum: 0, best: Value::Null }
}

/// Is `v` a better MIN or MAX than `best`?
pub fn better(fun: Fun, v: &Value, best: &Value) -> bool {
    if fun == Fun::Min {
        value::compare(v, best) < 0
    } else {
        value::compare(v, best) > 0
    }
}

/// `total` with `n` added (`Op::Add`) or taken away (`Op::Sub`), or `overflow`.
pub fn total(op: Op, total: long, n: &Value) -> Result<long, string> {
    let r = functions::arithmetic(op, &Value::Int(total), n)?;
    match r {
        Value::Int(t) => Ok(t),
        _ => Ok(total),
    }
}

/// Adds a value that is not NULL; `overflow` when the sum leaves the range.
pub fn accumulate(acc: &mut Acc, fun: Fun, v: &Value) -> Result<bool, string> {
    acc.count += 1;
    if fun == Fun::Min || fun == Fun::Max {
        if acc.count == 1 || better(fun, v, &acc.best) {
            acc.best = v.clone();
        }
    } else if fun != Fun::Count {
        acc.sum = total(Op::Add, acc.sum, v)?;
    }
    Ok(true)
}

pub fn finish(acc: &Acc, fun: Fun) -> Value {
    if fun == Fun::Count {
        Value::Int(acc.count)
    } else if acc.count == 0 {
        Value::Null
    } else if fun == Fun::Sum {
        Value::Int(acc.sum)
    } else if fun == Fun::Avg {
        Value::Int(acc.sum / acc.count)
    } else {
        acc.best.clone()
    }
}

/// One row per group: the grouped columns, then the aggregates.
fn grouped(ctx: &mut Ctx, cat: &Catalog, s: &PSelect, rows: &Vec<Row>) -> Vec<Row> {
    let mut groups = KeyTable::new();
    let mut accs: Vec<Acc> = Vec::new();
    let mut seen: Vec<KeyTable> = Vec::new();
    for _ in 0..s.aggs.len() {
        seen.push(KeyTable::new());
    }
    if s.one_group {
        groups.add(&value::row(vec![]));
        for _ in 0..s.aggs.len() {
            accs.push(new_acc());
        }
    }
    for r in rows.iter() {
        let mut key: Vec<Value> = Vec::with_capacity(s.keys.len());
        for k in s.keys.iter() {
            key.push(r.v[*k as usize].clone());
        }
        let before = groups.len();
        let g = groups.add(&value::row(key));
        if groups.len() > before {
            for _ in 0..s.aggs.len() {
                accs.push(new_acc());
            }
        }
        for a in 0..s.aggs.len() {
            let agg = &s.aggs[a];
            let v = if agg.args.len() == 0 { Value::Int(1) } else { ctx.eval(cat, &agg.args[0], r) };
            if value::is_null(&v) || (agg.distinct && !seen[a].insert(&value::row(vec![Value::Int(g), v.clone()]))) {
                continue;
            }
            if let Err(kind) = accumulate(&mut accs[g as usize * s.aggs.len() + a], agg.fun, &v) {
                ctx.fail(&kind);
            }
        }
    }
    let mut out: Vec<Row> = Vec::with_capacity(groups.len());
    for g in 0..groups.len() {
        let mut v: Vec<Value> = Vec::with_capacity(s.keys.len() + s.aggs.len());
        for k in groups.keys[g].v.iter() {
            v.push(k.clone());
        }
        for a in 0..s.aggs.len() {
            v.push(finish(&accs[g * s.aggs.len() + a], s.aggs[a].fun));
        }
        out.push(value::row(v));
    }
    out
}
