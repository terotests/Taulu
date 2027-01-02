use super::*;
use crate::exec::tests::{catalog, list_in, set_in};

const DATA: &str = "
    CREATE TABLE t (id INT PRIMARY KEY, n INT, s TEXT);
    INSERT INTO t VALUES (1, 10, 'a'), (2, NULL, 'b'), (3, 30, NULL);
    CREATE TABLE m (tid INT, v INT);
    INSERT INTO m VALUES (1, 5), (1, 6), (3, NULL);
    CREATE TABLE none (x INT);";

/// The value of an expression without columns.
fn value(expr: &str) -> String {
    list_in(&catalog(DATA), &format!("SELECT {}", expr))
}

fn rows(sql: &str) -> String {
    set_in(&catalog(DATA), sql)
}

#[test]
fn a_column_is_found_at_its_depth() {
    let c = catalog("");
    let (outer_rows, rows) = ([Row::from([Value::Int(1)])], [Row::from([Value::Int(2), Value::Int(3)])]);
    let outer = Env { rows: &outer_rows, outer: None, catalog: &c };
    let env = Env { rows: &rows, outer: Some(&outer), catalog: &c };
    let at = |depth, column| eval(&Expr::Column(ColumnRef { depth, source: 0, column }), &env);
    assert_eq!((at(0, 1), at(1, 0)), (Ok(Value::Int(3)), Ok(Value::Int(1))));
}

// Operators
case!(arithmetic_of_ints, value("1 + 2 * 3, -7 / 2, -7 % 2, 1 - 2 - 3"), "7|-3|-1|-4");
case!(arithmetic_with_null, value("NULL + 1, 1 - NULL, NULL * 0, NULL / 0, 1 % NULL, -NULL"), "NULL|NULL|NULL|NULL|NULL|NULL");
case!(division_by_zero, value("1 / 0, 1 % 0"), "NULL|NULL");
case!(concat_of_ints_and_texts, value("'a' || 1 || -2, NULL || 'a', 1 || NULL"), "a1-2|NULL|NULL");
case!(comparisons_give_one_or_zero, value("1 = 1, 1 <> 1, 1 < 2, 2 <= 1, 2 > 1, 1 >= 2"), "1|0|1|0|1|0");
case!(comparisons_with_null, value("NULL = NULL, 1 <> NULL, NULL < 1, 1 <= NULL, NULL > 1, 1 >= NULL"), "NULL|NULL|NULL|NULL|NULL|NULL");
case!(texts_compare_by_case, value("'a' = 'A', 'B' < 'a'"), "0|1");
case!(and_with_null, value("0 AND NULL, NULL AND 0, 1 AND NULL, NULL AND NULL"), "0|0|NULL|NULL");
case!(or_with_null, value("1 OR NULL, NULL OR 1, 0 OR NULL, NULL OR NULL"), "1|1|NULL|NULL");
case!(logic_gives_one_for_any_nonzero, value("5 AND -1, 7 OR 0, NOT 3, NOT 0, NOT NULL"), "1|1|0|1|NULL");
case!(is_null_is_never_null, value("NULL IS NULL, NULL IS NOT NULL, 1 IS NULL, 'a' IS NOT NULL"), "1|0|0|1");
case!(in_a_list, value("1 IN (2, 1), 3 IN (2, 1), 3 NOT IN (2, 1)"), "1|0|1");
case!(in_a_list_with_null, value("1 IN (NULL, 1), 2 IN (NULL, 1), 2 NOT IN (NULL, 1), NULL IN (1)"), "1|NULL|NULL|NULL");
case!(between_includes_its_ends, value("1 BETWEEN 1 AND 2, 2 BETWEEN 1 AND 2, 3 BETWEEN 1 AND 2, 3 NOT BETWEEN 1 AND 2"), "1|1|0|1");
case!(between_with_null, value("5 BETWEEN NULL AND 1, 5 BETWEEN NULL AND 9, NULL BETWEEN 1 AND 2, 5 NOT BETWEEN 6 AND NULL"), "0|NULL|NULL|1");
case!(between_with_ends_in_the_wrong_order, value("2 BETWEEN 3 AND 1"), "0");
case!(like_and_not_like, value("'Abc' LIKE 'a%', 'Abc' NOT LIKE 'a%', NULL LIKE 'a', 'a' NOT LIKE NULL"), "1|0|NULL|NULL");
case!(a_long_chain, value(&format!("1{}", " + 1".repeat(399))), "400");
case!(a_deep_nest, value(&format!("{}1{}", "(1 + ".repeat(200), ")".repeat(200))), "201");

