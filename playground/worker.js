// Runs scripts with the WebAssembly engines off the page's thread, so that a long query
// does not freeze the page and can be stopped.
import { load } from './taulu.mjs';

const engines = {};
async function engine(name) {
  if (!engines[name]) {
    const res = await fetch(`wasm/${name}.wasm`);
    if (!res.ok) throw new Error(`wasm/${name}.wasm: ${res.status}`);
    engines[name] = load(new Uint8Array(await res.arrayBuffer()));
  }
  return engines[name];
}

// { id, engine, scripts: [text, ...] } -> { id, results: [{ text, ms }, ...] } or { id, error }
self.onmessage = async ({ data }) => {
  try {
    const run = await engine(data.engine);
    const results = [];
    for (const script of data.scripts) {
      const t = performance.now();
      const text = run(script);
      results.push({ text, ms: performance.now() - t });
    }
    self.postMessage({ id: data.id, results });
  } catch (e) {
    // a trap: most often the stack, in a very deep expression
    self.postMessage({ id: data.id, error: String(e && e.message || e) });
  }
};
