use super::*;
use crate::ast::{InsertSource as Given, Statement};
use crate::binder;
use crate::catalog::{Policy, View};
use crate::parser::Parser;

/// Creates the tables and views of a script and adds its VALUES.
pub fn catalog(script: &str) -> Catalog {
    let mut catalog = Catalog::default();
    let mut parser = Parser::new(script);
    while let Some(statement) = parser.next_statement() {
        catalog.set_statement(parser.statement_text());
        match statement.unwrap() {
            Statement::CreateTable { name, columns, checks, foreign } => {
                let (columns, constraints) = binder::bind_table(&catalog, &name, &columns, &checks, &foreign).unwrap();
                catalog.create_constrained(&name, columns, constraints).unwrap()
            }
            Statement::CreateView { name, columns, query } => {
                catalog.create_view(&name, View { columns, query }).unwrap()
            }
            Statement::Insert { table, source: Given::Values(rows), .. } => {
                let source = Given::Values(rows);
                let plan = binder::bind_insert(&catalog, &table, &None, &source).unwrap();
                let InsertSource::Values(rows) = plan.source else { panic!("no values") };
                let env = Env { rows: &[], outer: None, catalog: &catalog };
                let rows = rows.iter().map(|r| eval_all(r, &env).unwrap().into()).collect();
                catalog.insert(&table, rows).unwrap();
            }
            Statement::CreateIndex { name, table, columns, unique } => {
                let places = binder::bind_index(&catalog, &name, &table, &columns).unwrap();
                catalog.create_index(&name, &table, places, unique, true).unwrap()
            }
            Statement::CreateRole(name) => catalog.create_role(&name).unwrap(),
            Statement::CreateUser { name, roles } => catalog.create_user(&name, roles).unwrap(),
            Statement::CreatePolicy { name, table, all, roles, cond } => {
                let cond = Rc::new(binder::bind_policy(&catalog, &name, &table, &roles, &cond).unwrap());
                catalog.create_policy(&table, Policy { name, all, roles, cond }).unwrap()
            }
            Statement::SetUser(name) => catalog.set_user(&name),
            other => panic!("not for setting up: {:?}", other),
        }
    }
    catalog
}

/// The rows of a query, as `1|a 2|b`, or the kind of error.
pub fn list_in(catalog: &Catalog, sql: &str) -> String {
    let Some(Ok(Statement::Query(query))) = Parser::new(sql).next_statement() else {
        return "syntax".to_string();
    };
    let result = binder::bind_query(catalog, &query).and_then(|q| run_query(&q, None, catalog, None));
    match result {
        Err(kind) => kind.to_string(),
        Ok(rows) => {
            let line = |r: &Row| r.iter().map(Value::to_string).collect::<Vec<_>>().join("|");
            rows.iter().map(line).collect::<Vec<_>>().join(" ")
        }
    }
}

/// The same with the rows in the order of their text, where any order is right.
pub fn set_in(catalog: &Catalog, sql: &str) -> String {
    let text = list_in(catalog, sql);
    let mut rows: Vec<&str> = text.split(' ').collect();
    rows.sort();
    rows.join(" ")
}

const DATA: &str = "
    CREATE TABLE p (id INT PRIMARY KEY, name TEXT, boss INT);
    INSERT INTO p VALUES (1, 'ann', NULL), (2, 'bo', 1), (3, 'cy', 1), (4, 'di', 9);
    CREATE TABLE o (pid INT, item TEXT, qty INT);
    INSERT INTO o VALUES (1, 'pen', 3), (1, 'ink', 1), (3, 'pen', 7), (NULL, 'cup', 2);
    CREATE TABLE g (k INT, v INT);
    INSERT INTO g VALUES (1, 10), (1, 20), (2, NULL), (NULL, 5), (NULL, 6), (2, NULL);
    CREATE TABLE none (x INT);
    CREATE TABLE e (a INT, b INT);
    INSERT INTO e VALUES (1, 2), (2, 3), (3, 4), (4, 2);
    CREATE TABLE tr (up INT, dn INT);
    INSERT INTO tr VALUES (1, 2), (1, 3), (2, 4), (3, 5), (2, 6), (5, 7);
    CREATE VIEW heavy (who, total) AS SELECT pid, SUM(qty) FROM o GROUP BY pid;
    CREATE VIEW big AS SELECT who FROM heavy WHERE total > 3;";

