use ranger::prelude::*;

use crate::ast::Statement;
use crate::binder::Binder;
use crate::catalog::{Catalog, Column};
use crate::parser::Parser;
use std::rc::Rc;

use crate::ast::Expr;
use crate::catalog::Policy;
use crate::plan::{Access, Guard, PExpr, PQuery, PSource};
use crate::value::{Ty, Value};

fn column(name: &str, ty: Ty, unique: bool) -> Column {
    Column { name: name.to_string(), ty: ty, not_null: false, unique: unique, default: Value::Null }
}

/// t (id INT UNIQUE, a INT, s TEXT), u (id INT UNIQUE, b INT), view v (x) of t.a.
fn catalog() -> Catalog {
    let mut c = Catalog::new();
    c.create_table("t", vec![column("id", Ty::Int, true), column("a", Ty::Int, false), column("s", Ty::Text, false)]);
    c.create_table("u", vec![column("id", Ty::Int, true), column("b", Ty::Int, false)]);
    if let Ok(Statement::CreateView(v)) = Parser::new("CREATE VIEW v (x) AS SELECT a FROM t;").statement() {
        c.create_view("v", vec!["x".to_string()], v.query);
    }
    c
}

fn bind(src: &str) -> Result<PQuery, string> {
    match Parser::new(src).statement()? {
        Statement::Select(q) => Binder::new().query(&catalog(), &q),
        _ => Err("not a query".to_string()),
    }
}

/// `ok`, or the kind of the error that checking the statement finds.
fn check(src: &str) -> string {
    check_on(&catalog(), src)
}

fn check_on(c: &Catalog, src: &str) -> string {
    let cat = c;
    let mut b = Binder::new();
    let s = match Parser::new(src).statement() {
        Ok(s) => s,
        Err(e) => return e,
    };
    let failed = match &s {
        Statement::Select(q) => b.query(&cat, q).err(),
        Statement::Insert(i) => b.insert(&cat, i).err(),
        Statement::Update(u) => b.change(&cat, &u.table, &u.cond, &u.sets).err(),
        Statement::Delete(d) => b.change(&cat, &d.table, &d.cond, &vec![]).err(),
        Statement::CreateTable(c) => b.table_columns(c).err(),
        Statement::CreateView(v) => b.view(&cat, &v.cols, &v.query).err(),
        Statement::CreateIndex(i) => b.index(&cat, i).err(),
        Statement::DropIndex(n) => b.drop_index(&cat, n).err(),
        _ => None,
    };
    match failed {
        Some(e) => e,
        None => "ok".to_string(),
    }
}

/// The output columns as `name:Type`.
fn cols(src: &str) -> string {
    match bind(src) {
        Ok(q) => {
            let mut out: Vec<string> = Vec::new();
            for c in q.cols.iter() {
                out.push(format!("{}:{:?}", c.name, c.ty));
            }
            out.join(" ")
        }
        Err(e) => e,
    }
}

/// A source of a query as its key index, and the numbers of pairs, filters,
/// other join conditions and conditions after a LEFT JOIN.
fn source(q: &PQuery, i: usize) -> string {
    let s: &PSource = &q.parts[0].select.sources[i];
    format!("key{} pairs{} filter{} on{} after{}", s.key, s.pairs.len(), s.filter.len(), s.on.len(), s.after.len())
}

fn sources(src: &str) -> string {
    match bind(src) {
        Ok(q) => {
            let mut out: Vec<string> = Vec::new();
            for i in 0..q.parts[0].select.sources.len() {
                out.push(source(&q, i));
            }
            out.join(", ")
        }
        Err(e) => e,
    }
}

// ---- output names

#[test]
fn a_column_gives_its_name_to_the_output() {
    assert_eq!(cols("SELECT A, t.S FROM t;"), "a:Int s:Text");
}

#[test]
fn an_alias_names_the_output() {
    assert_eq!(cols("SELECT a AS X, 1 y FROM t;"), "x:Int y:Int");
}

#[test]
fn another_expression_has_no_name() {
    assert_eq!(cols("SELECT a + 1, COUNT(*) OVER () FROM t;"), "?:Int ?:Int");
}

#[test]
fn a_star_gives_the_columns_of_all_sources_in_order() {
    assert_eq!(cols("SELECT * FROM u, t;"), "id:Int b:Int id:Int a:Int s:Text");
}

#[test]
fn a_table_star_gives_the_columns_of_one_source() {
    assert_eq!(cols("SELECT x.* FROM t, u x;"), "id:Int b:Int");
}

#[test]
fn set_operations_take_the_names_of_the_first_select() {
    assert_eq!(cols("SELECT a FROM t UNION SELECT b FROM u;"), "a:Int");
}

#[test]
fn a_column_list_names_the_columns_of_with() {
    assert_eq!(cols("WITH w (p, q) AS (SELECT 1, s FROM t) SELECT * FROM w;"), "p:Int q:Text");
}

#[test]
fn a_view_has_the_names_of_its_column_list() {
    assert_eq!(cols("SELECT * FROM v;"), "x:Int");
}

// ---- types

#[test]
fn comparisons_and_logic_give_int() {
    assert_eq!(cols("SELECT s = 'a', s IS NULL, s LIKE 'a', NOT 1, EXISTS (SELECT 1) FROM t;"), "?:Int ?:Int ?:Int ?:Int ?:Int");
}

