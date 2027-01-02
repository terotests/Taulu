use super::*;

fn name(s: &str) -> Token {
    Token::Name(s.to_string())
}

fn text(s: &str) -> Token {
    Token::Text(Rc::from(s))
}

use Token::{Bad, Int, Key, Sym};

case!(keywords_are_case_insensitive, tokenize("select Select SELECT"), vec![Key("SELECT"); 3]);
case!(names_become_lower_case, tokenize("Ab_1 _x"), vec![name("ab_1"), name("_x")]);
case!(a_keyword_inside_a_name_is_no_keyword, tokenize("selected"), vec![name("selected")]);
case!(every_keyword_is_found, KEYWORDS.iter().all(|k| tokenize(k) == [Key(k)]), true);
case!(names_of_functions_are_names, tokenize("COUNT"), vec![name("count")]);
case!(integers, tokenize("0 42"), vec![Int(0), Int(42)]);
case!(two_quotes_in_a_text_are_one, tokenize("'O''Neil' ''''"), vec![text("O'Neil"), text("'")]);
case!(a_text_may_be_empty, tokenize("''"), vec![text("")]);
case!(a_text_keeps_semicolon_dashes_and_case, tokenize("'A;--b'"), vec![text("A;--b")]);
case!(a_comment_runs_to_the_end_of_the_line, tokenize("1 -- x ; 'y\n2"), vec![Int(1), Int(2)]);
case!(a_comment_may_end_the_script, tokenize("1--"), vec![Int(1)]);
case!(one_minus_is_no_comment, tokenize("1-2"), vec![Int(1), Sym("-"), Int(2)]);
case!(both_signs_for_not_equal_are_one, tokenize("<> !="), vec![Sym("<>"), Sym("<>")]);
case!(the_longest_symbol_wins, tokenize("<=>=||"), vec![Sym("<="), Sym(">="), Sym("||")]);
case!(
    single_symbols,
    tokenize("(),;.*/%+=<>"),
    ["(", ")", ",", ";", ".", "*", "/", "%", "+", "=", "<>"].map(Sym).to_vec()
);
case!(unknown_characters_are_bad, tokenize("# | !"), vec![Bad, Bad, Bad]);
case!(a_text_without_end_is_bad, tokenize("'a; b"), vec![Bad]);
case!(a_name_cannot_begin_with_a_digit, tokenize("12ab"), vec![Bad]);
case!(newlines_and_tabs_separate_tokens, tokenize("a\n\tb\r\n"), vec![name("a"), name("b")]);
case!(a_text_may_hold_any_utf8, tokenize("'äö€😀'"), vec![text("äö€😀")]);
case!(a_character_beyond_ascii_outside_a_text_is_bad, tokenize("ä").iter().all(|t| *t == Bad), true);
case!(tokens_know_where_they_are, located("ab 'ä' <=").1, vec![(0, 2), (3, 7), (8, 10)]);
case!(index_is_a_keyword, tokenize("index Index"), vec![Key("INDEX"); 2]);
case!(the_words_of_security_and_sync_are_keywords, tokenize("role user policy for to using sync current_user"), ["ROLE", "USER", "POLICY", "FOR", "TO", "USING", "SYNC", "CURRENT_USER"].map(Key).to_vec());
case!(vacuum_is_a_keyword, tokenize("vacuum Vacuum"), vec![Key("VACUUM"), Key("VACUUM")]);

// 64-bit integers
case!(integers_past_32_and_53_bits_are_exact, tokenize("2147483648 9007199254740993"), vec![Int(2147483648), Int(9007199254740993)]);
case!(the_largest_int_is_an_integer, tokenize("9223372036854775807"), vec![Int(i64::MAX)]);
case!(leading_zeros_are_allowed, tokenize("007 000"), vec![Int(7), Int(0)]);
case!(one_past_the_largest_int_is_big_and_may_be_the_smallest, tokenize("9223372036854775808 0009223372036854775808"), vec![Token::Big(true), Token::Big(true)]);
case!(larger_integers_are_big, tokenize("9223372036854775809 18446744073709551616 99999999999999999999999"), vec![Token::Big(false); 3]);
case!(a_long_run_of_digits_with_a_letter_is_bad, tokenize("99999999999999999999a"), vec![Bad]);
case!(the_words_of_constraints_are_keywords, tokenize("check References foreign KEY cascade restrict no action set"), vec![Key("CHECK"), Key("REFERENCES"), Key("FOREIGN"), Key("KEY"), Key("CASCADE"), Key("RESTRICT"), Key("NO"), Key("ACTION"), Key("SET")]);
case!(a_question_mark_is_a_parameter, tokenize("a=?"), vec![name("a"), Sym("="), Sym("?")]);
