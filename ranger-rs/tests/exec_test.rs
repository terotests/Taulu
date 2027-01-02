use ranger::prelude::*;

use crate::ast::{Fun, SetOp, Statement};
use crate::binder::Binder;
use crate::catalog::{Catalog, Column};
use crate::evaluate::Ctx;
use crate::exec::*;
use crate::parser::Parser;
use crate::value::{row, show, text, Row, Ty, Value};

fn column(name: &str, ty: Ty, unique: bool) -> Column {
    Column { name: name.to_string(), ty: ty, not_null: false, unique: unique, default: Value::Null }
}

/// p (id INT UNIQUE, g INT, s TEXT): (1, 1, 'a'), (2, 1, 'b'), (3, NULL, 'a'), (4, 2, NULL);
/// q (k INT, v INT): (1, 10), (1, 11), (3, 30), (NULL, 40).
fn catalog() -> Catalog {
    let mut c = Catalog::new();
    c.create_table("p", vec![column("id", Ty::Int, true), column("g", Ty::Int, false), column("s", Ty::Text, false)]);
    c.create_table("q", vec![column("k", Ty::Int, false), column("v", Ty::Int, false)]);
    c.insert(0, &row(vec![Value::Int(1), Value::Int(1), text("a")]));
    c.insert(0, &row(vec![Value::Int(2), Value::Int(1), text("b")]));
    c.insert(0, &row(vec![Value::Int(3), Value::Null, text("a")]));
    c.insert(0, &row(vec![Value::Int(4), Value::Int(2), Value::Null]));
    c.insert(1, &row(vec![Value::Int(1), Value::Int(10)]));
    c.insert(1, &row(vec![Value::Int(1), Value::Int(11)]));
    c.insert(1, &row(vec![Value::Int(3), Value::Int(30)]));
    c.insert(1, &row(vec![Value::Null, Value::Int(40)]));
    c
}

fn line(r: &Row) -> string {
    let mut out: Vec<string> = Vec::new();
    for v in r.v.iter() {
        out.push(show(v));
    }
    out.join("|")
}

fn run_on(cat: &Catalog, src: &str) -> Vec<string> {
    let mut b = Binder::new();
    let plan = match Parser::new(src).statement() {
        Ok(Statement::Select(q)) => b.query(cat, &q),
        _ => Err("syntax".to_string()),
    };
    match plan {
        Ok(q) => {
            let mut ctx = Ctx::new(b.queries, b.sources, b.works);
            let mut out: Vec<string> = Vec::new();
            for r in run(&mut ctx, cat, &q, -1).list.iter() {
                out.push(line(r));
            }
            if ctx.failed() {
                return vec![ctx.error];
            }
            out
        }
        Err(e) => vec![e],
    }
}

/// The rows in the order they come.
fn ordered(src: &str) -> string {
    run_on(&catalog(), src).join(" ")
}

/// The rows sorted as lines, for results whose order is open.
fn rows(src: &str) -> string {
    let mut list = run_on(&catalog(), src);
    list.sort();
    list.join(" ")
}

// ---- sources and WHERE

#[test]
fn without_from_there_is_one_row() {
    assert_eq!(rows("SELECT 1 + 2;"), "3");
}

#[test]
fn without_from_where_can_drop_the_row() {
    assert_eq!(rows("SELECT 1 WHERE NULL;"), "");
}

#[test]
fn where_keeps_rows_that_are_neither_zero_nor_null() {
    assert_eq!(rows("SELECT id FROM p WHERE g - 1;"), "4");
}

#[test]
fn a_row_is_found_by_its_unique_column() {
    assert_eq!((rows("SELECT s FROM p WHERE id = 2;"), rows("SELECT s FROM p WHERE id = NULL;")), ("b".to_string(), "".to_string()));
}

#[test]
fn a_found_row_must_pass_the_other_conditions() {
    assert_eq!(rows("SELECT s FROM p WHERE id = 2 AND g = 2;"), "");
}

#[test]
fn a_query_in_from_is_a_source() {
    assert_eq!(rows("SELECT x.n + 1 FROM (SELECT id AS n FROM p WHERE g = 1) x;"), "2 3");
}

// ---- joins

#[test]
fn cross_join_and_comma_pair_all_rows() {
    assert_eq!((rows("SELECT COUNT(*) FROM p CROSS JOIN q;"), rows("SELECT COUNT(*) FROM p, q;")), ("16".to_string(), "16".to_string()));
}

