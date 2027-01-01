#!/usr/bin/env python3
"""Tests the database file (docs/rounds/4-storage.md) on the builds in out/.

  tests/storage.py                  all builds
  tests/storage.py rust blood       these builds (the first one also writes for the others)
  tests/storage.py -n 40            random scripts run in parts
"""
import argparse, glob, os, subprocess, sys, tempfile, time
HERE = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, HERE)
import gen, run as R
OUT = os.path.join(HERE, '..', 'out')
NOLOCK = {'ranger-js', 'rangerrs-js', 'ranger-java', 'rangerrs-java', 'blood-wasm', 'rust-wasm', 'rangerrs-wasm', 'ranger-wasm', 'rust-wasi', 'rangerrs-wasi', 'ranger-wasi'}

def go(cmd, db, sql, timeout=120):
    """Runs a script against the file db; (lines, exit code)."""
    with tempfile.TemporaryDirectory() as d:
        open(d + '/input.sql', 'w', encoding='utf-8').write(sql)
        r = subprocess.run(cmd + [db], cwd=d, capture_output=True, timeout=timeout)
    t = r.stdout.decode('utf-8', 'replace').split('\n')
    return (t[:-1] if t[-1] == '' else t), r.returncode

def check(cmd, db, stmts):
    """stmts: [(sql, expected lines, ordered)]; the first wrong one or None."""
    got, code = go(cmd, db, ''.join(s + ';\n' for s, _, _ in stmts)); got = R.split(got)
    for i, (s, w, o) in enumerate(stmts):
        if not (i < len(got) and R.same(got[i], w, o)): return f'{s[:200]!r}\n       want {w}\n       got  {got[i] if i < len(got) else "nothing"} (exit {code})'
    if code: return f'exit {code}'

def parts(seed, builds):
    """A random script in parts, each part a new process of the next build, on one file."""
    out = gen.G(seed).run(40); cuts = [0]; open_ = False
    for i, o in enumerate(out):
        w = o['sql'].split()[0].upper(); ok = o['exp'] == ['ok']
        if w == 'BEGIN' and ok: open_ = True
        if w in ('COMMIT', 'ROLLBACK') and ok: open_ = False
        if not open_ and (i - cuts[-1] >= 4) and (i * 7 + seed) % 3 == 0: cuts.append(i + 1)
    cuts.append(len(out))
    with tempfile.TemporaryDirectory() as d:
        db = d + '/t.taulu'
        for k in range(len(cuts) - 1):
            b = builds[k % len(builds)]; part = out[cuts[k]:cuts[k + 1]]
            e = check(CMD[b], db, [(o['sql'], o['exp'], o['ordered']) for o in part])
            if e: return f'part {k} by {b}: {e}'

