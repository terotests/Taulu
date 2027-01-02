use super::*;
use crate::ast::Statement;
use crate::parser::Parser;

/// Tables `t (a INT, b TEXT)` and `u (a INT, c INT)`, and a view `v (x)` on t.
fn catalog() -> Catalog {
    let mut catalog = Catalog::default();
    let script = "CREATE TABLE t (a INT PRIMARY KEY, b TEXT DEFAULT 'd'); CREATE TABLE u (a INT, c INT);
        CREATE VIEW v (x) AS SELECT a FROM t; CREATE VIEW w AS SELECT 1 AS one FROM v;";
    let mut parser = Parser::new(script);
    while let Some(Ok(statement)) = parser.next_statement() {
        match statement {
            Statement::CreateTable { name, columns, checks, foreign } => {
                let (columns, constraints) = bind_table(&catalog, &name, &columns, &checks, &foreign).unwrap();
                catalog.create_constrained(&name, columns, constraints).unwrap()
            }
            Statement::CreateView { name, columns, query } => {
                catalog.create_view(&name, View { columns, query }).unwrap()
            }
            _ => panic!("not a CREATE"),
        }
    }
    catalog
}

/// Binds a statement; gives the names and types of a query, else nothing.
fn bind_in(catalog: &Catalog, sql: &str) -> Bound<(Vec<String>, Vec<Type>)> {
    let nothing = (Vec::new(), Vec::new());
    match Parser::new(sql).next_statement().unwrap()? {
        Statement::Query(q) => bind_query(catalog, &q).map(|q| (q.names, q.types)),
        Statement::CreateTable { name, columns, checks, foreign } => {
            bind_table(catalog, &name, &columns, &checks, &foreign).map(|_| nothing)
        }
        Statement::CreateView { columns, query, .. } => {
            bind_view(catalog, &View { columns, query }).map(|c| (c.names, c.types))
        }
        Statement::Insert { table, columns, source } => {
            bind_insert(catalog, &table, &columns, &source).map(|_| nothing)
        }
        Statement::Update { table, set, filter } => {
            bind_update(catalog, &table, &set, &filter).map(|_| nothing)
        }
        Statement::Delete { table, filter } => {
            bind_update(catalog, &table, &[], &filter).map(|_| nothing)
        }
        other => panic!("nothing to bind in {:?}", other),
    }
}

fn names(sql: &str) -> String {
    bind_in(&catalog(), sql).map_or_else(|e| e.to_string(), |(names, _)| names.join(","))
}

fn types(sql: &str) -> Bound<Vec<Type>> {
    bind_in(&catalog(), sql).map(|(_, types)| types)
}

/// The statements that do not fail with this kind of error, with what they gave.
fn not_failing(kind: Error, list: &[&str]) -> Vec<String> {
    let catalog = catalog();
    let results = list.iter().map(|sql| (sql, bind_in(&catalog, sql).map(|_| ())));
    results.filter(|(_, r)| *r != Err(kind)).map(|(sql, r)| format!("{}: {:?}", sql, r)).collect()
}

fn failing(list: &[&str]) -> Vec<String> {
    let catalog = catalog();
    let results = list.iter().filter_map(|sql| bind_in(&catalog, sql).err().map(|e| (sql, e)));
    results.map(|(sql, e)| format!("{}: {}", sql, e)).collect()
}

macro_rules! fails {
    ($name:ident, $kind:ident, $($sql:expr),+ $(,)?) => {
        case!($name, not_failing(Error::$kind, &[$($sql),+]), Vec::<String>::new());
    };
}

macro_rules! passes {
    ($name:ident, $($sql:expr),+ $(,)?) => {
        case!($name, failing(&[$($sql),+]), Vec::<String>::new());
    };
}

// Names of output columns
case!(an_alias_names_the_column, names("SELECT a AS Xy, 1 z FROM t"), "xy,z");
case!(a_column_keeps_its_name, names("SELECT A, t.b, (a) FROM t"), "a,b,a");
case!(other_expressions_have_no_name, names("SELECT a + 1, COUNT(*) OVER (), (SELECT 1 AS x) FROM t"), "?,?,?");
case!(star_gives_all_columns_in_order, names("SELECT * FROM t, u"), "a,b,a,c");
case!(star_keeps_the_order_when_joins_are_reordered, names("SELECT * FROM u, t WHERE t.a = 1"), "a,c,a,b");
case!(table_star_gives_the_columns_of_one, names("SELECT x.*, t.a FROM t, u x"), "a,c,a");
case!(set_operations_take_the_first_names, names("SELECT a AS p FROM t UNION SELECT c FROM u"), "p");
case!(a_query_in_from_gives_its_names, names("SELECT * FROM (SELECT a AS q, 1 FROM t) d"), "q,?");
case!(with_columns_are_named_by_the_list, names("WITH x (p, q) AS (SELECT 1, 2) SELECT * FROM x"), "p,q");
case!(view_columns_are_named_by_the_list, names("SELECT * FROM v"), "x");

