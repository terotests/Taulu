//! Window functions over the rows of a query.

use crate::ast::{Agg, Bound, WinFunc};
use crate::catalog::Catalog;
use crate::eval::{eval, Env};
use crate::exec::{directed, total};
use crate::plan::{Expr, Window};
use crate::value::{position, Error, Row, Value};
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::ops::Range;

/// Adds to each row of the query one more source: the values of the windows.
pub fn add_windows(
    windows: &[Window],
    rows: &mut [Vec<Row>],
    outer: Option<&Env>,
    catalog: &Catalog,
) -> Result<(), Error> {
    let mut values = vec![Vec::with_capacity(windows.len()); rows.len()];
    for window in windows {
        for (row, value) in values.iter_mut().zip(compute(window, rows, outer, catalog)?) {
            row.push(value);
        }
    }
    for (row, values) in rows.iter_mut().zip(values) {
        row.push(values.into());
    }
    Ok(())
}

/// The value of one window function for each row.
fn compute(
    window: &Window,
    rows: &[Vec<Row>],
    outer: Option<&Env>,
    catalog: &Catalog,
) -> Result<Vec<Value>, Error> {
    let column = |expr: &Expr| -> Result<Vec<Value>, Error> {
        rows.iter().map(|rows| eval(expr, &Env { rows, outer, catalog })).collect()
    };
    let args = window.args.iter().map(column).collect::<Result<Vec<_>, _>>()?;
    let partition = window.partition.iter().map(column).collect::<Result<Vec<_>, _>>()?;
    let keys = window.order.iter().map(|(e, _)| column(e)).collect::<Result<Vec<_>, _>>()?;

    let by_partition = |a: usize, b: usize| {
        let orders = partition.iter().map(|c| c[a].cmp(&c[b]));
        orders.fold(Ordering::Equal, Ordering::then)
    };
    let by_keys = |a: usize, b: usize| {
        let orders = keys.iter().zip(&window.order).map(|(c, (_, d))| directed(c[a].cmp(&c[b]), *d));
        orders.fold(Ordering::Equal, Ordering::then)
    };
    let mut sorted: Vec<usize> = (0..rows.len()).collect();
    sorted.sort_by(|&a, &b| by_partition(a, b).then_with(|| by_keys(a, b)));

    let mut out = vec![Value::Null; rows.len()];
    let mut start = 0;
    while start < sorted.len() {
        let same = |i: &usize| by_partition(sorted[start], *i).is_eq();
        let length = sorted[start..].iter().take_while(|i| same(i)).count();
        let part = Partition { window, args: &args, rows: &sorted[start..start + length] };
        part.fill(|a, b| by_keys(a, b).is_eq(), &mut out)?;
        start += length;
    }
    Ok(out)
}

/// The rows of a partition in their order.
struct Partition<'a> {
    window: &'a Window,
    /// The arguments, each with its values for all rows.
    args: &'a [Vec<Value>],
    rows: &'a [usize],
}