// CASE and functions
case!(case_takes_the_first_true_condition, value("CASE WHEN 0 THEN 1 WHEN NULL THEN 2 WHEN 3 THEN 3 WHEN 1 THEN 4 END"), "3");
case!(case_without_a_match, value("CASE WHEN 0 THEN 1 END, CASE WHEN 0 THEN 1 ELSE 2 END"), "NULL|2");
case!(case_with_an_operand, value("CASE 2 WHEN 1 THEN 'a' WHEN 2 THEN 'b' ELSE 'c' END"), "b");
case!(case_of_null_matches_nothing, value("CASE NULL WHEN NULL THEN 1 ELSE 2 END"), "2");
case!(case_looks_only_at_the_chosen_result, value("CASE WHEN 1 THEN 1 ELSE (SELECT id FROM t) END"), "1");
case!(functions_are_called, value("LENGTH('abc'), UPPER('a'), LOWER('A'), SUBSTR('hello', 2, 2), ABS(-1)"), "3|A|a|el|1");
case!(functions_of_null, value("LENGTH(NULL), UPPER(NULL), LOWER(NULL), SUBSTR(NULL, 1, 1), SUBSTR('a', NULL, 1), ABS(NULL)"), "NULL|NULL|NULL|NULL|NULL|NULL");
case!(coalesce_takes_the_first_that_is_not_null, value("COALESCE(NULL, NULL, 3, 4), COALESCE(NULL, NULL)"), "3|NULL");
case!(nullif_gives_null_for_equals, value("NULLIF(1, 1), NULLIF(1, 2), NULLIF(1, NULL), NULLIF(NULL, 1)"), "NULL|1|1|NULL");

// Subqueries
case!(a_subquery_is_a_value, value("(SELECT MAX(n) FROM t) + 1"), "31");
case!(a_subquery_without_rows_is_null, value("(SELECT x FROM none)"), "NULL");
case!(a_subquery_with_two_rows_fails, value("(SELECT id FROM t)"), "cardinality");
case!(a_subquery_with_two_equal_rows_fails, value("(SELECT 1 FROM t)"), "cardinality");
case!(limit_makes_one_row, value("(SELECT id FROM t ORDER BY id DESC LIMIT 1)"), "3");
case!(exists_looks_for_a_row, value("EXISTS (SELECT 1 FROM t), EXISTS (SELECT x FROM none), NOT EXISTS (SELECT NULL)"), "1|0|0");
case!(in_a_query, value("1 IN (SELECT id FROM t), 9 IN (SELECT id FROM t), 9 NOT IN (SELECT id FROM t)"), "1|0|1");
case!(in_a_query_with_null, value("10 IN (SELECT n FROM t), 11 IN (SELECT n FROM t), 11 NOT IN (SELECT n FROM t)"), "1|NULL|NULL");
case!(null_in_a_query, value("NULL IN (SELECT id FROM t), NULL NOT IN (SELECT id FROM t)"), "NULL|NULL");
case!(in_an_empty_query, value("1 IN (SELECT x FROM none), NULL IN (SELECT x FROM none), NULL NOT IN (SELECT x FROM none)"), "0|0|1");
case!(a_correlated_value, rows("SELECT id, (SELECT SUM(v) FROM m WHERE tid = id) FROM t"), "1|11 2|NULL 3|NULL");
case!(a_correlated_exists, rows("SELECT id FROM t WHERE EXISTS (SELECT 1 FROM m WHERE m.tid = t.id)"), "1 3");
case!(a_correlated_in, rows("SELECT id FROM t WHERE 5 IN (SELECT v FROM m WHERE tid = t.id)"), "1");
case!(a_correlated_key, rows("SELECT v, (SELECT n FROM t WHERE id = m.tid) FROM m"), "5|10 6|10 NULL|30");
case!(a_correlated_value_with_two_rows_fails, rows("SELECT (SELECT v FROM m WHERE tid = id) FROM t"), "cardinality");
case!(an_inner_name_hides_an_outer_one, rows("SELECT id, (SELECT COUNT(*) FROM t WHERE id = 1) FROM t"), "1|1 2|1 3|1");
case!(a_subquery_sees_all_enclosing_queries, rows("SELECT id FROM t WHERE EXISTS (SELECT 1 FROM m WHERE tid = (SELECT MAX(x.id) FROM t x WHERE x.id = t.id AND m.v > 5))"), "1");
case!(a_subquery_sees_the_group, rows("SELECT tid, (SELECT s FROM t WHERE id = tid), COUNT(*) FROM m GROUP BY tid"), "1|a|2 3|NULL|1");
case!(a_subquery_inside_an_aggregate, rows("SELECT SUM((SELECT COUNT(*) FROM m WHERE tid = id)) FROM t"), "3");