// Types
case!(types_of_literals, types("SELECT 1, 'a', NULL"), Ok(vec![Type::Int, Type::Text, Type::Any]));
case!(null_takes_the_other_type, types("SELECT COALESCE(NULL, 'a'), CASE WHEN 1 THEN NULL ELSE 2 END"), Ok(vec![Type::Text, Type::Int]));
case!(only_nulls_are_untyped, types("SELECT COALESCE(NULL, NULL), CASE WHEN 1 THEN NULL END, (SELECT NULL), MAX(NULL)"), Ok(vec![Type::Any; 4]));
case!(nullif_has_the_type_of_its_first, types("SELECT NULLIF('a', NULL), NULLIF(NULL, 1)"), Ok(vec![Type::Text, Type::Any]));
case!(concat_gives_text, types("SELECT 1 || 2, 'a' || NULL"), Ok(vec![Type::Text; 2]));
case!(comparisons_give_int, types("SELECT 'a' = 'b', 'a' IN ('b'), 'a' LIKE 'b', NULL IS NULL, EXISTS (SELECT 'a')"), Ok(vec![Type::Int; 5]));
case!(set_operations_unify_null, types("SELECT NULL, 1 UNION SELECT 'a', NULL"), Ok(vec![Type::Text, Type::Int]));
case!(aggregate_types, types("SELECT COUNT(b), MIN(b), MAX(a), AVG(a) FROM t"), Ok(vec![Type::Int, Type::Text, Type::Int, Type::Int]));
case!(window_types, types("SELECT LAG(b) OVER (), FIRST_VALUE(a) OVER (), LEAD(NULL, 1, 'x') OVER (), RANK() OVER () FROM t"),
    Ok(vec![Type::Text, Type::Int, Type::Text, Type::Int]));

passes!(a_recursive_query_may_end_with_limit_and_offset, "WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 3) SELECT n FROM r",
    "WITH RECURSIVE r (n) AS (SELECT 1 UNION SELECT n + 1 FROM r LIMIT 3 OFFSET 2) SELECT n FROM r LIMIT 1");
case!(a_limited_recursive_query_keeps_its_names, names("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 3) SELECT * FROM r"), "n");

// table
fails!(unknown_tables, Table, "SELECT 1 FROM x", "SELECT (SELECT 1 FROM x)", "INSERT INTO x VALUES (1)", "UPDATE x SET a = 1", "DELETE FROM x");
fails!(unknown_qualifiers, Table, "SELECT x.a FROM t", "SELECT x.* FROM t", "SELECT t.a");
fails!(an_alias_hides_the_table_name, Table, "SELECT t.a FROM t x", "SELECT t.* FROM t AS x");
fails!(a_with_name_given_twice, Table, "WITH x AS (SELECT 1), x AS (SELECT 2) SELECT 1");
fails!(a_with_name_is_not_known_before_it, Table, "WITH x AS (SELECT * FROM y), y AS (SELECT 1) SELECT 1", "WITH x AS (SELECT * FROM x) SELECT 1");
fails!(views_take_no_changes, Table, "INSERT INTO v VALUES (1)", "UPDATE v SET x = 1", "DELETE FROM v");
fails!(a_with_name_is_gone_after_its_query, Table, "SELECT (WITH x AS (SELECT 1) SELECT 1), (SELECT 1 FROM x)");

#[test]
fn a_view_of_a_dropped_table_fails() {
    let mut catalog = catalog();
    catalog.drop_table("t").unwrap();
    assert_eq!(["SELECT * FROM v", "SELECT * FROM w"].map(|q| bind_in(&catalog, q)), [Err(Error::Table), Err(Error::Table)]);
}

