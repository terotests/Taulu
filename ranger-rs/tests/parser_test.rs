use ranger::prelude::*;

use crate::ast::*;
use crate::parser::{Parser, MAX_DEPTH};
use crate::value::{show, Value};

fn list(args: &Vec<Expr>) -> string {
    let mut out = String::new();
    for a in args.iter() {
        out.push(' ');
        out.push_str(&tree(a));
    }
    out
}

/// An expression as `(Operator operand ...)`.
fn tree(e: &Expr) -> string {
    match e {
        Expr::Lit(l) => match &l.v {
            Value::Text(s) => format!("'{}'", s),
            _ => show(&l.v),
        },
        Expr::Column(c) => {
            if c.table == "" {
                c.name.clone()
            } else {
                format!("{}.{}", c.table, c.name)
            }
        }
        Expr::User => "CURRENT_USER".to_string(),
        Expr::Param(k) => format!("?{}", k),
        Expr::Call(c) => format!("({:?}{})", c.op, list(&c.args)),
        Expr::Chain(c) => {
            let mut out = tree(&c.first);
            for s in c.steps.iter() {
                out = format!("({:?} {} {})", s.op, out, tree(&s.e));
            }
            out
        }
        Expr::Scalar(q) => format!("(Scalar {})", query_tree(q)),
        Expr::Exists(q) => format!("(Exists {})", query_tree(q)),
        Expr::InQuery(q) => format!("(InQuery {} {})", tree(&q.x), query_tree(&q.query)),
        Expr::Agg(a) => format!("({:?}{}{}{})", a.fun, if a.star { " *" } else { "" }, if a.distinct { " distinct" } else { "" }, list(&a.args)),
        Expr::Window(w) => {
            let mut order = String::new();
            for k in w.order.iter() {
                order.push_str(&format!(" {}{}", tree(&k.e), if k.desc { " desc" } else { "" }));
            }
            format!("({:?}{} n{} part{} order{} {}:{}..{}:{})", w.fun, list(&w.args), w.n, list(&w.partition), order, w.start.side, w.start.offset, w.end.side, w.end.offset)
        }
    }
}

fn query_tree(q: &Query) -> string {
    let mut out = String::new();
    for c in q.with.iter() {
        out.push_str(&format!("with{} {}[{}] ({}) ", if q.recursive { " recursive" } else { "" }, c.name, c.cols.join(","), query_tree(&c.query)));
    }
    for p in q.parts.iter() {
        if p.op != SetOp::First {
            out.push_str(&format!(" {:?} ", p.op));
        }
        out.push_str(&select_tree(&p.select));
    }
    for k in q.order.iter() {
        out.push_str(&format!(" order {}{}{}", tree(&k.e), if k.bare { " bare" } else { "" }, if k.desc { " desc" } else { "" }));
    }
    if q.limit >= 0 {
        out.push_str(&format!(" limit {} offset {}", q.limit, q.offset));
    }
    out
}

fn select_tree(s: &Select) -> string {
    let mut out = String::from(if s.distinct { "distinct" } else { "select" });
    for i in s.items.iter() {
        match i {
            Item::Star => out.push_str(" *"),
            Item::TableStar(t) => out.push_str(&format!(" {}.*", t)),
            Item::Value(v) => {
                out.push_str(&format!(" {}", tree(&v.e)));
                if v.alias != "" {
                    out.push_str(&format!(":{}", v.alias));
                }
            }
        }
    }
    for f in s.sources.iter() {
        out.push_str(if f.left { " left " } else { " from " });
        if let Some(q) = &f.query {
            out.push_str(&format!("({})", query_tree(q)));
        }
        out.push_str(&format!("{}:{}", f.table, f.name));
        if let Some(on) = &f.on {
            out.push_str(&format!(" on {}", tree(on)));
        }
    }
    if let Some(c) = &s.cond {
        out.push_str(&format!(" where {}", tree(c)));
    }
    if s.group.len() > 0 {
        out.push_str(&format!(" group{}", list(&s.group)));
    }
    if let Some(h) = &s.having {
        out.push_str(&format!(" having {}", tree(h)));
    }
    out
}

fn cond_tree(c: &Option<Expr>) -> string {
    match c {
        Some(e) => format!(" where {}", tree(e)),
        None => String::new(),
    }
}

