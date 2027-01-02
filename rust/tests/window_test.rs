use super::*;
use crate::exec::tests::{catalog, list_in};

/// Rows in the order of `i`: group, value.
const DATA: &str = "
    CREATE TABLE t (i INT, g TEXT, v INT);
    INSERT INTO t VALUES (1, 'a', 10), (2, 'a', 20), (3, 'a', 20), (4, 'a', NULL), (5, 'b', 5), (6, 'b', 7);
    CREATE TABLE n (x INT);
    INSERT INTO n VALUES (NULL), (1), (NULL), (2);";

/// The value of a window function for each row, in the order of `i`.
fn column(function: &str) -> String {
    list_in(&catalog(DATA), &format!("SELECT {} FROM t ORDER BY i", function))
}

fn list(sql: &str) -> String {
    list_in(&catalog(DATA), sql)
}

/// SUM over a frame of the values 1 to 5.
fn frame(bounds: &str) -> String {
    let with = "WITH RECURSIVE c (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM c WHERE i < 5)";
    list(&format!("{} SELECT SUM(i) OVER (ORDER BY i ROWS BETWEEN {}) FROM c ORDER BY i", with, bounds))
}

// Ranking
case!(row_number_counts, column("ROW_NUMBER() OVER (ORDER BY i DESC)"), "6 5 4 3 2 1");
case!(row_number_starts_again_in_each_partition, column("ROW_NUMBER() OVER (PARTITION BY g ORDER BY i)"), "1 2 3 4 1 2");
case!(rank_has_gaps, column("RANK() OVER (PARTITION BY g ORDER BY v)"), "2 3 3 1 1 2");
case!(rank_counts_all_rows_before_the_peers, column("RANK() OVER (ORDER BY g)"), "1 1 1 1 5 5");
case!(dense_rank_has_no_gaps, column("DENSE_RANK() OVER (ORDER BY g)"), "1 1 1 1 2 2");
case!(without_order_all_are_peers, column("RANK() OVER () + DENSE_RANK() OVER (PARTITION BY g)"), "2 2 2 2 2 2");
case!(rank_descending_puts_null_last, column("RANK() OVER (PARTITION BY g ORDER BY v DESC)"), "3 1 1 4 2 1");
case!(ntile_puts_larger_groups_first, column("NTILE(4) OVER (ORDER BY i)"), "1 1 2 2 3 4");
case!(ntile_with_equal_groups, column("NTILE(3) OVER (ORDER BY i)"), "1 1 2 2 3 3");
case!(ntile_with_few_rows, column("NTILE(9) OVER (ORDER BY i)"), "1 2 3 4 5 6");

// LAG and LEAD
case!(lag_is_the_row_before, column("LAG(v) OVER (PARTITION BY g ORDER BY i)"), "NULL 10 20 20 NULL 5");
case!(lead_is_the_row_after, column("LEAD(i) OVER (PARTITION BY g ORDER BY i)"), "2 3 4 NULL 6 NULL");
case!(lag_with_a_distance, column("LAG(i, 2) OVER (ORDER BY i)"), "NULL NULL 1 2 3 4");
case!(lag_of_zero_is_the_row_itself, column("LAG(i, 0) OVER (ORDER BY i)"), "1 2 3 4 5 6");
case!(the_default_is_computed_for_the_current_row, column("LEAD(i, 4, i * 10) OVER (ORDER BY i)"), "5 6 30 40 50 60");
case!(a_null_in_the_row_is_not_the_default, column("LAG(v, 1, -1) OVER (ORDER BY i)"), "-1 10 20 20 NULL 5");

// Over the frame
case!(first_value_of_the_partition, column("FIRST_VALUE(v) OVER (PARTITION BY g ORDER BY i)"), "10 10 10 10 5 5");
case!(first_value_does_not_skip_null, column("FIRST_VALUE(v) OVER (PARTITION BY g ORDER BY v)"), "NULL NULL NULL NULL 5 5");
case!(last_value_ends_at_the_last_peer, column("LAST_VALUE(g) OVER (ORDER BY g)"), "a a a a b b");
case!(last_value_of_the_whole_partition, column("LAST_VALUE(i) OVER (PARTITION BY g ORDER BY i ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING)"), "4 4 4 4 6 6");
case!(count_star_counts_rows, column("COUNT(*) OVER (PARTITION BY g)"), "4 4 4 4 2 2");
case!(count_skips_nulls, column("COUNT(v) OVER (PARTITION BY g)"), "3 3 3 3 2 2");
case!(count_takes_texts, column("COUNT(g) OVER ()"), "6 6 6 6 6 6");
case!(sum_runs_with_order, column("SUM(v) OVER (PARTITION BY g ORDER BY i)"), "10 30 50 50 5 12");
case!(sum_includes_the_peers, column("SUM(v) OVER (PARTITION BY g ORDER BY v)"), "10 50 50 NULL 5 12");
case!(avg_truncates, column("AVG(v) OVER (PARTITION BY g ORDER BY i)"), "10 15 16 16 5 6");
case!(min_of_the_partition, column("MIN(v) OVER (PARTITION BY g)"), "10 10 10 10 5 5");
case!(max_runs_with_order, column("MAX(v) OVER (ORDER BY i)"), "10 20 20 20 20 20");
case!(max_of_texts, column("MAX(g) OVER ()"), "b b b b b b");