// column
fails!(unknown_columns, Column, "SELECT x FROM t", "SELECT t.x FROM t", "SELECT a", "SELECT 1 FROM t WHERE x = 1", "SELECT 1 FROM t GROUP BY x", "SELECT 1 FROM t ORDER BY x");
fails!(ambiguous_columns, Column, "SELECT a FROM t, u", "SELECT 1 FROM t JOIN u ON a = 1", "SELECT 1 FROM t, u GROUP BY a");
fails!(unknown_columns_in_changes, Column, "INSERT INTO t (a, x) VALUES (1, 2)", "UPDATE t SET x = 1", "UPDATE t SET a = x", "DELETE FROM t WHERE x = 1", "INSERT INTO t VALUES (a, 'b')");
fails!(on_sees_only_the_sources_so_far, Column, "SELECT 1 FROM t JOIN v ON c = 1 JOIN u ON 1");
fails!(from_queries_do_not_see_their_neighbours, Column, "SELECT 1 FROM t, (SELECT b) d");
fails!(a_nearer_table_hides_the_outer_one, Column, "SELECT (SELECT x.b FROM u x) FROM t x");
fails!(aliases_are_not_known_in_where_or_over, Column, "SELECT a AS z FROM t WHERE z = 1", "SELECT a AS z, RANK() OVER (ORDER BY z) FROM t");
fails!(order_by_expressions_see_no_alias, Column, "SELECT a AS z FROM t ORDER BY z + 1");
fails!(set_operations_order_by_output_only, Column, "SELECT a AS z FROM t UNION SELECT 1 ORDER BY a");
fails!(with_and_views_see_no_outer_column, Column, "SELECT (WITH x AS (SELECT b) SELECT 1 FROM x) FROM t", "SELECT (SELECT 1 FROM (WITH x AS (SELECT b) SELECT 1 FROM x) y) FROM t");
passes!(ambiguity_is_within_one_query, "SELECT (SELECT a FROM u) FROM t", "SELECT (SELECT b FROM u) FROM t", "SELECT t.a, u.a FROM t, u");
passes!(from_queries_see_the_enclosing_query, "SELECT (SELECT MAX(z) FROM (SELECT b AS z FROM u) d) FROM t");
passes!(order_by_knows_aliases_and_columns, "SELECT a AS z FROM t ORDER BY z, b, a + 1, t.a");

// type
fails!(arithmetic_needs_ints, Type, "SELECT b + 1 FROM t", "SELECT 1 * 'a'", "SELECT -'a'", "SELECT 'a' % NULL");
fails!(comparisons_need_one_type, Type, "SELECT a = b FROM t", "SELECT 1 IN (1, 'a')", "SELECT 1 BETWEEN NULL AND 'a'", "SELECT 1 IN (SELECT 'a')", "SELECT NULL IN (1, 'a')");
fails!(conditions_are_ints, Type, "SELECT 1 FROM t WHERE b", "SELECT 1 FROM t HAVING 'a'", "SELECT 1 FROM t JOIN u ON b", "SELECT CASE WHEN 'a' THEN 1 END", "SELECT NOT 'a'", "SELECT 1 AND 'a'", "SELECT 'a' OR 1", "DELETE FROM t WHERE b");
fails!(like_needs_texts, Type, "SELECT 1 LIKE 'a'", "SELECT 'a' LIKE 1");
fails!(case_results_have_one_type, Type, "SELECT CASE WHEN 1 THEN 1 ELSE 'a' END", "SELECT CASE 1 WHEN 'a' THEN 1 END", "SELECT CASE WHEN 1 THEN 1 WHEN 2 THEN 'a' END");
fails!(arguments_of_functions, Type, "SELECT LENGTH(1)", "SELECT UPPER(1)", "SELECT LOWER(1)", "SELECT ABS('a')", "SELECT SUBSTR('a', 'b', 1)", "SELECT SUBSTR(1, 1, 1)", "SELECT COALESCE(1, 'a')", "SELECT NULLIF(1, 'a')");
fails!(arguments_of_aggregates, Type, "SELECT SUM(b) FROM t", "SELECT AVG(b) FROM t", "SELECT SUM(b) OVER () FROM t");
fails!(lag_default_has_the_type_of_its_value, Type, "SELECT LAG(a, 1, 'x') OVER () FROM t", "SELECT LEAD(b, 1, 0) OVER () FROM t");
fails!(changes_have_the_type_of_the_column, Type, "INSERT INTO t VALUES ('a', 'b')", "INSERT INTO t (b) SELECT a FROM t", "UPDATE t SET a = b", "CREATE TABLE x (a INT DEFAULT 'a')", "CREATE TABLE x (a TEXT DEFAULT -1)", "CREATE TABLE x (a TEXT DEFAULT -'a')");
fails!(set_operations_need_equal_types, Type, "SELECT 1 UNION SELECT 'a'", "SELECT NULL UNION SELECT 1 UNION SELECT 'a'");
fails!(a_recursive_step_has_the_types_of_the_first, Type, "WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT 'a' FROM r) SELECT 1");
passes!(null_fits_everywhere, "SELECT NULL + 1, NULL || 'a', LENGTH(NULL), NULL = 'a', NOT NULL, SUM(NULL), -NULL", "INSERT INTO t VALUES (NULL, NULL)", "INSERT INTO t SELECT NULL, NULL", "CREATE TABLE x (a INT DEFAULT NULL)");

