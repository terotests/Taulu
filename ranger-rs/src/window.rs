//! Window functions over the rows of a query.
use ranger::prelude::*;

use crate::ast::Fun;
use crate::catalog::Catalog;
use crate::evaluate::Ctx;
use crate::exec::{accumulate, better, finish, new_acc, total};
use crate::plan::PWindow;
use crate::value;
use crate::value::{KeyTable, Op, Row, Value};

/// The rows with the values of the window functions behind them, the first
/// function last.
pub fn extend(ctx: &mut Ctx, cat: &Catalog, windows: &Vec<PWindow>, rows: &Vec<Row>) -> Vec<Row> {
    let mut results: Vec<Row> = Vec::new();
    for w in windows.iter() {
        results.push(value::row(compute(ctx, cat, w, rows)));
    }
    let mut out: Vec<Row> = Vec::with_capacity(rows.len());
    for i in 0..rows.len() {
        let mut v: Vec<Value> = Vec::with_capacity(rows[i].v.len() + windows.len());
        for x in rows[i].v.iter() {
            v.push(x.clone());
        }
        let mut k = windows.len();
        while k > 0 {
            k -= 1;
            v.push(results[k].v[i].clone());
        }
        out.push(value::row(v));
    }
    out
}

/// The value of one window function for each row.
pub fn compute(ctx: &mut Ctx, cat: &Catalog, w: &PWindow, rows: &Vec<Row>) -> Vec<Value> {
    // one sort by partition and order puts the partitions behind each other
    let mut parts = KeyTable::new();
    let mut keys: Vec<Row> = Vec::with_capacity(rows.len());
    for r in rows.iter() {
        let part = ctx.eval_row(cat, &w.partition, r);
        let mut key: Vec<Value> = vec![Value::Int(parts.add(&part))];
        for e in w.order.iter() {
            let v = ctx.eval(cat, e, r);
            key.push(v);
        }
        keys.push(value::row(key));
    }
    let mut desc: Vec<bool> = vec![false];
    for d in w.desc.iter() {
        desc.push(*d);
    }
    let order = value::sort_order(&keys, &desc);
    let mut values: Vec<Value> = Vec::new();
    for _ in 0..rows.len() {
        values.push(Value::Null);
    }
    let part_only: Vec<bool> = vec![false];
    let mut from: usize = 0;
    while from < order.len() {
        let mut to = from + 1;
        while to < order.len() && value::compare_keys(&keys[order[from] as usize], &keys[order[to] as usize], &part_only) == 0 {
            to += 1;
        }
        let mut own: Vec<int> = Vec::new();
        for i in from..to {
            own.push(order[i]);
        }
        let ends = peer_ends(&own, &keys, &desc);
        let result = partition(ctx, cat, w, rows, &own, &ends);
        for i in 0..own.len() {
            values[own[i] as usize] = result[i].clone();
        }
        from = to;
    }
    values
}

/// For each place in the sorted partition, the place after its last peer.
fn peer_ends(own: &Vec<int>, keys: &Vec<Row>, desc: &Vec<bool>) -> Vec<int> {
    let n = own.len();
    let mut ends: Vec<int> = vec![n as int; n];
    let mut i = n;
    while i > 1 {
        i -= 1;
        let same = value::compare_keys(&keys[own[i - 1] as usize], &keys[own[i] as usize], desc) == 0;
        ends[i - 1] = if same { ends[i] } else { i as int };
    }
    ends
}

/// The values for a partition; `own` has its rows in order.
fn partition(ctx: &mut Ctx, cat: &Catalog, w: &PWindow, rows: &Vec<Row>, own: &Vec<int>, ends: &Vec<int>) -> Vec<Value> {
    match w.fun {
        Fun::RowNumber | Fun::Rank | Fun::DenseRank | Fun::Ntile => ranking(w, ends),
        Fun::Lag | Fun::Lead => offset(ctx, cat, w, rows, own),
        _ => framed(ctx, cat, w, rows, own, ends),
    }
}