#[test]
fn concatenation_takes_any_type_and_gives_text() {
    assert_eq!(cols("SELECT 1 || 2, s || a, NULL || NULL FROM t;"), "?:Text ?:Text ?:Text");
}

#[test]
fn null_is_untyped_until_it_meets_a_type() {
    assert_eq!(cols("SELECT NULL, COALESCE(NULL, NULL), CASE WHEN 1 THEN NULL END, COALESCE(NULL, 'a'), NULLIF(NULL, 1), -NULL;"), "?:Any ?:Any ?:Any ?:Text ?:Any ?:Int");
}

#[test]
fn null_in_a_set_operation_takes_the_other_type() {
    assert_eq!(cols("SELECT NULL UNION SELECT 'a' UNION SELECT NULL;"), "?:Text");
}

#[test]
fn null_fits_every_operand() {
    assert_eq!(check("SELECT NULL + 1, NULL = 'a', LENGTH(NULL), SUM(NULL), a IN (NULL), s IN (NULL) FROM t GROUP BY a, s;"), "ok");
}

#[test]
fn min_and_max_have_the_type_of_their_argument() {
    assert_eq!(cols("SELECT MIN(s), MAX(a), COUNT(s), SUM(a), AVG(a) FROM t;"), "?:Text ?:Int ?:Int ?:Int ?:Int");
}

#[test]
fn window_functions_have_the_type_of_their_argument_or_int() {
    assert_eq!(cols("SELECT LAG(s) OVER (), FIRST_VALUE(s) OVER (), LAST_VALUE(a) OVER (), RANK() OVER () FROM t;"), "?:Text ?:Text ?:Int ?:Int");
}

// ---- error: table

#[test]
fn an_unknown_table_is_a_table_error() {
    assert_eq!(check("SELECT 1 FROM nope;"), "table");
}

#[test]
fn an_unknown_qualifier_is_a_table_error() {
    assert_eq!((check("SELECT x.a FROM t;"), check("SELECT x.* FROM t;")), ("table".to_string(), "table".to_string()));
}

#[test]
fn a_table_with_an_alias_is_known_only_by_the_alias() {
    assert_eq!((check("SELECT t.a FROM t k;"), check("SELECT k.a FROM t k;")), ("table".to_string(), "ok".to_string()));
}

#[test]
fn changing_an_unknown_table_is_a_table_error() {
    assert_eq!((check("INSERT INTO nope VALUES (1);"), check("UPDATE nope SET a = 1;"), check("DELETE FROM nope;")), ("table".to_string(), "table".to_string(), "table".to_string()));
}

#[test]
fn changing_a_view_is_a_table_error() {
    assert_eq!((check("INSERT INTO v VALUES (1);"), check("UPDATE v SET x = 1;"), check("DELETE FROM v;")), ("table".to_string(), "table".to_string(), "table".to_string()));
}

#[test]
fn a_name_twice_in_with_is_a_table_error() {
    assert_eq!(check("WITH w AS (SELECT 1), w AS (SELECT 2) SELECT 3;"), "table");
}

#[test]
fn a_view_of_a_dropped_table_is_a_table_error() {
    let mut cat = catalog();
    cat.drop_name("t");
    let got = match Parser::new("SELECT * FROM v;").statement() {
        Ok(Statement::Select(q)) => Binder::new().query(&cat, &q).err(),
        _ => None,
    };
    assert_eq!(got, Some("table".to_string()));
}

// ---- error: column

#[test]
fn an_unknown_column_is_a_column_error() {
    assert_eq!((check("SELECT x FROM t;"), check("SELECT t.x FROM t;"), check("SELECT a;")), ("column".to_string(), "column".to_string(), "column".to_string()));
}

#[test]
fn a_name_that_fits_two_sources_is_a_column_error() {
    assert_eq!((check("SELECT id FROM t, u;"), check("SELECT t.id, b FROM t, u;")), ("column".to_string(), "ok".to_string()));
}

#[test]
fn values_see_no_columns() {
    assert_eq!(check("INSERT INTO u VALUES (b, 1);"), "column");
}

#[test]
fn unknown_columns_of_insert_and_update_are_column_errors() {
    assert_eq!((check("INSERT INTO u (x) VALUES (1);"), check("UPDATE u SET x = 1;")), ("column".to_string(), "column".to_string()));
}

#[test]
fn an_order_key_of_a_set_operation_must_be_an_output_column() {
    assert_eq!(check("SELECT a FROM t UNION SELECT b FROM u ORDER BY b;"), "column");
}

#[test]
fn a_window_does_not_know_output_aliases() {
    assert_eq!(check("SELECT a AS z, RANK() OVER (ORDER BY z) FROM t;"), "column");
}

#[test]
fn a_query_in_with_does_not_see_enclosing_columns() {
    assert_eq!(check("SELECT (WITH w AS (SELECT a) SELECT 1 FROM w) FROM t;"), "column");
}

#[test]
fn on_sees_only_the_sources_so_far() {
    assert_eq!(check("SELECT 1 FROM t JOIN u ON k.a = 1 JOIN t k ON 1;"), "table");
}

