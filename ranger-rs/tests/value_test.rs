use ranger::prelude::*;

use crate::value::*;

fn ints(list: Vec<int>) -> Row {
    let mut v: Vec<Value> = Vec::new();
    for n in list {
        v.push(Value::Int(n));
    }
    row(v)
}

#[test]
fn null_prints_as_null() {
    assert_eq!(show(&Value::Null), "NULL");
}

#[test]
fn integers_print_in_decimal() {
    assert_eq!(show(&Value::Int(-120)), "-120");
}

#[test]
fn text_prints_as_it_is() {
    assert_eq!(show(&text("O'Neil")), "O'Neil");
}

#[test]
fn null_sorts_below_integers() {
    assert_eq!(compare(&Value::Null, &Value::Int(-5)), -1);
}

#[test]
fn null_sorts_below_the_empty_text() {
    assert_eq!(compare(&text(""), &Value::Null), 1);
}

#[test]
fn nulls_are_equal_in_sorting() {
    assert_eq!(compare(&Value::Null, &Value::Null), 0);
}

#[test]
fn integers_compare_by_value() {
    assert_eq!(compare(&Value::Int(9), &Value::Int(10)), -1);
}

#[test]
fn texts_compare_by_character_code() {
    assert_eq!(compare(&text("Z"), &text("a")), -1);
}

#[test]
fn numeric_texts_compare_as_texts() {
    assert_eq!(compare(&text("10"), &text("9")), -1);
}

#[test]
fn a_prefix_is_below_the_longer_text() {
    assert_eq!(compare(&text("ab"), &text("abc")), -1);
}

#[test]
fn zero_and_null_do_not_pass_a_condition() {
    assert_eq!((is_true(&Value::Int(0)), is_true(&Value::Null), is_true(&Value::Int(-3))), (false, false, true));
}

#[test]
fn and_follows_three_valued_logic() {
    let v = vec![Value::Int(0), Value::Null, Value::Int(1)];
    let mut got = String::new();
    for a in v.iter() {
        for b in v.iter() {
            got.push_str(&show(&and(a, b)));
            got.push(' ');
        }
    }
    assert_eq!(got, "0 0 0 0 NULL NULL 0 NULL 1 ");
}

#[test]
fn or_follows_three_valued_logic() {
    let v = vec![Value::Int(0), Value::Null, Value::Int(1)];
    let mut got = String::new();
    for a in v.iter() {
        for b in v.iter() {
            got.push_str(&show(&or(a, b)));
            got.push(' ');
        }
    }
    assert_eq!(got, "0 NULL 1 NULL NULL 1 1 1 1 ");
}

#[test]
fn not_turns_truth_and_keeps_null() {
    assert_eq!((show(&not(&Value::Int(7))), show(&not(&Value::Int(0))), show(&not(&Value::Null))), ("0".to_string(), "1".to_string(), "NULL".to_string()));
}

#[test]
fn equal_rows_have_equal_hashes() {
    let a = row(vec![text("abc"), Value::Null, Value::Int(-7)]);
    let b = row(vec![text("abc"), Value::Null, Value::Int(-7)]);
    assert_eq!(hash_row(&a), hash_row(&b));
}

#[test]
fn hashes_are_never_negative() {
    assert!(hash(&Value::Int(-2147483648)) >= 0);
}

#[test]
fn a_key_table_gives_equal_rows_one_number() {
    let mut t = KeyTable::new();
    t.add(&ints(vec![1, 2]));
    t.add(&ints(vec![2, 1]));
    assert_eq!((t.add(&ints(vec![1, 2])), t.len()), (0, 2));
}

#[test]
fn a_key_table_treats_nulls_as_equal() {
    let mut t = KeyTable::new();
    t.add(&row(vec![Value::Null]));
    assert!(!t.insert(&row(vec![Value::Null])));
}

#[test]
fn a_key_table_does_not_find_what_is_not_there() {
    let mut t = KeyTable::new();
    t.add(&ints(vec![1]));
    assert_eq!(t.find(&ints(vec![2])), -1);
}

#[test]
fn a_key_table_finds_every_key_after_growing() {
    let mut t = KeyTable::new();
    for i in 0..1000 {
        t.add(&ints(vec![i * 64]));
    }
    let mut wrong = 0;
    for i in 0..1000 {
        if t.find(&ints(vec![i * 64])) != i {
            wrong += 1;
        }
    }
    assert_eq!(wrong, 0);
}

#[test]
fn sorting_keeps_the_order_of_equal_keys() {
    let keys = vec![ints(vec![2]), ints(vec![1]), ints(vec![2]), ints(vec![1]), ints(vec![0])];
    assert_eq!(sort_order(&keys, &vec![false]), vec![4, 1, 3, 0, 2]);
}

