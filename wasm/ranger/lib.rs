//! What Ranger writes from ranger/src for the Rust target, as a WebAssembly module.
//! scripts/wasm.sh puts that file in $TAULU_RGR.
include!(env!("TAULU_RGR"));

fn run_script(s: &str) -> String {
    Engine::run(s)
}
include!("../abi.rs");