// Frames
case!(frame_from_the_start_to_here, frame("UNBOUNDED PRECEDING AND CURRENT ROW"), "1 3 6 10 15");
case!(frame_from_here_to_the_end, frame("CURRENT ROW AND UNBOUNDED FOLLOWING"), "15 14 12 9 5");
case!(frame_of_everything, frame("UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING"), "15 15 15 15 15");
case!(frame_around_the_row, frame("1 PRECEDING AND 1 FOLLOWING"), "3 6 9 12 9");
case!(frame_of_one_row, frame("CURRENT ROW AND CURRENT ROW"), "1 2 3 4 5");
case!(frame_before_the_row, frame("2 PRECEDING AND 1 PRECEDING"), "NULL 1 3 5 7");
case!(frame_after_the_row, frame("1 FOLLOWING AND 2 FOLLOWING"), "5 7 9 5 NULL");
case!(frame_from_the_start_to_before, frame("UNBOUNDED PRECEDING AND 2 PRECEDING"), "NULL NULL 1 3 6");
case!(frame_from_after_to_the_end, frame("2 FOLLOWING AND UNBOUNDED FOLLOWING"), "12 9 5 NULL NULL");
case!(frame_of_zero_rows_away, frame("0 PRECEDING AND 0 FOLLOWING"), "1 2 3 4 5");
case!(frame_in_the_wrong_order_is_empty, frame("2 PRECEDING AND 5 PRECEDING"), "NULL NULL NULL NULL NULL");
case!(frame_larger_than_the_partition, frame("99 PRECEDING AND 99 FOLLOWING"), "15 15 15 15 15");
case!(an_empty_frame_counts_zero, column("COUNT(*) OVER (ORDER BY i ROWS BETWEEN 2 PRECEDING AND 1 PRECEDING)"), "0 1 2 2 2 2");
case!(an_empty_frame_has_no_first_value, column("FIRST_VALUE(i) OVER (ORDER BY i ROWS BETWEEN 1 FOLLOWING AND 2 FOLLOWING)"), "2 3 4 5 6 NULL");
case!(a_sliding_minimum, column("MIN(v) OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)"), "10 10 20 20 5 5");
case!(a_sliding_maximum, column("MAX(v) OVER (ORDER BY i ROWS BETWEEN CURRENT ROW AND 1 FOLLOWING)"), "20 20 20 5 7 7");
case!(a_sliding_maximum_before_the_row, column("MAX(v) OVER (ORDER BY i ROWS BETWEEN 3 PRECEDING AND 2 PRECEDING)"), "NULL NULL 10 20 20 20");
case!(a_frame_changes_nothing_for_ranks, column("RANK() OVER (ORDER BY g ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)"), "1 1 1 1 5 5");
case!(a_frame_changes_nothing_for_lag, column("LAG(i) OVER (ORDER BY i ROWS BETWEEN CURRENT ROW AND CURRENT ROW)"), "NULL 1 2 3 4 5");

