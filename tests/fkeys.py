#!/usr/bin/env python3
"""Tests CHECK constraints and foreign keys (docs/rounds/8-check-foreign-keys.md) on the builds in out/.

  tests/fkeys.py                 all builds
  tests/fkeys.py rust blood      these builds
  tests/fkeys.py -n 200          200 random scripts instead of 20

The random scripts change a family of tables one row at a time (SQLite checks UNIQUE row
by row, the engine on the finished table, so they agree only then); SQLite with
`PRAGMA foreign_keys = ON` gives the expected results. The cases cover what SQLite does
differently or does not have."""
import argparse, glob, os, random, re, sqlite3, subprocess, sys, tempfile
HERE = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, HERE)
OUT = os.path.join(HERE, '..', 'out')
RESULT = re.compile(r'ok|(inserted|updated|deleted) \d+|error: \w+')
C = 'error: constraint'

def split(lines):
    res, cur = [], []
    for l in lines:
        if not cur and RESULT.fullmatch(l): res.append(l); continue
        cur.append(l)
        if re.fullmatch(r'\(\d+ rows\)', l): res.append(cur); cur = []
    return res + ([cur] if cur else [])

def go(cmd, args, sql, timeout=120):
    with tempfile.TemporaryDirectory() as d:
        open(d + '/input.sql', 'w', encoding='utf-8').write(sql)
        try: r = subprocess.run(cmd + args, cwd=d, capture_output=True, timeout=timeout)
        except subprocess.TimeoutExpired: return ['timeout'], -1
    t = r.stdout.decode('utf-8', 'replace').split('\n'); t = t[:-1] if t[-1] == '' else t
    return split(t), r.returncode

def q(header, *rows): return [header] + [str(r) for r in rows] + [f'({len(rows)} rows)']

SCHEMA = [
    "CREATE TABLE p (id INT PRIMARY KEY, code TEXT UNIQUE, n INT CHECK (n >= 0))",
    "CREATE TABLE c (id INT PRIMARY KEY, pid INT REFERENCES p ON DELETE CASCADE ON UPDATE CASCADE, pcode TEXT, v INT CHECK (v < 100), "
    "FOREIGN KEY (pcode) REFERENCES p (code) ON UPDATE SET NULL ON DELETE SET NULL, CHECK (v IS NULL OR pid IS NULL OR v <> pid))",
    "CREATE TABLE g (id INT PRIMARY KEY, cid INT, FOREIGN KEY (cid) REFERENCES c (id))",
    "CREATE TABLE s (id INT PRIMARY KEY, boss INT REFERENCES s ON DELETE SET NULL ON UPDATE CASCADE, w INT NOT NULL CHECK (w BETWEEN 0 AND 9))",
]

SETUP = ';\n'.join(SCHEMA) + """;
INSERT INTO p VALUES (1, 'a', 5), (2, 'b', 0), (3, NULL, 7);
INSERT INTO c VALUES (10, 1, 'a', 3), (11, 1, 'b', 2), (12, 2, NULL, NULL), (13, NULL, 'a', 50);
INSERT INTO g VALUES (100, 10), (101, NULL);
INSERT INTO s VALUES (1, NULL, 0), (2, 1, 1), (3, 2, 2), (4, 4, 3);
"""
SETUP_OUT = ['ok'] * 4 + ['inserted 3', 'inserted 4', 'inserted 2', 'inserted 4']

