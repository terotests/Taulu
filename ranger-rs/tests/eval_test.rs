use ranger::prelude::*;

use crate::ast::Statement;
use crate::binder::Binder;
use crate::catalog::{Catalog, Column};
use crate::evaluate::Ctx;
use crate::parser::Parser;
use crate::value::{row, show, text, Ty, Value};

/// t (a INT, b INT, s TEXT) with the rows (1, 10, 'x'), (2, NULL, 'y'), (2, 30, NULL).
fn catalog() -> Catalog {
    let mut cols: Vec<Column> = Vec::new();
    cols.push(Column { name: "a".to_string(), ty: Ty::Int, not_null: false, unique: false, default: Value::Null });
    cols.push(Column { name: "b".to_string(), ty: Ty::Int, not_null: false, unique: false, default: Value::Null });
    cols.push(Column { name: "s".to_string(), ty: Ty::Text, not_null: false, unique: false, default: Value::Null });
    let mut c = Catalog::new();
    c.create_table("t", cols);
    c.insert(0, &row(vec![Value::Int(1), Value::Int(10), text("x")]));
    c.insert(0, &row(vec![Value::Int(2), Value::Null, text("y")]));
    c.insert(0, &row(vec![Value::Int(2), Value::Int(30), Value::Null]));
    c
}

/// The values of a list of expressions for the row (5, NULL, 'five') of `t`.
fn ev(items: &str) -> string {
    let cat = catalog();
    let mut b = Binder::new();
    let plan = match Parser::new(&format!("SELECT {} FROM t;", items)).statement() {
        Ok(Statement::Select(q)) => b.query(&cat, &q),
        _ => Err("syntax".to_string()),
    };
    match plan {
        Ok(q) => {
            let mut ctx = Ctx::new(b.queries, b.sources, b.works);
            let current = row(vec![Value::Int(5), Value::Null, text("five")]);
            let values = ctx.eval_row(&cat, &q.parts[0].select.items, &current);
            if ctx.failed() {
                return ctx.error;
            }
            let mut out: Vec<string> = Vec::new();
            for v in values.v.iter() {
                out.push(show(v));
            }
            out.join(" ")
        }
        Err(e) => e,
    }
}

// ---- NULL in every operator

#[test]
fn null_in_arithmetic_gives_null() {
    assert_eq!(ev("b + 1, 1 - b, b * 0, b / 1, 1 % b, -b"), "NULL NULL NULL NULL NULL NULL");
}

#[test]
fn null_in_a_comparison_gives_null() {
    assert_eq!(ev("b = b, b <> 1, 1 < b, b <= 1, b > 1, b >= b"), "NULL NULL NULL NULL NULL NULL");
}

#[test]
fn null_in_concatenation_gives_null() {
    assert_eq!(ev("'a' || b || 'c'"), "NULL");
}

#[test]
fn is_null_is_never_null() {
    assert_eq!(ev("b IS NULL, b IS NOT NULL, a IS NULL, a IS NOT NULL"), "1 0 0 1");
}

#[test]
fn null_in_and() {
    assert_eq!(ev("0 AND b, b AND 0, 1 AND b, b AND 1, b AND b"), "0 0 NULL NULL NULL");
}

#[test]
fn null_in_or() {
    assert_eq!(ev("1 OR b, b OR 1, 0 OR b, b OR 0, b OR b"), "1 1 NULL NULL NULL");
}

#[test]
fn not_null_is_null() {
    assert_eq!(ev("NOT b"), "NULL");
}

#[test]
fn null_in_between() {
    assert_eq!(ev("b BETWEEN 1 AND 2, 5 BETWEEN b AND 4, 5 BETWEEN b AND 6, 5 NOT BETWEEN b AND 4"), "NULL 0 NULL 1");
}

#[test]
fn null_in_like() {
    assert_eq!(ev("NULL LIKE 'a', 'a' LIKE NULL, 'a' NOT LIKE NULL"), "NULL NULL NULL");
}

#[test]
fn null_in_an_in_list() {
    assert_eq!(ev("b IN (1), 1 IN (1, b), 2 IN (1, b), 2 NOT IN (1, b), 1 NOT IN (1, b)"), "NULL 1 NULL NULL 0");
}

#[test]
fn null_in_in_query() {
    assert_eq!(ev("NULL IN (SELECT a FROM t), 10 IN (SELECT b FROM t), 11 IN (SELECT b FROM t), 11 NOT IN (SELECT b FROM t)"), "NULL 1 NULL NULL");
}