T = "CREATE TABLE t (a INT PRIMARY KEY, b TEXT); "
FIXED = [ # name, [(script, [expected results])] run one after another on one file
  ('survives', [(T + "INSERT INTO t VALUES (1, 'ä x'), (2, NULL), (3, 'a\nb')", ['ok', 'inserted 3']),
                ("SELECT a, b FROM t ORDER BY a", [['a|b', '1|ä x', '2|NULL', '3|a', 'b', '(3 rows)']])]),
  ('rollback and open end leave nothing', [(T + "BEGIN; INSERT INTO t VALUES (1, 'x'); ROLLBACK; INSERT INTO t VALUES (2, 'y'); BEGIN; INSERT INTO t VALUES (3, 'z')", ['ok', 'ok', 'inserted 1', 'ok', 'inserted 1', 'ok', 'inserted 1']),
                ("SELECT a FROM t", [['a', '2', '(1 rows)']])]),
  ('failed statement leaves nothing', [(T + "INSERT INTO t VALUES (1, 'x'); INSERT INTO t VALUES (2, 'y'), (1, 'z'); BEGIN; INSERT INTO t VALUES (5, 'q'); INSERT INTO t VALUES (5, 'r'); COMMIT", ['ok', 'inserted 1', 'error: constraint', 'ok', 'inserted 1', 'error: constraint', 'ok']),
                ("SELECT a, b FROM t ORDER BY a", [['a|b', '1|x', '5|q', '(2 rows)']])]),
  ('update delete drop view', [(T + "INSERT INTO t VALUES (1, 'x'), (2, 'y'), (3, 'z'); UPDATE t SET a = a + 1; DELETE FROM t WHERE a = 3; CREATE VIEW v AS SELECT b FROM t; CREATE TABLE u (k INT); DROP TABLE u", ['ok', 'inserted 3', 'updated 3', 'deleted 1', 'ok', 'ok', 'ok']),
                ("SELECT a, b FROM t ORDER BY a; SELECT * FROM v ORDER BY b; SELECT * FROM u; INSERT INTO t VALUES (2, 'dup')", [['a|b', '2|x', '4|z', '(2 rows)'], ['b', 'x', 'z', '(2 rows)'], 'error: table', 'error: constraint'])]),
  ('duplicate rows', [("CREATE TABLE d (a INT, b TEXT); INSERT INTO d VALUES (1, NULL), (1, NULL), (1, NULL), (2, 'a'); DELETE FROM d WHERE a = 1 AND b IS NULL AND 0; UPDATE d SET a = 7 WHERE a = 2", ['ok', 'inserted 4', 'deleted 0', 'updated 1']),
                ("DELETE FROM d WHERE a = 1; INSERT INTO d VALUES (1, NULL)", ['deleted 3', 'inserted 1']),
                ("SELECT a, b, COUNT(*) AS n FROM d GROUP BY a, b ORDER BY a", [['a|b|n', '1|NULL|1', '7|a|1', '(2 rows)']])]),
  ('ddl in transaction', [("BEGIN; CREATE TABLE q (a INT); INSERT INTO q VALUES (1); DROP TABLE q; CREATE TABLE q (b TEXT); INSERT INTO q VALUES ('s'); COMMIT", ['ok', 'ok', 'inserted 1', 'ok', 'ok', 'inserted 1', 'ok']),
                ("SELECT * FROM q", [['b', 's', '(1 rows)']])]),
]

def fixed(builds):
    bad = []
    for name, steps in FIXED:
        with tempfile.TemporaryDirectory() as d:
            for k, (sql, want) in enumerate(steps):
                b = builds[k % len(builds)]; stmts = [(s, w if isinstance(w, list) else [w], True) for s, w in zip(sql.split('; '), want)]
                e = check(CMD[b], d + '/t.taulu', stmts)
                if e: bad.append(f'{name}, step {k} by {b}: {e}'); break
    return bad

def damaged(b):
    """A torn last record is left out and cut away; a file that is not a database is refused."""
    bad = []
    with tempfile.TemporaryDirectory() as d:
        db = d + '/t.taulu'; go(CMD[b], db, "CREATE TABLE t (a INT); INSERT INTO t VALUES (1);")
        good = open(db, 'rb').read()
        for tail in [b'R 20 5\n+ t I', b'R 7 0\n+ t I2\n', b'R', b'R 7 999\n+ t I3\n']:
            open(db, 'wb').write(good + tail)
            got, code = go(CMD[b], db, "SELECT a FROM t;")
            if got != ['a', '1', '(1 rows)']: bad.append(f'torn {tail!r}: read gave {got}'); continue
            got, code = go(CMD[b], db, "INSERT INTO t VALUES (4); SELECT a FROM t ORDER BY a;")
            if got != ['inserted 1', 'a', '1', '4', '(2 rows)']: bad.append(f'torn {tail!r}: write gave {got}')
        open(db, 'wb').write(b'not a database\n')
        got, code = go(CMD[b], db, "SELECT 1;")
        if got != ['error: storage'] or code != 1: bad.append(f'not a database: {got}, exit {code}')
    return bad

