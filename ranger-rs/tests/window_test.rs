use ranger::prelude::*;

use crate::ast::Statement;
use crate::binder::Binder;
use crate::catalog::{Catalog, Column};
use crate::evaluate::Ctx;
use crate::parser::Parser;
use crate::value::{row, show, Row, Ty, Value};
use crate::window::*;

fn number(n: int) -> Value {
    if n < 0 {
        Value::Null
    } else {
        Value::Int(n)
    }
}

/// Rows of w (g, k, x), given as one number each: -1 is NULL.
fn sample() -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    // group 1: k = 1 2 2 3, x = 10 30 20 NULL; group 2: k = 5, x = 7; no group: k = 1, x = 1
    let data = vec![1, 2, 30, 1, 1, 10, 2, 5, 7, 1, 2, 20, -1, 1, 1, 1, 3, -1];
    let mut i: usize = 0;
    while i < data.len() {
        rows.push(row(vec![number(data[i]), number(data[i + 1]), number(data[i + 2])]));
        i += 3;
    }
    rows
}

fn values_of(function: &str, rows: &Vec<Row>) -> Vec<Value> {
    let mut cols: Vec<Column> = Vec::new();
    for name in "g k x".split(' ') {
        cols.push(Column { name: name.to_string(), ty: Ty::Int, not_null: false, unique: false, default: Value::Null });
    }
    let mut cat = Catalog::new();
    cat.create_table("w", cols);
    let mut b = Binder::new();
    let plan = match Parser::new(&format!("SELECT {} FROM w;", function)).statement() {
        Ok(Statement::Select(q)) => b.query(&cat, &q),
        _ => Err("syntax".to_string()),
    };
    match plan {
        Ok(q) => compute(&mut Ctx::new(b.queries, b.sources, b.works), &cat, &q.parts[0].select.windows[0], rows),
        Err(e) => panic!("{}", e),
    }
}

/// The value of a window function for each row of `sample`, in this order:
/// group 1 by k and x (x = 10, 20, 30, NULL), group 2, the row without a group.
fn win(function: &str) -> string {
    let v = values_of(function, &sample());
    let mut out: Vec<string> = Vec::new();
    for i in vec![1, 3, 0, 5, 2, 4] {
        out.push(show(&v[i as usize]));
    }
    out.join(" ")
}

// ---- ranking

#[test]
fn row_number_counts_the_rows_of_the_partition() {
    assert_eq!(win("ROW_NUMBER() OVER (PARTITION BY g ORDER BY k, x)"), "1 2 3 4 1 1");
}

#[test]
fn rank_has_gaps_after_peers() {
    assert_eq!(win("RANK() OVER (PARTITION BY g ORDER BY k)"), "1 2 2 4 1 1");
}

#[test]
fn dense_rank_has_no_gaps() {
    assert_eq!(win("DENSE_RANK() OVER (PARTITION BY g ORDER BY k)"), "1 2 2 3 1 1");
}

#[test]
fn without_order_all_rows_are_peers() {
    assert_eq!((win("RANK() OVER ()"), win("DENSE_RANK() OVER (PARTITION BY g)")), ("1 1 1 1 1 1".to_string(), "1 1 1 1 1 1".to_string()));
}

#[test]
fn a_constant_order_makes_all_rows_peers() {
    assert_eq!(win("RANK() OVER (ORDER BY 1)"), "1 1 1 1 1 1");
}

#[test]
fn order_by_may_go_down() {
    assert_eq!(win("RANK() OVER (PARTITION BY g ORDER BY k DESC)"), "4 2 2 1 1 1");
}

#[test]
fn null_sorts_below_everything_in_a_window() {
    assert_eq!(win("ROW_NUMBER() OVER (ORDER BY x)"), "4 5 6 1 3 2");
}

#[test]
fn ntile_gives_the_larger_groups_first() {
    assert_eq!(win("NTILE(4) OVER (ORDER BY g DESC, k, x)"), "1 2 2 3 1 4");
}

#[test]
fn ntile_with_few_rows_gives_each_row_its_own_group() {
    assert_eq!(win("NTILE(9) OVER (PARTITION BY g ORDER BY k, x)"), "1 2 3 4 1 1");
}

// ---- LAG and LEAD