fn statement_tree(s: &Statement) -> string {
    match s {
        Statement::CreateTable(c) => {
            let mut out = format!("create {}", c.name);
            for d in c.cols.iter() {
                out.push_str(&format!(" {}:{:?}:{}:{}:{}", d.name, d.ty, d.not_null, d.unique, show(&d.default)));
            }
            for e in c.checks.iter() {
                out.push_str(&format!(" check {}", tree(e)));
            }
            for f in c.foreign.iter() {
                out.push_str(&format!(" foreign [{}] {}[{}] {:?} {:?}", f.cols.join(","), f.parent, f.parent_cols.join(","), f.on_delete, f.on_update));
            }
            out
        }
        Statement::DropTable(t) => format!("drop table {}", t),
        Statement::CreateView(v) => format!("view {}[{}] {}", v.name, v.cols.join(","), query_tree(&v.query)),
        Statement::DropView(t) => format!("drop view {}", t),
        Statement::CreateIndex(c) => format!("{}index {} on {}[{}]", if c.unique { "unique " } else { "" }, c.name, c.table, c.cols.join(",")),
        Statement::DropIndex(i) => format!("drop index {}", i),
        Statement::CreateRole(r) => format!("role {}", r),
        Statement::CreateUser(u) => format!("user {}[{}]", u.name, u.roles.join(",")),
        Statement::CreatePolicy(p) => format!("policy {} on {} all:{} [{}] {}", p.name, p.table, p.all, p.roles.join(","), tree(&p.cond)),
        Statement::DropPolicy(p) => format!("drop policy {} on {}", p.name, p.table),
        Statement::SetUser(u) => format!("set user {}", u),
        Statement::Sync(path) => format!("sync {}", path),
        Statement::Vacuum => "vacuum".to_string(),
        Statement::Insert(i) => {
            let mut out = format!("insert {}[{}]", i.table, i.cols.join(","));
            for r in i.rows.iter() {
                out.push_str(&format!(" ({} )", list(&r.items)));
            }
            if let Some(q) = &i.query {
                out.push_str(&format!(" {}", query_tree(q)));
            }
            out
        }
        Statement::Update(u) => {
            let mut out = format!("update {}", u.table);
            for a in u.sets.iter() {
                out.push_str(&format!(" {}:={}", a.col, tree(&a.e)));
            }
            out + &cond_tree(&u.cond)
        }
        Statement::Delete(d) => format!("delete {}{}", d.table, cond_tree(&d.cond)),
        Statement::Begin => "begin".to_string(),
        Statement::Commit => "commit".to_string(),
        Statement::Rollback => "rollback".to_string(),
        Statement::Select(q) => query_tree(q),
    }
}

/// The tree of a statement, or its error.
fn st(src: &str) -> string {
    let mut p = Parser::new(src);
    match p.statement() {
        Ok(s) => statement_tree(&s),
        Err(e) => e,
    }
}

/// The tree of an expression, or its error.
fn ex(src: &str) -> string {
    let s = st(&format!("SELECT {};", src));
    match s.find("select ") {
        Some(i) => s[i + 7..].to_string(),
        None => s,
    }
}

// ---- precedence

#[test]
fn minus_binds_tighter_than_concatenation() {
    assert_eq!(ex("-a || b"), "(Concat (Neg a) b)");
}

#[test]
fn concatenation_binds_tighter_than_times() {
    assert_eq!(ex("a * b || c"), "(Mul a (Concat b c))");
}

#[test]
fn times_binds_tighter_than_plus() {
    assert_eq!(ex("a + b * c - d % e"), "(Sub (Add a (Mul b c)) (Mod d e))");
}

#[test]
fn plus_binds_tighter_than_comparison() {
    assert_eq!(ex("a + 1 < b - 1"), "(Lt (Add a 1) (Sub b 1))");
}

#[test]
fn comparison_binds_tighter_than_not() {
    assert_eq!(ex("NOT a = b"), "(Not (Eq a b))");
}

#[test]
fn not_binds_tighter_than_and() {
    assert_eq!(ex("NOT a AND NOT b"), "(And (Not a) (Not b))");
}

#[test]
fn and_binds_tighter_than_or() {
    assert_eq!(ex("a OR b AND c OR d"), "(Or a (And b c) d)");
}

#[test]
fn minus_is_left_associative() {
    assert_eq!(ex("a - b - c"), "(Sub (Sub a b) c)");
}

#[test]
fn division_and_times_are_left_associative() {
    assert_eq!(ex("a / b * c"), "(Mul (Div a b) c)");
}

#[test]
fn parentheses_go_first() {
    assert_eq!(ex("(a + b) * (c OR d)"), "(Mul (Add a b) (Or c d))");
}

#[test]
fn repeated_minus_signs_nest() {
    assert_eq!(ex("- - a"), "(Neg (Neg a))");
}

#[test]
fn between_takes_its_own_and() {
    assert_eq!(ex("a BETWEEN 1 AND 2 AND b"), "(And (Between a 1 2) b)");
}

// ---- expression forms

#[test]
fn both_forms_of_not_equal_are_the_same() {
    assert_eq!(ex("a <> b AND a != b"), "(And (Ne a b) (Ne a b))");
}

#[test]
fn the_other_comparisons_parse() {
    assert_eq!(ex("a <= b OR a > b OR a >= b"), "(Or (Le a b) (Gt a b) (Ge a b))");
}

#[test]
fn is_null_and_is_not_null_parse() {
    assert_eq!(ex("a IS NULL OR b IS NOT NULL"), "(Or (IsNull a) (Not (IsNull b)))");
}

#[test]
fn in_list_and_not_in_list_parse() {
    assert_eq!(ex("a IN (1, 2) OR a NOT IN (3)"), "(Or (InList a 1 2) (Not (InList a 3)))");
}

#[test]
fn in_query_parses() {
    assert_eq!(ex("a IN (SELECT 1)"), "(InQuery a select 1)");
}

#[test]
fn in_with_a_query_in_more_parentheses_is_a_list() {
    assert_eq!(ex("a IN ((SELECT 1))"), "(InList a (Scalar select 1))");
}

#[test]
fn not_between_and_not_like_parse() {
    assert_eq!(ex("a NOT BETWEEN 1 AND 2 OR a NOT LIKE 'x'"), "(Or (Not (Between a 1 2)) (Not (Like a 'x')))");
}

#[test]
fn case_with_conditions_parses() {
    assert_eq!(ex("CASE WHEN a THEN 1 WHEN b THEN 2 ELSE 3 END"), "(CaseWhen a 1 b 2 3)");
}

#[test]
fn case_with_a_value_parses() {
    assert_eq!(ex("CASE a WHEN 1 THEN 2 END"), "(CaseOf a 1 2)");
}

