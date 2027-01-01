//! rust/src as a WebAssembly module
#[path = "../../rust/src/ast.rs"]
mod ast;
#[path = "../../rust/src/binder.rs"]
mod binder;
#[path = "../../rust/src/catalog.rs"]
mod catalog;
#[path = "../../rust/src/engine.rs"]
mod engine;
#[path = "../../rust/src/eval.rs"]
mod eval;
#[path = "../../rust/src/exec.rs"]
mod exec;
#[path = "../../rust/src/functions.rs"]
mod functions;
#[path = "../../rust/src/journal.rs"]
mod journal;
#[path = "../../rust/src/vfs.rs"]
mod vfs;
#[path = "../../rust/src/lexer.rs"]
mod lexer;
#[path = "../../rust/src/parser.rs"]
mod parser;
#[path = "../../rust/src/plan.rs"]
mod plan;
#[path = "../../rust/src/security.rs"]
mod security;
#[path = "../../rust/src/sync.rs"]
mod sync;
#[path = "../../rust/src/value.rs"]
mod value;
#[path = "../../rust/src/window.rs"]
mod window;

fn run_script(s: &str) -> String {
    engine::run(s)
}
include!("../abi.rs");
