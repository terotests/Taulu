use super::*;

/// Expressions written with all their parentheses.
fn show(e: &Expr) -> String {
    let not = |n: &bool| if *n { "NOT " } else { "" };
    let list = |l: &[Expr]| l.iter().map(show).collect::<Vec<_>>().join(", ");
    match e {
        Expr::Literal(Value::Text(t)) => format!("'{}'", t),
        Expr::Literal(v) => v.to_string(),
        Expr::Param(v) => format!("?{}", v),
        Expr::CurrentUser => "user".to_string(),
        Expr::Column(None, c) => c.clone(),
        Expr::Column(Some(t), c) => format!("{}.{}", t, c),
        Expr::Neg(a) => format!("(-{})", show(a)),
        Expr::Not(a) => format!("(NOT {})", show(a)),
        Expr::And(a, b) => format!("({} AND {})", show(a), show(b)),
        Expr::Or(a, b) => format!("({} OR {})", show(a), show(b)),
        Expr::Binary(op, a, b) => format!("({} {:?} {})", show(a), op, show(b)),
        Expr::IsNull(a, n) => format!("({} IS {}NULL)", show(a), not(n)),
        Expr::InList(a, l, n) => format!("({} {}IN [{}])", show(a), not(n), list(l)),
        Expr::InQuery(a, _, n) => format!("({} {}IN query)", show(a), not(n)),
        Expr::Between(a, b, c, n) => {
            format!("({} {}BETWEEN {} AND {})", show(a), not(n), show(b), show(c))
        }
        Expr::Like(a, b, n) => format!("({} {}LIKE {})", show(a), not(n), show(b)),
        Expr::Case { operand, whens, other } => {
            let whens: Vec<_> =
                whens.iter().map(|(w, t)| format!("{}:{}", show(w), show(t))).collect();
            let part = |e: &Option<Box<Expr>>| e.as_ref().map_or("-".to_string(), |e| show(e));
            format!("case({}; {}; {})", part(operand), whens.join(", "), part(other))
        }
        Expr::Scalar(_) => "query".to_string(),
        Expr::Exists(_) => "exists".to_string(),
        Expr::Call(f, l) => format!("{:?}({})", f, list(l)),
        Expr::Aggregate { func, args, star, distinct } => {
            format!("{:?}({}{}{})", func, if *star { "*" } else { "" }, if *distinct { "distinct " } else { "" }, list(args))
        }
        Expr::Window { func, args, star, over } => format!(
            "{:?}({}{}) over({}; {}; {:?})",
            func,
            if *star { "*" } else { "" },
            list(args),
            list(&over.partition),
            over.order.iter().map(|k| format!("{} {}", show(&k.expr), k.desc)).collect::<Vec<_>>().join(", "),
            over.frame
        ),
    }
}

fn parse(sql: &str) -> Result<Statement, Error> {
    Parser::new(sql).next_statement().unwrap_or(Err(Error::Syntax))
}

fn query(sql: &str) -> Query {
    match parse(sql) {
        Ok(Statement::Query(q)) => q,
        other => panic!("{}: expected a query, came {:?}", sql, other),
    }
}

/// An expression with all its parentheses, or `error`.
fn expr(text: &str) -> String {
    match parse(&format!("SELECT {}", text)) {
        Ok(Statement::Query(q)) => match &q.first.items[..] {
            [Item::Expr(e, None)] => show(e),
            other => panic!("{}: expected one expression, came {:?}", text, other),
        },
        _ => "error".to_string(),
    }
}

/// How many of the texts are no syntax errors.
fn accepted(list: &[&str]) -> Vec<String> {
    list.iter().filter(|s| parse(s) != Err(Error::Syntax)).map(|s| s.to_string()).collect()
}

fn none() -> Vec<String> {
    Vec::new()
}