#[test]
fn an_inner_join_on_an_equality_pairs_equal_rows() {
    assert_eq!(rows("SELECT id, v FROM p JOIN q ON k = id;"), "1|10 1|11 3|30");
}

#[test]
fn null_joins_nothing() {
    assert_eq!(rows("SELECT id, v FROM p JOIN q ON g = k;"), "1|10 1|11 2|10 2|11");
}

#[test]
fn a_join_on_another_condition_tries_all_pairs() {
    assert_eq!(rows("SELECT id, v FROM p JOIN q ON id > k;"), "2|10 2|11 3|10 3|11 4|10 4|11 4|30");
}

#[test]
fn a_join_by_a_unique_column_finds_one_row() {
    assert_eq!(rows("SELECT v, s FROM q JOIN p ON p.id = q.k;"), "10|a 11|a 30|a");
}

#[test]
fn a_comma_join_with_an_equality_in_where_pairs_equal_rows() {
    assert_eq!(rows("SELECT id, v FROM p, q WHERE id = k AND v > 10;"), "1|11 3|30");
}

#[test]
fn a_left_join_keeps_rows_without_a_partner() {
    assert_eq!(rows("SELECT id, v FROM p LEFT JOIN q ON k = id;"), "1|10 1|11 2|NULL 3|30 4|NULL");
}

#[test]
fn a_left_join_condition_on_the_left_side_only_drops_partners() {
    assert_eq!(rows("SELECT id, v FROM p LEFT JOIN q ON k = id AND g = 1;"), "1|10 1|11 2|NULL 3|NULL 4|NULL");
}

#[test]
fn a_left_join_condition_on_the_right_side_only_drops_partners() {
    assert_eq!(rows("SELECT id, v FROM p LEFT JOIN q ON k = id AND v > 10;"), "1|11 2|NULL 3|30 4|NULL");
}

#[test]
fn where_after_a_left_join_drops_rows() {
    assert_eq!((rows("SELECT id FROM p LEFT JOIN q ON k = id WHERE v IS NULL;"), rows("SELECT id FROM p LEFT JOIN q ON k = id WHERE v = 30;")), ("2 4".to_string(), "3".to_string()));
}

#[test]
fn a_left_join_by_a_unique_column_keeps_rows_without_a_partner() {
    assert_eq!(rows("SELECT v, s FROM q LEFT JOIN p ON p.id = q.k;"), "10|a 11|a 30|a 40|NULL");
}

#[test]
fn a_left_join_with_no_rows_on_the_right_keeps_the_left() {
    assert_eq!(rows("SELECT id, x.v FROM p LEFT JOIN (SELECT v FROM q WHERE 0) x ON 1;"), "1|NULL 2|NULL 3|NULL 4|NULL");
}

#[test]
fn joins_are_made_from_the_left() {
    assert_eq!(rows("SELECT a.id, b.v, c.id FROM p a LEFT JOIN q b ON a.id = b.k JOIN p c ON c.id = b.k + 1;"), "1|10|2 1|11|2 3|30|4");
}

#[test]
fn the_columns_keep_their_order_when_joins_are_made_in_another() {
    assert_eq!(rows("SELECT * FROM q, p WHERE p.id = 3 AND k = id;"), "3|30|3|NULL|a");
}

// ---- groups

#[test]
fn group_by_puts_nulls_in_one_group() {
    assert_eq!(rows("SELECT k, COUNT(*) FROM q GROUP BY k;"), "1|2 3|1 NULL|1");
}

#[test]
fn group_by_two_columns_makes_a_group_for_each_pair() {
    assert_eq!(rows("SELECT g, s, COUNT(*) FROM p GROUP BY g, s;"), "1|a|1 1|b|1 2|NULL|1 NULL|a|1");
}

#[test]
fn aggregates_skip_nulls() {
    assert_eq!(rows("SELECT COUNT(*), COUNT(k), SUM(k), AVG(k), MIN(k), MAX(k) FROM q;"), "4|3|5|1|1|3");
}

#[test]
fn count_distinct_counts_each_value_once() {
    assert_eq!(rows("SELECT COUNT(DISTINCT k), COUNT(DISTINCT v) FROM q;"), "2|4");
}

#[test]
fn min_and_max_work_on_text() {
    assert_eq!(rows("SELECT MIN(s), MAX(s) FROM p;"), "a|b");
}

#[test]
fn without_group_by_no_rows_make_one_group() {
    assert_eq!(rows("SELECT COUNT(*), SUM(v), MIN(v) FROM q WHERE 0;"), "0|NULL|NULL");
}