// aggregate
fails!(aggregates_in_the_wrong_place, Aggregate, "SELECT 1 FROM t WHERE COUNT(*) > 1", "SELECT 1 FROM t JOIN u ON COUNT(*) > 1", "SELECT 1 FROM t GROUP BY COUNT(*)", "UPDATE t SET a = COUNT(*)", "DELETE FROM t WHERE MAX(a) = 1", "INSERT INTO t VALUES (COUNT(*), 'a')");
fails!(nested_aggregates, Aggregate, "SELECT SUM(COUNT(*)) FROM t", "SELECT MAX(1 + MIN(a)) FROM t");
fails!(columns_that_are_not_grouped, Aggregate, "SELECT a, COUNT(*) FROM t", "SELECT b FROM t GROUP BY a", "SELECT * FROM t GROUP BY a", "SELECT a FROM t GROUP BY a HAVING b = 'x'", "SELECT a FROM t GROUP BY a ORDER BY b", "SELECT a FROM t HAVING 1", "SELECT a FROM t ORDER BY COUNT(*)");
fails!(a_subquery_sees_only_grouped_columns, Aggregate, "SELECT (SELECT b) FROM t GROUP BY a");
fails!(windows_in_the_wrong_place, Aggregate, "SELECT 1 FROM t WHERE RANK() OVER () = 1", "SELECT 1 FROM t JOIN u ON COUNT(*) OVER () = 1", "SELECT 1 FROM t GROUP BY RANK() OVER ()", "SELECT 1 FROM t HAVING RANK() OVER () = 1", "UPDATE t SET a = RANK() OVER ()", "INSERT INTO t VALUES (RANK() OVER (), 'a')");
fails!(windows_inside_others, Aggregate, "SELECT SUM(RANK() OVER ()) FROM t", "SELECT SUM(RANK() OVER ()) OVER () FROM t", "SELECT RANK() OVER (ORDER BY RANK() OVER ()) FROM t", "SELECT RANK() OVER (PARTITION BY COUNT(*) OVER ()) FROM t");
fails!(windows_of_groups_see_grouped_columns, Aggregate, "SELECT RANK() OVER (ORDER BY b) FROM t GROUP BY a", "SELECT SUM(a) OVER (), COUNT(*) FROM t");
passes!(grouped_columns_in_expressions, "SELECT a + 1, t.a, COUNT(*) + a FROM t GROUP BY a HAVING a > 1 AND MIN(b) = 'x' ORDER BY a * 2, SUM(a)", "SELECT (SELECT c FROM u WHERE u.a = t.a) FROM t GROUP BY a", "SELECT SUM((SELECT LENGTH(b))) FROM t");
passes!(an_aggregate_belongs_to_its_own_query, "SELECT b FROM t WHERE a = (SELECT MAX(a) FROM u)", "SELECT SUM((SELECT COUNT(*) FROM u)) FROM t");
passes!(windows_over_groups_may_use_aggregates, "SELECT a, SUM(COUNT(*)) OVER (ORDER BY MAX(b), a) FROM t GROUP BY a");
passes!(a_window_alone_does_not_group, "SELECT a, b, COUNT(*) OVER () FROM t");