// Precedence
case!(unary_minus_binds_before_concat, expr("-a || b"), "((-a) Concat b)");
case!(minus_may_repeat, expr("- -1"), "(-(-1))");
case!(concat_binds_before_times, expr("a * b || c"), "(a Mul (b Concat c))");
case!(times_binds_before_plus, expr("1 + 2 * 3 - 4 / 5 % 6"), "((1 Add (2 Mul 3)) Sub ((4 Div 5) Mod 6))");
case!(minus_is_left_associative, expr("1 - 2 - 3"), "((1 Sub 2) Sub 3)");
case!(division_is_left_associative, expr("8 / 4 / 2"), "((8 Div 4) Div 2)");
case!(plus_binds_before_comparison, expr("a + 1 < b"), "((a Add 1) Lt b)");
case!(comparison_binds_before_not, expr("NOT a = b"), "(NOT (a Eq b))");
case!(not_binds_before_and, expr("NOT a AND b"), "((NOT a) AND b)");
case!(and_binds_before_or, expr("a OR b AND c OR d"), "((a OR (b AND c)) OR d)");
case!(parentheses_win, expr("(1 + 2) * 3"), "((1 Add 2) Mul 3)");
case!(between_takes_its_own_and, expr("a BETWEEN 1 AND 2 AND b"), "((a BETWEEN 1 AND 2) AND b)");
case!(between_bounds_are_sums, expr("a NOT BETWEEN b - 1 AND b + 1"), "(a NOT BETWEEN (b Sub 1) AND (b Add 1))");
case!(is_null_binds_before_not, expr("NOT a + 1 IS NOT NULL"), "(NOT ((a Add 1) IS NOT NULL))");
case!(in_takes_a_sum_on_the_left, expr("a + 1 NOT IN (1, b)"), "((a Add 1) NOT IN [1, b])");
case!(like_takes_concats, expr("a LIKE b || '%'"), "(a LIKE (b Concat '%'))");
case!(
    comparisons_do_not_chain,
    accepted(&["SELECT 1 = 1 = 1", "SELECT 1 < 2 IS NULL", "SELECT a IS NULL IS NULL", "SELECT a LIKE b LIKE c"]),
    none()
);
case!(comparisons_chain_with_parentheses, expr("(1 = 1) = 1"), "((1 Eq 1) Eq 1)");
case!(not_cannot_stand_behind_an_operator, accepted(&["SELECT 1 = NOT 1", "SELECT 1 + NOT 1"]), none());

// Expressions
case!(all_comparisons, expr("(a = b) + (a <> b) + (a != b) + (a <= b) + (a > b) + (a >= b)"),
    "((((((a Eq b) Add (a Ne b)) Add (a Ne b)) Add (a Le b)) Add (a Gt b)) Add (a Ge b))");
case!(literals, expr("coalesce(1, 'x''y', NULL)"), "Coalesce(1, 'x'y', NULL)");
case!(a_column_may_have_its_table, expr("T.C"), "t.c");
case!(case_with_conditions, expr("CASE WHEN a THEN 1 WHEN b THEN 2 END"), "case(-; a:1, b:2; -)");
case!(case_with_operand_and_else, expr("CASE a WHEN 1 THEN 2 ELSE 3 END"), "case(a; 1:2; 3)");
case!(case_needs_a_when_and_an_end, accepted(&["SELECT CASE ELSE 1 END", "SELECT CASE WHEN 1 THEN 2"]), none());
case!(a_query_in_parentheses_is_a_value, expr("(SELECT 1) + ((SELECT 2))"), "(query Add query)");
case!(exists_and_in_take_queries, expr("EXISTS (SELECT 1) AND a IN (WITH x AS (SELECT 1) SELECT 2)"), "(exists AND (a IN query))");
case!(functions_of_values, expr("length(upper(lower(substr(a, 1, abs(2)))))"), "Length(Upper(Lower(Substr(a, 1, Abs(2)))))");
case!(a_call_may_have_any_number_of_arguments, expr("nullif()"), "Nullif()");
case!(unknown_functions_are_errors, accepted(&["SELECT foo(1)", "SELECT SUM(*)", "SELECT SUM(DISTINCT a)", "SELECT COUNT(DISTINCT)"]), none());
case!(aggregates, expr("count(*) + count(a) + count(DISTINCT a) + sum(a) + avg(a) + min(a) + max(a)"),
    "((((((Count(*) Add Count(a)) Add Count(distinct a)) Add Sum(a)) Add Avg(a)) Add Min(a)) Add Max(a))");
case!(deep_parentheses_work, expr(&format!("{}1{}", "(".repeat(400), ")".repeat(400))), "1");
case!(a_chain_of_400_operators_works, expr(&format!("1{}", " + 1".repeat(399))).len(), 1 + 399 * 8);

// Window functions
case!(over_may_be_empty, expr("row_number() OVER ()"), "RowNumber() over(; ; None)");
case!(over_with_all_parts, expr("sum(a) OVER (PARTITION BY b, c ORDER BY d DESC, e ROWS BETWEEN 2 PRECEDING AND CURRENT ROW)"),
    "Agg(Sum)(a) over(b, c; d true, e false; Some((Preceding(2), CurrentRow)))");
case!(unbounded_frames, expr("count(*) OVER (ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING)"),
    "Agg(Count)(*) over(; ; Some((UnboundedPreceding, UnboundedFollowing)))");
case!(frame_with_following, expr("max(a) OVER (ROWS BETWEEN 1 FOLLOWING AND 3 FOLLOWING)"),
    "Agg(Max)(a) over(; ; Some((Following(1), Following(3))))");
case!(lag_and_ntile_take_literals, expr("lag(a, 2, 0) OVER () + ntile(3) OVER ()"),
    "(Lag(a, 2, 0) over(; ; None) Add Ntile(3) over(; ; None))");