fn list(sql: &str) -> String {
    list_in(&catalog(DATA), sql)
}

fn set(sql: &str) -> String {
    set_in(&catalog(DATA), sql)
}

// Sources and filter
case!(no_from_is_one_row, list("SELECT 1 + 2"), "3");
case!(no_from_with_a_false_where_is_no_row, list("SELECT 1 WHERE 0"), "");
case!(where_drops_zero_and_null, set("SELECT id FROM p WHERE boss"), "2 3 4");
case!(a_key_finds_its_row, list("SELECT name FROM p WHERE id = 3"), "cy");
case!(a_key_that_is_null_finds_nothing, list("SELECT name FROM p WHERE id = NULL"), "");
case!(a_key_with_other_conditions, list("SELECT name FROM p WHERE id = 3 AND boss = 2"), "");
case!(a_query_in_from, set("SELECT d.n + 1 FROM (SELECT id AS n FROM p WHERE id < 3) d"), "2 3");
case!(duplicate_rows_stay_without_distinct, set("SELECT item FROM o"), "cup ink pen pen");

// Joins
case!(comma_gives_all_pairs, set("SELECT a.id, b.id FROM p a, p b WHERE a.id < 3 AND b.id > 2"), "1|3 1|4 2|3 2|4");
case!(cross_join_gives_all_pairs, list("SELECT COUNT(*) FROM p CROSS JOIN o"), "16");
case!(inner_join_matches_keys, set("SELECT name, item FROM p JOIN o ON pid = id"), "ann|ink ann|pen cy|pen");
case!(inner_join_by_where, set("SELECT name, item FROM p, o WHERE pid = id AND qty > 1"), "ann|pen cy|pen");
case!(inner_join_without_equality, set("SELECT id, qty FROM p INNER JOIN o ON id > qty"), "2|1 3|1 3|2 4|1 4|2 4|3");
case!(null_keys_do_not_match, set("SELECT a.k, b.v FROM g a JOIN g b ON a.k = b.k WHERE a.k IS NULL"), "");
case!(left_join_keeps_rows_without_match, set("SELECT id, qty FROM p LEFT JOIN o ON pid = id"), "1|1 1|3 2|NULL 3|7 4|NULL");
case!(left_join_keeps_null_keys, set("SELECT item, name FROM o LEFT OUTER JOIN p ON pid = id"), "cup|NULL ink|ann pen|ann pen|cy");
case!(left_join_condition_on_the_right, set("SELECT id, qty FROM p LEFT JOIN o ON pid = id AND qty > 5"), "1|NULL 2|NULL 3|7 4|NULL");
case!(left_join_condition_on_the_left, set("SELECT id, qty FROM p LEFT JOIN o ON pid = id AND id > 1"), "1|NULL 2|NULL 3|7 4|NULL");
case!(left_join_without_equality, set("SELECT id, qty FROM p LEFT JOIN o ON qty > id + 2"), "1|7 2|7 3|7 4|7");
case!(left_join_with_a_false_condition, set("SELECT id, qty FROM p LEFT JOIN o ON 0"), "1|NULL 2|NULL 3|NULL 4|NULL");
case!(left_join_to_an_empty_table, set("SELECT id, x FROM p LEFT JOIN none ON x = id"), "1|NULL 2|NULL 3|NULL 4|NULL");
case!(where_comes_after_left_join, set("SELECT id FROM p LEFT JOIN o ON pid = id WHERE qty IS NULL"), "2 4");
case!(where_with_a_key_comes_after_left_join, set("SELECT o.item FROM o LEFT JOIN p ON pid = id WHERE id = 1"), "ink pen");
case!(joins_are_left_associative, set("SELECT a.id, b.id, qty FROM p a LEFT JOIN p b ON b.id = a.boss JOIN o ON o.pid = b.id"), "2|1|1 2|1|3 3|1|1 3|1|3");
case!(left_join_after_an_inner_join, set("SELECT a.name, b.name, item FROM p a JOIN p b ON a.boss = b.id LEFT JOIN o ON o.pid = a.id"), "bo|ann|NULL cy|ann|pen");
case!(a_join_with_two_keys, set("SELECT x.a, x.b FROM e x JOIN e y ON x.b = y.a AND x.a = y.b"), "");
case!(a_join_on_expressions, set("SELECT x.a, y.a FROM e x JOIN e y ON x.a + 1 = y.a * 2"), "1|1 3|2");
case!(three_sources_in_a_bad_order, set("SELECT x.a, y.a, z.a FROM e x, e y, e z WHERE x.b = z.a AND z.b = y.a"), "1|3|2 2|4|3 3|2|4 4|3|2");
case!(a_join_with_a_query_in_from, set("SELECT name, n FROM p JOIN (SELECT pid, COUNT(*) AS n FROM o GROUP BY pid) c ON c.pid = p.id"), "ann|2 cy|1");

