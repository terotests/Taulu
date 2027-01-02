//! Reads `input.sql`, runs it and prints the result. With `--api` it holds
//! requests of the library interface instead, see `api::serve`.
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
mod vfs;
mod journal;
mod security;
mod sync;
mod engine;
mod api;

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
#[path = "../tests/vfs_test.rs"]
mod vfs_test;
#[cfg(test)]
#[path = "../tests/journal_test.rs"]
mod journal_test;
#[cfg(test)]
#[path = "../tests/security_test.rs"]
mod security_test;
#[cfg(test)]
#[path = "../tests/sync_test.rs"]
mod sync_test;
#[cfg(test)]
#[path = "../tests/engine_test.rs"]
mod engine_test;
#[cfg(test)]
#[path = "../tests/api_test.rs"]
mod api_test;

fn read_input() -> String {
    let s: string = ranger::native!(
        rust: std::fs::read_to_string("input.sql").unwrap_or_default(),
        es6: "require('fs').readFileSync('input.sql', 'utf8')",
        go: "func() string {{ b, _ := os.ReadFile(\"input.sql\"); return string(b) }}()",
        go_import: "os",
        cpp: "[]() {{ std::ifstream f(\"input.sql\"); return std::string(std::istreambuf_iterator<char>(f), std::istreambuf_iterator<char>()); }}()",
        cpp_import: "<fstream> <iterator>",
        python: "open(\"input.sql\", encoding=\"utf-8\").read()",
        php: "file_get_contents(\"input.sql\")",
        java7: "((java.util.function.Supplier<String>) () -> {{ try {{ return new String(java.nio.file.Files.readAllBytes(java.nio.file.Paths.get(\"input.sql\")), java.nio.charset.StandardCharsets.UTF_8); }} catch (java.io.IOException e) {{ return \"\"; }} }}).get()",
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

/// Makes standard output UTF-8 where it follows the locale (Java, Python).
fn utf8_output() -> int {
    let n: int = ranger::native!(
        rust: 0,
        es6: "0",
        go: "0",
        cpp: "0",
        python: "(__import__('sys').stdout.reconfigure(encoding='utf-8') or 0)",
        php: "0",
        java7: "((java.util.function.Supplier<Integer>) () -> {{ try {{ System.setOut(new java.io.PrintStream(new java.io.FileOutputStream(java.io.FileDescriptor.out), true, \"UTF-8\")); }} catch (java.io.UnsupportedEncodingException e) {{ }} return 0; }}).get()",
    );
    n
}

/// Argument number `i` of the program, counted from 1, or "" behind the last.
fn argument(i: int) -> String {
    let s: string = ranger::native!(
        rust: std::env::args().nth(i as usize).unwrap_or_default(),
        es6: "(process.argv[{i} + 1] || \"\")",
        go: "func() string {{ if len(os.Args) > int({i}) {{ return os.Args[{i}] }}; return \"\" }}()",
        go_import: "os",
        cpp: "(__g_argc > {i} ? std::string(__g_argv[{i}]) : std::string(\"\"))",
        python: "(__import__('sys').argv[{i}] if len(__import__('sys').argv) > {i} else \"\")",
        php: "($GLOBALS['argv'][{i}] ?? \"\")",
        java7: "(RgArgs.args.length >= {i} ? RgArgs.args[{i} - 1] : \"\")",
    );
    s
}

/// The command line: an optional path of the database file, an optional
/// `--user name` and `--api`, in any order. The name is in lower case.
struct Options {
    path: string,
    user: string,
    api: bool,
    /// `--user` without a name
    broken: bool,
}

fn options() -> Options {
    let mut out = Options { path: String::new(), user: String::new(), api: false, broken: false };
    let mut i: int = 1;
    loop {
        let a = argument(i);
        i += 1;
        if a == "--user" {
            out.user = value::show(&functions::lower(&value::text(&argument(i))));
            out.broken = out.user == "";
            i += 1;
        } else if a == "--api" {
            out.api = true;
        } else if a == "" {
            break;
        } else if out.path == "" {
            out.path = a;
        }
    }
    out
}

fn stop(kind: &str) {
    print!("error: {}\n", kind);
    std::process::exit(1);
}

fn main() {
    if allow_deep_calls() == 0 && utf8_output() == 0 {
        let o = options();
        if o.broken {
            stop("permission");
        } else if o.api {
            match api::open(&o.path, &o.user) {
                Ok(db) => {
                    let mut session = db;
                    print!("{}", api::serve(&mut session, &read_input()));
                    session.close();
                }
                Err(kind) => stop(&kind),
            }
        } else if o.path == "" {
            print!("{}", engine::run(&read_input(), &o.user));
        } else {
            match engine::run_file(&read_input(), &o.path, &o.user) {
                Ok(out) => print!("{}", out),
                Err(kind) => stop(&kind),
            }
        }
    }
}