case!(
    window_functions_need_over,
    accepted(&["SELECT row_number()", "SELECT rank()", "SELECT dense_rank()", "SELECT ntile(1)", "SELECT lag(a)",
        "SELECT lead(a)", "SELECT first_value(a)", "SELECT last_value(a)"]),
    none()
);
case!(
    other_functions_take_no_over,
    accepted(&["SELECT length('a') OVER ()", "SELECT count(DISTINCT a) OVER ()", "SELECT coalesce(a, b) OVER ()"]),
    none()
);
case!(
    k_and_n_must_be_literals,
    accepted(&["SELECT ntile(a) OVER ()", "SELECT ntile(1 + 1) OVER ()", "SELECT lag(a, b) OVER ()",
        "SELECT lead(a, NULL) OVER ()", "SELECT sum(a) OVER (ROWS BETWEEN a PRECEDING AND CURRENT ROW)"]),
    none()
);
case!(
    frames_have_only_one_form,
    accepted(&["SELECT sum(a) OVER (ROWS 1 PRECEDING)", "SELECT sum(a) OVER (ROWS BETWEEN 1 AND 2)",
        "SELECT sum(a) OVER (ROWS BETWEEN CURRENT ROW AND UNBOUNDED)"]),
    none()
);

// Queries
#[test]
fn items_with_stars_and_aliases() {
    let Item::Expr(a, _) = &query("SELECT a").first.items[0] else { panic!("expected an expression") };
    let x = Some("x".to_string());
    let want = vec![Item::Star, Item::TableStar("t".into()), Item::Expr(a.clone(), x.clone()), Item::Expr(a.clone(), x)];
    assert_eq!(query("SELECT *, t.*, a AS x, a x FROM t").first.items, want);
}

#[test]
fn every_kind_of_join() {
    let q = query("SELECT * FROM a, b CROSS JOIN c JOIN d ON 1 INNER JOIN e ON 1 LEFT JOIN f ON 1 LEFT OUTER JOIN g ON 1");
    let got: Vec<_> = q.first.from.iter().map(|j| (j.left, j.on.is_some())).collect();
    assert_eq!(got, [(false, false), (false, false), (false, false), (false, true), (false, true), (true, true), (true, true)]);
}

#[test]
fn sources_with_aliases() {
    let q = query("SELECT * FROM a AS x, b y, (SELECT 1) z, (SELECT 1) AS w");
    let names = q.first.from.iter().map(|j| match &j.source {
        Source::Named { name, alias } => format!("{} {:?}", name, alias),
        Source::Query { alias, .. } => alias.clone(),
    });
    assert_eq!(names.collect::<Vec<_>>(), ["a Some(\"x\")", "b Some(\"y\")", "z", "w"]);
}

#[test]
fn all_clauses_of_a_select() {
    let q = query("SELECT DISTINCT a FROM t WHERE b GROUP BY a, t.c HAVING d ORDER BY 1 DESC, a ASC, b LIMIT 5 OFFSET 2");
    let s = &q.first;
    assert_eq!((s.distinct, s.filter.is_some(), s.group.len(), s.having.is_some()), (true, true, 2, true));
    assert_eq!(q.order.iter().map(|k| k.desc).collect::<Vec<_>>(), [true, false, false]);
    assert_eq!((q.limit, q.offset), (Some(5), 2));
}

#[test]
fn set_operations_in_their_order() {
    let q = query("SELECT 1 UNION SELECT 2 UNION ALL SELECT 3 EXCEPT SELECT 4 INTERSECT SELECT 5 ORDER BY 1");
    let ops: Vec<_> = q.rest.iter().map(|(op, _)| *op).collect();
    assert_eq!(ops, [SetOp::Union, SetOp::UnionAll, SetOp::Except, SetOp::Intersect]);
}

#[test]
fn with_lists() {
    let q = query("WITH RECURSIVE a (x, y) AS (SELECT 1, 2), b AS (SELECT 3) SELECT 4");
    let with: Vec<_> = q.with.iter().map(|w| (w.name.as_str(), w.columns.as_ref().map(Vec::len))).collect();
    assert_eq!((q.recursive, with), (true, vec![("a", Some(2)), ("b", None)]));
}

case!(
    malformed_queries_are_errors,
    accepted(&["SELECT", "SELECT FROM t", "SELECT a FROM", "SELECT a,", "SELECT a b c", "SELECT a FROM (SELECT 1)",
        "SELECT a FROM t JOIN u", "SELECT a FROM t LEFT u ON 1", "SELECT a FROM t CROSS JOIN u ON 1",
        "SELECT a WHERE", "SELECT a LIMIT b", "SELECT a OFFSET 1", "SELECT a ORDER a", "SELECT a UNION",
        "(SELECT 1)", "SELECT 1 ORDER BY 1 UNION SELECT 2", "SELECT (1", "SELECT 1)", "SELECT +1", "SELECT 1 2",
        "WITH a AS SELECT 1 SELECT 2", "SELECT 1 UNION WITH a AS (SELECT 1) SELECT 2", "SELECT #"]),
    none()
);
case!(group_by_takes_columns_only, accepted(&["SELECT 1 FROM t GROUP BY 1", "SELECT 1 FROM t GROUP BY a + 1"]), none());
case!(keywords_and_functions_are_no_names, accepted(&["SELECT 1 AS order", "SELECT 1 FROM count", "SELECT a AS max", "SELECT row"]), none());