// Groups
case!(group_by_makes_one_group_of_nulls, set("SELECT k, COUNT(*), COUNT(v), SUM(v) FROM g GROUP BY k"), "1|2|2|30 2|2|0|NULL NULL|2|2|11");
case!(no_group_by_is_one_group_for_no_rows, list("SELECT COUNT(*), COUNT(x), SUM(x), AVG(x), MIN(x), MAX(x) FROM none"), "0|0|NULL|NULL|NULL|NULL");
case!(group_by_is_no_group_for_no_rows, list("SELECT x, COUNT(*) FROM none GROUP BY x"), "");
case!(having_alone_makes_one_group, list("SELECT 1 FROM none HAVING COUNT(*) = 0"), "1");
case!(having_drops_groups, set("SELECT k FROM g GROUP BY k HAVING SUM(v) > 20"), "1");
case!(an_aggregate_in_order_by_groups, list("SELECT 1 FROM p ORDER BY COUNT(*)"), "1");
case!(avg_truncates_toward_zero, list("SELECT AVG(v), AVG(-v) FROM g"), "10|-10");
case!(avg_skips_nulls, list("SELECT AVG(boss) FROM p"), "3");
case!(min_and_max_of_texts, list("SELECT MIN(item), MAX(item) FROM o"), "cup|pen");
case!(count_distinct_skips_nulls_and_duplicates, list("SELECT COUNT(DISTINCT k), COUNT(DISTINCT v) FROM g"), "2|4");
case!(group_by_several_columns, set("SELECT k, v, COUNT(*) FROM g GROUP BY k, v"), "1|10|1 1|20|1 2|NULL|2 NULL|5|1 NULL|6|1");
case!(grouped_columns_in_expressions, set("SELECT k * 2 + COUNT(*) FROM g WHERE k > 0 GROUP BY k"), "4 6");
case!(an_aggregate_of_an_expression, list("SELECT SUM(CASE WHEN v > 5 THEN 1 ELSE 0 END) FROM g"), "3");

// DISTINCT and set operations
case!(distinct_holds_nulls_equal, set("SELECT DISTINCT k FROM g"), "1 2 NULL");
case!(distinct_looks_at_the_whole_row, set("SELECT DISTINCT k, v FROM g"), "1|10 1|20 2|NULL NULL|5 NULL|6");
case!(union_removes_duplicates, set("SELECT k FROM g UNION SELECT a FROM e"), "1 2 3 4 NULL");
case!(union_all_keeps_duplicates, set("SELECT 1 UNION ALL SELECT 1 UNION ALL SELECT 2"), "1 1 2");
case!(except_removes_duplicates_and_matches, set("SELECT k FROM g EXCEPT SELECT 1"), "2 NULL");
case!(except_holds_nulls_equal, set("SELECT k FROM g EXCEPT SELECT NULL"), "1 2");
case!(intersect_keeps_common_rows_once, set("SELECT k FROM g INTERSECT SELECT k FROM g WHERE k IS NULL OR k = 1"), "1 NULL");
case!(set_operations_are_left_associative, set("SELECT 1 UNION SELECT 2 EXCEPT SELECT 1"), "2");
case!(intersect_has_no_higher_precedence, set("SELECT 1 UNION SELECT 2 INTERSECT SELECT 2"), "2");
case!(union_all_after_union_keeps_duplicates, set("SELECT 1 UNION SELECT 1 UNION ALL SELECT 1"), "1 1");
case!(union_after_union_all_removes_them, set("SELECT 1 UNION ALL SELECT 1 UNION SELECT 1"), "1");

