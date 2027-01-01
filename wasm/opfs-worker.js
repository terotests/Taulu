// { id, wasm: url, script, file, user, server } -> { id, text, code } or { id, error }
import { taulu } from './opfs.mjs';
const engines = {};
self.onmessage = async ({ data: { id, wasm, script, file, ...more } }) => {
  try {
    engines[wasm] ??= fetch(wasm).then((r) => r.arrayBuffer()).then((b) => taulu(new Uint8Array(b)));
    self.postMessage({ id, ...(await (await engines[wasm])(script, file, more)) });
  } catch (e) { self.postMessage({ id, error: String(e) }); }
};