#[test]
fn a_query_in_from_does_not_see_the_other_sources() {
    assert_eq!(check("SELECT 1 FROM t, (SELECT a) x;"), "column");
}

// ---- error: type

#[test]
fn arithmetic_on_text_is_a_type_error() {
    assert_eq!((check("SELECT 1 + 'a';"), check("SELECT s * 2 FROM t;"), check("SELECT -s FROM t;")), ("type".to_string(), "type".to_string(), "type".to_string()));
}

#[test]
fn comparing_two_types_is_a_type_error() {
    assert_eq!((check("SELECT 1 = 'a';"), check("SELECT 1 IN (2, 'a');"), check("SELECT 1 BETWEEN 0 AND 'a';")), ("type".to_string(), "type".to_string(), "type".to_string()));
}

#[test]
fn in_query_of_another_type_is_a_type_error() {
    assert_eq!(check("SELECT 1 IN (SELECT s FROM t);"), "type");
}

#[test]
fn a_text_condition_is_a_type_error() {
    assert_eq!((check("SELECT 1 FROM t WHERE s;"), check("SELECT 1 FROM t JOIN u ON s;"), check("SELECT 1 HAVING 'a';"), check("SELECT CASE WHEN 'a' THEN 1 END;")), ("type".to_string(), "type".to_string(), "type".to_string(), "type".to_string()));
}

#[test]
fn logic_on_text_is_a_type_error() {
    assert_eq!((check("SELECT 'a' AND 1;"), check("SELECT 1 OR 'a';"), check("SELECT NOT 'a';")), ("type".to_string(), "type".to_string(), "type".to_string()));
}

#[test]
fn case_results_of_two_types_are_a_type_error() {
    assert_eq!((check("SELECT CASE WHEN 1 THEN 1 ELSE 'a' END;"), check("SELECT CASE 1 WHEN 'a' THEN 1 END;")), ("type".to_string(), "type".to_string()));
}

#[test]
fn arguments_of_the_wrong_type_are_type_errors() {
    assert_eq!((check("SELECT LENGTH(1);"), check("SELECT ABS('a');"), check("SELECT SUBSTR('a', 'b', 1);"), check("SELECT COALESCE(1, 'a');")), ("type".to_string(), "type".to_string(), "type".to_string(), "type".to_string()));
}

#[test]
fn like_on_integers_is_a_type_error() {
    assert_eq!(check("SELECT 1 LIKE 'a';"), "type");
}

#[test]
fn sum_of_text_is_a_type_error() {
    assert_eq!((check("SELECT SUM(s) FROM t;"), check("SELECT AVG(s) OVER () FROM t;")), ("type".to_string(), "type".to_string()));
}

#[test]
fn a_lag_default_of_another_type_is_a_type_error() {
    assert_eq!(check("SELECT LAG(a, 1, 'x') OVER () FROM t;"), "type");
}

#[test]
fn set_operation_columns_of_two_types_are_a_type_error() {
    assert_eq!(check("SELECT a FROM t UNION SELECT s FROM t;"), "type");
}

#[test]
fn stored_values_of_the_wrong_type_are_type_errors() {
    assert_eq!((check("INSERT INTO u VALUES (1, 'a');"), check("INSERT INTO u SELECT s, 1 FROM t;"), check("UPDATE t SET s = 1;")), ("type".to_string(), "type".to_string(), "type".to_string()));
}

#[test]
fn a_default_of_the_wrong_type_is_a_type_error() {
    assert_eq!((check("CREATE TABLE z (a INT DEFAULT 'x');"), check("CREATE TABLE z (a TEXT DEFAULT -1);"), check("CREATE TABLE z (a INT DEFAULT NULL);")), ("type".to_string(), "type".to_string(), "ok".to_string()));
}

// ---- error: aggregate

#[test]
fn aggregates_outside_items_having_and_order_are_errors() {
    assert_eq!((check("SELECT 1 FROM t WHERE COUNT(*) = 1;"), check("SELECT 1 FROM t JOIN u ON COUNT(*) = 1;"), check("SELECT 1 FROM t GROUP BY COUNT(*);")), ("aggregate".to_string(), "aggregate".to_string(), "aggregate".to_string()));
}

#[test]
fn an_aggregate_inside_an_aggregate_is_an_error() {
    assert_eq!(check("SELECT SUM(COUNT(*)) FROM t;"), "aggregate");
}

#[test]
fn aggregates_in_values_and_set_are_errors() {
    assert_eq!((check("INSERT INTO u VALUES (COUNT(*), 1);"), check("UPDATE u SET b = MAX(b);")), ("aggregate".to_string(), "aggregate".to_string()));
}

#[test]
fn a_column_that_is_not_grouped_is_an_error() {
    assert_eq!((check("SELECT s FROM t GROUP BY a;"), check("SELECT a, COUNT(*) FROM t;"), check("SELECT * FROM t GROUP BY a;"), check("SELECT 1 FROM t GROUP BY a ORDER BY s;")), ("aggregate".to_string(), "aggregate".to_string(), "aggregate".to_string(), "aggregate".to_string()));
}

#[test]
fn expressions_over_grouped_columns_are_fine() {
    assert_eq!(check("SELECT a + 1, t.a, SUM(id) FROM t GROUP BY a HAVING a > 1 AND MAX(s) > 'a' ORDER BY a * 2, MIN(id);"), "ok");
}