// Statements
#[test]
fn create_table_with_all_constraints() {
    let sql = "CREATE TABLE T (Id INT PRIMARY KEY, a TEXT UNIQUE NOT NULL DEFAULT 'x', b INT DEFAULT -5 UNIQUE)";
    let def = |name: &str, ty, primary, not_null, default| ColumnDef {
        name: name.to_string(), ty, primary, not_null, unique: true, default,
    };
    let columns = vec![
        def("id", Type::Int, true, true, None),
        def("a", Type::Text, false, true, Some((Value::text("x"), false))),
        def("b", Type::Int, false, false, Some((Value::Int(5), true))),
    ];
    assert_eq!(parse(sql), Ok(Statement::CreateTable { name: "t".into(), columns, checks: vec![], foreign: vec![] }));
}

#[test]
fn insert_with_values() {
    let Ok(Statement::Insert { table, columns, source: InsertSource::Values(rows) }) =
        parse("INSERT INTO t (a, b) VALUES (1, 2), (3, 4), (5, 6)") else { panic!("expected an INSERT with values") };
    assert_eq!((table.as_str(), columns, rows.len()), ("t", Some(vec!["a".into(), "b".into()]), 3));
}

#[test]
fn update_with_several_columns() {
    let Ok(Statement::Update { set, filter, .. }) = parse("UPDATE t SET a = 1, b = a = 2 WHERE c") else { panic!("expected an UPDATE") };
    let set: Vec<_> = set.iter().map(|(c, e)| format!("{}: {}", c, show(e))).collect();
    assert_eq!((set.join(", "), filter.is_some()), ("a: 1, b: (a Eq 2)".into(), true));
}

fn is_query_insert(sql: &str) -> bool {
    matches!(parse(sql), Ok(Statement::Insert { source: InsertSource::Query(_), .. }))
}

case!(insert_with_a_query, is_query_insert("INSERT INTO t SELECT 1"), true);
case!(insert_with_columns_and_with, is_query_insert("INSERT INTO t (a) WITH x AS (SELECT 1) SELECT 2"), true);
case!(delete_without_where, parse("DELETE FROM t"), Ok(Statement::Delete { table: "t".into(), filter: None }));
case!(delete_with_where, matches!(parse("DELETE FROM t WHERE a"), Ok(Statement::Delete { filter: Some(_), .. })), true);
case!(drop_table_and_view, (parse("DROP TABLE t"), parse("DROP VIEW v")), (Ok(Statement::DropTable("t".into())), Ok(Statement::DropView("v".into()))));
case!(transaction_statements, ["BEGIN", "COMMIT", "ROLLBACK"].map(parse), [Ok(Statement::Begin), Ok(Statement::Commit), Ok(Statement::Rollback)]);
case!(create_view_with_columns, matches!(parse("CREATE VIEW v (a, b) AS SELECT 1, 2"), Ok(Statement::CreateView { columns: Some(c), .. }) if c.len() == 2), true);
case!(create_view_without_columns, matches!(parse("CREATE VIEW v AS WITH x AS (SELECT 1) SELECT 2"), Ok(Statement::CreateView { columns: None, .. })), true);
case!(
    malformed_statements_are_errors,
    accepted(&["CREATE t (a INT)", "CREATE TABLE t ()", "CREATE TABLE t (a)", "CREATE TABLE t (a FLOAT)",
        "CREATE TABLE t (a INT DEFAULT 1 + 1)", "CREATE TABLE t (a INT PRIMARY)", "INSERT t VALUES (1)",
        "INSERT INTO t VALUES ()", "INSERT INTO t VALUES 1", "INSERT INTO t () VALUES (1)", "UPDATE t a = 1",
        "UPDATE t SET t.a = 1", "DELETE t", "DROP t", "BEGIN 1", "foo", "CREATE VIEW v SELECT 1", "1"]),
    none()
);

fn script(sql: &str) -> Vec<bool> {
    let mut parser = Parser::new(sql);
    std::iter::from_fn(|| parser.next_statement()).map(|s| s.is_ok()).collect()
}

case!(empty_statements_are_ignored, script(";; BEGIN ;; -- x\n; COMMIT;;"), vec![true, true]);
case!(after_an_error_the_next_statement_is_read, script("SELECT FROM 1 2 ; BEGIN; x ';' y; BEGIN;"), vec![false, true, false, true]);

#[test]
fn the_text_of_a_statement_is_as_written() {
    let mut parser = Parser::new(" ; create  TABLE t (s TEXT DEFAULT 'ä;b') -- x\n ; DROP TABLE t");
    let mut texts = Vec::new();
    while let Some(statement) = parser.next_statement() {
        assert!(statement.is_ok());
        texts.push(parser.statement_text().to_string());
    }
    let want = ["create  TABLE t (s TEXT DEFAULT 'ä;b')", "DROP TABLE t"];
    assert!(texts == want, "\nthe_text_of_a_statement_is_as_written\n  expected: {:?}\n  came:     {:?}", want, texts);
}