#[test]
fn with_group_by_no_rows_make_no_group() {
    assert_eq!(rows("SELECT COUNT(*) FROM q WHERE 0 GROUP BY k;"), "");
}

#[test]
fn having_drops_groups() {
    assert_eq!(rows("SELECT k FROM q GROUP BY k HAVING COUNT(*) > 1;"), "1");
}

#[test]
fn having_alone_makes_one_group() {
    assert_eq!((rows("SELECT 7 FROM q HAVING 1;"), rows("SELECT 7 FROM q HAVING COUNT(*) > 9;")), ("7".to_string(), "".to_string()));
}

#[test]
fn an_average_truncates_toward_zero() {
    let mut acc = new_acc();
    let _ = accumulate(&mut acc, Fun::Avg, &Value::Int(-4));
    let _ = accumulate(&mut acc, Fun::Avg, &Value::Int(-3));
    assert_eq!(show(&finish(&acc, Fun::Avg)), "-3");
}

#[test]
fn an_aggregate_of_nothing_is_null_and_count_zero() {
    let acc = new_acc();
    assert_eq!((show(&finish(&acc, Fun::Sum)), show(&finish(&acc, Fun::Max)), show(&finish(&acc, Fun::Count))), ("NULL".to_string(), "NULL".to_string(), "0".to_string()));
}

// ---- DISTINCT and set operations

#[test]
fn distinct_treats_nulls_as_equal() {
    assert_eq!(rows("SELECT DISTINCT x.g FROM (SELECT g FROM p UNION ALL SELECT NULL) x;"), "1 2 NULL");
}

fn set(op: SetOp) -> string {
    let a = vec![row(vec![Value::Int(1)]), row(vec![Value::Int(1)]), row(vec![Value::Null]), row(vec![Value::Int(2)])];
    let b = vec![row(vec![Value::Null]), row(vec![Value::Int(2)]), row(vec![Value::Int(3)]), row(vec![Value::Int(3)])];
    let mut out: Vec<string> = Vec::new();
    for r in combine(op, a, b).iter() {
        out.push(line(r));
    }
    out.sort();
    out.join(" ")
}

#[test]
fn union_all_keeps_every_row() {
    assert_eq!(set(SetOp::UnionAll), "1 1 2 2 3 3 NULL NULL");
}

#[test]
fn union_removes_duplicates() {
    assert_eq!(set(SetOp::Union), "1 2 3 NULL");
}

#[test]
fn except_removes_what_the_right_side_has() {
    assert_eq!(set(SetOp::Except), "1");
}

#[test]
fn intersect_keeps_what_both_sides_have() {
    assert_eq!(set(SetOp::Intersect), "2 NULL");
}

#[test]
fn set_operations_go_from_left_to_right() {
    assert_eq!(rows("SELECT 1 UNION SELECT 2 UNION ALL SELECT 2 INTERSECT SELECT 2;"), "2");
}

// ---- order and limit

#[test]
fn order_by_sorts_null_below_everything() {
    assert_eq!((ordered("SELECT g FROM p ORDER BY g;"), ordered("SELECT g FROM p ORDER BY g DESC;")), ("NULL 1 1 2".to_string(), "2 1 1 NULL".to_string()));
}

#[test]
fn order_by_goes_on_to_the_next_key() {
    assert_eq!(ordered("SELECT id, g FROM p ORDER BY 2 DESC, id DESC;"), "4|2 2|1 1|1 3|NULL");
}

#[test]
fn order_by_an_expression_that_is_not_in_the_output() {
    assert_eq!(ordered("SELECT id FROM p ORDER BY -id;"), "4 3 2 1");
}

#[test]
fn order_by_an_aggregate() {
    assert_eq!(ordered("SELECT k FROM q GROUP BY k ORDER BY SUM(v) DESC;"), "NULL 3 1");
}

#[test]
fn order_by_sorts_a_set_operation() {
    assert_eq!(ordered("SELECT k FROM q UNION SELECT id FROM p ORDER BY k DESC;"), "4 3 2 1 NULL");
}

#[test]
fn limit_and_offset_cut_the_sorted_rows() {
    assert_eq!((ordered("SELECT id FROM p ORDER BY id LIMIT 2;"), ordered("SELECT id FROM p ORDER BY id LIMIT 2 OFFSET 3;"), ordered("SELECT id FROM p LIMIT 0;")), ("1 2".to_string(), "4".to_string(), "".to_string()));
}

#[test]
fn limit_without_order_gives_that_many_rows() {
    assert_eq!(run_on(&catalog(), "SELECT id FROM p WHERE id > 1 LIMIT 2 OFFSET 1;").len(), 2);
}