#[test]
fn lag_gives_the_row_before() {
    assert_eq!(win("LAG(x) OVER (PARTITION BY g ORDER BY k, x)"), "NULL 10 20 30 NULL NULL");
}

#[test]
fn lead_gives_the_row_after() {
    assert_eq!(win("LEAD(x) OVER (PARTITION BY g ORDER BY k, x)"), "20 30 NULL NULL NULL NULL");
}

#[test]
fn lag_and_lead_take_a_distance() {
    assert_eq!((win("LAG(x, 2) OVER (PARTITION BY g ORDER BY k, x)"), win("LEAD(x, 2) OVER (PARTITION BY g ORDER BY k, x)")), ("NULL NULL 10 20 NULL NULL".to_string(), "30 NULL NULL NULL NULL NULL".to_string()));
}

#[test]
fn a_distance_of_zero_is_the_row_itself() {
    assert_eq!(win("LAG(x, 0) OVER (ORDER BY k)"), "10 20 30 NULL 7 1");
}

#[test]
fn the_default_is_computed_for_the_current_row() {
    assert_eq!(win("LAG(x, 1, k + 100) OVER (PARTITION BY g ORDER BY k, x)"), "101 10 20 30 105 101");
}

#[test]
fn a_null_in_the_other_row_does_not_give_the_default() {
    assert_eq!(win("LEAD(x, 1, 0) OVER (PARTITION BY g ORDER BY k, x)"), "20 30 NULL 0 0 0");
}

// ---- the frame when none is given

#[test]
fn with_order_the_frame_ends_at_the_last_peer() {
    assert_eq!(win("SUM(x) OVER (PARTITION BY g ORDER BY k)"), "10 60 60 60 7 1");
}

#[test]
fn without_order_the_frame_is_the_partition() {
    assert_eq!(win("SUM(x) OVER (PARTITION BY g)"), "60 60 60 60 7 1");
}

#[test]
fn nulls_make_one_partition() {
    let rows = vec![row(vec![Value::Null, Value::Int(1), Value::Int(3)]), row(vec![Value::Null, Value::Int(2), Value::Int(4)])];
    assert_eq!(show(&values_of("SUM(x) OVER (PARTITION BY g)", &rows)[0]), "7");
}

#[test]
fn a_partition_may_have_several_keys() {
    assert_eq!(win("COUNT(*) OVER (PARTITION BY g, k)"), "1 2 2 1 1 1");
}

// ---- functions of the frame

#[test]
fn count_star_counts_rows_and_count_counts_values() {
    assert_eq!((win("COUNT(*) OVER (PARTITION BY g)"), win("COUNT(x) OVER (PARTITION BY g)")), ("4 4 4 4 1 1".to_string(), "3 3 3 3 1 1".to_string()));
}

#[test]
fn avg_skips_nulls() {
    assert_eq!(win("AVG(x) OVER (PARTITION BY g ORDER BY k, x)"), "10 15 20 20 7 1");
}

#[test]
fn min_and_max_skip_nulls() {
    assert_eq!((win("MIN(x) OVER (PARTITION BY g)"), win("MAX(x) OVER (PARTITION BY g ORDER BY k, x)")), ("10 10 10 10 7 1".to_string(), "10 20 30 30 7 1".to_string()));
}

#[test]
fn first_value_is_the_start_of_the_frame() {
    assert_eq!(win("FIRST_VALUE(x) OVER (PARTITION BY g ORDER BY k, x)"), "10 10 10 10 7 1");
}

#[test]
fn last_value_is_the_end_of_the_frame_and_may_be_null() {
    assert_eq!(win("LAST_VALUE(x) OVER (PARTITION BY g ORDER BY k, x ROWS BETWEEN CURRENT ROW AND UNBOUNDED FOLLOWING)"), "NULL NULL NULL NULL 7 1");
}

// ---- frame forms

fn sum(frame: &str) -> string {
    win(&format!("SUM(x) OVER (PARTITION BY g ORDER BY k, x ROWS BETWEEN {})", frame))
}

#[test]
fn frame_from_the_start_to_the_current_row() {
    assert_eq!(sum("UNBOUNDED PRECEDING AND CURRENT ROW"), "10 30 60 60 7 1");
}