// arity
fails!(number_of_values, Arity, "INSERT INTO t VALUES (1)", "INSERT INTO t (a) VALUES (1, 'b')", "INSERT INTO t VALUES (1, 'a'), (2)", "INSERT INTO t SELECT 1");
fails!(columns_of_set_operations, Arity, "SELECT 1 UNION SELECT 1, 2", "WITH RECURSIVE r AS (SELECT 1 UNION SELECT 1, 2 FROM r) SELECT 1");
fails!(columns_of_subqueries, Arity, "SELECT (SELECT 1, 2)", "SELECT 1 IN (SELECT 1, 2)", "SELECT (SELECT * FROM t)");
fails!(number_of_arguments, Arity, "SELECT LENGTH('a', 'b')", "SELECT SUBSTR('a', 1)", "SELECT COALESCE(1)", "SELECT NULLIF(1)", "SELECT ABS()", "SELECT COUNT()", "SELECT SUM(1, 2)", "SELECT MAX()");
fails!(number_of_window_arguments, Arity, "SELECT ROW_NUMBER(1) OVER ()", "SELECT RANK(1) OVER ()", "SELECT NTILE() OVER ()", "SELECT LAG() OVER ()", "SELECT LEAD(1, 1, 1, 1) OVER ()", "SELECT FIRST_VALUE() OVER ()", "SELECT SUM() OVER ()");
fails!(order_by_position_out_of_range, Arity, "SELECT a FROM t ORDER BY 2", "SELECT a FROM t ORDER BY 0", "SELECT 1 UNION SELECT 2 ORDER BY 3");
fails!(length_of_column_lists, Arity, "WITH x (p) AS (SELECT 1, 2) SELECT 1", "WITH RECURSIVE r (p, q) AS (SELECT 1 UNION SELECT 1 FROM r) SELECT 1", "CREATE VIEW x (p, q) AS SELECT 1");
passes!(exists_takes_any_number_of_columns, "SELECT EXISTS (SELECT 1, 2)", "SELECT EXISTS (SELECT * FROM t)");

// WITH and views
fails!(an_unused_with_is_checked, Column, "WITH x AS (SELECT nope FROM t) SELECT 1");
fails!(a_view_is_checked_when_created, Column, "CREATE VIEW x AS SELECT nope FROM t");
passes!(with_names_are_seen_inside_and_after, "WITH x AS (SELECT 1 AS p), y AS (SELECT p FROM x) SELECT (SELECT p FROM y) FROM (SELECT p FROM x) d");
case!(a_with_name_hides_a_table, names("WITH t AS (SELECT 1 AS z) SELECT * FROM t"), "z");
case!(inside_its_query_a_with_name_is_the_outer_one, names("WITH t AS (SELECT * FROM t) SELECT * FROM t"), "a,b");
case!(a_view_does_not_see_with_names, names("WITH t AS (SELECT 'x' AS z) SELECT * FROM v"), "x");

// Plans
fn plan(sql: &str) -> Query {
    match Parser::new(sql).next_statement() {
        Some(Ok(Statement::Query(q))) => bind_query(&catalog(), &q).unwrap(),
        other => panic!("expected a query, came {:?}", other),
    }
}

/// For each step its source, its number of keys, and whether a UNIQUE column finds its rows.
fn steps(sql: &str) -> Vec<(usize, usize, bool)> {
    plan(sql).first.joins.steps.iter().map(|s| (s.source, s.keys.len(), s.lookup.is_some())).collect()
}

case!(an_equality_in_on_is_a_key, steps("SELECT 1 FROM u JOIN u x ON u.a = x.c"), vec![(0, 0, false), (1, 1, false)]);
case!(an_equality_in_where_is_a_key, steps("SELECT 1 FROM u, u x WHERE x.c = u.a AND u.c = x.a"), vec![(0, 0, false), (1, 2, false)]);
case!(a_left_join_has_keys_too, steps("SELECT 1 FROM u LEFT JOIN u x ON u.a = x.c AND u.a > 1"), vec![(0, 0, false), (1, 1, false)]);
case!(a_primary_key_finds_its_row, steps("SELECT 1 FROM t WHERE 5 = a"), vec![(0, 1, true)]);
case!(a_primary_key_finds_its_row_in_a_join, steps("SELECT 1 FROM u JOIN t ON t.a = u.c"), vec![(0, 0, false), (1, 1, true)]);
case!(a_source_found_by_its_key_goes_first, steps("SELECT 1 FROM u, t WHERE t.a = 5 AND t.a = u.a"), vec![(1, 1, true), (0, 1, false)]);
case!(where_gives_no_keys_to_a_left_join, steps("SELECT 1 FROM u LEFT JOIN t ON 1 WHERE t.a = 1"), vec![(0, 0, false), (1, 0, false)]);
case!(sources_without_a_key_wait, steps("SELECT 1 FROM u, u x, u y WHERE u.a = y.a AND y.c = x.c"), vec![(0, 0, false), (2, 1, false), (1, 1, false)]);

