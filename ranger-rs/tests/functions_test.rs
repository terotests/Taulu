use ranger::prelude::*;

use crate::functions::*;
use crate::value::{show, text, Op, Value};

fn int(op: Op, a: long, b: long) -> string {
    shown(arithmetic(op, &Value::Int(a), &Value::Int(b)))
}

/// The value, or `error: kind`.
fn shown(r: Result<Value, string>) -> string {
    match r {
        Ok(v) => show(&v),
        Err(kind) => format!("error: {}", kind),
    }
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

fn part(s: &str, start: long, len: long) -> string {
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
    assert_eq!(shown(arithmetic(Op::Mul, &Value::Int(0), &Value::Null)), "NULL");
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
    assert_eq!(shown(negate(&Value::Int(-4))), "4");
}

#[test]
fn abs_drops_the_sign() {
    assert_eq!((shown(abs(&Value::Int(-4))), shown(abs(&Value::Int(4)))), ("4".to_string(), "4".to_string()));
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
    let got = format!("{} {} {} {} {}", show(&length(&n)), show(&upper(&n)), show(&lower(&n)), shown(abs(&n)), shown(negate(&n)));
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

// ---- 64-bit integers and overflow

const MAX: &str = "9223372036854775807";
const MIN: &str = "-9223372036854775808";

fn max() -> long {
    crate::value::largest()
}

fn min() -> long {
    crate::value::smallest()
}

#[test]
fn results_past_32_and_53_bits_are_exact() {
    let big: long = 9007199254740993;
    let got = vec![int(Op::Add, 2147483647, 1), int(Op::Mul, 65536, 65536), int(Op::Mul, big, 3), int(Op::Div, big, 7), int(Op::Mod, big, 10)];
    assert_eq!(got.join(" "), "2147483648 4294967296 27021597764222979 1286742750677284 3");
}

#[test]
fn results_at_the_ends_of_the_range_fit() {
    let got = vec![int(Op::Sub, max(), 1), int(Op::Sub, -max(), 1), int(Op::Mul, 4611686018427387904, -2), int(Op::Mul, 3037000499, 3037000499), int(Op::Add, max(), min())];
    assert_eq!(got.join(" "), format!("9223372036854775806 {} {} 9223372030926249001 -1", MIN, MIN));
}

#[test]
fn a_sum_past_the_range_overflows() {
    assert_eq!((int(Op::Add, max(), 1), int(Op::Add, min(), -1)), ("error: overflow".to_string(), "error: overflow".to_string()));
}

#[test]
fn a_difference_past_the_range_overflows() {
    assert_eq!((int(Op::Sub, min(), 1), int(Op::Sub, max(), -1), int(Op::Sub, 0, min())), ("error: overflow".to_string(), "error: overflow".to_string(), "error: overflow".to_string()));
}

#[test]
fn a_product_past_the_range_overflows_with_any_signs() {
    let got = vec![int(Op::Mul, 4611686018427387904, 2), int(Op::Mul, 3037000500, 3037000500), int(Op::Mul, -4611686018427387905, 2), int(Op::Mul, 2, -4611686018427387905), int(Op::Mul, -3037000500, -3037000500), int(Op::Mul, min(), -1), int(Op::Mul, -1, min())];
    assert_eq!(got, vec!["error: overflow"; 7]);
}

#[test]
fn the_smallest_int_divided_by_minus_one_overflows() {
    assert_eq!(int(Op::Div, min(), -1), "error: overflow");
}

#[test]
fn the_smallest_int_modulo_minus_one_is_zero() {
    assert_eq!((int(Op::Mod, min(), -1), int(Op::Mod, max(), 1)), ("0".to_string(), "0".to_string()));
}

#[test]
fn the_smallest_int_has_no_negation_nor_absolute_value() {
    let m = Value::Int(min());
    assert_eq!((shown(negate(&m)), shown(abs(&m))), ("error: overflow".to_string(), "error: overflow".to_string()));
}

#[test]
fn the_largest_int_negates_and_keeps_its_absolute_value() {
    let m = Value::Int(max());
    assert_eq!((shown(negate(&m)), shown(abs(&Value::Int(-max())))), ("-9223372036854775807".to_string(), MAX.to_string()));
}

#[test]
fn an_overflow_through_unary_is_an_error() {
    assert_eq!(shown(unary(Op::Neg, &Value::Int(min()))), "error: overflow");
}

#[test]
fn substr_takes_any_length() {
    assert_eq!(part("abc", 2, max()), "bc");
}

#[test]
fn substr_from_any_start_past_the_end_is_empty() {
    assert_eq!((part("abc", max(), 1), part("äö", 3, max())), ("".to_string(), "".to_string()));
}

#[test]
fn substr_from_the_smallest_start_counts_from_the_first() {
    assert_eq!(part("abc", min(), max()), "abc");
}