fn ranking(w: &PWindow, ends: &Vec<int>) -> Vec<Value> {
    let n = ends.len() as int;
    let mut out: Vec<Value> = Vec::new();
    let mut rank: int = 1;
    let mut dense: int = 1;
    // the first `larger` of the NTILE groups have one row more
    let size = n / w.n;
    let larger = n % w.n;
    for i in 0..ends.len() {
        let at = i as int;
        if i > 0 && ends[i - 1] == at {
            rank = at + 1;
            dense += 1;
        }
        out.push(Value::Int(match w.fun {
            Fun::RowNumber => at + 1,
            Fun::Rank => rank,
            Fun::DenseRank => dense,
            _ => {
                if at < larger * (size + 1) {
                    at / (size + 1) + 1
                } else {
                    (at - larger) / size + 1
                }
            }
        }));
    }
    out
}

/// LAG and LEAD.
fn offset(ctx: &mut Ctx, cat: &Catalog, w: &PWindow, rows: &Vec<Row>, own: &Vec<int>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for i in 0..own.len() {
        let at = if w.fun == Fun::Lag { i as int - w.n } else { i as int + w.n };
        let v = if at >= 0 && at < own.len() as int {
            ctx.eval(cat, &w.args[0], &rows[own[at as usize] as usize])
        } else if w.args.len() > 1 {
            ctx.eval(cat, &w.args[1], &rows[own[i] as usize])
        } else {
            Value::Null
        };
        out.push(v);
    }
    out
}

fn clamp(x: int, n: int) -> int {
    if x < 0 {
        0
    } else if x > n {
        n
    } else {
        x
    }
}

/// Aggregates, FIRST_VALUE and LAST_VALUE over a frame. Both ends of the frame
/// only move forward, so every row enters and leaves it once. `best` has the
/// places that can still become the MIN or MAX, the current one at `head`.
fn framed(ctx: &mut Ctx, cat: &Catalog, w: &PWindow, rows: &Vec<Row>, own: &Vec<int>, ends: &Vec<int>) -> Vec<Value> {
    let n = own.len() as int;
    let mut values: Vec<Value> = Vec::with_capacity(own.len());
    for r in own.iter() {
        let v = if w.args.len() == 0 { Value::Int(1) } else { ctx.eval(cat, &w.args[0], &rows[*r as usize]) };
        values.push(v);
    }
    let extreme = w.fun == Fun::Min || w.fun == Fun::Max;
    let mut out: Vec<Value> = Vec::with_capacity(own.len());
    let mut acc = new_acc();
    let mut best: Vec<int> = Vec::new();
    let mut head: usize = 0;
    let mut lo: int = 0;
    let mut hi: int = 0;
    for i in 0..n {
        let start = if w.start.side < 0 {
            0
        } else if w.start.side > 0 {
            n
        } else {
            clamp(i + w.start.offset, n)
        };
        let end = if w.end.side > 0 {
            n
        } else if w.end.side < 0 {
            0
        } else if w.peers {
            ends[i as usize]
        } else {
            clamp(i + w.end.offset + 1, n)
        };
        if w.fun == Fun::FirstValue || w.fun == Fun::LastValue {
            out.push(if start >= end {
                Value::Null
            } else if w.fun == Fun::FirstValue {
                values[start as usize].clone()
            } else {
                values[end as usize - 1].clone()
            });
            continue;
        }
        // what leaves the frame goes first, so the sum is always of a part of it
        while lo < start && lo < hi {
            if !value::is_null(&values[lo as usize]) {
                acc.count -= 1;
                if !extreme {
                    match total(Op::Sub, acc.sum, &values[lo as usize]) {
                        Ok(t) => acc.sum = t,
                        Err(kind) => ctx.fail(&kind),
                    }
                }
            }
            lo += 1;
        }
        // rows before the start that were never added
        if lo < start {
            lo = start;
        }
        if hi < lo {
            hi = lo;
        }
        while hi < end {
            let v = &values[hi as usize];
            if !value::is_null(v) {
                if extreme {
                    acc.count += 1;
                    while best.len() > head && !better(w.fun, &values[best[best.len() - 1] as usize], v) {
                        best.pop();
                    }
                    best.push(hi);
                } else if let Err(kind) = accumulate(&mut acc, w.fun, v) {
                    ctx.fail(&kind);
                }
            }
            hi += 1;
        }
        while head < best.len() && best[head] < lo {
            head += 1;
        }
        if extreme {
            out.push(if head < best.len() { values[best[head] as usize].clone() } else { Value::Null });
        } else {
            out.push(finish(&acc, w.fun));
        }
    }
    out
}