#[test]
fn null_in_functions() {
    assert_eq!(ev("LENGTH(NULL), UPPER(NULL), LOWER(NULL), ABS(b), SUBSTR('a', b, 1)"), "NULL NULL NULL NULL NULL");
}

#[test]
fn null_as_a_condition_of_case_is_not_true() {
    assert_eq!(ev("CASE WHEN b THEN 1 ELSE 2 END"), "2");
}

#[test]
fn a_null_case_value_matches_nothing() {
    assert_eq!(ev("CASE b WHEN NULL THEN 1 ELSE 2 END, CASE 1 WHEN b THEN 1 ELSE 2 END"), "2 2");
}

// ---- operators

#[test]
fn columns_come_from_the_row() {
    assert_eq!(ev("a, b, s"), "5 NULL five");
}

#[test]
fn a_chain_is_computed_from_the_left() {
    assert_eq!(ev("10 - a - 1, 100 / a / 2, 2 + 3 * a"), "4 10 17");
}

#[test]
fn concatenation_writes_integers_in_decimal() {
    assert_eq!(ev("-a || '/' || a"), "-5/5");
}

#[test]
fn any_number_but_zero_is_true() {
    assert_eq!(ev("NOT 7, NOT 0, -1 AND 2, 0 OR 3"), "0 1 1 1");
}

#[test]
fn between_includes_both_ends() {
    assert_eq!(ev("a BETWEEN 5 AND 5, a BETWEEN 6 AND 4, a NOT BETWEEN 1 AND 4"), "1 0 1");
}

#[test]
fn in_list_finds_a_member() {
    assert_eq!(ev("a IN (1, 5), a IN (1, 2), 'x' IN ('X'), a NOT IN (1, 2)"), "1 0 0 1");
}

#[test]
fn case_takes_the_first_true_condition() {
    assert_eq!(ev("CASE WHEN a = 1 THEN 'p' WHEN a = 5 THEN 'q' WHEN 1 THEN 'r' END"), "q");
}

#[test]
fn case_with_a_value_takes_the_first_equal_one() {
    assert_eq!(ev("CASE a WHEN 1 THEN 'p' WHEN 5 THEN 'q' ELSE 'r' END, CASE a WHEN 1 THEN 'p' ELSE 'r' END"), "q r");
}

#[test]
fn case_without_a_match_and_else_is_null() {
    assert_eq!(ev("CASE WHEN 0 THEN 1 END, CASE a WHEN 1 THEN 1 END"), "NULL NULL");
}

#[test]
fn coalesce_gives_the_first_value() {
    assert_eq!(ev("COALESCE(b, NULL, a, 1), COALESCE(b, NULL)"), "5 NULL");
}

#[test]
fn nullif_gives_null_for_equal_values() {
    assert_eq!(ev("NULLIF(a, 5), NULLIF(a, 4), NULLIF(a, b), NULLIF(b, 1)"), "NULL 5 5 NULL");
}

#[test]
fn functions_are_called_with_their_arguments() {
    assert_eq!(ev("LENGTH(s), UPPER(s), LOWER('AB'), SUBSTR(s, 2, 2), ABS(1 - a), s LIKE 'F%'"), "4 FIVE ab iv 4 1");
}

// ---- subqueries

#[test]
fn a_subquery_without_rows_is_null() {
    assert_eq!(ev("(SELECT a FROM t WHERE 0)"), "NULL");
}

#[test]
fn a_subquery_with_one_row_is_its_value() {
    assert_eq!(ev("(SELECT MAX(b) FROM t) + 1"), "31");
}

#[test]
fn a_subquery_with_two_rows_is_a_cardinality_error() {
    assert_eq!(ev("(SELECT a FROM t)"), "cardinality");
}

#[test]
fn a_subquery_that_is_not_reached_gives_no_error() {
    assert_eq!(ev("CASE WHEN 1 THEN 2 ELSE (SELECT a FROM t) END"), "2");
}

#[test]
fn exists_asks_only_for_a_row() {
    assert_eq!(ev("EXISTS (SELECT b FROM t WHERE a = 2), EXISTS (SELECT 1 FROM t WHERE a = 9), NOT EXISTS (SELECT 1 FROM t WHERE 0)"), "1 0 1");
}

#[test]
fn in_an_empty_query_is_false_even_for_null() {
    assert_eq!(ev("NULL IN (SELECT a FROM t WHERE 0), b NOT IN (SELECT a FROM t WHERE 0)"), "0 1");
}

