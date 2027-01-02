use super::*;

fn int(i: i64) -> Value {
    Value::Int(i)
}

const T: Option<bool> = Some(true);
const F: Option<bool> = Some(false);

case!(comparing_with_null_is_unknown, compare(&Value::Null, &int(1)), None);
case!(comparing_two_nulls_is_unknown, compare(&Value::Null, &Value::Null), None);
case!(ints_compare_by_number, compare(&int(9), &int(10)), Some(Ordering::Less));
case!(texts_compare_by_character_code, compare(&Value::text("Z"), &Value::text("a")), Some(Ordering::Less));
case!(a_prefix_is_below_the_longer_text, compare(&Value::text("ab"), &Value::text("abc")), Some(Ordering::Less));
case!(null_sorts_below_everything, Value::Null < int(-5) && Value::Null < Value::text(""), true);
case!(false_and_unknown_is_false, (and(F, None), and(None, F)), (F, F));
case!(true_and_unknown_is_unknown, (and(T, None), and(None, T)), (None, None));
case!(true_or_unknown_is_true, (or(T, None), or(None, T)), (T, T));
case!(false_or_unknown_is_unknown, (or(F, None), or(None, F)), (None, None));
case!(and_or_of_known_values, (and(T, T), and(T, F), or(F, F), or(F, T)), (T, F, F, T));
case!(not_of_unknown_is_unknown, (not(None), not(T), not(F)), (None, F, T));
case!(a_condition_holds_unless_zero_or_null, (int(-3).truth(), int(0).truth(), Value::Null.truth()), (T, F, None));
case!(logic_gives_one_zero_and_null, [T, F, None].map(Value::from_truth), [int(1), int(0), Value::Null]);
case!(text_form_of_values, format!("{} {} {}", Value::Null, int(-12), Value::text("a b")), "NULL -12 a b");
case!(error_kinds_print_their_names, format!("{} {}", Error::Syntax, Error::Cardinality), "syntax cardinality");

#[test]
fn key_table_numbers_keys_in_order_and_finds_them() {
    let mut keys = KeyTable::new(2);
    let got = [[int(1), int(2)], [int(2), int(1)], [int(1), int(2)]].map(|k| keys.insert(&k));
    assert_eq!(got, [(0, true), (1, true), (0, false)]);
}

#[test]
fn key_table_holds_two_nulls_equal() {
    let mut keys = KeyTable::new(1);
    keys.insert(&[Value::Null]);
    assert_eq!((keys.insert(&[Value::Null]), keys.find(&[Value::Null])), ((0, false), Some(0)));
}

#[test]
fn key_table_keeps_int_and_text_apart() {
    let mut keys = KeyTable::new(1);
    keys.insert(&[int(1)]);
    assert_eq!(keys.find(&[Value::text("1")]), None);
}

#[test]
fn key_table_finds_all_keys_after_growing() {
    let mut keys = KeyTable::new(1);
    (0..5000).for_each(|i| assert_eq!(keys.insert(&[int(i * 64)]), (i as usize, true)));
    assert!((0..5000).all(|i| keys.find(&[int(i * 64)]) == Some(i as usize)));
    assert_eq!((keys.find(&[int(1)]), keys.len()), (None, 5000));
}

#[test]
fn key_table_of_width_zero_has_one_key() {
    let mut keys = KeyTable::new(0);
    assert_eq!((keys.insert(&[]), keys.insert(&[])), ((0, true), (0, false)));
}
case!(texts_compare_by_code_point, compare(&Value::text("😀"), &Value::text("！")), Some(Ordering::Greater));
case!(equal_texts_are_equal_bytes, Value::text("ä") == Value::text("ä") && Value::text("ä") != Value::text("a\u{308}"), true);
case!(permission_prints_its_name, Error::Permission.to_string(), "permission");

// 64-bit integers
case!(ints_past_32_bits_compare_by_number, compare(&int(i64::MIN), &int(-2147483649)).zip(compare(&int(9007199254740993), &int(9007199254740992))), Some((Ordering::Less, Ordering::Greater)));
case!(ints_print_exactly, (int(i64::MIN).to_string(), int(i64::MAX).to_string()), ("-9223372036854775808".to_string(), "9223372036854775807".to_string()));
case!(ints_past_2_to_53_are_different_keys, { let mut k = KeyTable::new(1); k.insert(&[int(9007199254740992)]); k.insert(&[int(9007199254740993)]).1 }, true);
case!(a_position_below_zero_is_zero, position(i64::MIN), 0);
case!(a_position_is_never_cut_to_fewer_bits, (position(i64::MAX), position(4294967298)), (usize::try_from(i64::MAX).unwrap_or(usize::MAX), usize::try_from(4294967298u64).unwrap_or(usize::MAX)));
case!(overflow_is_an_error_kind, Error::Overflow.to_string(), "overflow");

// The value form and literals
fn form(value: &Value) -> String {
    let mut out = Vec::new();
    write_form(&mut out, value);
    String::from_utf8(out).unwrap()
}

fn read(text: &str) -> Option<Value> {
    let mut at = 0;
    read_form(text.as_bytes(), &mut at).filter(|_| at == text.len())
}

case!(the_value_form_of_each_kind, [form(&Value::Null), form(&int(-5)), form(&Value::text("a b\nä"))], ["N", "I-5", "T6:a b\nä"]);
case!(the_value_form_reads_back, [read("N"), read("I-9223372036854775808"), read("T3:a\nb")], [Some(Value::Null), Some(int(i64::MIN)), Some(Value::text("a\nb"))]);
case!(a_broken_value_form_is_none, [read("X"), read("I"), read("I9223372036854775808"), read("T5:ab"), read("T2ab")], [None, None, None, None, None]);
case!(literals_of_values, [literal(&Value::Null), literal(&int(-7)), literal(&Value::text("it's"))], ["NULL", "-7", "'it''s'"]);