#[test]
fn a_subquery_may_use_only_grouped_columns_of_a_grouped_query() {
    assert_eq!((check("SELECT (SELECT a) FROM t GROUP BY a;"), check("SELECT (SELECT s) FROM t GROUP BY a;")), ("ok".to_string(), "aggregate".to_string()));
}

#[test]
fn an_aggregate_in_a_subquery_belongs_to_the_subquery() {
    assert_eq!(check("SELECT a FROM t WHERE a = (SELECT MAX(b) FROM u);"), "ok");
}

#[test]
fn window_functions_outside_items_and_order_are_errors() {
    assert_eq!((check("SELECT 1 FROM t WHERE RANK() OVER () = 1;"), check("SELECT 1 FROM t JOIN u ON RANK() OVER () = 1;"), check("SELECT 1 FROM t GROUP BY RANK() OVER ();"), check("SELECT 1 FROM t HAVING RANK() OVER () = 1;")), ("aggregate".to_string(), "aggregate".to_string(), "aggregate".to_string(), "aggregate".to_string()));
}

#[test]
fn window_functions_in_values_and_set_are_errors() {
    assert_eq!((check("INSERT INTO u VALUES (RANK() OVER (), 1);"), check("UPDATE u SET b = RANK() OVER ();")), ("aggregate".to_string(), "aggregate".to_string()));
}

#[test]
fn a_window_function_inside_an_aggregate_or_window_is_an_error() {
    assert_eq!((check("SELECT SUM(RANK() OVER ()) FROM t;"), check("SELECT SUM(RANK() OVER ()) OVER () FROM t;"), check("SELECT RANK() OVER (ORDER BY RANK() OVER ()) FROM t;")), ("aggregate".to_string(), "aggregate".to_string(), "aggregate".to_string()));
}

#[test]
fn a_window_in_a_grouped_query_uses_grouped_columns_and_aggregates() {
    assert_eq!((check("SELECT SUM(COUNT(*)) OVER (PARTITION BY a ORDER BY MAX(id)) FROM t GROUP BY a;"), check("SELECT RANK() OVER (ORDER BY s) FROM t GROUP BY a;")), ("ok".to_string(), "aggregate".to_string()));
}

#[test]
fn a_window_function_alone_does_not_group() {
    assert_eq!(check("SELECT s, COUNT(*) OVER () FROM t;"), "ok");
}

// ---- error: arity

#[test]
fn a_wrong_number_of_values_is_an_arity_error() {
    assert_eq!((check("INSERT INTO u VALUES (1);"), check("INSERT INTO u (b) VALUES (1, 2);"), check("INSERT INTO u SELECT 1;")), ("arity".to_string(), "arity".to_string(), "arity".to_string()));
}

#[test]
fn set_operations_need_the_same_number_of_columns() {
    assert_eq!(check("SELECT 1 UNION SELECT 1, 2;"), "arity");
}

#[test]
fn a_subquery_as_a_value_has_one_column() {
    assert_eq!((check("SELECT (SELECT 1, 2);"), check("SELECT 1 IN (SELECT 1, 2);"), check("SELECT EXISTS (SELECT 1, 2);")), ("arity".to_string(), "arity".to_string(), "ok".to_string()));
}

#[test]
fn a_wrong_number_of_arguments_is_an_arity_error() {
    assert_eq!((check("SELECT LENGTH();"), check("SELECT SUBSTR('a', 1);"), check("SELECT COALESCE(1);"), check("SELECT NULLIF(1);"), check("SELECT COUNT();"), check("SELECT MAX(1, 2);")), ("arity".to_string(), "arity".to_string(), "arity".to_string(), "arity".to_string(), "arity".to_string(), "arity".to_string()));
}

#[test]
fn a_wrong_number_of_window_arguments_is_an_arity_error() {
    assert_eq!((check("SELECT RANK(1) OVER ();"), check("SELECT NTILE() OVER ();"), check("SELECT LAG() OVER ();"), check("SELECT LEAD(1, 1, 1, 1) OVER ();"), check("SELECT SUM() OVER ();")), ("arity".to_string(), "arity".to_string(), "arity".to_string(), "arity".to_string(), "arity".to_string()));
}

#[test]
fn an_order_position_out_of_range_is_an_arity_error() {
    assert_eq!((check("SELECT 1 ORDER BY 2;"), check("SELECT 1 ORDER BY 0;"), check("SELECT 1 UNION SELECT 2 ORDER BY 2;")), ("arity".to_string(), "arity".to_string(), "arity".to_string()));
}

#[test]
fn a_column_list_of_the_wrong_length_is_an_arity_error() {
    assert_eq!((check("WITH w (a, b) AS (SELECT 1) SELECT 1;"), check("CREATE VIEW z (a, b) AS SELECT 1;")), ("arity".to_string(), "arity".to_string()));
}

// ---- scopes

#[test]
fn an_inner_name_hides_an_outer_one() {
    assert_eq!((cols("SELECT (SELECT a FROM (SELECT 'x' AS a) k) FROM t;"), check("SELECT (SELECT t.s FROM u t) FROM t;")), ("?:Text".to_string(), "column".to_string()));
}

