use ranger::prelude::*;

use crate::functions::*;
use crate::value::{show, text, Op, Value};

fn int(op: Op, a: int, b: int) -> string {
    show(&arithmetic(op, &Value::Int(a), &Value::Int(b)))
}

fn compared(op: Op) -> string {
    let mut out = String::new();
    for b in 1..4 {
        out.push_str(&show(&comparison(op, &Value::Int(2), &Value::Int(b))));
    }
    out
}

fn fits(s: &str, pattern: &str) -> string {
    show(&like(&text(s), &text(pattern)))
}

fn part(s: &str, start: int, len: int) -> string {
    show(&substr(&text(s), &Value::Int(start), &Value::Int(len)))
}

#[test]
fn plus_minus_and_times_work_on_integers() {
    assert_eq!((int(Op::Add, 2, 3), int(Op::Sub, 2, 3), int(Op::Mul, -2, 3)), ("5".to_string(), "-1".to_string(), "-6".to_string()));
}

#[test]
fn division_truncates_toward_zero() {
    assert_eq!((int(Op::Div, -7, 2), int(Op::Div, 7, -2), int(Op::Div, 7, 2)), ("-3".to_string(), "-3".to_string(), "3".to_string()));
}

#[test]
fn modulo_has_the_sign_of_the_left_operand() {
    assert_eq!((int(Op::Mod, -7, 2), int(Op::Mod, 7, -2)), ("-1".to_string(), "1".to_string()));
}

#[test]
fn division_by_zero_gives_null() {
    assert_eq!(int(Op::Div, 1, 0), "NULL");
}

#[test]
fn modulo_by_zero_gives_null() {
    assert_eq!(int(Op::Mod, 1, 0), "NULL");
}

#[test]
fn arithmetic_with_null_gives_null() {
    assert_eq!(show(&arithmetic(Op::Mul, &Value::Int(0), &Value::Null)), "NULL");
}

#[test]
fn equal_and_not_equal_compare() {
    assert_eq!((compared(Op::Eq), compared(Op::Ne)), ("010".to_string(), "101".to_string()));
}

#[test]
fn less_and_less_or_equal_compare() {
    assert_eq!((compared(Op::Lt), compared(Op::Le)), ("001".to_string(), "011".to_string()));
}

#[test]
fn greater_and_greater_or_equal_compare() {
    assert_eq!((compared(Op::Gt), compared(Op::Ge)), ("100".to_string(), "110".to_string()));
}

#[test]
fn comparing_null_with_null_gives_null() {
    assert_eq!(show(&comparison(Op::Eq, &Value::Null, &Value::Null)), "NULL");
}

#[test]
fn negate_changes_the_sign() {
    assert_eq!(show(&negate(&Value::Int(-4))), "4");
}

#[test]
fn abs_drops_the_sign() {
    assert_eq!((show(&abs(&Value::Int(-4))), show(&abs(&Value::Int(4)))), ("4".to_string(), "4".to_string()));
}

#[test]
fn length_counts_characters() {
    assert_eq!((show(&length(&text("abc"))), show(&length(&text("")))), ("3".to_string(), "0".to_string()));
}

#[test]
fn upper_and_lower_change_only_letters() {
    assert_eq!((show(&upper(&text("aZ-1"))), show(&lower(&text("aZ-1")))), ("AZ-1".to_string(), "az-1".to_string()));
}

#[test]
fn substr_counts_from_one() {
    assert_eq!(part("hello", 1, 2), "he");
}

#[test]
fn substr_ends_with_the_text() {
    assert_eq!(part("hello", 4, 100), "lo");
}

#[test]
fn substr_after_the_end_is_empty() {
    assert_eq!(part("hello", 6, 1), "");
}

#[test]
fn substr_of_no_length_is_empty() {
    assert_eq!(part("hello", 2, 0), "");
}

#[test]
fn functions_of_null_give_null() {
    let n = Value::Null;
    let got = format!("{} {} {} {} {}", show(&length(&n)), show(&upper(&n)), show(&lower(&n)), show(&abs(&n)), show(&negate(&n)));
    assert_eq!(got, "NULL NULL NULL NULL NULL");
}

#[test]
fn substr_with_any_null_gives_null() {
    let one = Value::Int(1);
    let got = format!("{} {} {}", show(&substr(&Value::Null, &one, &one)), show(&substr(&text("a"), &Value::Null, &one)), show(&substr(&text("a"), &one, &Value::Null)));
    assert_eq!(got, "NULL NULL NULL");
}

#[test]
fn like_without_wildcards_needs_the_whole_text() {
    assert_eq!((fits("abc", "abc"), fits("abcd", "abc"), fits("ab", "abc")), ("1".to_string(), "0".to_string(), "0".to_string()));
}

#[test]
fn like_matches_letters_in_either_case() {
    assert_eq!(fits("aBc", "AbC"), "1");
}

#[test]
fn like_does_not_fold_other_characters() {
    assert_eq!(fits("[", "{"), "0");
}

#[test]
fn like_percent_is_any_run() {
    assert_eq!((fits("abc", "a%"), fits("a", "a%"), fits("", "%"), fits("ba", "a%")), ("1".to_string(), "1".to_string(), "1".to_string(), "0".to_string()));
}

#[test]
fn like_percent_tries_later_places() {
    assert_eq!((fits("abcabd", "%ab_"), fits("aXbXc", "a%x%c"), fits("aab", "%ab%b")), ("1".to_string(), "1".to_string(), "0".to_string()));
}

#[test]
fn like_underscore_is_exactly_one() {
    assert_eq!((fits("a", "_"), fits("", "_"), fits("ab", "_")), ("1".to_string(), "0".to_string(), "0".to_string()));
}

#[test]
fn like_with_null_gives_null() {
    assert_eq!((show(&like(&Value::Null, &text("%"))), show(&like(&text("a"), &Value::Null))), ("NULL".to_string(), "NULL".to_string()));
}

// ---- UTF-8 text

#[test]
fn length_counts_code_points_not_bytes() {
    assert_eq!(show(&length(&text("äö€😀"))), "4");
}

#[test]
fn substr_counts_code_points() {
    assert_eq!(part("äö€😀", 2, 2), "ö€");
}

#[test]
fn substr_may_end_after_a_long_character() {
    assert_eq!(part("a😀b", 2, 5), "😀b");
}

#[test]
fn upper_changes_only_ascii_letters() {
    assert_eq!(show(&upper(&text("äa"))), "äA");
}

#[test]
fn lower_changes_only_ascii_letters() {
    assert_eq!(show(&lower(&text("ÄBö"))), "Äbö");
}

#[test]
fn like_underscore_is_one_code_point() {
    assert_eq!((fits("ä", "_"), fits("😀x", "__"), fits("😀", "__")), ("1".to_string(), "1".to_string(), "0".to_string()));
}

#[test]
fn like_does_not_fold_other_than_ascii_letters() {
    assert_eq!(fits("ä", "Ä"), "0");
}

#[test]
fn like_percent_runs_over_long_characters() {
    assert_eq!(fits("x€😀y", "x%y"), "1");
}