// ---- WITH and views

#[test]
fn with_names_can_be_read_more_than_once() {
    assert_eq!(rows("WITH w AS (SELECT id FROM p WHERE g = 1) SELECT a.id, b.id FROM w a, w b;"), "1|1 1|2 2|1 2|2");
}

#[test]
fn a_with_name_reads_the_ones_before_it() {
    assert_eq!(rows("WITH a AS (SELECT 1 AS x), b AS (SELECT x + 1 AS y FROM a) SELECT y FROM b;"), "2");
}

#[test]
fn a_with_name_is_seen_in_subqueries() {
    assert_eq!(rows("WITH w AS (SELECT 30 AS x) SELECT k FROM q WHERE v IN (SELECT x FROM w);"), "3");
}

#[test]
fn recursion_runs_until_there_is_nothing_new() {
    assert_eq!(rows("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 4) SELECT n FROM r;"), "1 2 3 4");
}

#[test]
fn recursion_with_union_drops_rows_it_has() {
    assert_eq!(rows("WITH RECURSIVE r (n) AS (SELECT 0 UNION SELECT (n + 1) % 3 FROM r) SELECT n FROM r;"), "0 1 2");
}

#[test]
fn a_recursive_step_sees_only_the_new_rows() {
    assert_eq!(rows("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n * 2 FROM r JOIN p ON p.id = 1 WHERE n < 8) SELECT COUNT(*), SUM(n) FROM r;"), "4|15");
}

#[test]
fn recursive_may_stand_before_an_ordinary_list() {
    assert_eq!(rows("WITH RECURSIVE w AS (SELECT 1 AS x UNION SELECT 2) SELECT x FROM w;"), "1 2");
}

#[test]
fn a_view_sees_the_data_of_the_moment() {
    let mut cat = catalog();
    if let Ok(Statement::CreateView(v)) = Parser::new("CREATE VIEW w AS SELECT COUNT(*) AS n FROM q;").statement() {
        cat.create_view("w", vec![], v.query);
    }
    let before = run_on(&cat, "SELECT n FROM w;").join(" ");
    cat.insert(1, &row(vec![Value::Null, Value::Null]));
    assert_eq!((before, run_on(&cat, "SELECT n FROM w;").join(" ")), ("4".to_string(), "5".to_string()));
}

// ---- UPDATE and DELETE

fn slots(src: &str) -> Vec<int> {
    let cat = catalog();
    let mut b = Binder::new();
    let plan = match Parser::new(src).statement() {
        Ok(Statement::Delete(d)) => b.change(&cat, &d.table, &d.cond, &vec![]),
        _ => Err("syntax".to_string()),
    };
    match plan {
        Ok(p) => matching_slots(&mut Ctx::new(b.queries, b.sources, b.works), &cat, &p.select),
        Err(_) => vec![-1],
    }
}

#[test]
fn a_change_finds_the_slots_of_its_rows() {
    assert_eq!((slots("DELETE FROM p WHERE g = 1;"), slots("DELETE FROM p;")), (vec![0, 1], vec![0, 1, 2, 3]));
}

#[test]
fn a_change_finds_a_row_by_its_unique_column() {
    assert_eq!((slots("DELETE FROM p WHERE id = 3;"), slots("DELETE FROM p WHERE id = 3 AND g = 1;")), (vec![2], vec![]));
}

// ---- speed: 20,000 rows, far too many for work that grows with the square

fn large() -> Catalog {
    let mut c = Catalog::new();
    c.create_table("a", vec![column("id", Ty::Int, true), column("x", Ty::Int, false)]);
    c.create_table("b", vec![column("id", Ty::Int, true), column("y", Ty::Int, false)]);
    for i in 0..20000 {
        c.insert(0, &row(vec![Value::Int(i), Value::Int((i * 7) % 20000)]));
        c.insert(1, &row(vec![Value::Int(i), Value::Int((i * 3) % 20000)]));
    }
    c
}

#[test]
fn large_joins_hash() {
    let c = large();
    assert_eq!((run_on(&c, "SELECT COUNT(*) FROM a JOIN b ON x = y;"), run_on(&c, "SELECT COUNT(b.id) FROM a LEFT JOIN b ON x = y;"), run_on(&c, "SELECT COUNT(*) FROM a, b WHERE x = y;")), (vec!["20000".to_string()], vec!["20000".to_string()], vec!["20000".to_string()]));
}