#[test]
fn a_subquery_uses_the_columns_of_the_enclosing_row() {
    assert_eq!(ev("(SELECT COUNT(*) FROM t k WHERE k.a < t.a), 2 IN (SELECT k.a FROM t k WHERE k.a < t.a)"), "3 1");
}

#[test]
fn a_subquery_uses_the_columns_of_every_enclosing_query() {
    assert_eq!(ev("(SELECT SUM((SELECT t.a + k.a + m.a FROM (SELECT 100 AS a) m)) FROM t k)"), "320");
}

#[test]
fn a_query_in_from_sees_the_queries_around_its_own() {
    assert_eq!(ev("(SELECT x.p FROM (SELECT t.a * 2 AS p) x)"), "10");
}

#[test]
fn current_user_is_admin_by_default() {
    assert_eq!(ev("CURRENT_USER, CURRENT_USER || '!'"), "admin admin!");
}

// ---- overflow

#[test]
fn an_overflow_is_the_error_of_the_statement() {
    assert_eq!(ev("1, 9223372036854775807 + a"), "overflow");
}

#[test]
fn a_chain_overflows_when_a_step_leaves_the_range() {
    assert_eq!((ev("9223372036854775807 + a - 10"), ev("9223372036854775807 - 10 + a")), ("overflow".to_string(), "9223372036854775802".to_string()));
}

#[test]
fn every_operator_may_overflow() {
    let got = vec![ev("-9223372036854775808 - a"), ev("a * 2000000000000000000"), ev("(-9223372036854775807 - 1) / (a - 6)"), ev("-(-9223372036854775807 - a + 4)"), ev("ABS(-9223372036854775807 - a + 4)")];
    assert_eq!(got.join(" "), "overflow overflow overflow overflow overflow");
}

#[test]
fn values_at_the_ends_of_the_range_do_not_overflow() {
    assert_eq!(ev("-9223372036854775808 + a - a, 9223372036854775807 - a + a, (-9223372036854775808) % (a - 6)"), "-9223372036854775808 9223372036854775807 0");
}

#[test]
fn case_evaluates_only_the_branch_it_takes() {
    assert_eq!(ev("CASE WHEN a = 5 THEN 0 ELSE 9223372036854775807 + a END, CASE a WHEN 4 THEN a * 9223372036854775807 ELSE 1 END"), "0 1");
}

#[test]
fn coalesce_stops_at_the_first_value() {
    assert_eq!(ev("COALESCE(a, 9223372036854775807 + a)"), "5");
}

#[test]
fn an_overflow_in_a_subquery_is_the_error() {
    assert_eq!(ev("(SELECT 9223372036854775807 + a FROM t WHERE a = 1)"), "overflow");
}

#[test]
fn the_first_error_is_kept() {
    assert_eq!(ev("9223372036854775807 * a, (SELECT a FROM t)"), "overflow");
}

#[test]
fn concatenation_writes_64_bit_integers() {
    assert_eq!(ev("(-9223372036854775807 - 1) || '', 9007199254740993 || 'x'"), "-9223372036854775808 9007199254740993x");
}

// ---- CHECK

/// Whether the row (5, NULL, 'five') keeps the conditions, or the error.
fn keeps(conds: &str) -> string {
    let cat = catalog();
    let mut checks = Vec::new();
    for c in conds.split(';') {
        match Parser::new(&format!("SELECT {} FROM t;", c)).statement() {
            Ok(Statement::Select(q)) => match Binder::new().query(&cat, &q) {
                Ok(p) => {
                    for e in p.parts[0].select.items.iter() {
                        checks.push(crate::plan::moved(e, 0));
                    }
                }
                Err(e) => return e,
            },
            _ => return "syntax".to_string(),
        }
    }
    let mut ctx = Ctx::new(0, 0, 0);
    let kept = ctx.keeps(&cat, &checks, &row(vec![Value::Int(5), Value::Null, text("five")]));
    if ctx.failed() {
        return ctx.error;
    }
    format!("{}", kept)
}

#[test]
fn a_check_that_is_true_is_kept() {
    assert_eq!(keeps("a > 0;s = 'five'"), "true");
}

#[test]
fn a_check_that_is_null_is_kept() {
    assert_eq!(keeps("b > 0;a = 5"), "true");
}

#[test]
fn a_check_that_is_zero_is_broken() {
    assert_eq!(keeps("a > 0;a > 5"), "false");
}

#[test]
fn an_overflow_in_a_check_is_an_error() {
    assert_eq!(keeps("a * 9223372036854775807 > 0"), "overflow");
}