CASES = [  # name, sql, expected results
    ('check passes null and blocks 0', "INSERT INTO p VALUES (4, 'd', NULL); INSERT INTO p VALUES (5, 'e', -1); UPDATE p SET n = n - 6 WHERE id = 1; SELECT COUNT(*) AS k FROM p",
     ['inserted 1', C, C, q('k', 4)]),
    ('table check sees every column', "INSERT INTO c VALUES (14, 2, NULL, 2); INSERT INTO c VALUES (14, 2, NULL, 3); UPDATE c SET v = 1 WHERE id = 10",
     [C, 'inserted 1', C]),
    ('child needs a parent', "INSERT INTO c VALUES (20, 9, NULL, NULL); INSERT INTO c VALUES (20, NULL, 'zz', NULL); INSERT INTO c VALUES (20, NULL, NULL, NULL); UPDATE c SET pid = 3 WHERE id = 20; UPDATE c SET pid = 4 WHERE id = 20",
     [C, C, 'inserted 1', 'updated 1', C]),
    ('delete cascades and sets null', "DELETE FROM p WHERE id = 2; SELECT id, pid, pcode FROM c ORDER BY id",
     ['deleted 1', q('id|pid|pcode', '10|1|a', '11|1|NULL', '13|NULL|a')]),
    ('cascade stops at no action', "DELETE FROM p WHERE id = 1; SELECT COUNT(*) AS k FROM c; DELETE FROM g WHERE id = 100; DELETE FROM p WHERE id = 1; SELECT id, pid, pcode FROM c ORDER BY id",
     [C, q('k', 4), 'deleted 1', 'deleted 1', q('id|pid|pcode', '12|2|NULL', '13|NULL|NULL')]),
    ('update cascades to children', "UPDATE p SET id = 7 WHERE id = 1; SELECT id, pid FROM c ORDER BY id; UPDATE p SET code = 'q' WHERE id = 2; SELECT id, pcode FROM c ORDER BY id",
     ['updated 1', q('id|pid', '10|7', '11|7', '12|2', '13|NULL'), 'updated 1', q('id|pcode', '10|a', '11|NULL', '12|NULL', '13|a')]),
    ('same key written back runs no action', "UPDATE p SET code = code, id = id; SELECT COUNT(*) AS k FROM c WHERE pcode IS NOT NULL",
     ['updated 3', q('k', 3)]),
    ('no action on update', "UPDATE c SET id = 99 WHERE id = 10; UPDATE c SET id = 99 WHERE id = 11; SELECT id FROM c ORDER BY id",
     [C, 'updated 1', q('id', 10, 12, 13, 99)]),
    ('self reference', "INSERT INTO s VALUES (5, 6, 0), (6, 5, 0); INSERT INTO s VALUES (7, 8, 0); DELETE FROM s WHERE id = 1; SELECT id, boss FROM s ORDER BY id; UPDATE s SET id = 20 WHERE id = 2; SELECT id, boss FROM s ORDER BY id",
     ['inserted 2', C, 'deleted 1', q('id|boss', '2|NULL', '3|2', '4|4', '5|6', '6|5'), 'updated 1', q('id|boss', '3|20', '4|4', '5|6', '6|5', '20|NULL')]),
    ('self reference delete all', "DELETE FROM s; SELECT COUNT(*) AS k FROM s", ['deleted 4', q('k', 0)]),
    ('a failed cascade changes nothing', "INSERT INTO c VALUES (30, 3, NULL, 3); DELETE FROM p WHERE id = 3; SELECT COUNT(*) AS k FROM c",
     [C, 'deleted 1', q('k', 4)]),
    ('whole statement judged at the end', "INSERT INTO g VALUES (102, 14); INSERT INTO c VALUES (14, NULL, NULL, NULL); INSERT INTO g VALUES (102, 14); DELETE FROM c WHERE id >= 13; SELECT COUNT(*) AS k FROM c",
     [C, 'inserted 1', 'inserted 1', C, q('k', 5)]),
    ('counts only the named table', "DELETE FROM g; DELETE FROM p WHERE id <= 2; SELECT COUNT(*) AS k FROM c",
     ['deleted 2', 'deleted 2', q('k', 1)]),
    ('drop parent', "DROP TABLE p; DROP TABLE g; DROP TABLE c; DROP TABLE p; DROP TABLE s", [C, 'ok', 'ok', 'ok', 'ok']),
    ('rollback', "BEGIN; DELETE FROM g; DELETE FROM p; ROLLBACK; SELECT COUNT(*) AS k FROM c", ['ok', 'deleted 2', 'deleted 3', 'ok', q('k', 4)]),
    ('unique index as parent key', "CREATE TABLE u (a INT, b TEXT); CREATE UNIQUE INDEX ub ON u (b, a); CREATE TABLE v (x INT, y TEXT, FOREIGN KEY (y, x) REFERENCES u (b, a) ON DELETE CASCADE); INSERT INTO u VALUES (1, 'x'); INSERT INTO v VALUES (1, 'x'), (NULL, 'zz'); INSERT INTO v VALUES (2, 'x'); DROP INDEX ub; DELETE FROM u; SELECT * FROM v",
     ['ok', 'ok', 'ok', 'inserted 1', 'inserted 2', C, C, 'deleted 1', q('x|y', 'NULL|zz')]),
    ('create errors', "CREATE TABLE z (a INT REFERENCES nosuch); CREATE TABLE z (a INT REFERENCES p (nosuch)); CREATE TABLE z (a INT, FOREIGN KEY (b) REFERENCES p); CREATE TABLE z (a TEXT REFERENCES p); CREATE TABLE z (a INT REFERENCES p (n)); CREATE TABLE z (a INT, b INT, FOREIGN KEY (a, b) REFERENCES p); CREATE TABLE z (a INT REFERENCES c (pid)); CREATE VIEW pv AS SELECT * FROM p; CREATE TABLE z (a INT REFERENCES pv)",
     ['error: table', 'error: column', 'error: column', 'error: type', C, 'error: column', C, 'ok', 'error: table']),
    ('create error order', "CREATE TABLE z (a TEXT REFERENCES nosuch (q)); CREATE TABLE z (a TEXT REFERENCES p (nosuch)); CREATE TABLE z (a TEXT REFERENCES p (n))",
     ['error: table', 'error: column', 'error: type']),
    ('check errors', "CREATE TABLE z (a INT CHECK (b > 0)); CREATE TABLE z (a TEXT CHECK (a)); CREATE TABLE z (a INT CHECK (SUM(a) > 0)); CREATE TABLE z (a INT CHECK (a IN (SELECT 1))); CREATE TABLE z (a INT, CHECK (a > 0), b INT CHECK (a < b)); INSERT INTO z VALUES (1, 1); INSERT INTO z VALUES (1, 2)",
     ['error: column', 'error: type', 'error: aggregate', 'error: syntax', 'ok', C, 'inserted 1']),
    ('self reference in create', "CREATE TABLE t2 (id INT PRIMARY KEY, up INT, FOREIGN KEY (up) REFERENCES t2); INSERT INTO t2 VALUES (1, 1), (2, 1); DELETE FROM t2 WHERE id = 1; DELETE FROM t2; DROP TABLE t2",
     ['ok', 'inserted 2', C, 'deleted 2', 'ok']),
    ('overflow in check', "CREATE TABLE z (a INT CHECK (a * 2 > 0)); INSERT INTO z VALUES (9223372036854775807); INSERT INTO z VALUES (3)",
     ['ok', 'error: overflow', 'inserted 1']),
]