#[test]
fn a_descending_key_turns_only_its_own_order() {
    let keys = vec![ints(vec![1, 1]), ints(vec![2, 2]), ints(vec![2, 1])];
    assert_eq!(sort_order(&keys, &vec![true, false]), vec![2, 1, 0]);
}

#[test]
fn has_null_sees_a_null_in_any_place() {
    assert_eq!((has_null(&row(vec![Value::Int(1), Value::Null])), has_null(&ints(vec![1]))), (true, false));
}

// ---- UTF-8 text

#[test]
fn texts_compare_by_code_point() {
    assert_eq!(compare(&text("😀"), &text("！")), 1);
}

#[test]
fn compare_text_orders_like_the_utf8_bytes() {
    assert_eq!((compare_text("ä", "z"), compare_text("a", "ä"), compare_text("äö", "äö")), (1, -1, 0));
}

#[test]
fn equal_texts_hash_alike() {
    assert_eq!(hash(&text("äö€😀")), hash(&text(&format!("{}{}", "äö", "€😀"))));
}

// ---- 64-bit integers

#[test]
fn the_range_is_that_of_64_bits() {
    assert_eq!((show(&Value::Int(largest())), show(&Value::Int(smallest()))), ("9223372036854775807".to_string(), "-9223372036854775808".to_string()));
}

#[test]
fn integers_past_53_bits_compare_exactly() {
    let a: long = 9007199254740993;
    let b: long = 9007199254740992;
    assert_eq!((compare(&Value::Int(a), &Value::Int(b)), compare(&Value::Int(smallest()), &Value::Int(largest()))), (1, -1));
}

#[test]
fn integers_past_53_bits_are_different_keys() {
    let mut t = KeyTable::new();
    let a: long = 9007199254740993;
    let b: long = 9007199254740992;
    t.add(&row(vec![Value::Int(a)]));
    t.add(&row(vec![Value::Int(b)]));
    t.add(&row(vec![Value::Int(a)]));
    assert_eq!(t.len(), 2);
}

#[test]
fn the_hash_of_any_integer_is_a_small_number() {
    let h = vec![hash(&Value::Int(largest())), hash(&Value::Int(smallest())), hash(&Value::Int(-1))];
    let mut ok = true;
    for x in h.iter() {
        ok = ok && *x >= 0 && *x < PRIME;
    }
    assert!(ok);
}

// ---- SQL literals and the value form

#[test]
fn the_sql_literal_of_null_and_integers_is_their_decimal_form() {
    assert_eq!((sql_literal(&Value::Null), sql_literal(&Value::Int(-42)), sql_literal(&Value::Int(smallest()))), ("NULL".to_string(), "-42".to_string(), "-9223372036854775808".to_string()));
}

#[test]
fn the_sql_literal_of_a_text_doubles_its_quotes() {
    assert_eq!(sql_literal(&text("'it's'ä")), "'''it''s''ä'");
}

#[test]
fn put_form_writes_null_int_and_text_with_its_byte_length() {
    let mut out = String::new();
    put_form(&mut out, &Value::Null);
    put_form(&mut out, &Value::Int(-7));
    put_form(&mut out, &text("ä\nb"));
    assert_eq!(out, "NI-7T4:ä\nb");
}

fn read(s: &str, at: usize) -> string {
    let b = s.as_bytes().to_vec();
    let r = read_form(&b, at);
    if r.next < 0 {
        return "broken".to_string();
    }
    format!("{} {}", show(&r.v), r.next)
}

#[test]
fn read_form_reads_each_kind_and_says_where_it_ends() {
    assert_eq!((read("N x", 0), read("xI-12 ", 1), read("T3:a b\n", 0), read("T0:", 0)), ("NULL 1".to_string(), "-12 5".to_string(), "a b 6".to_string(), " 3".to_string()));
}

#[test]
fn read_form_reads_the_whole_int_range() {
    assert_eq!((read("I9223372036854775807", 0), read("I-9223372036854775808", 0)), ("9223372036854775807 20".to_string(), "-9223372036854775808 21".to_string()));
}

#[test]
fn read_form_refuses_an_int_outside_the_range() {
    assert_eq!((read("I9223372036854775808", 0), read("I-9223372036854775809", 0), read("I99999999999999999999", 0)), ("broken".to_string(), "broken".to_string(), "broken".to_string()));
}

#[test]
fn read_form_refuses_what_is_not_a_value() {
    assert_eq!((read("", 0), read("X", 0), read("I", 0), read("I-", 0), read("T3a", 0), read("T:", 0), read("T5:ab", 0)), ("broken".to_string(), "broken".to_string(), "broken".to_string(), "broken".to_string(), "broken".to_string(), "broken".to_string(), "broken".to_string()));
}