// In the query
case!(nulls_are_one_partition, list("SELECT x, COUNT(*) OVER (PARTITION BY x) FROM n ORDER BY x"), "NULL|2 NULL|2 1|1 2|1");
case!(an_integer_in_over_is_a_constant, column("RANK() OVER (ORDER BY 1)"), "1 1 1 1 1 1");
case!(part_of_an_expression, column("i * 10 + ROW_NUMBER() OVER (ORDER BY i DESC)"), "16 25 34 43 52 61");
case!(several_order_keys, column("ROW_NUMBER() OVER (ORDER BY g DESC, i DESC)"), "6 5 4 3 2 1");
case!(windows_see_rows_after_where, list("SELECT COUNT(*) OVER () FROM t WHERE i > 4"), "2 2");
case!(windows_come_before_distinct, list("SELECT DISTINCT COUNT(*) OVER (PARTITION BY g) AS n FROM t ORDER BY n"), "2 4");
case!(windows_come_before_limit, list("SELECT COUNT(*) OVER () FROM t LIMIT 1"), "6");
case!(windows_in_order_by, list("SELECT i FROM t ORDER BY ROW_NUMBER() OVER (ORDER BY i DESC) LIMIT 2"), "6 5");
case!(windows_over_groups, list("SELECT g, SUM(v), RANK() OVER (ORDER BY SUM(v)), SUM(COUNT(*)) OVER (ORDER BY g) FROM t GROUP BY g ORDER BY g"), "a|50|2|4 b|12|1|6");
case!(windows_over_groups_after_having, list("SELECT g, COUNT(*) OVER () FROM t GROUP BY g HAVING COUNT(*) > 2"), "a|1");
case!(windows_in_a_correlated_subquery, list("SELECT i, (SELECT MAX(r) FROM (SELECT ROW_NUMBER() OVER () AS r FROM t u WHERE u.i < t.i) d) FROM t WHERE i < 4 ORDER BY i"), "1|NULL 2|1 3|2");
case!(no_rows_give_no_values, list("SELECT RANK() OVER () FROM t WHERE 0"), "");

#[test]
fn a_long_frame_from_the_current_row_is_one_pass() {
    let with = "WITH RECURSIVE c (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM c WHERE i < 20000)";
    let sql = "SELECT SUM(m) FROM (SELECT MAX(i) OVER (ORDER BY i ROWS BETWEEN CURRENT ROW AND UNBOUNDED FOLLOWING) AS m FROM c) d";
    assert_eq!(list(&format!("{} {}", with, sql)), "400000000");
}

// The functions of the module themselves
case!(a_frame_range_is_cut_at_the_partition, frame_range((Bound::Preceding(3), Bound::Following(9)), 1, 4), 0..4);
case!(a_frame_range_before_the_first_row_is_empty, frame_range((Bound::Preceding(2), Bound::Preceding(1)), 0, 4).is_empty(), true);
case!(a_frame_range_behind_the_last_row_is_empty, frame_range((Bound::Following(1), Bound::Following(2)), 3, 4).is_empty(), true);

#[test]
fn add_windows_puts_one_more_source_behind_the_others() {
    let window = |func| Window { func, args: Vec::new(), partition: Vec::new(), order: Vec::new(), frame: None };
    let mut rows = vec![vec![Row::from([Value::text("a")])], vec![Row::from([Value::text("b")])]];
    let windows = [window(WinFunc::RowNumber), window(WinFunc::Agg(Agg::Count))];
    add_windows(&windows, &mut rows, None, &Catalog::default()).unwrap();
    let added: Vec<_> = rows.iter().map(|r| r[1].to_vec()).collect();
    assert_eq!(added, [[Value::Int(1), Value::Int(2)], [Value::Int(2), Value::Int(2)]]);
}

// 64-bit sums and frames
const BIG: &str = "CREATE TABLE b (i INT, v INT);
    INSERT INTO b VALUES (1, 9223372036854775807), (2, 1), (3, -9223372036854775807);";
case!(the_largest_frame_bounds_are_fine, frame("9223372036854775807 PRECEDING AND 9223372036854775807 FOLLOWING"), "15 15 15 15 15");
case!(a_frame_the_largest_distance_ahead_is_empty, frame("9223372036854775807 FOLLOWING AND UNBOUNDED FOLLOWING"), "NULL NULL NULL NULL NULL");
case!(a_window_sum_is_exact, list_in(&catalog(BIG), "SELECT SUM(v) OVER () FROM b"), "1 1 1");
case!(a_window_sum_of_a_frame_past_the_largest_int_overflows, list_in(&catalog(BIG), "SELECT SUM(v) OVER (ORDER BY i) FROM b"), "overflow");
case!(a_window_avg_past_the_largest_int_overflows, list_in(&catalog(BIG), "SELECT AVG(v) OVER (ORDER BY i ROWS BETWEEN CURRENT ROW AND 1 FOLLOWING) FROM b"), "overflow");
case!(a_window_count_does_not_overflow, list_in(&catalog(BIG), "SELECT COUNT(v) OVER (ORDER BY i) FROM b ORDER BY i"), "1 2 3");
case!(lag_the_largest_distance_gives_the_default, list_in(&catalog(BIG), "SELECT LAG(i, 9223372036854775807, 0) OVER (ORDER BY i), LEAD(i, 9223372036854775807) OVER (ORDER BY i) FROM b ORDER BY i"), "0|NULL 0|NULL 0|NULL");
case!(ntile_of_the_largest_int, list_in(&catalog(BIG), "SELECT NTILE(9223372036854775807) OVER (ORDER BY i) FROM b ORDER BY i"), "1 2 3");