impl Partition<'_> {
    fn arg(&self, place: usize) -> &Value {
        &self.args[0][self.rows[place]]
    }

    /// Argument `n`, an integer literal.
    fn literal(&self, n: usize, default: i64) -> i64 {
        match self.args.get(n).map(|values| &values[self.rows[0]]) {
            Some(Value::Int(i)) => *i,
            _ => default,
        }
    }

    fn fill(&self, peers: impl Fn(usize, usize) -> bool, out: &mut [Value]) -> Result<(), Error> {
        let count = self.rows.len();
        // For each row where its peers begin and end, and their number.
        let mut first = vec![0; count];
        let mut end = vec![count; count];
        let mut dense = vec![1; count];
        for i in 1..count {
            let same = peers(self.rows[i - 1], self.rows[i]);
            first[i] = if same { first[i - 1] } else { i };
            dense[i] = dense[i - 1] + !same as i64;
        }
        for i in (1..count).rev() {
            end[i - 1] = if first[i] == i { i } else { end[i] };
        }
        let frame = |i: usize| match self.window.frame {
            Some(bounds) => frame_range(bounds, i, count),
            None => 0..end[i],
        };
        let mut set = |i: usize, value: Value| out[self.rows[i]] = value;
        match self.window.func {
            WinFunc::RowNumber => (0..count).for_each(|i| set(i, Value::Int(i as i64 + 1))),
            WinFunc::Rank => (0..count).for_each(|i| set(i, Value::Int(first[i] as i64 + 1))),
            WinFunc::DenseRank => (0..count).for_each(|i| set(i, Value::Int(dense[i]))),
            WinFunc::Ntile => {
                let (count, tiles) = (count as i64, self.literal(0, 1));
                let (size, larger) = (count / tiles, count % tiles);
                for i in 0..count {
                    let in_larger = larger * (size + 1);
                    let tile = if i < in_larger {
                        i / (size + 1)
                    } else {
                        larger + (i - in_larger) / size
                    };
                    set(i as usize, Value::Int(tile + 1));
                }
            }
            WinFunc::Lag | WinFunc::Lead => {
                let n = self.literal(1, 1);
                let offset = if self.window.func == WinFunc::Lag { -n } else { n };
                for i in 0..count {
                    let other = (i as i64).saturating_add(offset);
                    let value = if (0..count as i64).contains(&other) {
                        self.arg(other as usize).clone()
                    } else {
                        self.args.get(2).map_or(Value::Null, |d| d[self.rows[i]].clone())
                    };
                    set(i, value);
                }
            }
            WinFunc::FirstValue | WinFunc::LastValue => {
                for i in 0..count {
                    let frame = frame(i);
                    if !frame.is_empty() {
                        let first = self.window.func == WinFunc::FirstValue;
                        let place = if first { frame.start } else { frame.end - 1 };
                        set(i, self.arg(place).clone());
                    }
                }
            }
            WinFunc::Agg(agg @ (Agg::Min | Agg::Max)) => self.extremes(agg, frame, set),
            WinFunc::Agg(agg) => return self.sums(agg, frame, set),
        }
        Ok(())
    }

    /// COUNT, SUM and AVG from exact running totals; `overflow` when the SUM of a
    /// frame does not fit in an INT.
    fn sums(
        &self,
        agg: Agg,
        frame: impl Fn(usize) -> Range<usize>,
        mut set: impl FnMut(usize, Value),
    ) -> Result<(), Error> {
        let mut totals = vec![(0i64, 0i128)];
        for i in 0..self.rows.len() {
            let (count, sum) = totals[i];
            totals.push(if self.args.is_empty() {
                (count + 1, sum)
            } else {
                match self.arg(i) {
                    Value::Null => (count, sum),
                    Value::Int(n) => (count + 1, sum + *n as i128),
                    Value::Text(_) => (count + 1, sum),
                }
            });
        }
        for i in 0..self.rows.len() {
            let frame = frame(i);
            let (mut count, mut sum) = (0, 0);
            if !frame.is_empty() {
                let (from, to) = (totals[frame.start], totals[frame.end]);
                count = to.0 - from.0;
                sum = to.1 - from.1;
            }
            set(i, match agg {
                Agg::Count => Value::Int(count),
                _ if count == 0 => Value::Null,
                Agg::Avg => Value::Int(total(sum)? / count),
                _ => Value::Int(total(sum)?),
            });
        }
        Ok(())
    }

    /// MIN and MAX. Both ends of the frame only move forward, so the values that
    /// can still be the best wait in a queue, the best first.
    fn extremes(
        &self,
        agg: Agg,
        frame: impl Fn(usize) -> Range<usize>,
        mut set: impl FnMut(usize, Value),
    ) {
        let better = if agg == Agg::Min { Ordering::Less } else { Ordering::Greater };
        let mut queue: VecDeque<usize> = VecDeque::new();
        let mut added = 0;
        for i in 0..self.rows.len() {
            let frame = frame(i);
            while added < frame.end {
                let value = self.arg(added);
                if !value.is_null() {
                    while queue.back().is_some_and(|&b| self.arg(b).cmp(value) != better) {
                        queue.pop_back();
                    }
                    queue.push_back(added);
                }
                added += 1;
            }
            while queue.front().is_some_and(|&f| f < frame.start) {
                queue.pop_front();
            }
            if let (Some(&best), false) = (queue.front(), frame.is_empty()) {
                set(i, self.arg(best).clone());
            }
        }
    }
}

/// The places of the frame of row `i` among `count` rows.
fn frame_range((start, end): (Bound, Bound), i: usize, count: usize) -> Range<usize> {
    let back = |n: i64| i.saturating_sub(position(n));
    let forward = |n: i64| i.saturating_add(position(n)).min(count);
    let start = match start {
        Bound::UnboundedPreceding => 0,
        Bound::Preceding(n) => back(n),
        Bound::CurrentRow => i,
        Bound::Following(n) => forward(n),
        Bound::UnboundedFollowing => count,
    };
    let end = match end {
        Bound::UnboundedPreceding => 0,
        // One behind the last row; nothing when that row is before the first.
        Bound::Preceding(n) => (i + 1).saturating_sub(position(n)),
        Bound::CurrentRow => i + 1,
        Bound::Following(n) => forward(n).saturating_add(1).min(count),
        Bound::UnboundedFollowing => count,
    };
    start..end
}

#[cfg(test)]
#[path = "../tests/window_test.rs"]
mod tests;
