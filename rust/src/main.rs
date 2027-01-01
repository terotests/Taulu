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
mod journal;
mod lexer;
mod parser;
mod plan;
mod security;
mod sync;
mod value;
mod vfs;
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
    let (mut path, mut user) = (None, None);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--user" {
            user = args.next();
        } else if path.is_none() {
            path = Some(arg);
        }
    }
    let run = move || {
        let mut stdout = std::io::BufWriter::new(std::io::stdout().lock());
        // With a file each result is out as soon as it is committed.
        let live = path.is_some();
        let opened = engine::run_with(&script, path.as_deref(), user.as_deref(), &mut |text| {
            let _ = stdout.write_all(text.as_bytes());
            if live {
                let _ = stdout.flush();
            }
        });
        let _ = stdout.flush();
        if let Err(kind) = opened {
            let _ = writeln!(stdout, "error: {}", kind);
            let _ = stdout.flush();
            std::process::exit(1);
        }
    };
    if cfg!(target_os = "wasi") {
        // No threads there; the stack is set when the module is linked.
        return run();
    }
    match std::thread::Builder::new().stack_size(STACK).spawn(run).map(|thread| thread.join()) {
        Ok(Ok(())) => {}
        _ => std::process::exit(1),
    }
}