// ORDER BY and LIMIT
case!(null_sorts_first, list("SELECT boss FROM p ORDER BY boss"), "NULL 1 1 9");
case!(null_sorts_last_in_desc, list("SELECT boss FROM p ORDER BY boss DESC"), "9 1 1 NULL");
case!(order_by_position, list("SELECT id, name FROM p ORDER BY 2 DESC"), "4|di 3|cy 2|bo 1|ann");
case!(order_by_alias_means_the_output, list("SELECT -id AS id FROM p ORDER BY id"), "-4 -3 -2 -1");
case!(order_by_an_expression_means_the_input, list("SELECT -id AS id FROM p ORDER BY id + 0"), "-1 -2 -3 -4");
case!(order_by_a_column_that_is_not_output, list("SELECT name FROM p ORDER BY p.id DESC"), "di cy bo ann");
case!(order_by_several_keys, list("SELECT item, qty FROM o ORDER BY item DESC, qty"), "pen|3 pen|7 ink|1 cup|2");
case!(order_by_after_a_set_operation, list("SELECT 2 AS n UNION SELECT 3 UNION SELECT 1 ORDER BY n DESC"), "3 2 1");
case!(order_by_with_distinct, list("SELECT DISTINCT item FROM o ORDER BY item"), "cup ink pen");
case!(order_by_an_aggregate, list("SELECT item FROM o GROUP BY item ORDER BY SUM(qty) DESC"), "pen cup ink");
case!(texts_sort_by_character_code, list("SELECT 'b' AS c UNION SELECT 'B' UNION SELECT 'a' ORDER BY c"), "B a b");
case!(limit_cuts, list("SELECT id FROM p ORDER BY id LIMIT 2"), "1 2");
case!(offset_skips, list("SELECT id FROM p ORDER BY id LIMIT 2 OFFSET 3"), "4");
case!(offset_behind_the_end, list("SELECT id FROM p LIMIT 2 OFFSET 9"), "");
case!(limit_zero_is_empty, list("SELECT id FROM p LIMIT 0"), "");
case!(limit_without_order, list("SELECT COUNT(*) FROM (SELECT id FROM p LIMIT 3) d"), "3");
case!(limit_counts_distinct_rows, list("SELECT COUNT(*) FROM (SELECT DISTINCT item FROM o LIMIT 3) d"), "3");
case!(limit_belongs_to_the_whole_set_operation, list("SELECT 1 AS n UNION SELECT 2 ORDER BY n LIMIT 1"), "1");