// CREATE INDEX: the errors in their order
fn index_in(name: &str, table: &str, columns: &[&str]) -> Bound<Vec<usize>> {
    let mut c = catalog();
    c.create_index("ix", "u", vec![1], false, true).unwrap();
    let columns: Vec<String> = columns.iter().map(|c| c.to_string()).collect();
    bind_index(&c, name, table, &columns)
}
case!(an_index_gives_the_places_of_its_columns, index_in("i", "u", &["c", "a"]), Ok(vec![1, 0]));
case!(an_index_may_not_have_the_name_of_a_table, index_in("u", "nope", &["zz"]), Err(Error::Table));
case!(an_index_may_not_have_the_name_of_a_view, index_in("v", "u", &["a"]), Err(Error::Table));
case!(an_index_may_not_have_the_name_of_an_index, index_in("ix", "u", &["a"]), Err(Error::Table));
case!(an_index_of_an_unknown_table_is_table_before_column, index_in("i", "nope", &["zz"]), Err(Error::Table));
case!(an_index_of_a_view_is_table, index_in("i", "v", &["x"]), Err(Error::Table));
case!(an_index_of_an_unknown_column_is_column, index_in("i", "u", &["a", "zz"]), Err(Error::Column));
case!(an_index_may_not_list_a_column_twice, index_in("i", "u", &["a", "c", "a"]), Err(Error::Column));
case!(an_index_name_is_no_source, { let mut c = catalog(); c.create_index("ix", "u", vec![0], false, true).unwrap(); bind_in(&c, "SELECT * FROM ix").map(|_| ()) }, Err(Error::Table));

#[test]
fn an_index_makes_a_lookup_of_its_keys() {
    let mut c = catalog();
    c.create_index("ix", "u", vec![1, 0], false, true).unwrap();
    let Statement::Query(q) = Parser::new("SELECT * FROM u WHERE a = 1 AND 2 = c").next_statement().unwrap().unwrap() else { panic!() };
    let plan = bind_query(&c, &q).unwrap();
    assert_eq!(plan.first.joins.steps[0].lookup, Some(Lookup::Index { index: 0, keys: vec![1, 0], unique: false }));
}

#[test]
fn an_index_with_a_column_without_a_key_is_not_used() {
    let mut c = catalog();
    c.create_index("ix", "u", vec![0, 1], false, true).unwrap();
    let Statement::Query(q) = Parser::new("SELECT * FROM u WHERE a = 1 AND c > 2").next_statement().unwrap().unwrap() else { panic!() };
    assert_eq!(bind_query(&c, &q).unwrap().first.joins.steps[0].lookup, None);
}

// Policies and CURRENT_USER
/// What a policy `p` on the table for the role `r` with the condition gives.
fn policy(table: &str, roles: &[&str], cond: &str) -> String {
    let mut c = catalog();
    c.create_role("r").unwrap();
    let sql = format!("CREATE POLICY p ON {} TO {} USING ({})", table, roles.join(", "), cond);
    let Some(Ok(Statement::CreatePolicy { name, table, roles, cond, .. })) = Parser::new(&sql).next_statement() else {
        return "no policy".to_string();
    };
    bind_policy(&c, &name, &table, &roles, &cond).map_or_else(|e| e.to_string(), |_| "ok".to_string())
}

/// The kinds of errors of conditions on `t`.
fn conditions(list: &[&str]) -> Vec<String> {
    list.iter().map(|cond| policy("t", &["r"], cond)).collect()
}

case!(conditions_of_policies, conditions(&["a = 1", "t.b = CURRENT_USER", "NULL", "CASE WHEN a > 1 THEN LENGTH(b) END", "b LIKE 'x%' OR a IN (1, 2)"]), ["ok"; 5]);
case!(an_aggregate_in_a_policy, conditions(&["COUNT(*) > 1", "SUM(a)", "ROW_NUMBER() OVER () = 1"]), ["aggregate"; 3]);
case!(a_subquery_in_a_policy, conditions(&["(SELECT 1)", "EXISTS (SELECT 1)", "a IN (SELECT 1)", "a = 1 AND COALESCE(1, (SELECT 1))"]), ["syntax"; 4]);
case!(an_unknown_column_in_a_policy, conditions(&["zz", "t.zz = 1"]), ["column"; 2]);
case!(a_policy_must_be_int, conditions(&["b", "a + b", "CURRENT_USER"]), ["type"; 3]);
case!(another_table_in_a_policy, conditions(&["u.c = 1"]), ["table"]);
case!(a_policy_needs_a_table_and_known_roles, [policy("nope", &["r"], "1"), policy("v", &["r"], "1"), policy("taulu_pending", &["r"], "1"), policy("t", &["r", "q"], "1")], ["table"; 4]);
case!(current_user_is_a_text_without_a_name, (names("SELECT CURRENT_USER"), types("SELECT CURRENT_USER")), ("?".to_string(), Ok(vec![Type::Text])));
fails!(current_user_is_no_int, Type, "SELECT CURRENT_USER + 1", "SELECT 1 WHERE CURRENT_USER");
passes!(current_user_needs_no_group, "SELECT a, CURRENT_USER, COUNT(*) FROM t GROUP BY a");
fails!(the_engines_tables_are_read_only, Table, "INSERT INTO taulu_pending VALUES (1, 'a')", "UPDATE taulu_rejected SET n = 1", "DELETE FROM taulu_pending");
case!(the_engines_tables_can_be_read, (names("SELECT * FROM taulu_pending"), names("SELECT * FROM taulu_rejected")), ("n,sql".to_string(), "n,reason,sql".to_string()));
case!(no_index_on_the_engines_tables, bind_index(&catalog(), "i", "taulu_pending", &["n".to_string()]), Err(Error::Table));