// CREATE INDEX and DROP INDEX
fn index(name: &str, table: &str, columns: &[&str], unique: bool) -> Result<Statement, Error> {
    let columns = columns.iter().map(|c| c.to_string()).collect();
    Ok(Statement::CreateIndex { name: name.into(), table: table.into(), columns, unique })
}
case!(create_index_of_one_column, parse("CREATE INDEX i ON t (a)"), index("i", "t", &["a"], false));
case!(create_index_of_columns_in_their_order, parse("create index I on T (b, A, c)"), index("i", "t", &["b", "a", "c"], false));
case!(create_unique_index, parse("CREATE UNIQUE INDEX u ON t (a, b)"), index("u", "t", &["a", "b"], true));
case!(drop_index, parse("DROP INDEX Ix"), Ok(Statement::DropIndex("ix".into())));
case!(index_is_a_keyword_not_a_name, (parse("CREATE TABLE index (a INT)"), parse("SELECT a index FROM t"), parse("CREATE INDEX index ON t (a)")), (Err(Error::Syntax), Err(Error::Syntax), Err(Error::Syntax)));
case!(
    malformed_index_statements_are_errors,
    accepted(&["CREATE INDEX", "CREATE INDEX ON t (a)", "CREATE INDEX i t (a)", "CREATE INDEX i ON (a)",
        "CREATE INDEX i ON t ()", "CREATE INDEX i ON t", "CREATE INDEX i ON t a", "CREATE INDEX i ON t (a,)",
        "CREATE INDEX i ON t (a) x", "CREATE UNIQUE i ON t (a)", "CREATE UNIQUE TABLE t (a INT)",
        "CREATE INDEX i ON t (a + 1)", "CREATE INDEX i ON t (t.a)", "DROP INDEX", "DROP INDEX i j", "DROP INDEX 1"]),
    none()
);

// Users, roles, policies and SYNC
fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| n.to_string()).collect()
}

fn policy(all: bool, roles: &[&str]) -> Result<Statement, Error> {
    Ok(Statement::CreatePolicy { name: "p".into(), table: "t".into(), all, roles: names(roles), cond: Expr::Column(None, "a".into()) })
}

case!(create_role, parse("CREATE ROLE Sales"), Ok(Statement::CreateRole("sales".into())));
case!(create_user_without_roles, parse("CREATE USER Ann"), Ok(Statement::CreateUser { name: "ann".into(), roles: vec![] }));
case!(create_user_with_roles, parse("CREATE USER ann ROLE r, S"), Ok(Statement::CreateUser { name: "ann".into(), roles: names(&["r", "s"]) }));
case!(set_user, parse("SET USER Ann"), Ok(Statement::SetUser("ann".into())));
case!(a_policy_is_for_all_by_default, parse("CREATE POLICY p ON t TO r, s USING (a)"), policy(true, &["r", "s"]));
case!(a_policy_for_all, parse("CREATE POLICY p ON t FOR ALL TO r USING (a)"), policy(true, &["r"]));
case!(a_policy_for_select, parse("CREATE POLICY p ON t FOR SELECT TO r USING (a)"), policy(false, &["r"]));
case!(drop_policy, parse("DROP POLICY P ON T"), Ok(Statement::DropPolicy { name: "p".into(), table: "t".into() }));
case!(sync_has_a_path, parse("SYNC 'a b.taulu'"), Ok(Statement::Sync("a b.taulu".into())));
case!(current_user_is_an_expression, expr("CURRENT_USER || 'x' = a"), "((user Concat 'x') Eq a)");
case!(broken_security_statements, accepted(&["CREATE ROLE", "CREATE ROLE a, b", "CREATE USER a ROLE", "CREATE USER a r", "SET USER", "SET ann",
    "SET USER 'ann'", "CREATE POLICY p ON t USING (a)", "CREATE POLICY p ON t TO r", "CREATE POLICY p ON t TO r USING a",
    "CREATE POLICY p ON t FOR UPDATE TO r USING (a)", "CREATE POLICY p TO r USING (a)", "CREATE POLICY p ON t TO r USING (a) x",
    "DROP POLICY p", "DROP ROLE r", "DROP USER u", "SYNC", "SYNC path", "SYNC 1", "SYNC 'a' 'b'", "SELECT 1 AS role", "CREATE TABLE user (a INT)"]), none());

// VACUUM
case!(vacuum, parse("VACUUM"), Ok(Statement::Vacuum));
case!(vacuum_in_lower_case, parse("vacuum"), Ok(Statement::Vacuum));
case!(broken_vacuum_statements, accepted(&["VACUUM t", "VACUUM 'x'", "VACUUM VACUUM", "SELECT vacuum", "CREATE TABLE vacuum (a INT)"]), none());