// WITH and views
case!(with_is_a_source, list("WITH x AS (SELECT id FROM p WHERE id > 2) SELECT SUM(id) FROM x"), "7");
case!(with_used_twice, set("WITH x (n) AS (SELECT 1 UNION SELECT 2) SELECT a.n, b.n FROM x a, x b"), "1|1 1|2 2|1 2|2");
case!(with_uses_an_earlier_name, list("WITH x AS (SELECT 1 AS n), y AS (SELECT n + 1 AS n FROM x) SELECT n FROM y"), "2");
case!(with_hides_a_table, list("WITH p AS (SELECT 7 AS id) SELECT id FROM p"), "7");
case!(with_inside_an_expression, set("SELECT id FROM p WHERE id IN (WITH x AS (SELECT 2 AS n) SELECT n FROM x)"), "2");
case!(an_inner_with_hides_an_outer_one, list("WITH x AS (SELECT 1 AS n) SELECT n, (WITH x AS (SELECT 2 AS n) SELECT n FROM x) FROM x"), "1|2");
case!(with_before_a_set_operation, list("WITH x AS (SELECT 1 AS n) SELECT n FROM x UNION ALL SELECT n + 1 FROM x ORDER BY 1 DESC LIMIT 1"), "2");
case!(recursion_counts, list("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 5) SELECT n FROM r"), "1 2 3 4 5");
case!(recursive_union_stops_in_a_cycle, set("WITH RECURSIVE r (n) AS (SELECT 1 UNION SELECT b FROM r JOIN e ON a = n) SELECT n FROM r"), "1 2 3 4");
case!(recursive_union_drops_duplicates_of_the_first, set("WITH RECURSIVE r (n) AS (SELECT k FROM g UNION SELECT n FROM r) SELECT n FROM r"), "1 2 NULL");
case!(recursive_union_all_keeps_duplicates, set("WITH RECURSIVE r (n) AS (SELECT a FROM e WHERE b = 2 UNION ALL SELECT b FROM e JOIN r ON a = n WHERE n > 2) SELECT n FROM r"), "1 2 4");
case!(recursion_with_left_join, set("WITH RECURSIVE r (n) AS (SELECT 3 UNION ALL SELECT b FROM r LEFT JOIN e ON a = n AND b = 4 WHERE n IS NOT NULL) SELECT n FROM r"), "3 4 NULL");
case!(recursive_limit_skips_the_offset_and_stops, list("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 3 OFFSET 2) SELECT n FROM r"), "3 4 5");
case!(recursive_limit_zero_gives_no_rows, list("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 0) SELECT n FROM r"), "");
case!(recursive_limit_larger_than_the_result, list("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 3 LIMIT 9) SELECT n FROM r"), "1 2 3");
case!(recursive_limit_counts_rows_after_union_drops_duplicates, list("WITH RECURSIVE r (n) AS (SELECT 1 UNION SELECT n % 3 + 1 FROM r LIMIT 5) SELECT n FROM r"), "1 2 3");
case!(recursive_rows_come_children_of_a_row_before_the_next_rows_children, list("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT dn FROM tr JOIN r ON up = n LIMIT 7) SELECT n FROM r"), "1 2 3 4 6 5 7");
case!(recursive_rows_in_order_when_the_name_is_joined_last, list("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT dn FROM tr LEFT JOIN r ON up = n WHERE n IS NOT NULL) SELECT n FROM r"), "1 2 3 4 6 5 7");
case!(a_limit_on_the_reader_stops_endless_recursion, list("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT n FROM r WHERE n % 3 = 0 LIMIT 3 OFFSET 1"), "6 9 12");
case!(a_limit_on_the_reader_with_an_alias, list("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n * 2 FROM r) SELECT x.n FROM r AS x LIMIT 4"), "1 2 4 8");
case!(a_reader_limit_zero_gives_no_rows, list("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT n FROM r LIMIT 0"), "");
case!(a_scalar_subquery_stops_endless_recursion, list("SELECT (WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT n FROM r WHERE n > 4 LIMIT 1)"), "5");
case!(a_reader_limit_keeps_the_order_made, list("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT dn FROM tr JOIN r ON up = n) SELECT n FROM r LIMIT 5"), "1 2 3 4 6");
case!(both_limits_together, list("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 4 OFFSET 1) SELECT n FROM r LIMIT 2 OFFSET 1"), "3 4");
case!(a_grouped_reader_of_a_limited_recursion, list("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 4) SELECT SUM(n) FROM r"), "10");
case!(recursive_before_a_plain_list, list("WITH RECURSIVE x AS (SELECT 1 AS n UNION SELECT 1) SELECT n FROM x"), "1");
case!(a_view_runs_its_query, set("SELECT * FROM heavy"), "1|4 3|7 NULL|2");
case!(a_view_uses_another, set("SELECT name FROM big JOIN p ON id = who"), "ann cy");
case!(a_view_sees_no_with_names, set("WITH o AS (SELECT 1 AS pid, 1 AS qty) SELECT who FROM heavy"), "1 3 NULL");

#[test]
fn a_view_sees_the_data_of_the_moment() {
    let mut c = catalog(DATA);
    c.insert("o", vec![Rc::from([Value::Int(4), Value::text("x"), Value::Int(50)])]).unwrap();
    assert_eq!(set_in(&c, "SELECT who FROM big"), "1 3 4");
}

// The fast ways give the same as the slow ones.
/// Tables of pseudo-random rows, NULLs included.
fn random_catalog() -> Catalog {
    let mut seed = 7u64;
    let mut next = |n: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let mut script = String::new();
    for name in ["r", "s", "q"] {
        script += &format!("CREATE TABLE {} (id INT PRIMARY KEY, x INT, y INT);", name);
        for id in 0..40 {
            let mut value = || match next(8) {
                0 => "NULL".to_string(),
                n => n.to_string(),
            };
            script += &format!("INSERT INTO {} VALUES ({}, {}, {});", name, id, value(), value());
        }
    }
    catalog(&script)
}

fn same(fast: &str, slow: &str) {
    let c = random_catalog();
    let (fast_rows, slow_rows) = (set_in(&c, fast), set_in(&c, slow));
    assert!(fast_rows.len() > 20, "{}: expected rows, came {:?}", fast, fast_rows);
    assert!(fast_rows == slow_rows, "{}\n  expected: {}\n  came:     {}", fast, slow_rows, fast_rows);
}

#[test]
fn a_hash_join_gives_what_a_nested_loop_gives() {
    same("SELECT r.id, s.id FROM r JOIN s ON r.x = s.y AND s.x > 2", "SELECT r.id, s.id FROM r JOIN s ON NOT r.x <> s.y AND s.x > 2");
}

