/** Compiles a WebAssembly build; the result takes a script and returns what it prints. */
export function load(bytes) {
  const module = new WebAssembly.Module(bytes);
  return (script) => {
    let text = '';
    // a new instance for each script: memory of WebAssembly never shrinks
    const wasm = new WebAssembly.Instance(module, { env: { taulu_out(p, n) { text = new TextDecoder().decode(new Uint8Array(wasm.memory.buffer, p >>> 0, n >>> 0)); } } }).exports;
    wasm.__wasm_call_ctors?.();
    const input = typeof script === 'string' ? new TextEncoder().encode(script) : script;
    // Blood's own allocator, or the one in abi.rs, which taulu_run frees
    const p = (wasm.blood_alloc ? wasm.blood_alloc(input.length, 16) : wasm.taulu_alloc(input.length)) >>> 0;
    new Uint8Array(wasm.memory.buffer, p, input.length).set(input);
    wasm.taulu_run(p, input.length);
    return text;
  };
}