#[test]
fn a_query_that_uses_an_outer_column_is_correlated() {
    let got = match bind("SELECT 1 FROM t, (SELECT 1 k) x WHERE a = 1;") {
        Ok(q) => q.correlated,
        Err(_) => true,
    };
    assert!(!got);
}

#[test]
fn with_hides_a_table_and_an_outer_with() {
    assert_eq!(cols("WITH t AS (SELECT 1 AS p) SELECT *, (WITH t AS (SELECT 'x') SELECT * FROM t) FROM t;"), "p:Int ?:Text");
}

#[test]
fn a_name_inside_its_own_query_means_what_it_meant_outside() {
    assert_eq!(cols("WITH t AS (SELECT s FROM t) SELECT * FROM t;"), "s:Text");
}

#[test]
fn a_with_query_is_checked_when_it_is_not_used() {
    assert_eq!(check("WITH w AS (SELECT nope FROM t) SELECT 1;"), "column");
}

#[test]
fn a_view_does_not_see_with_names() {
    assert_eq!(cols("WITH t AS (SELECT 'x' AS a) SELECT * FROM v;"), "x:Int");
}

#[test]
fn a_recursive_step_has_the_types_of_the_first_select() {
    assert_eq!((check("WITH RECURSIVE r AS (SELECT 1 AS n UNION SELECT n || 'a' FROM r) SELECT 1;"), check("WITH RECURSIVE r AS (SELECT 1 AS n UNION SELECT n, n FROM r) SELECT 1;")), ("type".to_string(), "arity".to_string()));
}

#[test]
fn an_order_key_is_first_an_output_name_then_an_input_column() {
    let got = match bind("SELECT a AS s, s AS k FROM t ORDER BY s, id, 2;") {
        Ok(q) => q.order,
        Err(_) => vec![],
    };
    assert_eq!(got, vec![0, 2, 1]);
}

// ---- the way to the rows

#[test]
fn an_equality_of_two_sources_becomes_a_pair() {
    assert_eq!(sources("SELECT 1 FROM t, u WHERE a = b;"), "key-1 pairs0 filter0 on0 after0, key-1 pairs1 filter0 on0 after0");
}

#[test]
fn an_equality_with_a_unique_column_uses_its_key() {
    assert_eq!(sources("SELECT 1 FROM t WHERE id = 3 AND a > 1;"), "key0 pairs1 filter1 on0 after0");
}

#[test]
fn an_equality_in_a_left_join_becomes_a_pair() {
    assert_eq!(sources("SELECT 1 FROM t LEFT JOIN u ON a = b AND a > b AND b > 1;"), "key-1 pairs0 filter0 on0 after0, key-1 pairs1 filter1 on1 after0");
}

#[test]
fn where_judges_a_left_join_after_it_is_made() {
    assert_eq!(sources("SELECT 1 FROM t LEFT JOIN u ON a = b WHERE b IS NULL;"), "key-1 pairs0 filter0 on0 after0, key-1 pairs1 filter0 on0 after1");
}

#[test]
fn a_recursive_query_keeps_its_limit_and_offset() {
    let got = match bind("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 3 OFFSET 2) SELECT n FROM r;") {
        Ok(q) => match &q.parts[0].select.sources[0].query {
            Some(p) => (p.recursive, p.limit, p.offset),
            None => (false, -1, -1),
        },
        Err(_) => (false, -1, -1),
    };
    assert_eq!(got, (true, 3, 2));
}

// ---- indexes

/// The catalog of the other tests with the index `ti` on t (a).
fn with_index() -> Catalog {
    let mut c = catalog();
    c.create_index("ti", 0, vec![1], false, true);
    c
}

#[test]
fn create_index_on_columns_of_a_table_is_ok() {
    assert_eq!(check_on(&with_index(), "CREATE UNIQUE INDEX i ON t (s, id);"), "ok");
}

#[test]
fn create_index_gives_the_table_and_the_columns_in_order() {
    let c = catalog();
    let got = match Parser::new("CREATE INDEX i ON u (b, id);").statement() {
        Ok(Statement::CreateIndex(i)) => match Binder::new().index(&c, &i) {
            Ok(p) => format!("{} {:?}", p.table, p.cols),
            Err(e) => e,
        },
        _ => "syntax".to_string(),
    };
    assert_eq!(got, "1 [1, 0]");
}

#[test]
fn create_index_with_the_name_of_a_table_view_or_index_is_a_table_error() {
    let c = with_index();
    assert_eq!((check_on(&c, "CREATE INDEX t ON u (b);"), check_on(&c, "CREATE INDEX v ON u (b);"), check_on(&c, "CREATE INDEX ti ON u (b);")), ("table".to_string(), "table".to_string(), "table".to_string()));
}

#[test]
fn create_index_on_a_missing_table_or_a_view_is_a_table_error() {
    let c = with_index();
    assert_eq!((check_on(&c, "CREATE INDEX i ON nope (a);"), check_on(&c, "CREATE INDEX i ON v (x);"), check_on(&c, "CREATE INDEX i ON ti (a);")), ("table".to_string(), "table".to_string(), "table".to_string()));
}

#[test]
fn create_index_on_an_unknown_column_is_a_column_error() {
    assert_eq!((check_on(&with_index(), "CREATE INDEX i ON t (a, nope);"), check_on(&with_index(), "CREATE INDEX i ON t (b);")), ("column".to_string(), "column".to_string()));
}