#[test]
fn a_hash_left_join_gives_what_a_nested_loop_gives() {
    same(
        "SELECT r.id, s.id, q.id FROM r LEFT JOIN s ON r.x = s.y AND s.x > r.y LEFT JOIN q ON q.id = s.id WHERE r.y > 2",
        "SELECT r.id, s.id, q.id FROM r LEFT JOIN s ON NOT r.x <> s.y AND s.x > r.y LEFT JOIN q ON NOT q.id <> s.id WHERE r.y > 2",
    );
}

#[test]
fn a_join_in_another_order_gives_the_same() {
    same(
        "SELECT r.id, s.id, q.id FROM r, s, q WHERE r.x = q.x AND q.id = s.y AND s.id > 5",
        "SELECT r.id, s.id, q.id FROM r, s, q WHERE NOT r.x <> q.x AND NOT q.id <> s.y AND s.id > 5",
    );
}

#[test]
fn a_repeated_lookup_gives_what_a_scan_gives() {
    same(
        "SELECT id, (SELECT COUNT(*) FROM s JOIN q ON q.x = s.x WHERE s.y = r.x AND s.id > 3) FROM r",
        "SELECT id, (SELECT COUNT(*) FROM s JOIN q ON NOT q.x <> s.x WHERE NOT s.y <> r.x AND s.id > 3) FROM r",
    );
}

// Rows for UPDATE and DELETE
fn places(filter: &str) -> Vec<u32> {
    let c = catalog(DATA);
    let Some(Ok(Statement::Delete { table, filter })) =
        Parser::new(&format!("DELETE FROM p WHERE {}", filter)).next_statement() else { panic!("no DELETE") };
    let plan = binder::bind_update(&c, &table, &[], &filter).unwrap();
    matching(&table, &plan, &c).unwrap().iter().map(|(p, _)| *p).collect()
}

case!(matching_finds_a_key, places("id = 1 + 1"), vec![1]);
case!(matching_checks_the_rest_for_a_key, places("id = 2 AND name = 'x'"), Vec::<u32>::new());
case!(matching_scans, places("boss = 1 OR p.name = 'di'"), vec![1, 2, 3]);
case!(matching_with_a_false_constant, places("0 AND id > 0"), Vec::<u32>::new());
case!(matching_with_a_subquery, places("id IN (SELECT pid FROM o) AND EXISTS (SELECT 1 FROM o WHERE pid = p.id AND qty > 5)"), vec![2]);

// Indexes: the same rows as without, reading only the rows found
/// `big (id, k, v, t)` of 1,000 rows, with k of 50 values, and `small (x, y)`; with
/// the indexes given, or none.
fn indexed(indexes: &str) -> Catalog {
    let mut script = String::from("CREATE TABLE big (id INT, k INT, v INT, t TEXT); CREATE TABLE small (x INT, y INT);");
    for i in 0..1000 {
        let k = if i % 97 == 0 { "NULL".to_string() } else { (i % 50).to_string() };
        script += &format!("INSERT INTO big VALUES ({}, {}, {}, 't{}');", i, k, i % 7, i % 3);
    }
    script += "INSERT INTO small VALUES (1, 2), (3, 0), (NULL, 1), (3, 5), (60, 1);";
    catalog(&(script + indexes))
}

/// The rows of the query with the indexes, the rows without, and how many rows of
/// `big` the query read with the indexes.
fn with_index(indexes: &str, sql: &str) -> (String, String, usize) {
    let c = indexed(indexes);
    let big = c.table("big").unwrap();
    let before = big.rows_read();
    let rows = set_in(&c, sql);
    // The same tables and views without the indexes.
    let plain: String = indexes.split_inclusive(';').filter(|s| !s.contains("INDEX")).collect();
    (rows, set_in(&indexed(&plain), sql), big.rows_read() - before)
}

fn reads_only(indexes: &str, sql: &str, most: usize) {
    let (fast, slow, read) = with_index(indexes, sql);
    assert!(fast == slow, "{}\n  expected: {}\n  came:     {}", sql, slow, fast);
    assert!(!fast.is_empty(), "{}: no rows", sql);
    assert!(read <= most, "{}: read {} rows of big, at most {} wanted", sql, read, most);
}

const K: &str = "CREATE INDEX bk ON big (k);";

#[test]
fn an_index_finds_the_rows_of_a_literal() {
    reads_only(K, "SELECT id FROM big WHERE k = 3", 20);
}