#[test]
fn the_source_of_a_statement_ends_at_its_semicolon() {
    let mut parser = Parser::new("-- c\n INSERT INTO t\n VALUES (';') -- d\n ; DELETE FROM t \n");
    let mut found = Vec::new();
    while let Some(_) = parser.next_statement() {
        found.push(parser.statement_source().to_string());
    }
    assert_eq!(found, ["INSERT INTO t\n VALUES (';') -- d\n ", "DELETE FROM t"]);
}

// 64-bit literals
case!(a_literal_may_be_the_largest_int, expr("9223372036854775807"), "9223372036854775807");
case!(a_literal_past_the_largest_int_overflows, (parse("SELECT 9223372036854775808"), parse("SELECT 1 + 99999999999999999999")), (Err(Error::Overflow), Err(Error::Overflow)));
case!(minus_before_one_past_the_largest_is_the_smallest_int, expr("-9223372036854775808"), "-9223372036854775808");
case!(minus_before_a_larger_literal_overflows, parse("SELECT -9223372036854775809"), Err(Error::Overflow));
case!(the_smallest_int_needs_the_minus_directly_before, (parse("SELECT -(9223372036854775808)"), parse("SELECT 1 - 9223372036854775808")), (Err(Error::Overflow), Err(Error::Overflow)));
case!(minus_minus_before_the_smallest_is_a_negation, expr("- -9223372036854775808"), "(--9223372036854775808)");
case!(a_default_may_be_the_smallest_int, match parse("CREATE TABLE t (a INT DEFAULT -9223372036854775808)") { Ok(Statement::CreateTable { columns, .. }) => columns[0].default.clone(), _ => None }, Some((Value::Int(i64::MIN), false)));
case!(a_default_past_the_largest_int_overflows, parse("CREATE TABLE t (a INT DEFAULT 9223372036854775808)"), Err(Error::Overflow));
case!(limit_offset_and_frames_past_the_largest_int_overflow, ["SELECT 1 LIMIT 9223372036854775808", "SELECT 1 LIMIT 1 OFFSET 99999999999999999999", "SELECT sum(1) OVER (ROWS BETWEEN 9223372036854775808 PRECEDING AND CURRENT ROW)", "SELECT ntile(9223372036854775808) OVER ()"].map(|s| parse(s).err()), [Some(Error::Overflow); 4]);
case!(the_first_problem_from_the_left_is_the_error, (parse("SELECT 99999999999999999999 FROM"), parse("SELECT FROM 99999999999999999999")), (Err(Error::Overflow), Err(Error::Syntax)));
case!(leading_zeros_in_literals, expr("007"), "7");

// Nesting depth
fn depth_error(sql: &str) -> bool {
    parse(sql) == Err(Error::Syntax)
}
case!(a_chain_of_600_operators_is_too_deep, depth_error(&format!("SELECT 1{}", " + 1".repeat(599))), true);
case!(nots_count_each_are_too_deep, (expr(&format!("{}1", "NOT ".repeat(400))).len() > 1, depth_error(&format!("SELECT {}1", "NOT ".repeat(600)))), (true, true));
case!(minus_signs_count_each, (expr(&format!("{}1", "- ".repeat(400))).len() > 1, depth_error(&format!("SELECT {}1", "- ".repeat(600)))), (true, true));
case!(six_hundred_parentheses_are_too_deep, depth_error(&format!("SELECT {}1{}", "(".repeat(600), ")".repeat(600))), true);
case!(left_nested_parentheses_with_operators_count_both, (expr(&format!("{}1{}", "(".repeat(200), " + 1)".repeat(200))).len() > 1, depth_error(&format!("SELECT {}1{}", "(".repeat(300), " + 1)".repeat(300)))), (true, true));
case!(nested_calls_count_each, (expr(&format!("{}1{}", "abs(".repeat(400), ")".repeat(400))).len() > 1, depth_error(&format!("SELECT {}1{}", "abs(".repeat(600), ")".repeat(600)))), (true, true));
case!(nested_case_counts_each, (expr(&format!("{}1{}", "CASE WHEN 1 THEN ".repeat(400), " END".repeat(400))).len() > 1, depth_error(&format!("SELECT {}1{}", "CASE WHEN 1 THEN ".repeat(600), " END".repeat(600)))), (true, true));
case!(nested_subqueries_count_each, (parse(&format!("SELECT {}1{}", "(SELECT ".repeat(400), ")".repeat(400))).is_ok(), depth_error(&format!("SELECT {}1{}", "(SELECT ".repeat(600), ")".repeat(600)))), (true, true));
case!(nested_in_lists_count_each, (parse(&format!("SELECT {}1{}", "1 IN (".repeat(400), ")".repeat(400))).is_ok(), depth_error(&format!("SELECT {}1{}", "1 IN (".repeat(600), ")".repeat(600)))), (true, true));
case!(a_chain_of_set_operations_counts_each, (parse(&format!("SELECT 1{}", " UNION SELECT 1".repeat(400))).is_ok(), depth_error(&format!("SELECT 1{}", " UNION ALL SELECT 1".repeat(600)))), (true, true));
case!(nested_from_subqueries_count_each, (parse(&format!("SELECT * FROM {}t{}", "(SELECT * FROM ".repeat(400), ") x".repeat(400))).is_ok(), depth_error(&format!("SELECT * FROM {}t{}", "(SELECT * FROM ".repeat(600), ") x".repeat(600)))), (true, true));
case!(a_deep_where_in_update_is_too_deep, depth_error(&format!("UPDATE t SET a = 1 WHERE {}1{}", "(".repeat(600), ")".repeat(600))), true);
case!(too_deep_before_a_big_literal_is_syntax, parse(&format!("SELECT 1{} + 99999999999999999999", " + 1".repeat(600))), Err(Error::Syntax));
case!(the_depth_starts_again_with_each_statement, { let mut p = Parser::new(&format!("SELECT {}1{}; SELECT 1;", "(".repeat(600), ")".repeat(600))); (p.next_statement().map(|r| r.is_err()), p.next_statement().map(|r| r.is_ok())) }, (Some(true), Some(true)));
case!(a_very_deep_statement_does_not_crash_the_parser, depth_error(&format!("SELECT {}1{}", "(".repeat(100000), ")".repeat(100000))), true);

