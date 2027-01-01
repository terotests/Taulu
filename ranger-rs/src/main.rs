//! Reads `input.sql`, runs it and prints the result.
use ranger::prelude::*;

mod value;
mod lexer;
mod ast;
mod parser;
mod catalog;
mod plan;
mod binder;
mod functions;
// PHP has no class named `Eval`, which the module's own name would give
#[path = "eval.rs"]
mod evaluate;
mod exec;
mod window;
mod engine;

#[cfg(test)]
#[path = "../tests/value_test.rs"]
mod value_test;
#[cfg(test)]
#[path = "../tests/lexer_test.rs"]
mod lexer_test;
#[cfg(test)]
#[path = "../tests/parser_test.rs"]
mod parser_test;
#[cfg(test)]
#[path = "../tests/catalog_test.rs"]
mod catalog_test;
#[cfg(test)]
#[path = "../tests/binder_test.rs"]
mod binder_test;
#[cfg(test)]
#[path = "../tests/functions_test.rs"]
mod functions_test;
#[cfg(test)]
#[path = "../tests/eval_test.rs"]
mod eval_test;
#[cfg(test)]
#[path = "../tests/exec_test.rs"]
mod exec_test;
#[cfg(test)]
#[path = "../tests/window_test.rs"]
mod window_test;
#[cfg(test)]
#[path = "../tests/engine_test.rs"]
mod engine_test;

fn read_input() -> String {
    let s: string = ranger::native!(
        rust: std::fs::read_to_string("input.sql").unwrap_or_default(),
        es6: "require('fs').readFileSync('input.sql', 'utf8')",
        go: "func() string {{ b, _ := os.ReadFile(\"input.sql\"); return string(b) }}()",
        cpp: "[]() {{ std::ifstream f(\"input.sql\"); return std::string(std::istreambuf_iterator<char>(f), std::istreambuf_iterator<char>()); }}()",
        python: "open(\"input.sql\", encoding=\"utf-8\").read()",
        php: "file_get_contents(\"input.sql\")",
        java7: "((java.util.function.Supplier<String>) () -> {{ try {{ return new String(java.nio.file.Files.readAllBytes(java.nio.file.Paths.get(\"input.sql\"))); }} catch (java.io.IOException e) {{ return \"\"; }} }}).get()",
    );
    s
}

/// Python counts calls and stops at 1000, too few for deeply nested
/// expressions. The other targets have nothing to set.
fn allow_deep_calls() -> int {
    let n: int = ranger::native!(
        rust: 0,
        es6: "0",
        go: "0",
        cpp: "0",
        python: "(__import__('sys').setrecursionlimit(100000) or 0)",
        php: "0",
        java7: "0",
    );
    n
}

fn main() {
    if allow_deep_calls() == 0 {
        print!("{}", engine::run(&read_input()));
    }
}