// 64-bit integers
fails!(an_order_by_position_of_the_largest_int_is_out_of_range, Arity, "SELECT a FROM t ORDER BY 9223372036854775807");
case!(the_smallest_int_in_order_by_is_a_value, names("SELECT a FROM t ORDER BY -9223372036854775808"), "a");
case!(the_smallest_int_is_an_int, types("SELECT -9223372036854775808"), Ok(vec![Type::Int]));

// CHECK and foreign keys
passes!(checks_and_foreign_keys_that_fit,
    "CREATE TABLE n (x INT CHECK (x > 0 AND n.x < LENGTH('ab')), y INT REFERENCES t, CHECK (y IS NULL OR x < y), FOREIGN KEY (y) REFERENCES t (a))",
    "CREATE TABLE n (id INT PRIMARY KEY, up INT REFERENCES n ON DELETE CASCADE, s TEXT UNIQUE, r TEXT REFERENCES n (s))",
    "CREATE TABLE n (x INT CHECK (CASE WHEN x > 1 THEN 1 ELSE NULL END), y TEXT CHECK (y LIKE 'a%'), z INT CHECK (COALESCE(z, 0) >= 0))");
fails!(a_check_on_an_unknown_column, Column, "CREATE TABLE n (x INT CHECK (y > 0))", "CREATE TABLE n (x INT, CHECK (zz IS NULL))");
fails!(a_check_that_is_not_int, Type, "CREATE TABLE n (x TEXT CHECK (x))", "CREATE TABLE n (x INT CHECK (x || 'a'))", "CREATE TABLE n (x INT CHECK (x = 'a'))");
fails!(a_check_with_an_aggregate_or_window_function, Aggregate, "CREATE TABLE n (x INT CHECK (COUNT(*) > 0))", "CREATE TABLE n (x INT CHECK (ROW_NUMBER() OVER () > 0))");
fails!(a_check_with_a_subquery, Syntax, "CREATE TABLE n (x INT CHECK (x IN (SELECT a FROM t)))", "CREATE TABLE n (x INT CHECK (EXISTS (SELECT 1)))", "CREATE TABLE n (x INT CHECK ((SELECT 1) = x))");
fails!(a_parent_that_is_no_table, Table, "CREATE TABLE n (x INT REFERENCES nope)", "CREATE TABLE n (x INT REFERENCES v)", "CREATE TABLE n (x INT REFERENCES taulu_pending)");
fails!(foreign_key_columns_that_do_not_fit, Column,
    "CREATE TABLE n (x INT, FOREIGN KEY (y) REFERENCES t)",
    "CREATE TABLE n (x INT REFERENCES t (zz))",
    "CREATE TABLE n (x INT, y INT, FOREIGN KEY (x, x) REFERENCES u (a, c))",
    "CREATE TABLE n (x INT REFERENCES t (a, b))",
    "CREATE TABLE n (x INT REFERENCES u)",
    "CREATE TABLE n (x INT REFERENCES n)",
    "CREATE TABLE n (x INT, y TEXT, FOREIGN KEY (x, y) REFERENCES t)");
fails!(a_child_column_of_another_type, Type, "CREATE TABLE n (x TEXT REFERENCES t)", "CREATE TABLE n (x INT REFERENCES n (y), y TEXT UNIQUE)");
fails!(parent_columns_that_are_no_key, Constraint, "CREATE TABLE n (x INT REFERENCES u (a))", "CREATE TABLE n (x TEXT REFERENCES t (b))", "CREATE TABLE n (x INT REFERENCES n (x))");
fails!(a_missing_parent_comes_before_other_foreign_key_errors, Table, "CREATE TABLE n (x TEXT REFERENCES t (zz), y INT REFERENCES nope)");
fails!(a_column_error_comes_before_a_type_error, Column, "CREATE TABLE n (x TEXT REFERENCES t, y INT REFERENCES t (zz))");
fails!(a_type_error_comes_before_a_key_error, Type, "CREATE TABLE n (x INT REFERENCES u (a), y TEXT REFERENCES t)");
fails!(a_taken_name_comes_first, Table, "CREATE TABLE t (x INT CHECK (y))", "CREATE TABLE v (x INT REFERENCES u (a))");

