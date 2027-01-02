// Tests of playground/lib.mjs and of every example against a WebAssembly build:
// node playground/test.mjs out/rust-wasm/taulu.wasm [more.wasm ...]
import fs from 'node:fs';
import assert from 'node:assert/strict';
import { splitStatements, parseResults, createdNames, tableColumns, csvToSql, parseCsv, chartColumns, isQuery, schemaOf, dumpQuery, readDump, dumpScript } from './lib.mjs';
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
  assert.deepEqual(tableColumns(['CREATE TABLE c (id INT, p INT REFERENCES a, CHECK (id > 0), FOREIGN KEY (id) REFERENCES a (id));'], 'c').map((c) => c.name + c.key), ['id', 'pFK']);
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

test('schema', () => {
  const s = schemaOf(['CREATE TABLE a (x INT);', 'CREATE INDEX ia ON a (x);', 'CREATE TABLE b (y TEXT);', 'DROP TABLE a;',
    'CREATE TABLE a (x INT, z TEXT);', 'BEGIN;', 'CREATE VIEW v AS SELECT 1;', 'DROP TABLE b;', 'ROLLBACK;', 'CREATE UNIQUE INDEX iz ON a (z);', 'CREATE ROLE r;', 'CREATE POLICY p ON a TO r USING (x > 1);']);
  assert.deepEqual(s.objects.map((o) => `${o.kind} ${o.name}`), ['table b', 'table a', 'index iz', 'role r', 'policy p']);
  assert.equal(s.open, false);
  assert.equal(schemaOf(['BEGIN;', 'CREATE TABLE a (x INT);']).open, true);
});

// the log of a session and the short script made of it print the same
const LOG = [
  "CREATE TABLE pets (id INT PRIMARY KEY, name TEXT NOT NULL, kind TEXT, age INT DEFAULT -1);",
  "INSERT INTO pets VALUES (1, 'Musti', 'dog', 4), (2, 'Mirri', 'cat', 7);",
  "DROP TABLE pets;",
  "-- pets again\nCREATE TABLE pets (id INT PRIMARY KEY, name TEXT NOT NULL, kind TEXT, age INT DEFAULT -1);",
  "INSERT INTO pets VALUES (1, 'a|b', 'NULL', -4), (2, 'two\nlines', NULL, NULL), (3, 'äö€😀 ''q''', '', 2888);",
  "INSERT INTO pets (id, name) VALUES (4, '(1 rows)');",
  "CREATE UNIQUE INDEX pets_name ON pets (name);",
  "CREATE TABLE empty (x INT);",
  "CREATE VIEW old AS SELECT name FROM pets WHERE age > 100;",
  "BEGIN;", "DELETE FROM pets WHERE id = 1;", "ROLLBACK;",
  "UPDATE pets SET age = age + 1 WHERE id = 3;",
  "CREATE ROLE staff;", "CREATE USER alice ROLE staff;", "CREATE POLICY own ON pets FOR SELECT TO staff USING (id > 2);",
  "CREATE TABLE owners (id INT PRIMARY KEY, boss INT REFERENCES owners, n INT CHECK (n >= 0), CHECK (id <> boss));",
  "INSERT INTO owners VALUES (1, NULL, 9223372036854775807), (2, 1, 0), (3, 2, 1);",
  "UPDATE owners SET boss = 3 WHERE id = 1;",
  "CREATE TABLE toys (id INT, owner INT, FOREIGN KEY (owner) REFERENCES owners (id) ON DELETE CASCADE);",
  "INSERT INTO toys VALUES (1, 3), (2, 1);",
];
const PROBE = ["SELECT * FROM owners ORDER BY id;", "SELECT * FROM toys ORDER BY id;", "INSERT INTO owners VALUES (4, 7, 1);", "INSERT INTO owners VALUES (5, 1, -1);", "DELETE FROM owners WHERE id = 3;", "SELECT COUNT(*) FROM toys;", "SELECT * FROM pets ORDER BY id;", "SELECT * FROM old;", "SELECT COUNT(*) FROM empty;", "INSERT INTO pets (id, name) VALUES (9, '(1 rows)');", "SET USER alice;", "SELECT id FROM pets ORDER BY id;"];
function shortOf(run, log, batch = 500) {
  const s = schemaOf(log);
  const tables = s.objects.filter((o) => o.kind === 'table').map((o) => ({ name: o.name, columns: tableColumns([o.sql], o.name) }));
  const text = run(log.join('\n') + '\n' + tables.map((t) => dumpQuery(t.name, t.columns)).join('\n'));
  const lines = text.split('\n');
  assert.ok(!lines.slice(0, log.length).some((l) => l.startsWith('error')), lines.slice(0, log.length).join('\n'));
  return splitStatements(dumpScript(s.objects, tables, readDump(lines.slice(log.length).join('\n'), tables), s.user, batch).join('\n'));
}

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
        // errors only where the example shows one on purpose
        results.slice(0, setup.length).forEach((r, i) => assert.notEqual(r.kind, 'error', `${statements[i]}\n-> ${r.error}`));
        assert.deepEqual(results.slice(setup.length).filter((r) => r.kind === 'error').map((r) => r.error), ex.errors || [], ex.title);
        const key = `${ds.id}/${ex.title}`;
        const text = JSON.stringify(results.slice(setup.length).map((r) => r.kind === 'table' ? { ...r, rows: [...r.rows].map(String).sort() } : r));
        if (outputs[key]) assert.equal(text, outputs[key], 'differs from the first build');
        else outputs[key] = text;
      });
    }
  }
  test(`${path}: short script of a session`, () => {
    // one row per INSERT: owners refers to itself, and row 1 now refers to row 3
    const one = shortOf(run, LOG, 1);
    assert.equal(run([...one, ...PROBE].join('\n')).split('\n').slice(one.length).join('\n'), run([...LOG, ...PROBE].join('\n')).split('\n').slice(LOG.length).join('\n'));
    const short = shortOf(run, LOG);
    assert.equal(short.filter((x) => /^\s*(--[^\n]*\s*)*CREATE TABLE pets/.test(x)).length, 1);
    assert.equal(run([...short, ...PROBE].join('\n')).split('\n').slice(short.length).join('\n'), run([...LOG, ...PROBE].join('\n')).split('\n').slice(LOG.length).join('\n'));
    // and of the example data after the examples that change it
    for (const ds of DATASETS) {
      const log = splitStatements(ds.make().join('\n'));
      const s2 = shortOf(run, log);
      const q = ds.queries.map((x) => x.sql).join('\n');
      assert.equal(run(s2.join('\n') + '\n' + q).split('\n').slice(s2.length).join('\n'), run(log.join('\n') + '\n' + q).split('\n').slice(log.length).join('\n'), ds.id);
    }
  });
  test(`${path}: csv import`, () => {
    const m = csvToSql('city,temp\nOulu,-3.5\nTurku,1.25\n', 'w');
    const s = [...m.statements, 'SELECT city, temp_x100 FROM w ORDER BY temp_x100;'];
    const r = parseResults(run(s.join('\n')), s);
    assert.deepEqual(r[r.length - 1].rows, [['Oulu', '-350'], ['Turku', '125']]);
  });
}
if (failed) { console.log(`${failed} failed`); process.exit(1); }