#[test]
fn large_correlated_subqueries_find_their_rows() {
    let c = large();
    assert_eq!(run_on(&c, "SELECT COUNT(*) FROM a WHERE (SELECT y FROM b WHERE b.id = a.x) >= 0 AND EXISTS (SELECT 1 FROM b WHERE y = a.id);"), vec!["20000".to_string()]);
}

#[test]
fn large_in_query_and_set_operations_hash() {
    let c = large();
    assert_eq!(run_on(&c, "SELECT COUNT(*) FROM (SELECT x FROM a WHERE x IN (SELECT y FROM b) EXCEPT SELECT 1) k;"), vec!["19999".to_string()]);
}

#[test]
fn a_deep_recursion_reads_each_row_once() {
    let c = large();
    assert_eq!(run_on(&c, "WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT a.id + 1 FROM a JOIN r ON a.id + 0 = r.n) SELECT COUNT(*) FROM r;"), vec!["20000".to_string()]);
}

// ---- LIMIT stops a recursive query

#[test]
fn limit_inside_a_recursive_query_skips_and_stops() {
    assert_eq!(ordered("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 3 OFFSET 2) SELECT n FROM r;"), "3 4 5");
}

#[test]
fn limit_zero_inside_a_recursive_query_gives_no_rows() {
    assert_eq!(ordered("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 0) SELECT COUNT(*) FROM r;"), "0");
}

#[test]
fn limit_inside_counts_rows_after_union_drops_the_ones_it_has() {
    assert_eq!(ordered("WITH RECURSIVE r (n) AS (SELECT 0 UNION SELECT (n + 1) % 3 FROM r LIMIT 5) SELECT n FROM r;"), "0 1 2");
}

#[test]
fn a_rows_children_come_before_the_next_rows_children() {
    let c = catalog();
    let got = run_on(&c, "WITH RECURSIVE r (n, d) AS (SELECT 1, 0 UNION ALL SELECT q.v, d + 1 FROM r JOIN q ON q.k = r.n % 10 LIMIT 5) SELECT n, d FROM r;");
    assert_eq!(got.join(" "), "1|0 10|1 11|1 10|2 11|2");
}

#[test]
fn limit_of_the_reading_query_stops_an_endless_recursion() {
    assert_eq!(ordered("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT n FROM r WHERE n % 3 = 0 LIMIT 3 OFFSET 1;"), "6 9 12");
}

#[test]
fn limit_of_the_reading_query_works_with_an_alias() {
    assert_eq!(ordered("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n * 2 FROM r) SELECT x.n FROM r AS x WHERE x.n > 4 LIMIT 2;"), "8 16");
}

#[test]
fn limit_of_the_reading_query_zero_gives_no_rows() {
    assert_eq!(ordered("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT n FROM r LIMIT 0;"), "");
}

#[test]
fn both_limits_apply_together() {
    assert_eq!(ordered("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 4) SELECT n FROM r WHERE n > 1 LIMIT 10;"), "2 3 4");
}

#[test]
fn an_endless_recursion_in_exists_stops_at_the_first_row() {
    assert_eq!(ordered("SELECT EXISTS (WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT n FROM r WHERE n = 7 LIMIT 1);"), "1");
}

// ---- indexes

/// a (id INT UNIQUE, g INT, s TEXT) with ids 0..99, g = id % 10 (NULL for 99),
/// s = 'x' || id % 4; b (k INT, v INT) with k = i % 20, v = i for i in 0..40.
/// With `indexes`: `ag` on a (g), `ags` on a (g, s) and `bk` on b (k).
fn big(indexes: bool) -> Catalog {
    let mut c = Catalog::new();
    c.create_table("a", vec![column("id", Ty::Int, true), column("g", Ty::Int, false), column("s", Ty::Text, false)]);
    c.create_table("b", vec![column("k", Ty::Int, false), column("v", Ty::Int, false)]);
    for i in 0..100 {
        let g = if i == 99 { Value::Null } else { Value::Int(i % 10) };
        c.insert(0, &row(vec![Value::Int(i), g, text(&format!("x{}", i % 4))]));
    }
    for i in 0..40 {
        c.insert(1, &row(vec![Value::Int(i % 20), Value::Int(i)]));
    }
    if indexes {
        c.create_index("ag", 0, vec![1], false, true);
        c.create_index("ags", 0, vec![1, 2], false, true);
        c.create_index("bk", 1, vec![0], false, true);
    }
    c.end_statement(true);
    c
}

