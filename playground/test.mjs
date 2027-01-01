// Tests of playground/lib.mjs and of every example against a WebAssembly build:
// node playground/test.mjs out/rust-wasm/taulu.wasm [more.wasm ...]
import fs from 'node:fs';
import assert from 'node:assert/strict';
import { splitStatements, parseResults, createdNames, tableColumns, csvToSql, parseCsv, chartColumns, isQuery } from './lib.mjs';
import { DATASETS } from './examples.mjs';
import { load } from '../wasm/taulu.mjs';

let failed = 0;
function test(name, f) { try { f(); console.log(`ok   ${name}`); } catch (e) { failed++; console.log(`FAIL ${name}\n${e.stack}`); } }

test('split', () => {
  assert.deepEqual(splitStatements("SELECT 'a;b'; -- x; y\n SELECT 'it''s';;  \n-- only\n"), ["SELECT 'a;b';", "-- x; y\n SELECT 'it''s';"]);
  assert.deepEqual(splitStatements('SELECT 1'), ['SELECT 1;']);
  assert.equal(isQuery('-- c\n (SELECT 1)'), true);
  assert.equal(isQuery("INSERT INTO t SELECT 1"), false);
});
test('parse', () => {
  const r = parseResults("ok\nok\na\n(1 rows)\nerror: column\nx|y\n1|a|b\n2|two\nlines\n(2 rows)\n", ['CREATE TABLE t (a INT);', "SELECT 'a' AS ok;", 'SELECT z;', 'SELECT x, y FROM t;']);
  assert.deepEqual(r[0], { kind: 'done', text: 'ok' });
  assert.deepEqual(r[1].rows, [['a']]);
  assert.deepEqual(r[2], { kind: 'error', error: 'column' });
  assert.deepEqual(r[3].rows, [['1', 'a|b'], ['2', 'two\nlines']]);
});
test('names and columns', () => {
  const s = ['CREATE TABLE a (id INT PRIMARY KEY, e TEXT UNIQUE, n INT DEFAULT 3);', 'CREATE VIEW v AS SELECT 1;', 'CREATE TABLE b (x INT);', 'DROP TABLE b;'];
  assert.deepEqual(createdNames(s), [{ name: 'a', view: false }, { name: 'v', view: true }]);
  assert.deepEqual(tableColumns(s, 'a').map((c) => c.key), ['PK', 'UNIQUE', '']);
});
test('csv', () => {
  assert.deepEqual(parseCsv('a;b\r\n"x;""y""";2\n'), [['a', 'b'], ['x;"y"', '2']]);
  const m = csvToSql('Name,Hinta €,Määrä,select\nÄijä,"1,50",3,x\nBob,2.25,-4,\n', 'My data');
  assert.equal(m.statements[0], 'CREATE TABLE my_data (name TEXT, hinta_x100 INT, maara INT, select_ TEXT);');
  assert.equal(m.statements[1], "INSERT INTO my_data VALUES\n('Äijä', 150, 3, 'x'),\n('Bob', 225, -4, '');");
});
test('chart', () => {
  assert.deepEqual(chartColumns({ kind: 'table', columns: ['c', 'n'], rows: [['a', '1'], ['b', '-2']] }), { label: 0, value: 1 });
  assert.equal(chartColumns({ kind: 'table', columns: ['c'], rows: [['a'], ['b']] }), null);
});

// every example on every build given: no errors, and every build prints the same
const builds = process.argv.slice(2);
const outputs = {};
for (const path of builds) {
  const run = load(fs.readFileSync(path));
  for (const ds of DATASETS) {
    const setup = splitStatements(ds.make().join('\n'));
    for (const ex of ds.queries) {
      test(`${path}: ${ds.id} / ${ex.title}`, () => {
        const statements = [...setup, ...splitStatements(ex.sql)];
        const results = parseResults(run(statements.join('\n')), statements);
        results.forEach((r, i) => assert.notEqual(r.kind, 'error', `${statements[i]}\n-> ${r.error}`));
        const key = `${ds.id}/${ex.title}`;
        const text = JSON.stringify(results.slice(setup.length).map((r) => r.kind === 'table' ? { ...r, rows: [...r.rows].map(String).sort() } : r));
        if (outputs[key]) assert.equal(text, outputs[key], 'differs from the first build');
        else outputs[key] = text;
      });
    }
  }
  test(`${path}: csv import`, () => {
    const m = csvToSql('city,temp\nOulu,-3.5\nTurku,1.25\n', 'w');
    const s = [...m.statements, 'SELECT city, temp_x100 FROM w ORDER BY temp_x100;'];
    const r = parseResults(run(s.join('\n')), s);
    assert.deepEqual(r[r.length - 1].rows, [['Oulu', '-350'], ['Turku', '125']]);
  });
}
if (failed) { console.log(`${failed} failed`); process.exit(1); }