fn foreign_of(sql: &str) -> Bound<Vec<(Vec<usize>, String, Vec<usize>, ast::Action, ast::Action)>> {
    let Ok(Statement::CreateTable { name, columns, checks, foreign }) = Parser::new(sql).next_statement().unwrap() else { panic!("not a CREATE TABLE") };
    let (_, constraints) = bind_table(&catalog(), &name, &columns, &checks, &foreign)?;
    Ok(constraints.foreign.into_iter().map(|k| (k.columns, k.parent, k.parent_columns, k.on_delete, k.on_update)).collect())
}

case!(a_foreign_key_without_parent_columns_refers_to_the_primary_key, foreign_of("CREATE TABLE n (p INT, q INT, x INT, FOREIGN KEY (x) REFERENCES t ON UPDATE SET NULL)"), Ok(vec![(vec![2], "t".to_string(), vec![0], ast::Action::NoAction, ast::Action::SetNull)]));
case!(a_foreign_key_may_refer_to_its_own_table, foreign_of("CREATE TABLE n (id INT PRIMARY KEY, up INT REFERENCES n ON DELETE CASCADE)"), Ok(vec![(vec![1], "n".to_string(), vec![0], ast::Action::Cascade, ast::Action::NoAction)]));

// VACUUM: a CREATE TABLE of the file
fn from_file(sql: &str) -> Bound<Vec<String>> {
    let Ok(Statement::CreateTable { name, columns, checks, foreign }) = Parser::new(sql).next_statement().unwrap() else { panic!("not a CREATE TABLE") };
    let (_, constraints) = bind_table_from_file(&catalog(), &name, &columns, &checks, &foreign)?;
    Ok(constraints.foreign.into_iter().map(|k| k.parent).collect())
}
case!(a_table_of_the_file_keeps_the_foreign_keys_that_fit, from_file("CREATE TABLE n (id INT PRIMARY KEY, x INT REFERENCES t, up INT REFERENCES n)"), Ok(vec!["t".to_string(), "n".to_string()]));
case!(a_table_of_the_file_leaves_out_a_parent_that_is_not_there, from_file("CREATE TABLE n (x INT REFERENCES later, y INT REFERENCES t, z INT REFERENCES v)"), Ok(vec!["t".to_string()]));
case!(a_table_of_the_file_still_needs_a_free_name, from_file("CREATE TABLE t (x INT REFERENCES later)"), Err(Error::Table));

// Parameters
fn with_values(sql: &str, values: &[Value]) -> Bound<(Vec<String>, Vec<Type>)> {
    match Parser::with_values(sql, values.to_vec()).next_statement().unwrap()? {
        Statement::Query(q) => bind_query(&catalog(), &q).map(|q| (q.names, q.types)),
        Statement::Insert { table, columns, source } => {
            bind_insert(&catalog(), &table, &columns, &source).map(|_| (Vec::new(), Vec::new()))
        }
        other => panic!("nothing to bind in {:?}", other),
    }
}

case!(
    a_parameter_has_the_type_of_its_value,
    with_values("SELECT ?, ?, ?", &[Value::Int(1), Value::text("a"), Value::Null]).map(|(_, t)| t),
    Ok(vec![Type::Int, Type::Text, Type::Any])
);
case!(a_parameter_of_the_wrong_type_is_a_type_error, with_values("SELECT ? + 1", &[Value::text("a")]), Err(Error::Type));
case!(an_inserted_parameter_of_the_wrong_type_is_a_type_error, with_values("INSERT INTO t VALUES (?, 'x')", &[Value::text("a")]), Err(Error::Type));
case!(a_null_parameter_fits_everywhere, with_values("SELECT b FROM t WHERE a = ? AND b LIKE ?", &[Value::Null, Value::Null]).is_ok(), true);
case!(a_parameter_is_named_by_its_alias_or_question_mark, with_values("SELECT ?, ? AS x", &[Value::Int(1), Value::Int(2)]).map(|(n, _)| n.join(",")), Ok("?,x".to_string()));
case!(an_integer_parameter_in_order_by_is_no_column_position, with_values("SELECT a FROM t ORDER BY ?", &[Value::Int(5)]).is_ok(), true);