/// The rows of a query, sorted, and the number of rows read from tables.
fn counted(cat: &Catalog, src: &str) -> (string, int) {
    let mut b = Binder::new();
    let plan = match Parser::new(src).statement() {
        Ok(Statement::Select(q)) => b.query(cat, &q),
        _ => Err("syntax".to_string()),
    };
    match plan {
        Ok(q) => {
            let mut ctx = Ctx::new(b.queries, b.sources, b.works);
            let mut out: Vec<string> = Vec::new();
            for r in run(&mut ctx, cat, &q, -1).list.iter() {
                out.push(line(r));
            }
            out.sort();
            (out.join(" "), ctx.read)
        }
        Err(e) => (e, 0),
    }
}

/// The rows with the indexes and without them, and the rows read with them.
fn compared(src: &str) -> (string, string, int) {
    let (with, read) = counted(&big(true), src);
    let (without, _) = counted(&big(false), src);
    (with, without, read)
}

#[test]
fn an_equality_on_an_indexed_column_reads_only_the_rows_found() {
    let (a, b, read) = compared("SELECT id FROM a WHERE g = 3;");
    assert_eq!((a.clone(), read), (b, 10));
}

#[test]
fn an_equality_written_the_other_way_round_uses_the_index_too() {
    let (a, b, read) = compared("SELECT id FROM a WHERE 3 = g;");
    assert_eq!((a.clone(), read), (b, 10));
}

#[test]
fn the_other_terms_are_checked_on_the_rows_found() {
    let (a, b, read) = compared("SELECT id FROM a WHERE g = 3 AND id > 50 AND s <> 'x1';");
    assert_eq!((a.clone(), a, read), (b, "63 83".to_string(), 10));
}

#[test]
fn an_index_of_two_columns_needs_an_equality_on_both() {
    let (a, b, read) = compared("SELECT id FROM a WHERE s = 'x1' AND g = 3;");
    assert_eq!((a.clone(), a, read), (b, "13 33 53 73 93".to_string(), 5));
}

#[test]
fn an_equality_with_an_expression_of_literals_uses_the_index() {
    let (a, b, read) = compared("SELECT id FROM a WHERE g = 1 + 2 AND s = 'x' || 1;");
    assert_eq!((a.clone(), read), (b, 5));
}

#[test]
fn an_equality_with_null_finds_no_rows_and_reads_none() {
    let (a, b, read) = compared("SELECT id FROM a WHERE g = NULL;");
    assert_eq!((a.clone(), a, read), (b, "".to_string(), 0));
}

#[test]
fn without_an_equality_the_table_is_scanned() {
    let (a, b, read) = compared("SELECT id FROM a WHERE g > 8;");
    assert_eq!((a.clone(), read), (b, 100));
}

#[test]
fn a_join_finds_the_rows_of_the_source_on_its_right_through_its_index() {
    let (a, b, read) = compared("SELECT a.id, b.v FROM a JOIN b ON b.k = a.id WHERE a.id < 5;");
    // a is scanned, then b is found through bk: 2 rows for each of 5 rows of a
    assert_eq!((a.clone(), read), (b, 100 + 5 * 2));
}

#[test]
fn a_left_join_through_an_index_keeps_rows_without_a_partner() {
    let (a, b, _) = compared("SELECT a.id, b.v FROM a LEFT JOIN b ON b.k = a.g AND b.v > 30 WHERE a.id > 95;");
    assert_eq!((a.clone(), a), (b, "96|NULL 97|NULL 98|NULL 99|NULL".to_string()));
}

#[test]
fn a_correlated_subquery_finds_its_rows_through_an_index() {
    let (a, b, read) = compared("SELECT COUNT(*) FROM b WHERE (SELECT COUNT(*) FROM a WHERE a.g = b.k) > 0;");
    // 40 rows of b; k < 10 for 20 of them, each finding the 10 rows of a with
    // that g (9 for g = 9, as a.g of id 99 is NULL)
    assert_eq!((a.clone(), a, read), (b, "20".to_string(), 40 + 18 * 10 + 2 * 9));
}

#[test]
fn a_correlated_subquery_without_an_index_reads_its_table_once() {
    let (a, b, read) = compared("SELECT COUNT(*) FROM a WHERE (SELECT MAX(id) FROM a x WHERE x.s = a.s) > 97;");
    assert_eq!((a.clone(), a, read), (b, "50".to_string(), 200));
}

#[test]
fn a_correlated_lookup_without_an_index_checks_other_outer_terms_on_the_rows_found() {
    let (a, b, read) = compared("SELECT COUNT(*) FROM a WHERE EXISTS (SELECT 1 FROM a x WHERE x.s = a.s AND x.id > a.id + 90);");
    assert_eq!((a.clone(), a, read), (b, "8".to_string(), 200));
}