#[test]
fn a_subquery_without_outer_columns_runs_once() {
    // If it ran for each row, 20,000 rows would be read 20,000 times.
    let mut script = String::from("CREATE TABLE b (i INT, j INT);");
    (0..20000).for_each(|i| script += &format!("INSERT INTO b VALUES ({}, {});", i, i % 7));
    let sql = "SELECT COUNT(*) FROM b x WHERE i >= (SELECT AVG(i) FROM b WHERE j >= 0) AND i IN (SELECT i FROM b)";
    let start = std::time::Instant::now();
    assert_eq!(list_in(&catalog(&script), sql), "10001");
    assert!(start.elapsed().as_secs() < 20, "expected a few seconds, came {:?}", start.elapsed());
}

// CURRENT_USER
case!(current_user_is_admin_by_default, value("CURRENT_USER, CURRENT_USER = 'admin', LENGTH(CURRENT_USER)"), "admin|1|5");
case!(current_user_is_the_user_of_the_catalog, { let mut c = catalog(DATA); c.set_user("ann"); list_in(&c, "SELECT CURRENT_USER || '!'") }, "ann!");

// Overflow
case!(arithmetic_past_32_bits_is_exact, value("2147483647 + 1, -2147483648 - 1, 65536 * 65536, 'x' || 4294967296"), "2147483648|-2147483649|4294967296|x4294967296");
case!(a_result_past_the_largest_int_overflows, value("9223372036854775807 + 1"), "overflow");
case!(negating_the_smallest_int_overflows, value("-(-9223372036854775808)"), "overflow");
case!(abs_of_the_smallest_int_overflows, value("ABS(-9223372036854775808)"), "overflow");
case!(the_smallest_int_divided_by_minus_one, value("-9223372036854775808 / -1"), "overflow");
case!(the_smallest_int_remainder_minus_one, value("-9223372036854775808 % -1"), "0");
case!(an_overflow_of_a_column_overflows, rows("SELECT n * 922337203685477581 FROM t WHERE id = 1"), "overflow");
case!(case_evaluates_only_the_branch_it_takes, value("CASE WHEN 1 THEN 1 ELSE 9223372036854775807 + 1 END, CASE WHEN 0 THEN 9223372036854775807 * 2 ELSE 2 END"), "1|2");
case!(coalesce_stops_at_the_first_value, value("COALESCE(1, 9223372036854775807 + 1)"), "1");
case!(a_subquery_whose_value_is_needed_overflows, value("(SELECT 9223372036854775807 + 1)"), "overflow");
case!(an_overflow_in_a_condition_overflows, rows("SELECT id FROM t WHERE n + 9223372036854775800 > 0"), "overflow");
case!(null_in_arithmetic_does_not_overflow, value("NULL * 9223372036854775807 + 9223372036854775807"), "NULL");

// CHECK
fn checked(a: Value, b: Value) -> Result<(), Error> {
    let c = catalog("CREATE TABLE k (a INT CHECK (a > 0), b INT, CHECK (a < b OR b IS NULL), CHECK (b - 1 < 100))");
    check_row(c.table("k").unwrap(), &vec![a, b].into(), &c)
}

case!(a_row_that_makes_every_check_true_passes, checked(Value::Int(1), Value::Int(2)), Ok(()));
case!(a_check_that_is_zero_is_broken, checked(Value::Int(0), Value::Null), Err(Error::Constraint));
case!(a_check_that_is_null_passes, checked(Value::Null, Value::Null), Ok(()));
case!(every_check_of_the_table_is_judged, (checked(Value::Int(5), Value::Int(3)), checked(Value::Int(1), Value::Int(200))), (Err(Error::Constraint), Err(Error::Constraint)));
case!(an_overflow_in_a_check_is_overflow, checked(Value::Null, Value::Int(i64::MIN)), Err(Error::Overflow));