// CHECK and foreign keys
#[test]
fn checks_of_columns_and_of_the_table_are_gathered() {
    let sql = "CREATE TABLE t (a INT CHECK (a > 0) NOT NULL, CHECK (a < b), b INT CHECK (b <> a))";
    let Ok(Statement::CreateTable { columns, checks, .. }) = parse(sql) else { panic!("not a CREATE TABLE") };
    let names: Vec<&str> = columns.iter().map(|c| c.name.as_str()).collect();
    let checks: Vec<String> = checks.iter().map(show).collect();
    assert_eq!((names, columns[0].not_null, checks), (vec!["a", "b"], true, vec!["(a Gt 0)".to_string(), "(a Lt b)".to_string(), "(b Ne a)".to_string()]));
}

fn foreign_keys(sql: &str) -> Vec<ForeignKey> {
    match parse(sql) {
        Ok(Statement::CreateTable { foreign, .. }) => foreign,
        other => panic!("{}: expected a CREATE TABLE, came {:?}", sql, other),
    }
}

fn key(columns: &[&str], parent: &str, parent_columns: Option<&[&str]>, on_delete: Action, on_update: Action) -> ForeignKey {
    let names = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    ForeignKey { columns: names(columns), parent: parent.to_string(), parent_columns: parent_columns.map(names), on_delete, on_update }
}

case!(a_column_references_the_primary_key_with_no_action, foreign_keys("CREATE TABLE t (a INT REFERENCES P UNIQUE)"), vec![key(&["a"], "p", None, Action::NoAction, Action::NoAction)]);
case!(a_column_references_columns_with_actions, foreign_keys("CREATE TABLE t (a INT REFERENCES p (x) ON UPDATE CASCADE ON DELETE SET NULL)"), vec![key(&["a"], "p", Some(&["x"]), Action::SetNull, Action::Cascade)]);
case!(a_table_foreign_key_names_its_columns, foreign_keys("CREATE TABLE t (FOREIGN KEY (b, a) REFERENCES q (x, y) ON DELETE RESTRICT ON UPDATE NO ACTION, a INT, b INT)"), vec![key(&["b", "a"], "q", Some(&["x", "y"]), Action::Restrict, Action::NoAction)]);
case!(a_column_may_reference_twice, foreign_keys("CREATE TABLE t (a INT REFERENCES p ON DELETE CASCADE REFERENCES q)").len(), 2);
case!(constraint_syntax_errors, accepted(&[
    "CREATE TABLE t (a INT CHECK a > 0)",
    "CREATE TABLE t (a INT CHECK ())",
    "CREATE TABLE t (a INT REFERENCES p ON DELETE CASCADE ON DELETE SET NULL)",
    "CREATE TABLE t (a INT REFERENCES p ON UPDATE CASCADE ON UPDATE CASCADE)",
    "CREATE TABLE t (a INT REFERENCES p ON INSERT CASCADE)",
    "CREATE TABLE t (a INT REFERENCES p ON DELETE NO)",
    "CREATE TABLE t (a INT REFERENCES p ON DELETE SET DEFAULT)",
    "CREATE TABLE t (a INT REFERENCES p ())",
    "CREATE TABLE t (a INT, FOREIGN (a) REFERENCES p)",
    "CREATE TABLE t (a INT, FOREIGN KEY a REFERENCES p)",
    "CREATE TABLE t (CHECK (1))",
    "CREATE TABLE t (a INT,)",
]), none());
case!(the_new_keywords_are_no_names, accepted(&["CREATE TABLE no (a INT)", "SELECT 1 AS cascade", "SELECT check FROM t", "CREATE TABLE t (action INT)", "SELECT restrict, foreign, references FROM t"]), none());