#[test]
fn create_index_with_a_column_twice_is_a_column_error() {
    assert_eq!(check_on(&with_index(), "CREATE INDEX i ON t (a, s, a);"), "column");
}

#[test]
fn a_taken_name_is_found_before_a_missing_table() {
    assert_eq!(check_on(&with_index(), "CREATE INDEX ti ON nope (a);"), "table");
}

#[test]
fn a_missing_table_is_found_before_an_unknown_column() {
    assert_eq!((check_on(&with_index(), "CREATE INDEX i ON nope (zz);"), check_on(&with_index(), "CREATE INDEX i ON v (zz);")), ("table".to_string(), "table".to_string()));
}

#[test]
fn drop_index_of_an_index_is_ok() {
    assert_eq!(check_on(&with_index(), "DROP INDEX ti;"), "ok");
}

#[test]
fn drop_index_of_anything_but_an_index_is_a_table_error() {
    let c = with_index();
    assert_eq!((check_on(&c, "DROP INDEX t;"), check_on(&c, "DROP INDEX v;"), check_on(&c, "DROP INDEX nope;")), ("table".to_string(), "table".to_string(), "table".to_string()));
}

#[test]
fn an_equality_on_every_column_of_an_index_uses_it() {
    let c = with_index();
    let q = match Parser::new("SELECT id FROM t WHERE a = 3 AND s = 'x';").statement() {
        Ok(Statement::Select(q)) => Binder::new().query(&c, &q),
        _ => Err("syntax".to_string()),
    };
    let got = match q {
        Ok(p) => source(&p, 0),
        Err(e) => e,
    };
    assert_eq!(got, "key1 pairs2 filter0 on0 after0");
}

// ---- users and policies

fn cond(src: &str) -> Rc<Expr> {
    match Parser::new(&format!("CREATE POLICY p ON t TO r USING ({});", src)).statement() {
        Ok(Statement::CreatePolicy(p)) => p.cond,
        _ => panic!("no policy"),
    }
}

/// `ok`, or the error that the condition of a policy on `t` has.
fn policy(src: &str) -> string {
    match Binder::new().policy(&catalog(), "t", &cond(src)) {
        Ok(_) => "ok".to_string(),
        Err(e) => e,
    }
}

#[test]
fn a_condition_of_a_policy_uses_the_columns_of_its_table() {
    assert_eq!((policy("a > 1 AND t.s = CURRENT_USER"), policy("nope"), policy("t.nope"), policy("u.id")), ("ok".to_string(), "column".to_string(), "column".to_string(), "table".to_string()));
}

#[test]
fn a_condition_of_a_policy_is_an_int() {
    assert_eq!((policy("s"), policy("a || s"), policy("a = s"), policy("NULL")), ("type".to_string(), "type".to_string(), "type".to_string(), "ok".to_string()));
}

#[test]
fn an_aggregate_or_window_function_in_a_policy_is_an_aggregate_error() {
    assert_eq!((policy("COUNT(*) > 1"), policy("RANK() OVER () = 1")), ("aggregate".to_string(), "aggregate".to_string()));
}

#[test]
fn a_subquery_anywhere_in_a_policy_is_a_syntax_error() {
    assert_eq!((policy("a IN (SELECT 1)"), policy("1 + (SELECT 1)"), policy("NOT EXISTS (SELECT 1)"), policy("COALESCE(a, (SELECT 1))")), ("syntax".to_string(), "syntax".to_string(), "syntax".to_string(), "syntax".to_string()));
}

#[test]
fn a_policy_needs_a_table() {
    assert_eq!((Binder::new().policy(&catalog(), "v", &cond("1")).err(), Binder::new().policy(&catalog(), "nope", &cond("1")).err()), (Some("table".to_string()), Some("table".to_string())));
}

#[test]
fn current_user_is_a_text() {
    assert_eq!((cols("SELECT CURRENT_USER AS a, CURRENT_USER;"), check("SELECT CURRENT_USER + 1;")), ("a:Text ?:Text".to_string(), "type".to_string()));
}

/// The access of ann to `t` with a FOR SELECT and a FOR ALL policy, of which
/// those in `mine` are hers.
fn access(mine: Vec<int>) -> Access {
    let mut c = catalog();
    c.create_policy(Policy { name: "p".to_string(), on: "t".to_string(), table: 0, all: false, roles: vec![], cond: cond("a = 1") });
    c.create_policy(Policy { name: "q".to_string(), on: "t".to_string(), table: 0, all: true, roles: vec![], cond: cond("a = 2") });
    Binder::of(Rc::new(Access { user: "ann".to_string(), guards: vec![] })).access(&c, &mine)
}

fn counts(g: &Guard) -> (bool, usize, usize) {
    (g.secured, g.read.len(), g.change.len())
}

#[test]
fn a_select_policy_is_for_reading_and_an_all_policy_for_both() {
    let a = access(vec![0, 1]);
    assert_eq!((counts(&a.guards[0]), counts(&a.guards[1])), ((true, 2, 1), (false, 0, 0)));
}

#[test]
fn a_table_with_only_policies_of_others_is_secured() {
    assert_eq!(counts(&access(vec![]).guards[0]), (true, 0, 0));
}

fn secured() -> Binder {
    Binder::of(Rc::new(access(vec![0])))
}