#[test]
fn scalar_query_and_exists_parse() {
    assert_eq!(ex("(SELECT 1) + 1, EXISTS (SELECT 2)"), "(Add (Scalar select 1) 1) (Exists select 2)");
}

#[test]
fn literals_parse() {
    assert_eq!(ex("1, 'a''b', NULL"), "1 'a'b' NULL");
}

#[test]
fn qualified_columns_parse() {
    assert_eq!(ex("T.Col"), "t.col");
}

#[test]
fn scalar_functions_parse() {
    assert_eq!(ex("SUBSTR(a, 1, 2), Length(a)"), "(Substr a 1 2) (Length a)");
}

#[test]
fn a_function_without_arguments_parses_for_the_binder_to_refuse() {
    assert_eq!(ex("LENGTH()"), "(Length)");
}

#[test]
fn aggregates_parse() {
    assert_eq!(ex("COUNT(*), COUNT(a), COUNT(DISTINCT a), SUM(a)"), "(Count *) (Count a) (Count distinct a) (Sum a)");
}

#[test]
fn a_window_without_a_frame_ends_at_the_current_row() {
    assert_eq!(ex("SUM(a) OVER (PARTITION BY b, c ORDER BY d DESC, e)"), "(Sum a n1 part b c order d desc e -1:0..0:0)");
}

#[test]
fn frame_bounds_parse() {
    assert_eq!(ex("SUM(a) OVER (ROWS BETWEEN 2 PRECEDING AND 3 FOLLOWING)"), "(Sum a n1 part order 0:-2..0:3)");
}

#[test]
fn unbounded_frame_bounds_parse() {
    assert_eq!(ex("COUNT(*) OVER (ROWS BETWEEN CURRENT ROW AND UNBOUNDED FOLLOWING)"), "(Count n1 part order 0:0..1:0)");
}

#[test]
fn lag_keeps_its_distance_and_default_apart() {
    assert_eq!(ex("LAG(a, 2, b) OVER (ORDER BY c)"), "(Lag a b n2 part order c -1:0..0:0)");
}

#[test]
fn ntile_keeps_its_number() {
    assert_eq!(ex("NTILE(4) OVER ()"), "(Ntile n4 part order -1:0..0:0)");
}

// ---- queries

#[test]
fn items_have_aliases_with_and_without_as() {
    assert_eq!(st("SELECT a AS x, b y, *, t.* FROM t;"), "select a:x b:y * t.* from t:t");
}

#[test]
fn every_join_form_parses() {
    assert_eq!(st("SELECT * FROM a, b CROSS JOIN c JOIN d ON 1 INNER JOIN e ON 2 LEFT JOIN f ON 3 LEFT OUTER JOIN g ON 4;"), "select * from a:a from b:b from c:c from d:d on 1 from e:e on 2 left f:f on 3 left g:g on 4");
}

#[test]
fn sources_have_aliases() {
    assert_eq!(st("SELECT * FROM t AS a, t b, (SELECT 1) AS c, (SELECT 2) d;"), "select * from t:a from t:b from (select 1):c from (select 2):d");
}

#[test]
fn all_clauses_parse_in_order() {
    assert_eq!(st("SELECT DISTINCT a FROM t WHERE b GROUP BY a, t.c HAVING d ORDER BY 1, e DESC, f + 1 ASC LIMIT 3 OFFSET 4;"), "distinct a from t:t where b group a t.c having d order 1 bare order e bare desc order (Add f 1) limit 3 offset 4");
}

#[test]
fn set_operations_parse_from_left_to_right() {
    assert_eq!(st("SELECT 1 UNION SELECT 2 UNION ALL SELECT 3 EXCEPT SELECT 4 INTERSECT SELECT 5;"), "select 1 Union select 2 UnionAll select 3 Except select 4 Intersect select 5");
}

#[test]
fn with_parses() {
    assert_eq!(st("WITH a AS (SELECT 1), b (x, y) AS (SELECT 2, 3) SELECT 4;"), "with a[] (select 1) with b[x,y] (select 2 3) select 4");
}

#[test]
fn with_recursive_parses() {
    assert_eq!(st("WITH RECURSIVE a AS (SELECT 1) SELECT 4;"), "with recursive a[] (select 1) select 4");
}

#[test]
fn with_may_start_any_query() {
    assert_eq!(ex("(WITH a AS (SELECT 1) SELECT 2)"), "(Scalar with a[] (select 1) select 2)");
}

// ---- other statements

#[test]
fn create_table_parses_constraints_in_any_order() {
    assert_eq!(st("CREATE TABLE t (a INT PRIMARY KEY, b TEXT DEFAULT 'x' NOT NULL, c INT UNIQUE DEFAULT -3, d TEXT);"), "create t a:Int:true:true:NULL b:Text:true:false:x c:Int:false:true:-3 d:Text:false:false:NULL");
}

#[test]
fn two_primary_keys_are_a_syntax_error() {
    assert_eq!(st("CREATE TABLE t (a INT PRIMARY KEY, b INT PRIMARY KEY);"), "syntax");
}

// ---- CHECK and foreign keys

#[test]
fn a_check_is_a_column_or_a_table_constraint() {
    assert_eq!(st("CREATE TABLE t (a INT CHECK (a > 0) NOT NULL, CHECK (a < b), b INT);"), "create t a:Int:true:false:NULL b:Int:false:false:NULL check (Gt a 0) check (Lt a b)");
}

