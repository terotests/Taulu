//! ranger-rs/src as a WebAssembly module
#[path = "../../ranger-rs/src/ast.rs"]
mod ast;
#[path = "../../ranger-rs/src/binder.rs"]
mod binder;
#[path = "../../ranger-rs/src/catalog.rs"]
mod catalog;
#[path = "../../ranger-rs/src/engine.rs"]
mod engine;
#[path = "../../ranger-rs/src/eval.rs"]
mod evaluate;
#[path = "../../ranger-rs/src/exec.rs"]
mod exec;
#[path = "../../ranger-rs/src/functions.rs"]
mod functions;
#[path = "../../ranger-rs/src/journal.rs"]
mod journal;
#[path = "../../ranger-rs/src/vfs.rs"]
mod vfs;
#[path = "../../ranger-rs/src/lexer.rs"]
mod lexer;
#[path = "../../ranger-rs/src/parser.rs"]
mod parser;
#[path = "../../ranger-rs/src/plan.rs"]
mod plan;
#[path = "../../ranger-rs/src/security.rs"]
mod security;
#[path = "../../ranger-rs/src/sync.rs"]
mod sync;
#[path = "../../ranger-rs/src/value.rs"]
mod value;
#[path = "../../ranger-rs/src/window.rs"]
mod window;

fn run_script(s: &str) -> String {
    engine::run(s, "admin")
}
include!("../abi.rs");