#[test]
fn every_read_of_a_secured_table_gets_the_guard_as_its_first_filter() {
    let q = match Parser::new("SELECT 1 FROM t WHERE s = 'x';").statement() {
        Ok(Statement::Select(q)) => secured().query(&catalog(), &q),
        _ => Err("syntax".to_string()),
    };
    let first = match q {
        Ok(p) => match &p.parts[0].select.sources[0].filter[0] {
            PExpr::Call(c) => format!("{:?}", c.op),
            _ => "other".to_string(),
        },
        Err(e) => e,
    };
    assert_eq!(first, "Or");
}

#[test]
fn a_change_of_a_secured_table_has_a_check_and_an_open_one_has_none() {
    let checks = |src: &str| match Parser::new(src).statement() {
        Ok(Statement::Update(u)) => secured().change(&catalog(), &u.table, &u.cond, &u.sets).map(|p| p.check.len()),
        Ok(Statement::Insert(i)) => secured().insert(&catalog(), &i).map(|p| p.check.len()),
        _ => Err("syntax".to_string()),
    };
    assert_eq!((checks("UPDATE t SET a = 1;"), checks("INSERT INTO t VALUES (1, 1, 'x');"), checks("UPDATE u SET b = 1;")), (Ok(1), Ok(1), Ok(0)));
}

#[test]
fn a_system_table_is_read_but_not_changed() {
    let mut c = catalog();
    c.create_system_table("sys", vec![column("n", Ty::Int, false)]);
    let got = (check_on(&c, "SELECT n FROM sys;"), check_on(&c, "INSERT INTO sys VALUES (1);"), check_on(&c, "UPDATE sys SET n = 1;"), check_on(&c, "DELETE FROM sys;"), check_on(&c, "CREATE INDEX i ON sys (n);"));
    assert_eq!(got, ("ok".to_string(), "table".to_string(), "table".to_string(), "table".to_string(), "table".to_string()));
}

// ---- CHECK and foreign keys

/// `ok`, or the error of the CHECKs and foreign keys of a CREATE TABLE, with
/// the catalog's t having id as its PRIMARY KEY and u a UNIQUE index on (b, id).
fn constrained(src: &str) -> string {
    let mut c = catalog();
    c.tables[0].primary = 0;
    c.create_index("ub", 1, vec![1, 0], true, true);
    let s = match Parser::new(src).statement() {
        Ok(Statement::CreateTable(s)) => s,
        _ => return "syntax".to_string(),
    };
    let cols = match Binder::new().table_columns(&s) {
        Ok(cols) => cols,
        Err(e) => return e,
    };
    c.create_table(&s.name, cols);
    let t = c.table(&s.name);
    for i in 0..s.cols.len() {
        if s.cols[i].primary {
            c.tables[t as usize].primary = i as int;
        }
    }
    match Binder::new().constraints(&c, t, &s) {
        Ok(_) => "ok".to_string(),
        Err(e) => e,
    }
}

#[test]
fn a_check_may_use_every_column_of_its_table() {
    assert_eq!(constrained("CREATE TABLE k (a INT CHECK (a < b AND k.b > 0), b INT, s TEXT, CHECK (LENGTH(s) > a OR s IS NULL));"), "ok");
}

#[test]
fn a_check_of_an_unknown_column_is_a_column_error() {
    assert_eq!(constrained("CREATE TABLE k (a INT CHECK (id > 0));"), "column");
}

#[test]
fn a_check_that_is_no_int_is_a_type_error() {
    assert_eq!((constrained("CREATE TABLE k (a TEXT CHECK (a));"), constrained("CREATE TABLE k (a INT CHECK (a + 'x' > 0));")), ("type".to_string(), "type".to_string()));
}

#[test]
fn an_aggregate_or_window_function_in_a_check_is_an_aggregate_error() {
    assert_eq!((constrained("CREATE TABLE k (a INT CHECK (MAX(a) > 0));"), constrained("CREATE TABLE k (a INT CHECK (RANK() OVER () = 1));")), ("aggregate".to_string(), "aggregate".to_string()));
}

#[test]
fn a_subquery_in_a_check_is_a_syntax_error() {
    assert_eq!(constrained("CREATE TABLE k (a INT CHECK (a IN (SELECT id FROM t)));"), "syntax");
}

#[test]
fn the_checks_of_a_table_are_bound_in_order() {
    let mut c = catalog();
    for src in ["a > 0", "s <> 'x'"].iter() {
        c.tables[0].checks.push(cond(src));
    }
    assert_eq!(Binder::new().checks(&c, 0).map(|l| l.len()), Ok(2));
}

#[test]
fn a_foreign_key_may_refer_to_a_primary_key_a_unique_column_or_a_unique_index() {
    assert_eq!((constrained("CREATE TABLE k (a INT REFERENCES t);"), constrained("CREATE TABLE k (a INT REFERENCES u (id));"), constrained("CREATE TABLE k (a INT, b INT, FOREIGN KEY (a, b) REFERENCES u (id, b));")), ("ok".to_string(), "ok".to_string(), "ok".to_string()));
}