// Parameters
fn with_values(sql: &str, values: &[Value]) -> Result<Statement, Error> {
    Parser::with_values(sql, values.to_vec()).next_statement().unwrap_or(Err(Error::Syntax))
}

fn param_expr(text: &str, values: &[Value]) -> String {
    match with_values(&format!("SELECT {}", text), values) {
        Ok(Statement::Query(q)) => match &q.first.items[..] {
            [Item::Expr(e, None)] => show(e),
            other => panic!("{}: expected one expression, came {:?}", text, other),
        },
        Err(kind) => kind.to_string(),
        other => panic!("{}: expected a query, came {:?}", text, other),
    }
}

fn parameter_errors(list: &[(&str, usize)]) -> Vec<String> {
    let values = |n: usize| vec![Value::Int(1); n];
    let failing = list.iter().filter(|(sql, n)| with_values(sql, &values(*n)) != Err(Error::Parameter));
    failing.map(|(sql, n)| format!("{} with {} values", sql, n)).collect()
}

case!(parameters_take_their_values_from_left_to_right, param_expr("? - ? || ?", &[Value::Int(1), Value::text("x"), Value::Null]), "(?1 Sub (?x Concat ?NULL))");
case!(a_parameter_binds_as_a_literal_does, param_expr("-? * ?", &[Value::Int(2), Value::Int(3)]), "((-?2) Mul ?3)");
case!(
    a_parameter_stands_wherever_an_expression_does,
    [
        "SELECT ? FROM t WHERE a = ? GROUP BY a HAVING COUNT(*) > ? ORDER BY ?",
        "SELECT * FROM t JOIN u ON t.a = ? WHERE b IN (?, ?) AND c BETWEEN ? AND ? AND d LIKE ?",
        "SELECT CASE ? WHEN ? THEN ? ELSE ? END, SUBSTR(?, ?, ?), (SELECT ?), EXISTS (SELECT ? FROM t)",
        "INSERT INTO t VALUES (?, ?)",
        "UPDATE t SET a = ? WHERE b = ?",
        "DELETE FROM t WHERE a IN (SELECT ? FROM u)",
        "WITH x AS (SELECT ? AS n) SELECT n FROM x",
        "SELECT LAG(a, 1, ?) OVER (PARTITION BY ? ORDER BY ?) FROM t",
    ]
    .iter()
    .filter(|sql| {
        let count = sql.matches('?').count();
        with_values(sql, &vec![Value::Int(1); count]).is_err()
    })
    .count(),
    0
);
case!(
    a_parameter_where_a_literal_or_a_name_is_asked_is_a_syntax_error,
    [
        "SELECT 1 LIMIT ?", "SELECT 1 LIMIT 1 OFFSET ?", "CREATE TABLE t (a INT DEFAULT ?)",
        "SELECT NTILE(?) OVER () FROM t", "SELECT LAG(a, ?) OVER () FROM t", "SYNC ?",
        "SELECT a FROM ?", "SELECT a AS ? FROM t", "UPDATE t SET ? = 1", "SELECT a FROM t GROUP BY ?",
        "SELECT SUM(a) OVER (ROWS BETWEEN ? PRECEDING AND CURRENT ROW) FROM t", "SET USER ?",
    ]
    .iter()
    .filter(|sql| with_values(sql, &[Value::Int(1)]) != Err(Error::Syntax))
    .count(),
    0
);
case!(
    a_parameter_in_a_kept_statement_is_a_parameter_error,
    parameter_errors(&[
        ("CREATE VIEW v AS SELECT ?", 1),
        ("CREATE TABLE t (a INT CHECK (a > ?))", 1),
        ("CREATE POLICY p ON t TO r USING (a = ?)", 1),
    ]),
    none()
);
case!(a_parameter_in_a_script_is_a_parameter_error, parse("SELECT ?"), Err(Error::Parameter));
case!(
    a_count_of_values_other_than_the_count_of_parameters_is_a_parameter_error,
    parameter_errors(&[("SELECT ?", 0), ("SELECT ?", 2), ("SELECT 1", 1), ("SELECT ?, ?", 1)]),
    none()
);
case!(a_syntax_error_comes_before_a_parameter_error, with_values("SELECT ? FROM", &[]), Err(Error::Syntax));
case!(
    the_source_of_a_statement_has_the_literals_of_its_values,
    {
        let values = vec![Value::Int(-5), Value::text("it's"), Value::Null];
        let mut parser = Parser::with_values("UPDATE t SET a = ?, b = ? WHERE c IS ? ;", values);
        let _ = parser.next_statement();
        parser.statement_source()
    },
    "UPDATE t SET a = -5, b = 'it''s' WHERE c IS NULL "
);
case!(statements_that_are_not_empty_are_counted, Parser::new(";; SELECT 1; ;SELECT 'a;b' -- ;x\n;").count_statements(), 2);
