// The offline copy in a real browser: Workers, OPFS and the WASI builds. node tests/browser.mjs [builds]
import http from 'node:http'; import fs from 'node:fs'; import path from 'node:path'; import { createRequire } from 'node:module';
const { chromium } = createRequire(import.meta.url)('playwright');
const ROOT = path.resolve(import.meta.dirname, '..'), builds = process.argv.slice(2).length ? process.argv.slice(2) : ['rust-wasi', 'rangerrs-wasi', 'ranger-wasi'].filter((b) => fs.existsSync(`${ROOT}/out/${b}/taulu.wasm`));
const type = { '.js': 'text/javascript', '.mjs': 'text/javascript', '.wasm': 'application/wasm' };
const web = http.createServer((q, r) => {
  const p = path.join(ROOT, path.normalize(q.url.split('?')[0])), ok = q.url !== '/' && fs.existsSync(p) && fs.statSync(p).isFile();
  r.writeHead(q.url === '/' || ok ? 200 : 404, { 'content-type': type[path.extname(p)] ?? 'text/html' }); r.end(ok ? fs.readFileSync(p) : '<!doctype html><title>Taulu</title>');
}).listen(0, '127.0.0.1');
await new Promise((r) => web.on('listening', r));
const url = `http://127.0.0.1:${web.address().port}/`, browser = await chromium.launch(), context = await browser.newContext();
const tab = async () => {
  const page = await context.newPage(); await page.goto(url);
  await page.evaluate(() => { const w = new Worker('/wasm/opfs-worker.js', { type: 'module' }), wait = {}; let id = 0; w.onmessage = (e) => wait[e.data.id](e.data); window.run = (m) => new Promise((r) => { wait[++id] = r; w.postMessage({ id, ...m }); }); });
  return { page, run: async (build, file, user, script, server = 'server') => { const r = await page.evaluate((m) => window.run(m), { wasm: `/out/${build}/taulu.wasm`, file, user, script, server }); return r.error ?? r.text.trim().split('\n').join(' '); } };
};
let bad = 0;
const is = (name, got, want) => { if (got !== want) { bad++; console.log(`FAIL ${name}\n     want ${want}\n     got  ${got}`); } };
for (const [i, b] of builds.entries()) {
  const other = builds[(i + 1) % builds.length], f = (n) => `${b}-${n}`, S = f('server');
  let a = await tab();
  is('server', await a.run(b, S, null, "CREATE TABLE s (id INT PRIMARY KEY, who TEXT, n INT); CREATE ROLE r; CREATE USER alice ROLE r; CREATE USER bob ROLE r; CREATE POLICY p ON s TO r USING (who = CURRENT_USER); INSERT INTO s VALUES (1, 'alice', 10), (2, 'bob', 20);", null), 'ok ok ok ok ok inserted 2');
  is('first sync', await a.run(b, f('alice'), 'alice', `SYNC '${S}'; SELECT id FROM s;`, S), 'pushed 0 rejected 0 id 1 (1 rows)');
  await context.setOffline(true);
  is('offline', await a.run(b, f('alice'), 'alice', "INSERT INTO s VALUES (3, 'alice', 5), (4, 'alice', 7); UPDATE s SET n = n + 1 WHERE id = 1; SELECT COUNT(*) AS c, SUM(n) AS t FROM s;", null), 'inserted 2 updated 1 c|t 3|23 (1 rows)');
  is('no server', await a.run(b, f('alice'), 'alice', "SYNC 'gone'; SELECT COUNT(*) AS c FROM taulu_pending;", 'gone'), 'error: storage c 2 (1 rows)');
  await context.setOffline(false); await a.page.close(); a = await tab();
  is('after the tab was closed, by another build', await a.run(other, f('alice'), null, 'SELECT CURRENT_USER AS u; SELECT COUNT(*) AS c FROM taulu_pending;', null), 'u alice (1 rows) c 2 (1 rows)');
  is('server changes meanwhile', await a.run(b, S, null, 'UPDATE s SET n = 99 WHERE id = 1;', null), 'updated 1');
  is('sync', await a.run(b, f('alice'), null, `SYNC '${S}'; SELECT n, reason FROM taulu_rejected; SELECT id, n FROM s ORDER BY id;`, S), 'pushed 1 rejected 1 n|reason 2|conflict (1 rows) id|n 1|99 3|5 4|7 (3 rows)');
  // two tabs push to one server at once
  const t2 = await tab(), many = (k, who) => Array.from({ length: 20 }, (_, j) => `INSERT INTO s VALUES (${k + j}, '${who}', 1); SYNC '${S}';`);
  is('bob', await t2.run(b, f('bob'), 'bob', `SYNC '${S}';`, S), 'pushed 0 rejected 0');
  const all = (await Promise.all([...many(100, 'alice').map((q) => a.run(b, f('alice'), null, q, S)), ...many(200, 'bob').map((q) => t2.run(other, f('bob'), null, q, S))]));
  is('two tabs at once', [...new Set(all)].join(), 'inserted 1 pushed 1 rejected 0');
  is('server at the end', await a.run(b, S, null, 'SELECT who, COUNT(*) AS c FROM s GROUP BY who ORDER BY who;', null), 'who|c alice|23 bob|21 (2 rows)');
  await a.page.close(); await t2.page.close();
}
console.log(bad ? `${bad} wrong` : `ok   browser: ${builds.join(', ')}`); await browser.close(); web.close(); process.exitCode = bad ? 1 : 0;