#[test]
fn frame_of_the_whole_partition() {
    assert_eq!(sum("UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING"), "60 60 60 60 7 1");
}

#[test]
fn frame_from_the_start_to_rows_before() {
    assert_eq!(sum("UNBOUNDED PRECEDING AND 1 PRECEDING"), "NULL 10 30 60 NULL NULL");
}

#[test]
fn frame_from_the_start_to_rows_after() {
    assert_eq!(sum("UNBOUNDED PRECEDING AND 1 FOLLOWING"), "30 60 60 60 7 1");
}

#[test]
fn frame_around_the_current_row() {
    assert_eq!(sum("1 PRECEDING AND 1 FOLLOWING"), "30 60 50 30 7 1");
}

#[test]
fn frame_of_rows_before() {
    assert_eq!(sum("2 PRECEDING AND 1 PRECEDING"), "NULL 10 30 50 NULL NULL");
}

#[test]
fn frame_of_rows_before_to_the_end() {
    assert_eq!(sum("1 PRECEDING AND UNBOUNDED FOLLOWING"), "60 60 50 30 7 1");
}

#[test]
fn frame_of_the_current_row() {
    assert_eq!(sum("CURRENT ROW AND CURRENT ROW"), "10 20 30 NULL 7 1");
}

#[test]
fn frame_from_the_current_row_on() {
    assert_eq!((sum("CURRENT ROW AND 1 FOLLOWING"), sum("CURRENT ROW AND UNBOUNDED FOLLOWING")), ("30 50 30 NULL 7 1".to_string(), "60 50 30 NULL 7 1".to_string()));
}

#[test]
fn frame_of_rows_after() {
    assert_eq!((sum("1 FOLLOWING AND 2 FOLLOWING"), sum("1 FOLLOWING AND UNBOUNDED FOLLOWING")), ("50 30 NULL NULL NULL NULL".to_string(), "50 30 NULL NULL NULL NULL".to_string()));
}

#[test]
fn an_empty_frame_gives_count_zero_and_null() {
    let frame = "OVER (PARTITION BY g ORDER BY k, x ROWS BETWEEN 2 PRECEDING AND 5 PRECEDING)";
    let got = format!("{}, {}, {}, {}", win(&format!("COUNT(*) {}", frame)), win(&format!("MAX(x) {}", frame)), win(&format!("FIRST_VALUE(x) {}", frame)), win(&format!("LAST_VALUE(x) {}", frame)));
    assert_eq!(got, "0 0 0 0 0 0, NULL NULL NULL NULL NULL NULL, NULL NULL NULL NULL NULL NULL, NULL NULL NULL NULL NULL NULL");
}

#[test]
fn min_and_max_follow_a_moving_frame() {
    assert_eq!((win("MIN(x) OVER (PARTITION BY g ORDER BY k, x ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)"), win("MAX(x) OVER (PARTITION BY g ORDER BY k DESC, x ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)")), ("10 10 20 30 7 1".to_string(), "30 20 30 NULL 7 1".to_string()));
}

#[test]
fn a_frame_changes_nothing_for_ranking_and_lag() {
    assert_eq!((win("RANK() OVER (PARTITION BY g ORDER BY k ROWS BETWEEN 1 FOLLOWING AND 1 FOLLOWING)"), win("LAG(x) OVER (PARTITION BY g ORDER BY k, x ROWS BETWEEN CURRENT ROW AND CURRENT ROW)")), ("1 2 2 4 1 1".to_string(), "NULL 10 20 30 NULL NULL".to_string()));
}

// ---- rows

#[test]
fn no_rows_have_no_values() {
    assert_eq!(values_of("NTILE(3) OVER (ORDER BY x)", &vec![]).len(), 0);
}

#[test]
fn a_large_running_maximum_costs_one_pass() {
    let mut rows: Vec<Row> = Vec::new();
    for i in 0..50000 {
        rows.push(row(vec![Value::Int(0), Value::Int(i), Value::Int(50000 - i)]));
    }
    let v = values_of("MAX(x) OVER (ORDER BY k ROWS BETWEEN CURRENT ROW AND UNBOUNDED FOLLOWING)", &rows);
    assert_eq!(show(&v[49999]), "1");
}

// ---- 64-bit sums and huge frames