#[test]
fn a_foreign_key_may_refer_to_its_own_table() {
    assert_eq!((constrained("CREATE TABLE k (id INT PRIMARY KEY, up INT REFERENCES k);"), constrained("CREATE TABLE k (n TEXT UNIQUE, up TEXT REFERENCES k (n));")), ("ok".to_string(), "ok".to_string()));
}

#[test]
fn a_parent_that_is_no_table_is_a_table_error() {
    assert_eq!((constrained("CREATE TABLE k (a INT REFERENCES nope);"), constrained("CREATE TABLE k (a INT REFERENCES v (x));")), ("table".to_string(), "table".to_string()));
}

#[test]
fn unknown_or_repeated_key_columns_are_column_errors() {
    let got = (constrained("CREATE TABLE k (a INT, FOREIGN KEY (z) REFERENCES t);"), constrained("CREATE TABLE k (a INT REFERENCES t (z));"), constrained("CREATE TABLE k (a INT, FOREIGN KEY (a, a) REFERENCES u (b, id));"), constrained("CREATE TABLE k (a INT, b INT, FOREIGN KEY (a, b) REFERENCES u (id, id));"));
    assert_eq!(got, ("column".to_string(), "column".to_string(), "column".to_string(), "column".to_string()));
}

#[test]
fn key_lists_of_different_lengths_are_a_column_error() {
    assert_eq!((constrained("CREATE TABLE k (a INT, FOREIGN KEY (a) REFERENCES u (b, id));"), constrained("CREATE TABLE k (a INT, b INT, FOREIGN KEY (a, b) REFERENCES t);")), ("column".to_string(), "column".to_string()));
}

#[test]
fn a_parent_without_primary_key_needs_its_columns_named() {
    assert_eq!(constrained("CREATE TABLE k (a INT REFERENCES u);"), "column");
}

#[test]
fn a_key_column_of_another_type_is_a_type_error() {
    assert_eq!(constrained("CREATE TABLE k (a TEXT REFERENCES t);"), "type");
}

#[test]
fn parent_columns_that_are_no_unique_key_are_a_constraint_error() {
    assert_eq!((constrained("CREATE TABLE k (a INT REFERENCES t (a));"), constrained("CREATE TABLE k (a INT REFERENCES u (b));")), ("constraint".to_string(), "constraint".to_string()));
}

#[test]
fn the_errors_of_foreign_keys_come_by_kind() {
    let got = (constrained("CREATE TABLE k (a TEXT REFERENCES t (a), b INT REFERENCES nope);"), constrained("CREATE TABLE k (a TEXT REFERENCES t (a), b INT REFERENCES t (z));"), constrained("CREATE TABLE k (a INT REFERENCES t (a), b TEXT REFERENCES t);"));
    assert_eq!(got, ("table".to_string(), "column".to_string(), "type".to_string()));
}

#[test]
fn the_key_columns_follow_the_order_of_the_parent_index() {
    let mut c = catalog();
    c.create_index("ub", 1, vec![1, 0], true, true);
    let s = match Parser::new("CREATE TABLE k (x INT, y INT, FOREIGN KEY (x, y) REFERENCES u (id, b) ON DELETE CASCADE);").statement() {
        Ok(Statement::CreateTable(s)) => s,
        _ => panic!("no table"),
    };
    let cols = Binder::new().table_columns(&s).unwrap_or(vec![]);
    c.create_table("k", cols);
    let f = Binder::new().constraints(&c, 2, &s).unwrap_or(vec![]);
    assert_eq!(format!("{:?} {} {}", f[0].cols, f[0].parent, f[0].key), "[1, 0] 1 1");
}

// ---- parameters

/// The output columns of a query whose parameters have these values, or its error.
fn cols_with(src: &str, values: Vec<Value>) -> string {
    let q = match Parser::new(src).statement() {
        Ok(Statement::Select(q)) => q,
        _ => return "not a query".to_string(),
    };
    let access = Rc::new(Access { user: "admin".to_string(), guards: vec![] });
    match Binder::given(access, &values).query(&catalog(), &q) {
        Ok(p) => {
            let mut out: Vec<string> = Vec::new();
            for c in p.cols.iter() {
                out.push(format!("{}:{:?}", c.name, c.ty));
            }
            out.join(" ")
        }
        Err(e) => e,
    }
}

#[test]
fn a_parameter_has_the_type_of_its_value_and_no_name() {
    assert_eq!(cols_with("SELECT ?, ?, ?, ? AS p;", vec![Value::Int(1), crate::value::text("a"), Value::Null, Value::Int(2)]), "?:Int ?:Text ?:Any p:Int");
}

#[test]
fn a_parameter_is_checked_as_the_literal_of_its_value() {
    assert_eq!((cols_with("SELECT ? + 1;", vec![crate::value::text("a")]), cols_with("SELECT a FROM t WHERE s = ?;", vec![Value::Int(1)]), cols_with("SELECT ? + 1;", vec![Value::Null])), ("type".to_string(), "type".to_string(), "?:Int".to_string()));
}

#[test]
fn a_parameter_in_order_by_is_never_a_position() {
    assert_eq!(cols_with("SELECT a FROM t ORDER BY ?;", vec![Value::Int(5)]), "a:Int");
}

#[test]
fn a_parameter_without_a_value_is_a_parameter_error() {
    assert_eq!(cols_with("SELECT ?, ?;", vec![Value::Int(1)]), "parameter");
}