def fmt(b):
    """The bytes of a small file, as docs/rounds/4-storage.md says them."""
    with tempfile.TemporaryDirectory() as d:
        db = d + '/t.taulu'
        go(CMD[b], db, "CREATE TABLE t (a INT, b TEXT);\nINSERT INTO t VALUES (-5, 'ä y'), (NULL, NULL);\nSELECT 1;\nUPDATE t SET a = 3 WHERE a = -5;")
        got = open(db, 'rb').read()
    def rec(p):
        c = 0
        for x in p: c = (c * 31 + x) % 65521
        return b'R %d %d\n' % (len(p), c) + p
    q = 'CREATE TABLE t (a INT, b TEXT)'.encode()
    want = b'taulu 1\n' + rec(b'Q T%d:' % len(q) + q + b'\n') + rec(b"+ t I-5 T4:\xc3\xa4 y\n+ t N N\n") + rec(b"- t I-5 T4:\xc3\xa4 y\n+ t I3 T4:\xc3\xa4 y\n")
    if got != want: return [f'file\n       want {want!r}\n       got  {got!r}']
    return []

def together(builds, n=30):
    """Processes of several builds add to one counter at the same time; none is lost."""
    with tempfile.TemporaryDirectory() as d:
        db = d + '/t.taulu'; go(CMD[builds[0]], db, "CREATE TABLE c (n INT); INSERT INTO c VALUES (0); CREATE TABLE w (who INT, k INT);")
        ps = []
        for i, b in enumerate(builds):
            sql = ''.join(f"BEGIN; UPDATE c SET n = n + 1; INSERT INTO w VALUES ({i}, {k}); COMMIT; SELECT COUNT(*) AS k FROM w;\n" if k % 2 else f"UPDATE c SET n = n + 1; INSERT INTO w SELECT {i}, n FROM c;\n" for k in range(n))
            os.mkdir(f'{d}/{i}'); open(f'{d}/{i}/input.sql', 'w').write(sql)
            ps.append(subprocess.Popen(CMD[b] + [db], cwd=f'{d}/{i}', stdout=subprocess.PIPE, stderr=subprocess.PIPE))
        outs = [p.communicate(timeout=300) for p in ps]
        errs = [f'{b}: {o[1][-200:]!r}' for b, o in zip(builds, outs) if b'error' in o[0] or ps[builds.index(b)].returncode]
        got, _ = go(CMD[builds[0]], db, "SELECT n FROM c; SELECT COUNT(*) AS k, COUNT(DISTINCT who) AS w FROM w;")
        m = len(builds) * n
        if got != ['n', str(m), '(1 rows)', 'k|w', f'{m}|{len(builds)}', '(1 rows)'] or errs: return [f'{len(builds)} builds together: {got} {errs}']
    return []

def main():
    global CMD
    a = argparse.ArgumentParser(); a.add_argument('builds', nargs='*'); a.add_argument('-n', type=int, default=20); a = a.parse_args()
    builds = a.builds or sorted(os.path.basename(os.path.dirname(p)) for p in glob.glob(OUT + '/*/run') if '-wasm' not in p)
    CMD = {b: open(f'{OUT}/{b}/run').read().split() for b in builds}
    bad = False
    for b in builds:
        t = time.time(); e = fixed([b]) + damaged(b) + fmt(b)
        e += [f'random {s}: {x}' for s in range(a.n) for x in [parts(s, [b])] if x]
        print(f'{"FAIL" if e else "ok  "} {b:16} {time.time() - t:.1f} s'); bad |= bool(e)
        for x in e[:3]: print('     ' + x)
    if len(builds) > 1:
        e = fixed(builds) + [f'random {s}: {x}' for s in range(a.n) for x in [parts(s, builds[s % len(builds):] + builds[:s % len(builds)])] if x]
        print(f'{"FAIL" if e else "ok  "} {"files shared by all builds":28}'); bad |= bool(e)
        for x in e[:3]: print('     ' + x)
    lock = [b for b in builds if b not in NOLOCK]
    for group in [[b] * 4 for b in lock] + ([lock] if len(lock) > 1 else []):
        e = together(group); bad |= bool(e)
        print(f'{"FAIL" if e else "ok  "} together: {", ".join(sorted(set(group)))} ({len(group)} processes)')
        for x in e: print('     ' + x)
    sys.exit(bad)
if __name__ == '__main__': main()
