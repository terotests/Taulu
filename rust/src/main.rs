//! Reads `input.sql`, runs it and prints the results.

/// A named unit test: what came must be what was expected.
#[cfg(test)]
macro_rules! case {
    ($name:ident, $got:expr, $want:expr) => {
        #[test]
        fn $name() {
            let (got, want) = ($got, $want);
            assert!(got == want, "\n{}\n  expected: {:?}\n  came:     {:?}", stringify!($name), want, got);
        }
    };
}

mod ast;
mod binder;
mod catalog;
mod engine;
mod eval;
mod exec;
mod functions;
mod lexer;
mod parser;
mod plan;
mod value;
mod window;

use std::io::Write;

/// Deeply nested expressions are walked by recursion.
const STACK: usize = 1 << 28;

fn main() {
    let script = match std::fs::read("input.sql") {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => {
            eprintln!("input.sql: {}", error);
            std::process::exit(1);
        }
    };
    let run = std::thread::Builder::new().stack_size(STACK).spawn(move || engine::run(&script));
    match run.map(|thread| thread.join()) {
        Ok(Ok(out)) => {
            let _ = std::io::stdout().write_all(out.as_bytes());
        }
        _ => std::process::exit(1),
    }
}