#[test]
fn an_index_is_used_with_the_literal_on_the_left_and_other_terms() {
    reads_only(K, "SELECT id FROM big WHERE 1 + 2 = k AND v > 2 AND t <> 't1'", 20);
}

#[test]
fn a_multi_column_index_needs_a_term_for_each_column() {
    reads_only("CREATE INDEX bkv ON big (v, k);", "SELECT id FROM big WHERE k = 3 AND v = 3", 10);
    let (_, _, read) = with_index("CREATE INDEX bkv ON big (v, k);", "SELECT id FROM big WHERE k = 3");
    assert_eq!(read, 1000);
}

#[test]
fn a_null_key_finds_no_rows() {
    let (fast, slow, read) = with_index(K, "SELECT id FROM big WHERE k = NULL");
    assert_eq!((fast.as_str(), slow.as_str(), read), ("", "", 0));
}

#[test]
fn an_index_is_used_in_a_join_with_a_column_to_its_left() {
    reads_only(K, "SELECT s.x, b.id FROM small s JOIN big b ON b.k = s.x WHERE s.y > 0", 40);
    reads_only(K, "SELECT s.x, b.id FROM small s LEFT JOIN big b ON b.k = s.x + 1", 80);
}

#[test]
fn an_index_is_used_in_a_correlated_subquery() {
    reads_only(K, "SELECT x, (SELECT COUNT(*) FROM big b WHERE b.k = s.x AND b.v = s.y) FROM small s", 80);
}

#[test]
fn an_index_is_used_in_a_view_and_a_with_query() {
    let view = "CREATE VIEW bv AS SELECT id, k FROM big WHERE k = 4;";
    reads_only(&format!("{}{}", K, view), "SELECT id FROM bv", 20);
    reads_only(K, "WITH w AS (SELECT id FROM big WHERE k = 4) SELECT id FROM w", 20);
    reads_only(K, "SELECT id FROM (SELECT id FROM big WHERE k = 4) q", 20);
}

#[test]
fn a_unique_index_finds_one_row() {
    reads_only("CREATE UNIQUE INDEX bid ON big (id);", "SELECT k FROM big WHERE id = 500", 1);
}

#[test]
fn a_correlated_lookup_without_an_index_reads_the_table_once_or_twice() {
    reads_only("", "SELECT x FROM small s WHERE (SELECT COUNT(*) FROM big b WHERE b.k = s.x) > 0", 2000);
    reads_only("CREATE VIEW bv AS SELECT k, v FROM big;", "SELECT x, (SELECT COUNT(*) FROM bv WHERE bv.k = s.x) FROM small s", 2000);
}

/// The places an UPDATE or DELETE of big finds, and the rows of big it read.
fn big_places(indexes: &str, filter: &str) -> (Vec<u32>, usize) {
    let c = indexed(indexes);
    let Some(Ok(Statement::Delete { table, filter })) =
        Parser::new(&format!("DELETE FROM big WHERE {}", filter)).next_statement() else { panic!("no DELETE") };
    let plan = binder::bind_update(&c, &table, &[], &filter).unwrap();
    let before = c.table("big").unwrap().rows_read();
    let mut places: Vec<u32> = matching(&table, &plan, &c).unwrap().iter().map(|(p, _)| *p).collect();
    places.sort();
    (places, c.table("big").unwrap().rows_read() - before)
}

#[test]
fn matching_finds_rows_through_an_index() {
    let (fast, read) = big_places(K, "k = 7 AND v < 4");
    let (slow, _) = big_places("", "k = 7 AND v < 4");
    assert_eq!((fast == slow, fast.is_empty(), read), (true, false, 20));
}

// Row-level security
const GUARDED: &str = "
    CREATE ROLE r; CREATE USER ann ROLE r; CREATE USER bo;
    CREATE TABLE t (id INT PRIMARY KEY, g INT, own TEXT); CREATE INDEX tg ON t (g);
    INSERT INTO t VALUES (1, 1, 'ann'), (2, 1, 'bo'), (3, 2, 'ann'), (4, 2, 'bo'), (5, 3, 'bo');
    CREATE TABLE o (tid INT, v INT); INSERT INTO o VALUES (1, 10), (2, 20), (3, 30), (9, 90);
    CREATE VIEW v AS SELECT id, g FROM t;
    CREATE POLICY mine ON t TO r USING (own = CURRENT_USER); SET USER ann;";