#[test]
fn a_correlated_lookup_in_a_view_or_with_name_reads_it_once() {
    let src = "WITH w AS (SELECT s, id FROM a) SELECT COUNT(*) FROM a WHERE (SELECT MAX(id) FROM w WHERE w.s = a.s) > 97;";
    let (a, b, read) = compared(src);
    assert_eq!((a.clone(), a, read), (b, "50".to_string(), 200));
}

#[test]
fn a_query_inside_with_uses_an_index() {
    let (a, b, read) = compared("WITH w AS (SELECT id FROM a WHERE g = 4) SELECT COUNT(*) FROM w;");
    assert_eq!((a.clone(), read), (b, 10));
}

#[test]
fn a_key_of_a_unique_column_is_used_like_an_index() {
    let (a, b, read) = compared("SELECT g FROM a WHERE id = 42;");
    assert_eq!((a.clone(), a, read), (b, "2".to_string(), 1));
}

/// The ids an UPDATE or DELETE of a with this WHERE is about, and the rows read.
fn changed(cat: &Catalog, cond: &str) -> (string, int) {
    let src = format!("DELETE FROM a WHERE {};", cond);
    let mut b = Binder::new();
    match Parser::new(&src).statement() {
        Ok(Statement::Delete(d)) => match b.change(cat, &d.table, &d.cond, &vec![]) {
            Ok(plan) => {
                let mut ctx = Ctx::new(b.queries, b.sources, b.works);
                let mut out: Vec<string> = Vec::new();
                for slot in matching_slots(&mut ctx, cat, &plan.select) {
                    out.push(show(&cat.tables[0].rows[slot as usize].v[0]));
                }
                out.sort();
                (out.join(" "), ctx.read)
            }
            Err(e) => (e, 0),
        },
        _ => ("syntax".to_string(), 0),
    }
}

#[test]
fn update_and_delete_find_their_rows_through_an_index() {
    let (a, read) = changed(&big(true), "g = 7 AND s = 'x3'");
    let (b, _) = changed(&big(false), "g = 7 AND s = 'x3'");
    assert_eq!((a.clone(), a, read), (b, "27 47 67 7 87".to_string(), 5));
}

#[test]
fn an_index_gives_no_rows_that_were_deleted_or_changed() {
    let mut c = big(true);
    c.delete(0, 3);
    c.update(0, &vec![13], &vec![row(vec![Value::Int(13), Value::Int(4), text("x1")])]);
    c.end_statement(true);
    let (a, read) = counted(&c, "SELECT id FROM a WHERE g = 3;");
    assert_eq!((a, read), ("23 33 43 53 63 73 83 93".to_string(), 8));
}

// ---- a guard of a table

/// Runs a query as a user who sees only the rows of `p` (number 0) with g = 1.
fn guarded(src: &str) -> string {
    let cat = catalog();
    let conds = match Parser::new("CREATE POLICY a ON p TO r USING (g = 1);").statement() {
        Ok(Statement::CreatePolicy(p)) => Binder::new().policy(&cat, "p", &p.cond),
        _ => Err("syntax".to_string()),
    };
    let read = match conds {
        Ok(e) => vec![e],
        Err(_) => vec![],
    };
    let access = crate::plan::Access { user: "ann".to_string(), guards: vec![crate::plan::Guard { secured: true, read: read, change: vec![] }] };
    let mut b = Binder::of(std::rc::Rc::new(access));
    let plan = match Parser::new(src).statement() {
        Ok(Statement::Select(q)) => b.query(&cat, &q),
        _ => Err("syntax".to_string()),
    };
    match plan {
        Ok(q) => {
            let mut ctx = Ctx::new(b.queries, b.sources, b.works);
            let rows = run(&mut ctx, &cat, &q, -1);
            if ctx.failed() {
                return ctx.error;
            }
            let mut out: Vec<string> = Vec::new();
            for r in rows.list.iter() {
                out.push(line(r));
            }
            out.sort();
            out.join(" ")
        }
        Err(e) => e,
    }
}

#[test]
fn a_hidden_row_is_not_found_by_scan_key_or_hash() {
    assert_eq!((guarded("SELECT id FROM p;"), guarded("SELECT id FROM p WHERE id = 3;"), guarded("SELECT q.v FROM q JOIN p ON p.s = 'a' AND p.id = q.k;")), ("1 2".to_string(), "".to_string(), "10 11".to_string()));
}

