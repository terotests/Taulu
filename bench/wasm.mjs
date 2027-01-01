// Times the WebAssembly builds in out/ against SQLite's own WebAssembly build, all in Node:
//   npm install --no-save @sqlite.org/sqlite-wasm && node bench/wasm.mjs [runs] [--small]
// --small takes the modules that are built for size.
// Workloads and method are those of bench/speed.py, but without starting a program for each script.
import fs from 'node:fs';
import { execFileSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { pathToFileURL } from 'node:url';
import { load } from '../wasm/taulu.mjs';
const root = new URL('..', import.meta.url).pathname, runs = Number(process.argv[2] ?? 4);
const from = createRequire(process.cwd() + '/x.js').resolve('@sqlite.org/sqlite-wasm');
const sqlite3 = await (await import(pathToFileURL(from).href)).default({ print() {}, printErr() {} });
const { load: LOAD, workloads } = JSON.parse(execFileSync('python3', [root + 'bench/speed.py', '--json'], { maxBuffer: 1 << 28 }));
const text = (v) => (v === null ? 'NULL' : String(v));
const engines = { [`SQLite ${sqlite3.version.libVersion}`]: (script) => {
  // sqlite3_exec() runs the whole script inside WebAssembly and calls back for each row
  const db = new sqlite3.oo1.DB(':memory:'), rows = [], { capi } = sqlite3;
  const rc = capi.sqlite3_exec(db.pointer, script, (values) => { rows.push(values.map(text).join('|')); return 0; }, 0, 0);
  if (rc) throw new Error(capi.sqlite3_errmsg(db.pointer));
  db.close();
  return rows;
} };
for (const b of ['blood', 'rust', 'rangerrs', 'ranger']) {
  const taulu = load(fs.readFileSync(`${root}out/${b}-wasm/taulu${process.argv.includes('--small') ? '-small' : ''}.wasm`));
  // the rows only: no header, count or `ok`
  engines[b] = (script) => taulu(script);
}
const rowsOf = (out) => { const rows = []; let head = true; for (const l of out.split('\n').slice(0, -1)) { if (/^(ok|(inserted|updated|deleted) \d+|error: .*)$/.test(l)) continue; if (/^\(\d+ rows\)$/.test(l)) { head = true; continue; } if (head) head = false; else rows.push(l); } return rows; };
const table = [['load 70,000 rows', LOAD, 1], ...workloads.map(([n, s]) => [n, [...LOAD, ...s], new Set(s).size === 1 ? s.length : 1])].map(([n, s, d]) => [n, s.join('\n') + '\n', d]);
const best = {}, rows = {};
for (let i = 0; i < runs; i++) for (const [e, run] of Object.entries(engines)) for (const [n, script] of table) {
  const t = performance.now(), out = run(script), ms = performance.now() - t;
  (best[e] ??= {})[n] = Math.min(best[e][n] ?? Infinity, ms);
  if (!i) { const r = (typeof out === 'string' ? rowsOf(out) : out).join('\n'); rows[n] ??= r; if (rows[n] !== r) console.log(`DIFFERENT ${e} ${n}: ${r.slice(0, 80)} / ${rows[n].slice(0, 80)}`); }
}
const f = (v) => (v < 10 ? v.toFixed(1) : v.toFixed(0)), E = Object.keys(engines);
console.log(`| Workload, ms | ${E.join(' | ')} |\n|${' --- |'.repeat(E.length + 1)}`);
for (const [n, , d] of table) console.log(`| ${n} | ${E.map((e) => f((best[e][n] - (n === table[0][0] ? 0 : best[e][table[0][0]])) / d)).join(' | ')} |`);