FILES = [  # constraints come back with the file
    ('file', [
        ([], "CREATE TABLE p (id INT PRIMARY KEY); CREATE TABLE c (pid INT REFERENCES p ON DELETE CASCADE, v INT CHECK (v > 0)); INSERT INTO p VALUES (1), (2); INSERT INTO c VALUES (1, 5), (2, 6)",
         ['ok', 'ok', 'inserted 2', 'inserted 2']),
        ([], "INSERT INTO c VALUES (3, 1); INSERT INTO c VALUES (1, 0); DELETE FROM p WHERE id = 1; SELECT * FROM c",
         [C, C, 'deleted 1', q('pid|v', '2|6')]),
        ([], "DROP TABLE p", [C]),
    ]),
    ('security', [  # actions change rows the user cannot see; constraints see every row
        ([], "CREATE TABLE p (id INT PRIMARY KEY, owner TEXT); CREATE TABLE c (id INT PRIMARY KEY, pid INT REFERENCES p ON DELETE CASCADE, owner TEXT); CREATE ROLE r; CREATE USER al ROLE r; CREATE POLICY pp ON p TO r USING (owner = CURRENT_USER); CREATE POLICY cp ON c TO r USING (owner = CURRENT_USER); INSERT INTO p VALUES (1, 'al'), (2, 'bo'); INSERT INTO c VALUES (10, 1, 'bo'), (11, 2, 'al')",
         ['ok'] * 6 + ['inserted 2', 'inserted 2']),
        (['--user', 'al'], "SELECT COUNT(*) AS k FROM c; DELETE FROM p; SELECT COUNT(*) AS k FROM c; INSERT INTO c VALUES (12, 2, 'al'); INSERT INTO c VALUES (13, 3, 'al')",
         [q('k', 1), 'deleted 1', q('k', 1), 'inserted 1', C]),
        ([], "SELECT id FROM c ORDER BY id", [q('id', 11, 12)]),
    ]),
]