fn guarded(sql: &str) -> String {
    set_in(&catalog(GUARDED), sql)
}

case!(a_scan_gives_the_rows_the_user_may_read, guarded("SELECT id FROM t"), "1 3");
case!(a_lookup_by_key_finds_no_hidden_row, guarded("SELECT (SELECT g FROM t WHERE id = 1), (SELECT g FROM t WHERE id = 2)"), "1|NULL");
case!(a_lookup_by_an_index_finds_no_hidden_row, guarded("SELECT id FROM t WHERE g = 1"), "1");
case!(aggregates_see_the_readable_rows, guarded("SELECT COUNT(*), MAX(id) FROM t"), "2|3");
case!(a_join_by_key_sees_the_readable_rows, guarded("SELECT v, id FROM o LEFT JOIN t ON id = tid"), "10|1 20|NULL 30|3 90|NULL");
case!(a_join_by_another_column_sees_the_readable_rows, guarded("SELECT v, t.own FROM o JOIN t ON t.id + 0 = o.tid"), "10|ann 30|ann");
case!(a_nested_loop_sees_the_readable_rows, guarded("SELECT x.id, y.id FROM t x JOIN t y ON x.id < y.id"), "1|3");
case!(a_cross_join_sees_the_readable_rows, guarded("SELECT COUNT(*) FROM o, t"), "8");
case!(a_view_runs_as_its_user, guarded("SELECT id FROM v"), "1 3");
case!(a_with_query_sees_the_readable_rows, guarded("WITH x AS (SELECT id FROM t) SELECT id FROM x"), "1 3");
case!(subqueries_see_the_readable_rows, guarded("SELECT tid FROM o WHERE tid IN (SELECT id FROM t) AND EXISTS (SELECT 1 FROM t WHERE id > tid)"), "1");
case!(a_correlated_subquery_sees_the_readable_rows, guarded("SELECT v, (SELECT COUNT(*) FROM t WHERE t.id + 1 > o.tid) FROM o"), "10|2 20|1 30|1 90|0");
case!(a_hidden_row_is_hidden_before_the_where_runs, guarded("SELECT id FROM t WHERE id = 2 OR (SELECT a.id FROM t a WHERE a.own = t.own AND a.id < 3) = 1"), "1 3");
case!(a_user_without_a_role_sees_nothing, { let mut c = catalog(GUARDED); c.set_user("bo"); list_in(&c, "SELECT COUNT(*) FROM t") }, "0");
case!(each_row_is_read_once_under_a_policy, { let c = catalog(GUARDED); list_in(&c, "SELECT id FROM t"); c.table("t").unwrap().rows_read() }, 5);

// 64-bit sums and limits
const BIG: &str = "CREATE TABLE b (g INT, v INT);
    INSERT INTO b VALUES (1, 9223372036854775807), (1, 1), (2, 9223372036854775807), (2, -9223372036854775807), (3, -9223372036854775808), (3, -1);";
case!(sum_past_32_bits_is_exact, list_in(&catalog(BIG), "SELECT SUM(v) FROM b WHERE g = 2 OR v = 1"), "1");
case!(sum_past_the_largest_int_overflows, list_in(&catalog(BIG), "SELECT SUM(v) FROM b WHERE g = 1"), "overflow");
case!(avg_past_the_largest_int_overflows, list_in(&catalog(BIG), "SELECT AVG(v) FROM b WHERE g = 3"), "overflow");
case!(sum_overflows_in_any_group, list_in(&catalog(BIG), "SELECT g, SUM(v) FROM b GROUP BY g HAVING g = 2"), "overflow");
case!(avg_divides_an_exact_total, list_in(&catalog(BIG), "SELECT AVG(v) FROM b WHERE v <> 1"), "0");
case!(count_min_max_of_big_ints, list_in(&catalog(BIG), "SELECT COUNT(v), MIN(v), MAX(v) FROM b"), "6|-9223372036854775808|9223372036854775807");
case!(the_largest_limit_and_offset_are_fine, list("SELECT 1 LIMIT 9223372036854775807 OFFSET 9223372036854775807"), "");
case!(the_largest_limit_keeps_all_rows, list("SELECT 1 UNION ALL SELECT 2 ORDER BY 1 LIMIT 9223372036854775807"), "1 2");
case!(an_order_key_that_overflows_fails, list_in(&catalog(BIG), "SELECT g FROM b ORDER BY v + 1"), "overflow");