/// The values of a window function over w (g, k, x) with `xs` as x, k = 1, 2, ...,
/// in the order of k; or the error of the statement.
fn over(function: &str, xs: Vec<long>) -> string {
    let mut cols: Vec<Column> = Vec::new();
    for name in "g k x".split(' ') {
        cols.push(Column { name: name.to_string(), ty: Ty::Int, not_null: false, unique: false, default: Value::Null });
    }
    let mut cat = Catalog::new();
    cat.create_table("w", cols);
    let mut rows: Vec<Row> = Vec::new();
    let mut k: long = 1;
    for x in xs {
        rows.push(row(vec![Value::Int(1), Value::Int(k), Value::Int(x)]));
        k += 1;
    }
    let mut b = Binder::new();
    let plan = match Parser::new(&format!("SELECT {} FROM w;", function)).statement() {
        Ok(Statement::Select(q)) => b.query(&cat, &q),
        _ => Err("syntax".to_string()),
    };
    match plan {
        Ok(q) => {
            let mut ctx = Ctx::new(b.queries, b.sources, b.works);
            let v = compute(&mut ctx, &cat, &q.parts[0].select.windows[0], &rows);
            if ctx.failed() {
                return ctx.error;
            }
            let mut out: Vec<string> = Vec::new();
            for x in v.iter() {
                out.push(show(x));
            }
            out.join(" ")
        }
        Err(e) => e,
    }
}

#[test]
fn a_window_sum_is_exact_past_53_bits() {
    assert_eq!(over("SUM(x) OVER (ORDER BY k ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)", vec![9007199254740993, 2147483648, -4294967296]), "9007199254740993 9007201402224641 -2147483648");
}

#[test]
fn a_window_sum_past_the_range_overflows() {
    assert_eq!(over("SUM(x) OVER (ORDER BY k)", vec![9223372036854775807, 2147483648]), "overflow");
}

#[test]
fn a_window_average_whose_sum_overflows_overflows() {
    assert_eq!(over("AVG(x) OVER ()", vec![-9223372036854775807, -2]), "overflow");
}

#[test]
fn a_sliding_frame_drops_rows_before_adding_new_ones() {
    assert_eq!(over("SUM(x) OVER (ORDER BY k ROWS BETWEEN CURRENT ROW AND CURRENT ROW)", vec![9223372036854775807, 9223372036854775807, 1]), "9223372036854775807 9223372036854775807 1");
}

#[test]
fn a_frame_that_jumps_ahead_holds_only_its_rows() {
    assert_eq!(over("SUM(x) OVER (ORDER BY k ROWS BETWEEN 2 FOLLOWING AND 2 FOLLOWING)", vec![9223372036854775807, 9223372036854775807, 1, 2, 3]), "1 2 3 NULL NULL");
}

#[test]
fn min_max_and_count_over_the_whole_range_do_not_overflow() {
    let got = vec![over("MIN(x) OVER ()", vec![9223372036854775807, -9223372036854775807 - 1]), over("MAX(x) OVER ()", vec![9223372036854775807, -9223372036854775807 - 1]), over("COUNT(x) OVER ()", vec![9223372036854775807, 9223372036854775807])];
    assert_eq!(got.join(" "), "-9223372036854775808 -9223372036854775808 9223372036854775807 9223372036854775807 2 2");
}

#[test]
fn the_largest_frame_offsets_take_the_whole_partition() {
    assert_eq!(over("COUNT(*) OVER (ORDER BY k ROWS BETWEEN 9223372036854775807 PRECEDING AND 9223372036854775807 FOLLOWING)", vec![1, 2, 3]), "3 3 3");
}

#[test]
fn a_frame_past_the_partition_by_the_largest_offset_is_empty() {
    assert_eq!(over("SUM(x) OVER (ORDER BY k ROWS BETWEEN 9223372036854775807 FOLLOWING AND 9223372036854775807 FOLLOWING)", vec![1, 2]), "NULL NULL");
}

#[test]
fn lag_and_ntile_take_the_largest_literal() {
    let got = (over("LAG(x, 9223372036854775807, 0) OVER (ORDER BY k)", vec![5, 6]), over("NTILE(9223372036854775807) OVER (ORDER BY k)", vec![5, 6]));
    assert_eq!(got, ("0 0".to_string(), "1 2".to_string()));
}
