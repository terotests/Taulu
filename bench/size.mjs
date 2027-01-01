// The sizes of the builds in out/ and of SQLite: node bench/size.mjs
// Native programs are measured after `strip`; gzip and brotli are what a web server would send.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import zlib from 'node:zlib';
import { execFileSync } from 'node:child_process';
import { createRequire } from 'node:module';
const out = new URL('../out/', import.meta.url).pathname, tmp = fs.mkdtempSync(os.tmpdir() + '/size');
const kb = (n) => (n / 1000).toLocaleString('en', { maximumFractionDigits: 0 });
const packed = (b) => [b.length, zlib.gzipSync(b, { level: 9 }).length, zlib.brotliCompressSync(b).length];
const table = (title, rows) => { console.log(`\n| ${title} | kB | gzip | brotli |\n| --- | --- | --- | --- |`); for (const [n, b] of rows) console.log(`| ${n} | ${packed(b).map(kb).join(' | ')} |`); };
const read = (p) => (fs.existsSync(p) ? fs.readFileSync(p) : null);
const strip = (p) => { if (!fs.existsSync(p)) return null; const t = path.join(tmp, 'x'); execFileSync('strip', ['-o', t, p]); return fs.readFileSync(t); };
const have = (rows) => rows.filter(([, b]) => b);
let lite; try { lite = path.dirname(createRequire(process.cwd() + '/x.js').resolve('@sqlite.org/sqlite-wasm')); } catch { /* not installed */ }
const names = { blood: 'Blood', rust: 'Rust', rangerrs: 'Ranger `.rs`', ranger: 'Ranger `.rgr`' };
table('WebAssembly', have([
  ...Object.keys(names).flatMap((b) => [[names[b], read(`${out}${b}-wasm/taulu.wasm`)], [`${names[b]}, for size`, read(`${out}${b}-wasm/taulu-small.wasm`)]]),
  ['SQLite', lite && read(lite + '/sqlite3.wasm')],
]));
const native = ['blood', 'rust', 'rangerrs-cargo', 'rangerrs-cpp', 'rangerrs-go', 'ranger-rust', 'ranger-cpp', 'ranger-go'];
const lib = ['/usr/lib/x86_64-linux-gnu/libsqlite3.so.0', '/usr/lib64/libsqlite3.so.0'].find((p) => fs.existsSync(p));
table('Native, Linux x86-64', have([...native.map((b) => [b, strip(`${out}${b}/taulu`)]), ['SQLite, libsqlite3.so', lib && strip(lib)]]));
const classes = (d) => (fs.existsSync(d) ? Buffer.concat(fs.readdirSync(d).filter((f) => f.endsWith('.class')).map((f) => fs.readFileSync(path.join(d, f)))) : null);
table('Needs a runtime', have(['ranger', 'rangerrs'].flatMap((b) => [[`${b}-js`, read(`${out}${b}-js/main.js`)], [`${b}-python`, read(`${out}${b}-python/main.py`)], [`${b}-php`, read(`${out}${b}-php/main.php`)], [`${b}-java, classes`, classes(`${out}${b}-java/classes`)]])));
fs.rmSync(tmp, { recursive: true });
