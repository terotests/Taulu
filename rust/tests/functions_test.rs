use super::*;
use Value::{Int, Null};

fn t(s: &str) -> Value {
    Value::text(s)
}

fn is_like(text: &str, pattern: &str) -> Option<bool> {
    like(&t(text), &t(pattern))
}

case!(plus_minus_times, [BinOp::Add, BinOp::Sub, BinOp::Mul].map(|op| arithmetic(op, &Int(7), &Int(-2))), [Int(5), Int(9), Int(-14)]);
case!(division_truncates_toward_zero, (arithmetic(BinOp::Div, &Int(-7), &Int(2)), arithmetic(BinOp::Div, &Int(7), &Int(-2))), (Int(-3), Int(-3)));
case!(remainder_has_the_sign_of_the_left, (arithmetic(BinOp::Mod, &Int(-7), &Int(2)), arithmetic(BinOp::Mod, &Int(7), &Int(-2))), (Int(-1), Int(1)));
case!(division_by_zero_gives_null, arithmetic(BinOp::Div, &Int(1), &Int(0)), Null);
case!(remainder_by_zero_gives_null, arithmetic(BinOp::Mod, &Int(1), &Int(0)), Null);
case!(arithmetic_with_null_gives_null, (arithmetic(BinOp::Add, &Null, &Int(1)), arithmetic(BinOp::Mul, &Int(0), &Null)), (Null, Null));
case!(negate_changes_the_sign, (negate(&Int(3)), negate(&Null)), (Int(-3), Null));
case!(concat_joins_texts, concat(&t("ab"), &t("c")), t("abc"));
case!(concat_writes_ints_in_decimal, concat(&Int(-1), &Int(20)), t("-120"));
case!(concat_with_null_gives_null, (concat(&Null, &t("a")), concat(&Int(1), &Null)), (Null, Null));
case!(length_counts_characters, (length(&t("abc")), length(&t("")), length(&Null)), (Int(3), Int(0), Null));
case!(upper_and_lower_change_letters, (upper(&t("aB1")), lower(&t("aB1"))), (t("AB1"), t("ab1")));
case!(upper_and_lower_of_null, (upper(&Null), lower(&Null)), (Null, Null));
case!(substr_counts_from_one, substr(&t("hello"), &Int(2), &Int(3)), t("ell"));
case!(substr_stops_at_the_end, substr(&t("hello"), &Int(4), &Int(99)), t("lo"));
case!(substr_behind_the_end_is_empty, substr(&t("abc"), &Int(4), &Int(1)), t(""));
case!(substr_of_length_zero_is_empty, substr(&t("abc"), &Int(1), &Int(0)), t(""));
case!(substr_with_any_null_gives_null, (substr(&Null, &Int(1), &Int(1)), substr(&t("a"), &Null, &Int(1)), substr(&t("a"), &Int(1), &Null)), (Null, Null, Null));
case!(abs_drops_the_sign, (abs(&Int(-4)), abs(&Int(4)), abs(&Null)), (Int(4), Int(4), Null));
case!(like_ignores_case, is_like("Hello", "hELLO"), Some(true));
case!(like_is_about_the_whole_text, (is_like("abc", "ab"), is_like("abc", "bc")), (Some(false), Some(false)));
case!(percent_is_any_run, ["%", "a%", "%c", "%b%", "a%c", "abc%", "a%%c"].map(|p| is_like("abc", p)), [Some(true); 7]);
case!(percent_tries_again_further_on, is_like("aXbXc", "a%Xc"), Some(true));
case!(percent_matches_the_empty_text, (is_like("", "%"), is_like("", "")), (Some(true), Some(true)));
case!(underscore_is_exactly_one, (is_like("abc", "a_c"), is_like("ac", "a_c"), is_like("", "_")), (Some(true), Some(false), Some(false)));
case!(percent_and_underscore_together, (is_like("abcd", "%_d"), is_like("d", "%_d")), (Some(true), Some(false)));
case!(like_is_fast_with_many_percents, is_like(&"a".repeat(5000), &format!("{}b", "%a".repeat(50))), Some(false));
case!(like_with_null_is_unknown, (like(&Null, &t("%")), like(&t("a"), &Null)), (None, None));