#[test]
fn a_left_join_gives_nulls_for_a_hidden_row() {
    assert_eq!(guarded("SELECT q.k, p.id FROM q LEFT JOIN p ON p.id = q.k;"), "1|1 1|1 3|NULL NULL|NULL");
}

#[test]
fn a_subquery_does_not_see_a_hidden_row() {
    assert_eq!(guarded("SELECT (SELECT COUNT(*) FROM p), 3 IN (SELECT id FROM p);"), "2|0");
}

#[test]
fn no_condition_of_the_query_is_judged_for_a_hidden_row() {
    assert_eq!(guarded("SELECT id FROM p WHERE CASE WHEN id > 2 THEN (SELECT k FROM q) ELSE 1 END;"), "1 2");
}

// ---- 64-bit sums and overflow

#[test]
fn a_sum_is_exact_past_53_bits() {
    assert_eq!(rows("SELECT SUM(v) FROM (SELECT 9007199254740993 AS v UNION ALL SELECT 9007199254740993) s;"), "18014398509481986");
}

#[test]
fn a_sum_past_the_range_overflows() {
    assert_eq!((rows("SELECT SUM(v) FROM (SELECT 9223372036854775807 AS v UNION ALL SELECT 1) s;"), rows("SELECT SUM(v) FROM (SELECT -9223372036854775808 AS v UNION ALL SELECT -1) s;")), ("overflow".to_string(), "overflow".to_string()));
}

#[test]
fn an_average_whose_sum_overflows_overflows() {
    assert_eq!(rows("SELECT AVG(v) FROM (SELECT 9223372036854775807 AS v UNION ALL SELECT 9223372036854775807) s;"), "overflow");
}

#[test]
fn an_average_of_large_values_divides_the_exact_sum() {
    assert_eq!(rows("SELECT AVG(v) FROM (SELECT 4611686018427387904 AS v UNION ALL SELECT 4611686018427387903) s;"), "4611686018427387903");
}

#[test]
fn an_overflow_in_one_group_fails_the_query() {
    let both = "SELECT g, SUM(v) FROM (SELECT 1 AS g, 9223372036854775807 AS v UNION ALL SELECT 1, 1 UNION ALL SELECT 2, 5) s GROUP BY g";
    assert_eq!((rows(&format!("{};", both)), rows(&format!("{} HAVING g = 2;", both))), ("overflow".to_string(), "overflow".to_string()));
}

#[test]
fn count_min_and_max_do_not_overflow() {
    assert_eq!(rows("SELECT COUNT(v), MIN(v), MAX(v) FROM (SELECT 9223372036854775807 AS v UNION ALL SELECT -9223372036854775808) s;"), "2|-9223372036854775808|9223372036854775807");
}

#[test]
fn accumulating_past_the_range_is_an_overflow() {
    let mut acc = new_acc();
    let first = accumulate(&mut acc, Fun::Sum, &Value::Int(crate::value::largest()));
    let second = accumulate(&mut acc, Fun::Sum, &Value::Int(1));
    assert_eq!((first, second), (Ok(true), Err("overflow".to_string())));
}

#[test]
fn an_overflow_in_where_fails_the_query() {
    assert_eq!(rows("SELECT id FROM p WHERE id * 4611686018427387904 > 0;"), "overflow");
}

#[test]
fn an_overflow_in_an_order_key_fails_the_query() {
    assert_eq!(rows("SELECT id FROM p ORDER BY id * 4611686018427387904;"), "overflow");
}

#[test]
fn an_overflow_in_having_fails_the_query() {
    assert_eq!(rows("SELECT g FROM p GROUP BY g HAVING COUNT(*) * 9223372036854775807 > 0;"), "overflow");
}

#[test]
fn rows_left_out_by_where_are_not_evaluated() {
    assert_eq!(rows("SELECT id * 4611686018427387904 FROM p WHERE id = 1;"), "4611686018427387904");
}

#[test]
fn any_limit_and_offset_work() {
    let got = (rows("SELECT id FROM p ORDER BY id LIMIT 9223372036854775807 OFFSET 2;"), rows("SELECT id FROM p LIMIT 9223372036854775807 OFFSET 9223372036854775807;"));
    assert_eq!(got, ("3 4".to_string(), "".to_string()));
}

#[test]
fn a_recursive_query_that_overflows_stops() {
    assert_eq!(rows("WITH RECURSIVE r(k) AS (SELECT 1 UNION ALL SELECT k * 2 FROM r) SELECT COUNT(*) FROM r;"), "overflow");
}
