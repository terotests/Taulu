mod ast;
mod bind;
mod db;
mod exec;
mod lexer;
mod parser;
mod value;

use std::io::Write;

fn main() {
    // Deeply nested expressions recurse, so run on a large stack.
    let worker = std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(|| {
            let src = std::fs::read("input.sql").unwrap_or_default();
            let out = db::run_script(&src);
            let mut stdout = std::io::stdout().lock();
            let _ = stdout.write_all(out.as_bytes());
            let _ = stdout.flush();
        })
        .expect("spawn");
    if worker.join().is_err() {
        std::process::exit(1);
    }
}