#[test]
fn a_column_reference_refers_with_that_column() {
    assert_eq!(st("CREATE TABLE t (a INT REFERENCES p, b INT REFERENCES q (x));"), "create t a:Int:false:false:NULL b:Int:false:false:NULL foreign [a] p[] NoAction NoAction foreign [b] q[x] NoAction NoAction");
}

#[test]
fn a_table_foreign_key_names_its_columns() {
    assert_eq!(st("CREATE TABLE t (a INT, b INT, FOREIGN KEY (a, b) REFERENCES p (x, y));"), "create t a:Int:false:false:NULL b:Int:false:false:NULL foreign [a,b] p[x,y] NoAction NoAction");
}

#[test]
fn on_delete_and_on_update_come_in_either_order() {
    assert_eq!((st("CREATE TABLE t (a INT REFERENCES p ON DELETE CASCADE ON UPDATE SET NULL);"), st("CREATE TABLE t (a INT REFERENCES p ON UPDATE RESTRICT ON DELETE NO ACTION);")), ("create t a:Int:false:false:NULL foreign [a] p[] Cascade SetNull".to_string(), "create t a:Int:false:false:NULL foreign [a] p[] NoAction Restrict".to_string()));
}

#[test]
fn an_on_clause_given_twice_is_a_syntax_error() {
    assert_eq!((st("CREATE TABLE t (a INT REFERENCES p ON DELETE CASCADE ON DELETE CASCADE);"), st("CREATE TABLE t (a INT REFERENCES p ON UPDATE CASCADE ON UPDATE RESTRICT);")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn an_unknown_action_is_a_syntax_error() {
    assert_eq!((st("CREATE TABLE t (a INT REFERENCES p ON DELETE SET DEFAULT);"), st("CREATE TABLE t (a INT REFERENCES p ON DELETE NO);")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn a_foreign_key_needs_its_columns_in_parentheses() {
    assert_eq!((st("CREATE TABLE t (a INT, FOREIGN KEY a REFERENCES p);"), st("CREATE TABLE t (a INT, FOREIGN KEY () REFERENCES p);")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn a_table_of_constraints_only_is_a_syntax_error() {
    assert_eq!(st("CREATE TABLE t (CHECK (1));"), "syntax");
}

#[test]
fn a_check_may_not_be_empty() {
    assert_eq!(st("CREATE TABLE t (a INT CHECK ());"), "syntax");
}

#[test]
fn drop_statements_parse() {
    assert_eq!((st("DROP TABLE t;"), st("DROP VIEW v;")), ("drop table t".to_string(), "drop view v".to_string()));
}

#[test]
fn create_view_parses() {
    assert_eq!(st("CREATE VIEW v (a) AS SELECT 1;"), "view v[a] select 1");
}

#[test]
fn insert_values_parses() {
    assert_eq!(st("INSERT INTO t (a, b) VALUES (1, 2), (3, NULL);"), "insert t[a,b] ( 1 2 ) ( 3 NULL )");
}

#[test]
fn insert_select_parses() {
    assert_eq!(st("INSERT INTO t WITH a AS (SELECT 1) SELECT 2;"), "insert t[] with a[] (select 1) select 2");
}

#[test]
fn update_parses() {
    assert_eq!(st("UPDATE t SET a = a + 1, b = 2 WHERE c = 3;"), "update t a:=(Add a 1) b:=2 where (Eq c 3)");
}

#[test]
fn delete_parses() {
    assert_eq!((st("DELETE FROM t;"), st("DELETE FROM t WHERE a;")), ("delete t".to_string(), "delete t where a".to_string()));
}

#[test]
fn transaction_statements_parse() {
    assert_eq!((st("BEGIN;"), st("commit;"), st("Rollback;")), ("begin".to_string(), "commit".to_string(), "rollback".to_string()));
}

// ---- the script

#[test]
fn empty_statements_are_passed_over() {
    let mut p = Parser::new(" ;; -- x\n ; ");
    assert!(p.at_end());
}

#[test]
fn after_an_error_parsing_goes_on_after_the_semicolon() {
    let mut p = Parser::new("SELECT FROM 'a;b' x; BEGIN;");
    let failed = p.statement().is_err();
    p.skip();
    let next = match p.statement() {
        Ok(s) => statement_tree(&s),
        Err(e) => e,
    };
    assert_eq!((failed, next), (true, "begin".to_string()));
}

#[test]
fn skipping_stops_at_the_end_of_the_script() {
    let mut p = Parser::new("SELECT 'a");
    let failed = p.statement().is_err();
    p.skip();
    assert!(failed && p.at_end());
}

// ---- syntax errors

#[test]
fn comparisons_do_not_chain() {
    assert_eq!((ex("1 = 1 = 1"), ex("a IS NULL IS NULL"), ex("a AND b < c < d")), ("syntax".to_string(), "syntax".to_string(), "syntax".to_string()));
}

#[test]
fn a_statement_needs_its_semicolon() {
    assert_eq!(st("SELECT 1"), "syntax");
}

#[test]
fn an_unknown_statement_is_a_syntax_error() {
    assert_eq!(st("EXPLAIN SELECT 1;"), "syntax");
}

#[test]
fn a_select_needs_items() {
    assert_eq!(st("SELECT FROM t;"), "syntax");
}

#[test]
fn a_keyword_is_not_a_name() {
    assert_eq!(st("SELECT 1 AS order;"), "syntax");
}

#[test]
fn a_function_name_is_not_a_name() {
    assert_eq!(st("SELECT 1 AS count;"), "syntax");
}

#[test]
fn an_unknown_function_is_a_syntax_error() {
    assert_eq!(ex("foo(1)"), "syntax");
}

#[test]
fn a_query_in_from_needs_an_alias() {
    assert_eq!(st("SELECT * FROM (SELECT 1);"), "syntax");
}

#[test]
fn a_join_needs_its_condition() {
    assert_eq!(st("SELECT * FROM a JOIN b;"), "syntax");
}

#[test]
fn group_by_takes_only_columns() {
    assert_eq!((st("SELECT 1 FROM t GROUP BY a + 1;"), st("SELECT 1 FROM t GROUP BY 1;")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn group_by_lets_an_aggregate_through_for_the_binder() {
    assert_eq!(st("SELECT 1 FROM t GROUP BY COUNT(*);"), "select 1 from t:t group (Count *)");
}

#[test]
fn limit_takes_only_a_literal() {
    assert_eq!((st("SELECT 1 LIMIT a;"), st("SELECT 1 LIMIT -1;")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn order_by_comes_after_set_operations() {
    assert_eq!(st("SELECT 1 ORDER BY 1 UNION SELECT 2;"), "syntax");
}

#[test]
fn not_cannot_stand_inside_a_comparison() {
    assert_eq!(ex("1 = NOT 2"), "syntax");
}

#[test]
fn an_empty_in_list_is_a_syntax_error() {
    assert_eq!(ex("1 IN ()"), "syntax");
}

#[test]
fn unfinished_expressions_are_syntax_errors() {
    assert_eq!((ex("1 +"), ex("(1"), ex("CASE WHEN 1 THEN 2"), ex("CASE END")), ("syntax".to_string(), "syntax".to_string(), "syntax".to_string(), "syntax".to_string()));
}

#[test]
fn only_count_takes_a_star_or_distinct() {
    assert_eq!((ex("SUM(*)"), ex("SUM(DISTINCT a)")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn every_window_only_function_needs_over() {
    let mut got = String::new();
    for f in "ROW_NUMBER() RANK() DENSE_RANK() NTILE(2) LAG(a) LEAD(a) FIRST_VALUE(a) LAST_VALUE(a)".split(' ') {
        got.push_str(&ex(f));
        got.push(' ');
    }
    assert_eq!(got, "syntax syntax syntax syntax syntax syntax syntax syntax ");
}

#[test]
fn over_after_another_function_is_a_syntax_error() {
    assert_eq!((ex("LENGTH(a) OVER ()"), ex("COUNT(DISTINCT a) OVER ()")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn ntile_needs_a_positive_literal() {
    assert_eq!((ex("NTILE(a) OVER ()"), ex("NTILE(0) OVER ()"), ex("NTILE('1') OVER ()")), ("syntax".to_string(), "syntax".to_string(), "syntax".to_string()));
}

#[test]
fn lag_and_lead_need_a_literal_distance() {
    assert_eq!((ex("LAG(a, b) OVER ()"), ex("LEAD(a, -1) OVER ()")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn a_frame_needs_both_bounds() {
    assert_eq!((ex("SUM(a) OVER (ROWS 1 PRECEDING)"), ex("SUM(a) OVER (ROWS BETWEEN a PRECEDING AND CURRENT ROW)")), ("syntax".to_string(), "syntax".to_string()));
}

// ---- size

#[test]
fn three_hundred_parentheses_parse() {
    assert_eq!(ex(&format!("{}a{}", "(".repeat(300), ")".repeat(300))), "a");
}

#[test]
fn a_chain_of_four_hundred_operators_is_one_node() {
    let src = format!("SELECT a{};", " AND a".repeat(400));
    let mut p = Parser::new(&src);
    let count = match p.statement() {
        Ok(Statement::Select(q)) => match &q.parts[0].select.items[0] {
            Item::Value(v) => match &v.e {
                Expr::Call(c) => c.args.len(),
                _ => 0,
            },
            _ => 0,
        },
        _ => 0,
    };
    assert_eq!(count, 401);
}

// ---- nesting depth

/// The error of the statement, or `ok`.
fn error_of(src: &str) -> string {
    let mut p = Parser::new(src);
    match p.statement() {
        Ok(_) => "ok".to_string(),
        Err(e) => e,
    }
}

/// What `f` gives, run on a stack as large as the release build's: the frames
/// of a test build are many times larger.
fn on_big_stack(f: fn() -> string) -> string {
    std::thread::Builder::new().stack_size(64 << 20).spawn(f).unwrap().join().unwrap()
}

/// `n` times `pre`, then `mid`, then `n` times `post`.
fn deep(n: usize, pre: &str, mid: &str, post: &str) -> string {
    format!("{}{}{}", pre.repeat(n), mid, post.repeat(n))
}

fn four_hundred_levels() -> string {
    let cases = vec![
        format!("SELECT {};", deep(400, "(", "1", ")")),
        format!("SELECT 1{};", " + 1".repeat(399)),
        format!("SELECT {}1;", "NOT ".repeat(400)),
        format!("SELECT {}1;", "- ".repeat(400)),
        format!("SELECT {};", deep(400, "ABS(", "1", ")")),
        format!("SELECT {};", deep(400, "CASE WHEN 1 THEN ", "1", " END")),
        format!("SELECT {};", deep(400, "(SELECT ", "1", ")")),
        format!("SELECT {};", deep(200, "1 IN (SELECT ", "1", ")")),
        format!("SELECT 1{};", " UNION SELECT 1".repeat(399)),
    ];
    let mut out: Vec<string> = Vec::new();
    for c in cases.iter() {
        out.push(error_of(c));
    }
    out.join(" ")
}

#[test]
fn four_hundred_levels_of_each_kind_parse() {
    assert_eq!(on_big_stack(four_hundred_levels), "ok ok ok ok ok ok ok ok ok");
}

fn one_level_too_deep() -> string {
    let n = MAX_DEPTH as usize + 1;
    let cases = vec![
        format!("SELECT {};", deep(n, "(", "1", ")")),
        format!("SELECT 1{};", " + 1".repeat(n)),
        format!("SELECT 1{};", " AND 1".repeat(n)),
        format!("SELECT 1{};", " || 1".repeat(n)),
        format!("SELECT {}1;", "NOT ".repeat(n)),
        format!("SELECT {}1;", "- ".repeat(n)),
        format!("SELECT {};", deep(n, "ABS(", "1", ")")),
        format!("SELECT {};", deep(n, "CASE WHEN 1 THEN ", "1", " END")),
        format!("SELECT {};", deep(n, "(SELECT ", "1", ")")),
        format!("SELECT {};", deep(n, "EXISTS (SELECT ", "1", ")")),
        format!("SELECT {};", deep(n, "(1 IN ", "(1)", ")")),
        format!("SELECT {};", deep(n, "(1 BETWEEN 0 AND ", "1", ")")),
        format!("SELECT {};", deep(n, "('a' LIKE ", "'a'", ")")),
        format!("SELECT {};", deep(n, "((", "1", ") IS NULL)")),
        format!("SELECT 1{};", " UNION ALL SELECT 1".repeat(n)),
    ];
    let mut out: Vec<string> = Vec::new();
    for c in cases.iter() {
        out.push(error_of(c));
    }
    out.join(" ")
}

#[test]
fn more_than_the_limit_of_each_kind_is_a_syntax_error() {
    assert_eq!(on_big_stack(one_level_too_deep), vec!["syntax"; 15].join(" "));
}

fn far_too_deep() -> string {
    let cases = vec![
        format!("SELECT {};", deep(100000, "(", "1", ")")),
        format!("SELECT {};", deep(100000, "(SELECT ", "1", ")")),
        format!("UPDATE t SET a = {};", deep(100000, "ABS(", "1", ")")),
    ];
    let mut out: Vec<string> = Vec::new();
    for c in cases.iter() {
        out.push(error_of(c));
    }
    out.join(" ")
}

#[test]
fn a_very_deep_statement_is_a_syntax_error_without_deep_recursion() {
    assert_eq!(on_big_stack(far_too_deep), "syntax syntax syntax");
}

#[test]
fn the_depth_starts_again_with_each_statement() {
    let one = format!("SELECT {};", deep(300, "(", "1", ")"));
    let mut p = Parser::new(&format!("{}{}", one, one));
    let first = p.statement().is_ok();
    assert_eq!((first, p.statement().is_ok()), (true, true));
}

#[test]
fn a_statement_after_a_too_deep_one_parses() {
    let mut p = Parser::new(&format!("SELECT {}; SELECT 1;", deep(600, "(", "1", ")")));
    let first = p.statement().is_ok();
    p.skip();
    assert_eq!((first, p.statement().is_ok()), (false, true));
}

// ---- integer literals

#[test]
fn literals_keep_64_bits() {
    assert_eq!(ex("2147483648, 9007199254740993, 9223372036854775807, 007"), "2147483648 9007199254740993 9223372036854775807 7");
}

#[test]
fn a_literal_past_the_range_is_an_overflow() {
    assert_eq!((ex("9223372036854775808"), ex("99999999999999999999999")), ("overflow".to_string(), "overflow".to_string()));
}

#[test]
fn the_smallest_int_is_a_literal_right_after_a_minus() {
    assert_eq!(ex("-9223372036854775808"), "-9223372036854775808");
}

#[test]
fn a_minus_before_the_smallest_int_keeps_the_others() {
    assert_eq!(ex("- - -9223372036854775808, 1 - -9223372036854775808"), "(Neg (Neg -9223372036854775808)) (Sub 1 -9223372036854775808)");
}

#[test]
fn two_to_the_63_in_parentheses_is_an_overflow() {
    assert_eq!((ex("-(9223372036854775808)"), ex("- 9223372036854775809")), ("overflow".to_string(), "overflow".to_string()));
}

#[test]
fn a_default_may_be_the_smallest_int() {
    assert_eq!(st("CREATE TABLE d (a INT DEFAULT -9223372036854775808, b INT DEFAULT -3);"), "create d a:Int:false:false:-9223372036854775808 b:Int:false:false:-3");
}

#[test]
fn a_default_past_the_range_is_an_overflow() {
    assert_eq!((st("CREATE TABLE d (a INT DEFAULT 9223372036854775808);"), st("CREATE TABLE d (a INT DEFAULT -9223372036854775809);")), ("overflow".to_string(), "overflow".to_string()));
}

#[test]
fn the_first_problem_from_the_left_is_the_error() {
    let mut p = Parser::new("SELECT 9223372036854775808 FROM; SELECT 1 FROM WHERE 9223372036854775808; SELECT (((9223372036854775808;");
    let mut out: Vec<string> = Vec::new();
    for _ in 0..3 {
        match p.statement() {
            Ok(_) => out.push("ok".to_string()),
            Err(e) => {
                out.push(e);
                p.skip();
            }
        }
    }
    assert_eq!(out.join(" "), "overflow syntax overflow");
}

#[test]
fn limit_offset_and_frames_past_the_range_are_an_overflow() {
    let got = vec![
        st("SELECT 1 LIMIT 9223372036854775808;"),
        st("SELECT 1 LIMIT 1 OFFSET 9223372036854775808;"),
        st("SELECT SUM(1) OVER (ROWS BETWEEN 9223372036854775808 PRECEDING AND CURRENT ROW);"),
        st("SELECT NTILE(9223372036854775808) OVER ();"),
    ];
    assert_eq!(got.join(" "), "overflow overflow overflow overflow");
}

#[test]
fn huge_counts_are_cut_to_most() {
    let got = st("SELECT 1 LIMIT 9223372036854775807 OFFSET 9223372036854775807;");
    assert_eq!(got, format!("select 1 limit {} offset {}", MOST, MOST));
}

#[test]
fn huge_frame_offsets_are_cut_to_most() {
    assert_eq!(ex("SUM(a) OVER (ROWS BETWEEN 9223372036854775807 PRECEDING AND 9223372036854775807 FOLLOWING)"), format!("(Sum a n1 part order 0:-{}..0:{})", MOST, MOST));
}

// ---- the text of a statement

#[test]
fn the_text_of_a_statement_is_as_written() {
    let mut p = Parser::new("  CREATE  TABLE t (s TEXT DEFAULT 'ä;') ; DROP VIEW v;");
    let _ = p.statement();
    let first = p.text();
    let _ = p.statement();
    assert_eq!((first, p.text()), ("CREATE  TABLE t (s TEXT DEFAULT 'ä;')".to_string(), "DROP VIEW v".to_string()));
}

#[test]
fn a_recursive_query_may_end_with_limit_and_offset() {
    match Parser::new("WITH RECURSIVE r (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 3 OFFSET 2) SELECT n FROM r;").statement() {
        Ok(Statement::Select(q)) => assert_eq!((q.with[0].query.limit, q.with[0].query.offset), (3, 2)),
        _ => panic!("not a query"),
    }
}

// ---- indexes

#[test]
fn create_index_parses_with_one_column() {
    assert_eq!(st("CREATE INDEX ix ON t (a);"), "index ix on t[a]");
}

#[test]
fn create_index_keeps_its_columns_in_order() {
    assert_eq!(st("create index IX on T (b, A, c);"), "index ix on t[b,a,c]");
}

#[test]
fn create_unique_index_parses() {
    assert_eq!(st("CREATE UNIQUE INDEX ix ON t (a, b);"), "unique index ix on t[a,b]");
}

#[test]
fn drop_index_parses() {
    assert_eq!(st("DROP INDEX Ix;"), "drop index ix");
}

#[test]
fn create_index_needs_a_name() {
    assert_eq!((st("CREATE INDEX ON t (a);"), st("CREATE UNIQUE INDEX ON t (a);")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn create_index_needs_on() {
    assert_eq!((st("CREATE INDEX ix t (a);"), st("CREATE INDEX ix ON (a);")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn create_index_needs_a_column_list() {
    assert_eq!((st("CREATE INDEX ix ON t;"), st("CREATE INDEX ix ON t ();"), st("CREATE INDEX ix ON t a;")), ("syntax".to_string(), "syntax".to_string(), "syntax".to_string()));
}

#[test]
fn create_index_columns_are_names() {
    assert_eq!((st("CREATE INDEX ix ON t (a + 1);"), st("CREATE INDEX ix ON t (a,);"), st("CREATE INDEX ix ON t (a DESC);")), ("syntax".to_string(), "syntax".to_string(), "syntax".to_string()));
}

#[test]
fn unique_needs_index_after_it() {
    assert_eq!((st("CREATE UNIQUE ix ON t (a);"), st("CREATE UNIQUE TABLE t (a INT);")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn nothing_may_follow_an_index_statement() {
    assert_eq!((st("CREATE INDEX ix ON t (a) WHERE a = 1;"), st("DROP INDEX ix ON t;")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn drop_index_needs_a_name() {
    assert_eq!((st("DROP INDEX;"), st("DROP INDEX index;")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn index_is_a_keyword_and_no_name() {
    assert_eq!((st("CREATE TABLE index (a INT);"), st("SELECT a index FROM t;"), st("SELECT index FROM t;")), ("syntax".to_string(), "syntax".to_string(), "syntax".to_string()));
}

// ---- users, policies and SYNC

#[test]
fn create_role_parses() {
    assert_eq!(st("CREATE ROLE Sales;"), "role sales");
}

#[test]
fn create_user_parses_with_and_without_roles() {
    assert_eq!((st("CREATE USER Bob;"), st("CREATE USER bob ROLE a, B;")), ("user bob[]".to_string(), "user bob[a,b]".to_string()));
}

#[test]
fn create_user_needs_a_role_after_role() {
    assert_eq!(st("CREATE USER bob ROLE;"), "syntax");
}

#[test]
fn create_policy_is_for_all_by_default() {
    assert_eq!(st("CREATE POLICY p ON t TO a, b USING (x = CURRENT_USER);"), "policy p on t all:true [a,b] (Eq x CURRENT_USER)");
}

#[test]
fn create_policy_for_select_and_for_all_parse() {
    assert_eq!((st("CREATE POLICY p ON t FOR SELECT TO a USING (1);"), st("CREATE POLICY p ON t FOR ALL TO a USING (1);")), ("policy p on t all:false [a] 1".to_string(), "policy p on t all:true [a] 1".to_string()));
}

#[test]
fn create_policy_needs_roles_and_a_condition_in_parentheses() {
    assert_eq!((st("CREATE POLICY p ON t USING (1);"), st("CREATE POLICY p ON t TO a USING 1;"), st("CREATE POLICY p ON t TO a;"), st("CREATE POLICY p ON t FOR UPDATE TO a USING (1);")), ("syntax".to_string(), "syntax".to_string(), "syntax".to_string(), "syntax".to_string()));
}

#[test]
fn drop_policy_names_its_table() {
    assert_eq!((st("DROP POLICY p ON t;"), st("DROP POLICY p;")), ("drop policy p on t".to_string(), "syntax".to_string()));
}

#[test]
fn set_user_parses() {
    assert_eq!((st("SET USER Ann;"), st("SET ann;")), ("set user ann".to_string(), "syntax".to_string()));
}

#[test]
fn sync_takes_a_text() {
    assert_eq!((st("SYNC 'a b.taulu';"), st("SYNC x;"), st("SYNC 5;")), ("sync a b.taulu".to_string(), "syntax".to_string(), "syntax".to_string()));
}

#[test]
fn vacuum_stands_alone() {
    assert_eq!((st("vacuum;"), st("VACUUM t;"), st("VACUUM 'x';")), ("vacuum".to_string(), "syntax".to_string(), "syntax".to_string()));
}

#[test]
fn vacuum_is_not_a_name() {
    assert_eq!((st("CREATE TABLE vacuum (a INT);"), st("SELECT vacuum FROM t;")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn written_keeps_everything_up_to_the_semicolon() {
    let mut p = Parser::new("SELECT 'ä'; DELETE  FROM t -- é\n ; SELECT 2;");
    let both = p.statement().is_ok() && p.statement().is_ok();
    assert!(both);
    assert_eq!(p.written_with(&vec![]), "DELETE  FROM t -- é\n ");
}

// ---- parameters

/// The tree of the only statement of a text, or its error.
fn only(src: &str) -> string {
    let mut p = Parser::new(src);
    match p.only_statement() {
        Ok(s) => statement_tree(&s),
        Err(e) => e,
    }
}

#[test]
fn parameters_are_numbered_from_left_to_right() {
    assert_eq!(ex("?, (? + ?)"), "?1 (Add ?2 ?3)");
}

#[test]
fn a_parameter_stands_where_an_expression_stands() {
    assert_eq!(st("UPDATE t SET a = ? WHERE b IN (?, ?) AND c BETWEEN ? AND ? AND d LIKE ?;"), "update t a:=?1 where (And (InList b ?2 ?3) (Between c ?4 ?5) (Like d ?6))");
}

#[test]
fn a_parameter_in_order_by_is_a_value_not_a_position() {
    let mut p = Parser::new("SELECT a FROM t ORDER BY ?;");
    let ok = match p.statement() {
        Ok(Statement::Select(q)) => match &q.order[0].e {
            Expr::Param(k) => *k == 1,
            _ => false,
        },
        _ => false,
    };
    assert!(ok);
}

#[test]
fn a_parameter_where_a_literal_is_needed_is_a_syntax_error() {
    assert_eq!((st("SELECT 1 LIMIT ?;"), st("SELECT 1 LIMIT 1 OFFSET ?;"), st("CREATE TABLE k (a INT DEFAULT ?);"), st("SELECT NTILE(?) OVER () FROM t;"), st("SELECT LAG(a, ?) OVER () FROM t;"), st("SYNC ?;"), st("SELECT a FROM t GROUP BY ?;")), ("syntax".to_string(), "syntax".to_string(), "syntax".to_string(), "syntax".to_string(), "syntax".to_string(), "syntax".to_string(), "syntax".to_string()));
}

#[test]
fn a_parameter_is_not_a_name() {
    assert_eq!((st("SELECT a FROM ?;"), st("SET USER ?;")), ("syntax".to_string(), "syntax".to_string()));
}

#[test]
fn params_counts_the_parameters_of_the_last_statement() {
    let mut p = Parser::new("SELECT ?, ?; SELECT ?;");
    let first = p.statement().is_ok();
    let two = p.params();
    let second = p.statement().is_ok();
    assert_eq!((first, two, second, p.params()), (true, 2, true, 1));
}

#[test]
fn only_statement_takes_one_statement_with_or_without_a_semicolon() {
    assert_eq!((only("SELECT 1"), only(" SELECT 1 ; -- done\n")), ("select 1".to_string(), "select 1".to_string()));
}

#[test]
fn only_statement_refuses_no_statement_or_two() {
    assert_eq!((only(""), only(" -- nothing\n"), only(";"), only("SELECT 1; SELECT 2"), only("SELECT 1;;")), ("syntax".to_string(), "syntax".to_string(), "syntax".to_string(), "syntax".to_string(), "syntax".to_string()));
}

#[test]
fn written_with_puts_the_literal_of_each_value_in_place_of_its_parameter() {
    let mut p = Parser::new("INSERT INTO t VALUES (?, ?, ?) -- ?\n");
    let ok = p.only_statement().is_ok();
    let values = vec![Value::Int(-5), crate::value::text("it's"), Value::Null];
    assert_eq!((ok, p.written_with(&values)), (true, "INSERT INTO t VALUES (-5, 'it''s', NULL) -- ?\n".to_string()));
}
