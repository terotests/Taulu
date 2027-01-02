use ranger::prelude::*;

use crate::lexer::*;

/// The tokens as `Kind:text`, an integer with its value, without the end.
fn show(src: &str) -> string {
    let mut out = String::new();
    for t in tokenize(src).iter() {
        if t.kind == Tok::End {
            break;
        }
        if out != "" {
            out.push(' ');
        }
        if t.kind == Tok::Int {
            out.push_str(&format!("Int:{}", t.num));
        } else {
            out.push_str(&format!("{:?}:{}", t.kind, t.text));
        }
    }
    out
}

#[test]
fn keywords_are_case_insensitive() {
    assert_eq!(show("SELECT select SeLeCt"), "Keyword:select Keyword:select Keyword:select");
}

#[test]
fn names_become_lower_case() {
    assert_eq!(show("Users _a1"), "Name:users Name:_a1");
}

#[test]
fn function_names_are_not_names() {
    assert_eq!(show("Count row_number"), "Function:count Function:row_number");
}

#[test]
fn a_keyword_inside_a_name_is_part_of_the_name() {
    assert_eq!(show("selected order_by"), "Name:selected Name:order_by");
}

#[test]
fn newlines_and_tabs_separate_tokens() {
    assert_eq!(show("a\n\tb\r\nc"), "Name:a Name:b Name:c");
}

#[test]
fn a_comment_runs_to_the_end_of_the_line() {
    assert_eq!(show("a -- b ; 'c\nd"), "Name:a Name:d");
}

#[test]
fn a_single_minus_is_an_operator() {
    assert_eq!(show("1-2 - 3"), "Int:1 Symbol:- Int:2 Symbol:- Int:3");
}

#[test]
fn integers_have_their_value() {
    assert_eq!(show("0 007 2147483647"), "Int:0 Int:7 Int:2147483647");
}

#[test]
fn text_keeps_case_semicolons_and_dashes() {
    assert_eq!(show("'A;b -- c'"), "Text:A;b -- c");
}

#[test]
fn two_quotes_inside_a_text_are_one() {
    assert_eq!(show("'O''Neil' ''''"), "Text:O'Neil Text:'");
}

#[test]
fn the_empty_text_is_a_text() {
    assert_eq!(show("''"), "Text:");
}

#[test]
fn an_unfinished_text_is_bad() {
    assert_eq!(show("'abc; d"), "Bad:abc; d");
}

#[test]
fn two_character_operators_are_one_token() {
    assert_eq!(show("<= >= <> != ||"), "Symbol:<= Symbol:>= Symbol:<> Symbol:!= Symbol:||");
}

#[test]
fn one_character_symbols_are_tokens() {
    assert_eq!(show("(a.b),c;*/%+=<>"), "Symbol:( Name:a Symbol:. Name:b Symbol:) Symbol:, Name:c Symbol:; Symbol:* Symbol:/ Symbol:% Symbol:+ Symbol:= Symbol:<>");
}

#[test]
fn characters_of_no_statement_are_bad() {
    assert_eq!(show("@ | !"), "Bad:@ Bad:| Bad:!");
}

#[test]
fn an_empty_script_has_only_the_end() {
    assert_eq!(tokenize(" -- nothing").len(), 1);
}

#[test]
fn a_text_keeps_its_utf8_characters() {
    assert_eq!(show("'äö€😀' 'x''ä'"), "Text:äö€😀 Text:x'ä");
}

#[test]
fn a_character_outside_a_text_is_bad() {
    assert_eq!(tokenize("ä")[0].kind, Tok::Bad);
}

#[test]
fn a_token_knows_its_byte_offsets() {
    let t = tokenize("  'ä' x");
    assert_eq!((t[0].at, t[0].end, t[1].at, t[1].end), (2, 6, 7, 8));
}

#[test]
fn vacuum_is_a_keyword() {
    assert_eq!(show("VACUUM vacuum"), "Keyword:vacuum Keyword:vacuum");
}

#[test]
fn the_words_of_users_policies_and_sync_are_keywords() {
    assert_eq!(show("ROLE User policy FOR to USING sync CURRENT_USER"), "Keyword:role Keyword:user Keyword:policy Keyword:for Keyword:to Keyword:using Keyword:sync Keyword:current_user");
}

// ---- integers of 64 bits

/// Each integer token as `value:mark`.
fn integers(src: &str) -> string {
    let mut out: Vec<string> = Vec::new();
    for t in tokenize(src).iter() {
        if t.kind == Tok::Int {
            out.push(format!("{}:{}", t.num, t.text));
        }
    }
    out.join(" ")
}

#[test]
fn an_integer_keeps_64_bits() {
    assert_eq!(integers("2147483648 9007199254740993 9223372036854775807"), "2147483648: 9007199254740993: 9223372036854775807:");
}

#[test]
fn leading_zeros_are_allowed() {
    assert_eq!(integers("007 0000000000000000000000001"), "7: 1:");
}

#[test]
fn two_to_the_63_is_marked_min_with_the_smallest_value() {
    assert_eq!(integers("9223372036854775808 0009223372036854775808"), "-9223372036854775808:min -9223372036854775808:min");
}

#[test]
fn a_larger_integer_is_marked_big() {
    assert_eq!(integers("9223372036854775809 123456789012345678901234567890"), "0:big 0:big");
}

#[test]
fn a_big_integer_is_one_token() {
    assert_eq!(show("99999999999999999999999+1"), "Int:0 Symbol:+ Int:1");
}

#[test]
fn the_words_of_constraints_are_keywords() {
    assert_eq!(show("check references foreign key cascade restrict no action set"), "Keyword:check Keyword:references Keyword:foreign Keyword:key Keyword:cascade Keyword:restrict Keyword:no Keyword:action Keyword:set");
}

#[test]
fn a_question_mark_is_a_symbol() {
    assert_eq!(show("? (?)"), "Symbol:? Symbol:( Symbol:? Symbol:)");
}
