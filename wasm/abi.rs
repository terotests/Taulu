// The interface of the WebAssembly modules that are built with rustc, included by each of them.
// JavaScript writes the script to taulu_alloc(n) and calls taulu_run(p, n); the module gives
// the text to the imported env.taulu_out(p, n).
#[link(wasm_import_module = "env")]
extern "C" {
    fn taulu_out(p: *const u8, n: usize);
}

#[no_mangle]
pub extern "C" fn taulu_alloc(n: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; n].into_boxed_slice()) as *mut u8
}

#[no_mangle]
pub extern "C" fn taulu_run(p: *mut u8, n: usize) {
    let bytes = unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, n)) };
    let out = run_script(&String::from_utf8_lossy(&bytes));
    unsafe { taulu_out(out.as_ptr(), out.len()) }
}
