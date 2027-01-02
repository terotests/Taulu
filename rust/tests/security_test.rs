use super::*;
use crate::exec::tests::catalog;
use crate::parser::Parser;

const DATA: &str = "
    CREATE ROLE sales; CREATE ROLE boss; CREATE ROLE idle;
    CREATE USER ann ROLE sales; CREATE USER bo ROLE sales, boss; CREATE USER cy ROLE idle; CREATE USER di;
    CREATE TABLE open (a INT);
    CREATE TABLE t (id INT, own TEXT, n INT);
    CREATE POLICY mine ON t TO sales USING (own = CURRENT_USER);
    CREATE POLICY shared ON t FOR SELECT TO sales, idle USING (t.n > 10);
    CREATE POLICY every ON t FOR ALL TO boss USING (id < 100);";

fn row(id: i64, own: &str, n: Option<i64>) -> Row {
    vec![Value::Int(id), Value::text(own), n.map_or(Value::Null, Value::Int)].into()
}

/// Whether the user may read and change the row of `t`.
fn rights(user: &str, row: &Row) -> (bool, bool) {
    let mut c = catalog(DATA);
    c.set_user(user);
    (allows(&reading(&c, "t"), row, &c), allows(&changing(&c, "t"), row, &c))
}

// Rows
case!(admin_is_not_limited, rights("admin", &row(500, "ann", None)), (true, true));
case!(a_policy_for_all_lets_read_and_change, rights("ann", &row(1, "ann", None)), (true, true));
case!(a_policy_for_select_lets_only_read, rights("ann", &row(1, "bo", Some(11))), (true, false));
case!(a_row_without_a_true_policy_does_not_exist, rights("ann", &row(1, "bo", Some(10))), (false, false));
case!(an_unknown_condition_is_not_true, rights("cy", &row(1, "cy", None)), (false, false));
case!(the_policies_of_all_roles_count, rights("bo", &row(1, "ann", None)), (true, true));
case!(policies_of_other_roles_do_not_count, rights("cy", &row(1, "cy", Some(1))), (false, false));
case!(a_user_without_roles_sees_nothing, rights("di", &row(1, "di", Some(50))), (false, false));
case!(a_user_that_was_not_created_has_no_roles, rights("zoe", &row(1, "zoe", Some(50))), (false, false));
case!(a_table_without_policies_is_open, { let mut c = catalog(DATA); c.set_user("zoe"); (reading(&c, "open").is_none(), changing(&c, "open").is_none()) }, (true, true));
case!(dropping_the_last_policy_opens_the_table, { let mut c = catalog(DATA); ["mine", "shared", "every"].map(|p| c.drop_policy("t", p).unwrap()); c.set_user("zoe"); reading(&c, "t").is_none() }, true);

/// Whether the user may add the rows to `t`.
fn adds(user: &str, rows: &[Row]) -> Result<(), Error> {
    let mut c = catalog(DATA);
    c.set_user(user);
    check_new(&changing(&c, "t"), rows.iter(), &c)
}

case!(a_new_row_must_pass_a_policy_for_all, adds("ann", &[row(1, "ann", None)]), Ok(()));
case!(one_new_row_that_does_not_is_permission, adds("ann", &[row(1, "ann", None), row(2, "bo", Some(50))]), Err(Error::Permission));
case!(no_new_rows_need_no_policy, adds("di", &[]), Ok(()));
case!(admin_may_add_any_row, adds("admin", &[row(500, "x", None)]), Ok(()));

// Statements
/// The statements that the user may run.
fn runs(user: &str, in_copy: bool, list: &[&'static str]) -> Vec<&'static str> {
    let mut c = Catalog::default();
    c.set_user(user);
    let may = |sql: &&&str| may_run(&Parser::new(sql).next_statement().unwrap().unwrap(), &c, in_copy).is_ok();
    list.iter().filter(may).copied().collect()
}

const OWNERS: [&str; 11] = ["CREATE TABLE t (a INT)", "DROP TABLE t", "CREATE VIEW v AS SELECT 1", "DROP VIEW v", "CREATE INDEX i ON t (a)", "DROP INDEX i",
    "CREATE ROLE r", "CREATE USER u", "CREATE POLICY p ON t TO r USING (1)", "DROP POLICY p ON t", "SET USER u"];
const ANYBODYS: [&str; 8] = ["SELECT 1", "INSERT INTO t VALUES (1)", "UPDATE t SET a = 1", "DELETE FROM t", "BEGIN", "COMMIT", "ROLLBACK", "SYNC 'x'"];

case!(admin_may_run_everything, (runs("admin", false, &OWNERS).len(), runs("admin", false, &ANYBODYS).len()), (11, 8));
case!(others_may_not_define_or_change_the_user, runs("ann", false, &OWNERS), Vec::<&str>::new());
case!(in_a_local_copy_not_even_admin_may, runs("admin", true, &OWNERS), Vec::<&str>::new());
case!(everybody_may_run_the_rest, (runs("ann", false, &ANYBODYS).len(), runs("ann", true, &ANYBODYS).len()), (8, 8));
case!(a_refused_statement_is_permission, { let mut c = Catalog::default(); c.set_user("ann"); may_run(&Statement::CreateRole("r".into()), &c, false) }, Err(Error::Permission));

// The session
case!(a_session_is_admin_by_default, session_user(None, None), Ok("admin".to_string()));
case!(a_session_is_the_user_asked_for_in_lower_case, session_user(Some("Ann"), None), Ok("ann".to_string()));
case!(a_copy_gives_its_user, (session_user(None, Some("ann")), session_user(Some("ANN"), Some("ann"))), (Ok("ann".to_string()), Ok("ann".to_string())));
case!(a_copy_of_another_user_is_permission, (session_user(Some("bo"), Some("ann")), session_user(Some("admin"), Some("ann"))), (Err(Error::Permission), Err(Error::Permission)));

// CHECK
case!(checks_are_judged_for_every_user, {
    let mut c = catalog("CREATE ROLE r; CREATE TABLE k (a INT CHECK (a > 0)); CREATE POLICY none ON k TO r USING (0); CREATE USER zed;");
    c.set_user("zed");
    (check_constraints(&c, "k", &vec![Value::Int(1)].into()), check_constraints(&c, "k", &vec![Value::Int(0)].into()))
}, (Ok(()), Err(Error::Constraint)));
case!(anybody_may_vacuum_also_in_a_local_copy, [("admin", false), ("ann", false), ("ann", true)].map(|(u, copy)| runs(u, copy, &["VACUUM"]).len()), [1; 3]);