# ---- random scripts checked against SQLite
def fuzz(seed):
    r = random.Random(seed); sql, want = [], []
    db = sqlite3.connect(':memory:', isolation_level=None); db.execute('PRAGMA foreign_keys = ON')
    for s in SCHEMA: db.execute(s); sql.append(s); want.append('ok')
    for s, w in zip(SETUP.split(';\n')[4:8], SETUP_OUT[4:]): db.execute(s); sql.append(s); want.append(w)
    codes = ['a', 'b', 'c', 'd', None]
    def pick(): return r.randint(1, 6)
    def lit(v): return 'NULL' if v is None else f"'{v}'" if isinstance(v, str) else str(v)
    def step():
        k = r.choice(['ip', 'ip', 'ic', 'ic', 'ic', 'ig', 'is', 'is', 'up', 'up', 'uc', 'us', 'dp', 'dc', 'ds', 'dg', 'sel'])
        if k == 'ip': return f"INSERT INTO p VALUES ({pick()}, {lit(r.choice(codes))}, {lit(r.choice([0, 1, 5, -1, None]))})"
        if k == 'ic': return f"INSERT INTO c VALUES ({r.randint(10, 16)}, {lit(r.choice([1, 2, 3, 4, 7, None]))}, {lit(r.choice(codes))}, {lit(r.choice([1, 2, 3, 99, 100, None]))})"
        if k == 'ig': return f"INSERT INTO g VALUES ({r.randint(100, 104)}, {lit(r.choice([10, 11, 12, 13, 14, None]))})"
        if k == 'is': return f"INSERT INTO s VALUES ({pick()}, {lit(r.choice([1, 2, 3, 4, None]))}, {r.choice([0, 3, 9, 10])})"
        if k == 'up': return r.choice([f"UPDATE p SET id = {pick()} WHERE id = {pick()}", f"UPDATE p SET code = {lit(r.choice(codes))} WHERE id = {pick()}", f"UPDATE p SET n = n - {r.randint(0, 6)} WHERE id = {pick()}"])
        if k == 'uc': return r.choice([f"UPDATE c SET pid = {lit(r.choice([1, 2, 3, 7, None]))} WHERE id = {r.randint(10, 16)}", f"UPDATE c SET v = v + {r.randint(1, 60)} WHERE id = {r.randint(10, 16)}", f"UPDATE c SET id = {r.randint(10, 16)} WHERE id = {r.randint(10, 16)}"])
        if k == 'us': return f"UPDATE s SET {r.choice(['id', 'boss'])} = {pick()} WHERE id = {pick()}"
        if k == 'dp': return r.choice([f"DELETE FROM p WHERE id = {pick()}", f"DELETE FROM p WHERE n > {r.randint(0, 5)}"])
        if k == 'dc': return f"DELETE FROM c WHERE {r.choice(['id', 'pid', 'v'])} = {r.randint(1, 14)}"
        if k == 'ds': return f"DELETE FROM s WHERE id = {pick()}"
        if k == 'dg': return f"DELETE FROM g WHERE cid = {r.randint(10, 14)}"
        t = r.choice(['p', 'c', 'g', 's'])
        return f"SELECT * FROM {t} ORDER BY id"
    for _ in range(40):
        s = step()
        try:
            cur = db.execute(s)
            if s.startswith('SELECT'):
                rows = cur.fetchall(); head = '|'.join(d[0] for d in cur.description)
                want.append([head] + ['|'.join('NULL' if v is None else str(v) for v in row) for row in rows] + [f'({len(rows)} rows)'])
            else:
                want.append(f"{ {'INSERT': 'inserted', 'UPDATE': 'updated', 'DELETE': 'deleted'}[s.split()[0]]} {cur.rowcount}")
        except sqlite3.IntegrityError:
            want.append(C)
        sql.append(s)
    return ';\n'.join(sql) + ';\n', want

def main():
    ap = argparse.ArgumentParser(); ap.add_argument('builds', nargs='*'); ap.add_argument('-n', type=int, default=20); a = ap.parse_args()
    builds = a.builds or sorted(b for b in (os.path.basename(os.path.dirname(p)) for p in glob.glob(OUT + '/*/run')))
    bad = 0
    for b in builds:
        cmd = open(f'{OUT}/{b}/run').read().split(); fails = []
        files = not b.endswith('-wasm')
        for name, sql, want in CASES:
            got, code = go(cmd, [], SETUP + sql + ';\n')
            if got[:len(SETUP_OUT)] != SETUP_OUT: fails.append(f'{name}: setup gave {got[:len(SETUP_OUT)]}'); continue
            got = got[len(SETUP_OUT):]
            if got != want: fails.append(f'{name}:\n       want {want}\n       got  {got} (exit {code})')
        if files:
            for name, steps in FILES:
                with tempfile.TemporaryDirectory() as d:
                    for i, (args, sql, want) in enumerate(steps):
                        got, code = go(cmd, [d + '/t.taulu'] + args, sql + ';\n')
                        if got != want: fails.append(f'{name}, step {i}:\n       want {want}\n       got  {got} (exit {code})'); break
        for k in range(a.n):
            sql, want = fuzz(k); got, code = go(cmd, [], sql)
            for i, w in enumerate(want):
                g = got[i] if i < len(got) else 'nothing'
                if g != w:
                    fails.append(f'random {k}: {sql.split(";")[i].strip()[:300]}\n       want {w}\n       got  {g} (exit {code})'); break
        n = len(CASES) + (len(FILES) if files else 0) + a.n
        print(f"{'ok  ' if not fails else 'FAIL'} {b:16} {n - len(fails)}/{n} cases")
        for f in fails[:6]: print('     ', f)
        bad += bool(fails)
    sys.exit(1 if bad else 0)

if __name__ == '__main__': main()
