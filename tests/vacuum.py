#!/usr/bin/env python3
"""Tests VACUUM and the compact database file (docs/rounds/9-vacuum.md) on the builds in out/.

  tests/vacuum.py                  all builds that have files
  tests/vacuum.py rust ranger-go   these builds (and files shared between them)
  tests/vacuum.py -n 20            random scripts in parts with VACUUM, and sync simulations
"""
import argparse, glob, os, random, re, shutil, subprocess, sys, tempfile, time
HERE = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, HERE)
import gen, run as R, sync as S
from security import split
OUT = os.path.join(HERE, '..', 'out')
NOLOCK = S.NOLOCK

def go(cmd, args, sql, timeout=300):
    """Runs a script; (results, one list of lines per statement; exit code)."""
    with tempfile.TemporaryDirectory() as d:
        open(d + '/input.sql', 'w', encoding='utf-8').write(sql)
        r = subprocess.run(cmd + args, cwd=d, capture_output=True, timeout=timeout)
    t = r.stdout.decode('utf-8', 'replace').split('\n'); t = t[:-1] if t[-1] == '' else t
    return [x if isinstance(x, list) else [x] for x in split(t)], r.returncode

def q(header, *rows): return [header] + [str(x) for x in rows] + [f'({len(rows)} rows)']

# ---------------------------------------------------------------- reading a file
def value(b, i):
    """One value at b[i]; (value, index after it)."""
    c = b[i:i + 1]
    if c == b'N': return None, i + 1
    if c == b'I':
        j = i + 1
        while j < len(b) and b[j:j + 1] not in b' \n': j += 1
        return int(b[i + 1:j]), j
    if c == b'T':
        j = b.index(b':', i); n = int(b[i + 1:j]); return b[j + 1:j + 1 + n].decode('utf-8'), j + 1 + n
    raise ValueError(f'value at {i}: {b[i:i + 20]!r}')

def ops(p):
    """The ops of a payload: [(letter, [values])]; a table name of + and - is a str."""
    out, i = [], 0
    while i < len(p):
        k = p[i:i + 1].decode(); i += 2; vals = []
        if k in '+-':
            j = i
            while p[j:j + 1] not in b' \n': j += 1
            vals.append(p[i:j].decode()); i = j + (p[j:j + 1] == b' ')
        while p[i:i + 1] != b'\n':
            v, i = value(p, i); vals.append(v)
            if p[i:i + 1] == b' ': i += 1
        out.append((k, vals)); i += 1
    return out

def parse(path):
    """(header words, [payload bytes]) of a database file; raises on anything that is not whole."""
    b = open(path, 'rb').read(); n = b.index(b'\n'); head = b[:n].decode().split(); i = n + 1; recs = []
    while i < len(b):
        j = b.index(b'\n', i); h = b[i:j].split(); assert h[0] == b'R', b[i:j]; k = int(h[1]); p = b[j + 1:j + 1 + k]
        c = 0
        for x in p: c = (c * 31 + x) % 65521
        assert len(p) == k and c == int(h[2]), f'torn record at {i}'
        recs.append(p); i = j + 1 + k
    return head, recs

def header_ok(path, generation):
    """None when the file is one compact file of this generation, else what is wrong."""
    head, recs = parse(path); size = os.path.getsize(path)
    if head != ['taulu', '1', str(generation), str(size)]: return f'header {head}, want taulu 1 {generation} {size}'
    if len(recs) > 1: return f'{len(recs)} records, want one'

# ---------------------------------------------------------------- one build
OBJECTS = ["CREATE TABLE parent (id INT PRIMARY KEY, name TEXT NOT NULL)",
           "CREATE TABLE gone (a INT)",
           "CREATE TABLE child (id INT PRIMARY KEY, parent_id INT REFERENCES parent ON DELETE CASCADE, qty INT CHECK (qty > 0), note TEXT)",
           "CREATE UNIQUE INDEX child_note ON child (note)",
           "CREATE INDEX dropped ON child (qty)",
           "CREATE VIEW totals AS SELECT parent_id, SUM(qty) AS q FROM child GROUP BY parent_id",
           "CREATE ROLE reader", "CREATE USER ann ROLE reader",
           "CREATE POLICY mine ON child FOR SELECT TO reader USING (parent_id = 1)",
           "DROP TABLE gone", "DROP INDEX dropped",
           "CREATE TABLE late (k INT, s TEXT)"]
KEPT = [s for s in OBJECTS if not s.startswith('DROP') and 'gone' not in s and 'dropped' not in s]
FILL = ["INSERT INTO parent VALUES (1, 'a'), (2, 'b'), (3, 'c')",
        "INSERT INTO child VALUES (1, 1, 5, 'x'), (2, 1, 6, NULL), (3, 2, 7, 'ä\nb c'), (4, 3, 1, NULL)",
        "INSERT INTO late VALUES (NULL, NULL), (-9223372036854775807, ''), (NULL, NULL)"]
FILL_OUT = [['inserted 3'], ['inserted 4'], ['inserted 3']]
CHURN = [f"UPDATE child SET qty = qty + 1 WHERE id = {1 + k % 4}" for k in range(120)] + \
        [f"INSERT INTO parent VALUES ({10 + k}, 'tmp')" for k in range(30)] + ["DELETE FROM parent WHERE id >= 10"]
LOOK = ["SELECT * FROM parent ORDER BY id", "SELECT * FROM child ORDER BY id", "SELECT * FROM totals ORDER BY parent_id",
        "SELECT k, s, COUNT(*) AS n FROM late GROUP BY k, s ORDER BY k"]

def basic(cmd):
    bad = []
    with tempfile.TemporaryDirectory() as d:
        db = d + '/t.taulu'
        got, code = go(cmd, [db], ';\n'.join(OBJECTS + FILL + CHURN) + ';\n')
        if got != [['ok']] * len(OBJECTS) + FILL_OUT + [['updated 1']] * 120 + [['inserted 1']] * 30 + [['deleted 30']]:
            return [f'setup: {got[:3]}… (exit {code})']
        before, _ = go(cmd, [db], ';\n'.join(LOOK) + ';\n'); size = os.path.getsize(db)
        if open(db, 'rb').readline() != b'taulu 1\n': bad.append('a small file was compacted by itself')
        got, code = go(cmd, [db], "VACUUM;\n")
        if got != [['ok']]: return bad + [f'VACUUM: {got} (exit {code})']
        e = header_ok(db, 1)
        if e: return bad + [e]
        if os.path.getsize(db) * 3 > size: bad.append(f'file {size} -> {os.path.getsize(db)} bytes, want much smaller')
        o = ops(parse(db)[1][0])
        qs = [v[0] for k, v in o if k == 'Q']
        if qs != KEPT: bad.append(f'Q ops {qs}\n       want {KEPT}')
        if [k for k, _ in o] != ['Q'] * len(qs) + ['+'] * (len(o) - len(qs)): bad.append(f'ops in the wrong order: {"".join(k for k, _ in o)}')
        rows = {}
        for k, v in o:
            if k == '+': rows.setdefault(v[0], []).append(tuple(v[1:]))
        want = {'late': [(None, None), (-9223372036854775807, ''), (None, None)], 'child': [(1, 1, 35, 'x'), (2, 1, 36, None), (3, 2, 37, 'ä\nb c'), (4, 3, 31, None)], 'parent': [(1, 'a'), (2, 'b'), (3, 'c')]}
        for t, w in want.items():
            if sorted(rows.get(t, []), key=repr) != sorted(w, key=repr): bad.append(f'rows of {t}: {rows.get(t)}')
        if [t for t in rows] != ['parent', 'child', 'late']: bad.append(f'tables of + ops in order {list(rows)}')
        got, _ = go(cmd, [db], ';\n'.join(LOOK) + ';\n')
        if got != before: bad.append(f'after VACUUM: {got}\n       before {before}')
        # the rules still hold, the history is gone, and the next VACUUM is generation 2
        got, code = go(cmd, [db], "INSERT INTO child VALUES (9, 7, 1, NULL); INSERT INTO child VALUES (9, 1, 0, NULL); INSERT INTO child VALUES (9, 1, 1, 'x'); "
                                   "DELETE FROM parent WHERE id = 1; SELECT id FROM child ORDER BY id; VACUUM; VACUUM;\n")
        if got != [['error: constraint']] * 3 + [['deleted 1'], q('id', 3, 4), ['ok'], ['ok']]: bad.append(f'rules after VACUUM: {got} (exit {code})')
        e = header_ok(db, 3)
        if e: bad.append('after two more: ' + e)
        got, _ = go(cmd, [db, '--user', 'ann'], "SELECT COUNT(*) AS n FROM child; VACUUM;\n")
        if got != [q('n', 0), ['ok']]: bad.append(f'user ann: {got}')
        got, _ = go(cmd, [db], "BEGIN; VACUUM; INSERT INTO parent VALUES (1, 'z'); COMMIT; SELECT COUNT(*) AS n FROM parent;\n")
        if got != [['ok'], ['error: transaction'], ['inserted 1'], ['ok'], q('n', 3)]: bad.append(f'VACUUM in a transaction: {got}')
    got, code = go(cmd, [], "VACUUM; CREATE TABLE t (a INT); VACUUM; SELECT COUNT(*) AS n FROM t;\n")
    if got != [['ok'], ['ok'], ['ok'], q('n', 0)] or code: bad.append(f'without a file: {got} (exit {code})')
    with tempfile.TemporaryDirectory() as d:
        db = d + '/e.taulu'; go(cmd, [db], "CREATE TABLE t (a INT); DROP TABLE t;\n"); go(cmd, [db], "VACUUM;\n")
        if open(db, 'rb').read() != b'taulu 1 1 13\n': bad.append(f'empty database: {open(db, "rb").read()[:60]!r}')
    return bad

def leftover(cmd):
    """A compact file left behind is never read and gets overwritten; one that cannot be written fails whole."""
    bad = []
    with tempfile.TemporaryDirectory() as d:
        db = d + '/t.taulu'; go(cmd, [db], "CREATE TABLE t (a INT); INSERT INTO t VALUES (1), (2);\n")
        open(db + '.vacuum', 'wb').write(b'taulu 1 7 30\nR 9 0\n+ t I99\n' + b'x' * 100000)
        got, _ = go(cmd, [db], "SELECT SUM(a) AS s FROM t; VACUUM; INSERT INTO t VALUES (3); SELECT SUM(a) AS s FROM t;\n")
        if got != [q('s', 3), ['ok'], ['inserted 1'], q('s', 6)]: bad.append(f'with an old {db}.vacuum: {got}')
        e = parse(db)
        if e[0][:3] != ['taulu', '1', '1'] or len(e[1]) != 2: bad.append(f'after VACUUM and one insert: header {e[0]}, {len(e[1])} records')
        if os.path.exists(db + '.vacuum'): os.remove(db + '.vacuum')
        os.mkdir(db + '.vacuum'); old = open(db, 'rb').read()
        got, code = go(cmd, [db], "VACUUM; INSERT INTO t VALUES (4); SELECT SUM(a) AS s FROM t;\n")
        if got != [['error: storage'], ['inserted 1'], q('s', 10)]: bad.append(f'VACUUM that cannot write: {got} (exit {code})')
        if not open(db, 'rb').read().startswith(old): bad.append('VACUUM that failed changed the file')
    return bad

def auto(cmd):
    """The file stays at most max(1 MiB, twice its compact size) after every commit."""
    bad = []
    with tempfile.TemporaryDirectory() as d:
        db = d + '/t.taulu'; r = random.Random(5)
        go(cmd, [db], "CREATE TABLE big (k INT PRIMARY KEY, s TEXT); INSERT INTO big VALUES (1, 'x');\n")
        for part in range(3):
            sql = ''.join(f"UPDATE big SET s = '{chr(97 + r.randrange(26)) * 3000}' WHERE k = 1;\n" for _ in range(150))
            got, code = go(cmd, [db], sql)
            if got != [['updated 1']] * 150: return [f'updates: {got[:2]} (exit {code})']
            head, _ = parse(db); size = os.path.getsize(db)
            if size > max(1048576, 2 * int((head + ['0', '0'])[3])) + 7000: bad.append(f'after {150 * (part + 1)} updates: {size} bytes, header {head}'); break
        got, _ = go(cmd, [db], "SELECT LENGTH(s) AS n FROM big;\n")
        if got != [q('n', 3000)]: bad.append(f'after: {got}')
        # a large database: the bound is twice its size
        rows = ', '.join(f"({k}, '{'y' * 2000}')" for k in range(2, 400))
        got, _ = go(cmd, [db], f"INSERT INTO big VALUES {rows}; UPDATE big SET s = 'z' || s WHERE k > 1; UPDATE big SET s = 'w' || s WHERE k > 1; UPDATE big SET s = 'v' || s WHERE k > 1;\n")
        if got != [['inserted 398'], ['updated 398'], ['updated 398'], ['updated 398']]: bad.append(f'large: {got}')
        head, _ = parse(db); size = os.path.getsize(db)
        if len(head) != 4 or size > 2 * int(head[3]) + 10000 or int(head[3]) < 800000: bad.append(f'large: {size} bytes, header {head}')
        got, _ = go(cmd, [db], "SELECT COUNT(*) AS n, SUM(LENGTH(s)) AS l FROM big;\n")
        if got != [q('n|l', f'399|{3000 + 398 * 2003}')]: bad.append(f'large after: {got}')
    return bad

# ---------------------------------------------------------------- several builds
def parts(seed, builds, cmd):
    """A random script with VACUUMs in it, in parts, each part a new process of the next build, on one file."""
    r = random.Random(seed); out = []; open_ = False
    for o in gen.G(seed).run(40):
        w = o['sql'].split()[0].upper(); ok = o['exp'] == ['ok']
        if r.random() < .15: out.append({'sql': 'VACUUM', 'exp': ['error: transaction' if open_ else 'ok'], 'ordered': True})
        out.append(o)
        if w == 'BEGIN' and ok: open_ = True
        if w in ('COMMIT', 'ROLLBACK') and ok: open_ = False
    cuts = [0]; open_ = False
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
            got, code = go(cmd[b], [db], ''.join(o['sql'] + ';\n' for o in part))
            for i, o in enumerate(part):
                if not (i < len(got) and R.same(got[i], o['exp'], o['ordered'])):
                    return f'part {k} by {b}: {o["sql"][:200]!r}\n       want {o["exp"]}\n       got  {got[i] if i < len(got) else "nothing"} (exit {code})'

def together(builds, cmd, n=30):
    """Processes add to one counter at the same time and VACUUM now and then; nothing is lost."""
    with tempfile.TemporaryDirectory() as d:
        db = d + '/t.taulu'; go(cmd[builds[0]], [db], "CREATE TABLE c (n INT); INSERT INTO c VALUES (0); CREATE TABLE w (who INT, k INT, pad TEXT);\n")
        ps = []
        for i, b in enumerate(builds):
            sql = ''.join((f"BEGIN; UPDATE c SET n = n + 1; INSERT INTO w VALUES ({i}, {k}, '{'p' * 500}'); COMMIT;\n" if k % 2 else
                           f"UPDATE c SET n = n + 1; INSERT INTO w SELECT {i}, n, 'q' FROM c;\n") + ("VACUUM;\n" if k % 5 == i % 5 else '') for k in range(n))
            os.mkdir(f'{d}/{i}'); open(f'{d}/{i}/input.sql', 'w').write(sql)
            ps.append(subprocess.Popen(cmd[b] + [db], cwd=f'{d}/{i}', stdout=subprocess.PIPE, stderr=subprocess.PIPE))
        outs = [p.communicate(timeout=300) for p in ps]
        errs = [f'{b}: {o[0][-200:]!r} {o[1][-200:]!r}' for b, o, p in zip(builds, outs, ps) if b'error' in o[0] or p.returncode]
        got, _ = go(cmd[builds[0]], [db], "SELECT n FROM c; SELECT COUNT(*) AS k, COUNT(DISTINCT who) AS w FROM w;\n")
        m = len(builds) * n
        if got != [q('n', m), q('k|w', f'{m}|{len(builds)}')] or errs: return [f'{len(builds)} processes ({", ".join(sorted(set(builds)))}): {got} {errs}']
        head = parse(db)[0]
        if len(head) != 4 or int(head[2]) < 1: return [f'nothing was compacted: header {head}']
    return []

def copies(builds, cmd):
    """A server and local copies: VACUUM keeps the copies registered, the outcomes remembered, and pending work."""
    B = lambda i: cmd[builds[i % len(builds)]]; bad = []
    with tempfile.TemporaryDirectory() as d:
        srv, A, C = d + '/server.taulu', d + '/alice.taulu', d + '/carol.taulu'
        got, _ = go(B(0), [srv], ';\n'.join(S.SETUP) + ';\n')
        if [x[0] for x in got] != S.SETUP_OUT: return [f'setup: {got}']
        steps = [
            (A, 'alice', "SYNC '$S'", [['pushed 0 rejected 0']]),
            (C, 'carol', "SYNC '$S'", [['pushed 0 rejected 0']]),
            (A, 'alice', "INSERT INTO sales VALUES (6, 'alice', 'south', 5); UPDATE sales SET amount = 11 WHERE id = 1", [['inserted 1'], ['updated 1']]),
            (C, 'carol', "UPDATE sales SET amount = 12 WHERE id = 1", [['updated 0']]),
            (C, 'carol', "UPDATE sales SET amount = 33 WHERE id = 3; INSERT INTO sales VALUES (7, 'carol', 'north', 1)", [['updated 1'], ['inserted 1']]),
            ('copy', A), ('copy', C),
            (A, 'alice', "SYNC '$S'", [['pushed 2 rejected 0']]),
            (srv, None, "UPDATE sales SET amount = 0 WHERE id = 3; VACUUM", [['updated 1'], ['ok']]),
            (C, 'carol', "SYNC '$S'; SELECT n, reason FROM taulu_rejected", [['pushed 1 rejected 1'], q('n|reason', '1|conflict')]),
            ('back', A), ('back', C),
            (srv, None, "VACUUM", [['ok']]),
            (A, 'alice', "SELECT COUNT(*) AS n FROM taulu_pending; VACUUM; SELECT n FROM taulu_pending ORDER BY n", [q('n', 2), ['ok'], q('n', 1, 2)]),
            (A, 'alice', "SYNC '$S'; SELECT id, amount FROM sales ORDER BY id", [['pushed 2 rejected 0'], q('id|amount', '1|11', '4|40', '6|5')]),
            (C, 'carol', "VACUUM; SYNC '$S'; SELECT n, reason FROM taulu_rejected", [['ok'], ['pushed 1 rejected 1'], q('n|reason', '1|conflict')]),
            (srv, None, "SELECT id, amount FROM sales ORDER BY id", [q('id|amount', '1|11', '2|20', '3|0', '4|40', '5|50', '6|5', '7|1')]),
            (d + '/bob.taulu', 'bob', "SYNC '$S'; INSERT INTO sales VALUES (8, 'bob', 'x', 1); SYNC '$S'", [['pushed 0 rejected 0'], ['inserted 1'], ['pushed 1 rejected 0']]),
            (srv, None, "VACUUM; SELECT COUNT(*) AS n FROM sales", [['ok'], q('n', 8)]),
        ]
        for i, st in enumerate(steps):
            if st[0] == 'copy': shutil.copy(st[1], st[1] + '.old'); continue
            if st[0] == 'back': shutil.copy(st[1] + '.old', st[1]); continue
            f, user, sql, want = st
            got, code = go(B(i), [f] + (['--user', user] if user else []), sql.replace('$S', srv) + ';\n')
            if got != want: return [f'step {i} ({builds[i % len(builds)]}, {user or "server"}): {sql}\n       want {want}\n       got  {got} (exit {code})']
        o = ops(parse(srv)[1][0]); kinds = ''.join(k for k, _ in o)
        if not re.fullmatch(r'C{3}O{5}Q+\++', kinds): bad.append(f'server ops {kinds}, want C C C, five O, Q…, +…')
        if [v for k, v in o if k == 'O'] != [[1, 1, ''], [1, 2, ''], [2, 1, 'conflict'], [2, 2, ''], [3, 1, '']]:
            bad.append(f'O ops {[v for k, v in o if k == "O"]}')
        head, recs = parse(A)
        if head[2:3] != ['1'] or not recs or not recs[0].startswith(b'B '): bad.append(f'copy after VACUUM: header {head}, first op {recs[0][:10] if recs else None!r}')
    return bad

def syncs(seed, builds, steps):
    """The random sync simulation of tests/sync.py, with VACUUM now and then on the server and in the copies."""
    r = random.Random(1000 + seed); turn, admin = S.turn, S.admin_turn
    def turn2(*a):
        s, e = turn(*a)
        if r.random() < .25: s, e = s + ['VACUUM'], e + ['ok']
        return s, e
    def admin2(*a):
        s, e = admin(*a)
        if r.random() < .5: s, e = s + ['VACUUM'], e + ['ok']
        return s, e
    S.turn, S.admin_turn = turn2, admin2
    try: return S.simulate(seed, builds, steps)
    finally: S.turn, S.admin_turn = turn, admin

def main():
    ap = argparse.ArgumentParser(); ap.add_argument('builds', nargs='*'); ap.add_argument('-n', type=int, default=10); ap.add_argument('--steps', type=int, default=40); a = ap.parse_args()
    builds = a.builds or sorted(b for b in (os.path.basename(os.path.dirname(p)) for p in glob.glob(OUT + '/*/run')) if not b.endswith('-wasm'))
    cmd = {b: open(f'{OUT}/{b}/run').read().split() for b in builds}
    bad = False
    def show(name, e, t):
        nonlocal bad; bad |= bool(e)
        print(f'{"FAIL" if e else "ok  "} {name:40} {time.time() - t:.1f} s')
        for x in e[:3]: print('     ' + x)
    for b in builds:
        t = time.time(); e = basic(cmd[b]) + leftover(cmd[b]) + auto(cmd[b]); show(f'{b}: VACUUM, files, by itself', e, t)
        t = time.time(); e = [f'random {s}: {x}' for s in range(a.n) for x in [parts(s, [b], cmd)] if x]; show(f'{b}: random scripts with VACUUM', e, t)
        t = time.time(); e = copies([b], cmd) + [f'simulation {s}: {x}' for s in range(max(1, a.n // 2)) for x in [syncs(s, [b], a.steps)] if x]; show(f'{b}: server and copies', e, t)
    if len(builds) > 1:
        t = time.time(); e = [f'random {s}: {x}' for s in range(a.n) for x in [parts(s, builds[s % len(builds):] + builds[:s % len(builds)], cmd)] if x]; show('files shared by all builds', e, t)
        t = time.time(); e = copies(builds, cmd) + [f'simulation {s}: {x}' for s in range(max(1, a.n // 2)) for x in [syncs(100 + s, builds, a.steps)] if x]; show('server and copies, builds in turn', e, t)
    lock = [b for b in builds if b not in NOLOCK]
    for group in [[b] * 4 for b in lock] + ([lock] if len(lock) > 1 else []):
        t = time.time(); show(f'together: {", ".join(sorted(set(group)))} ({len(group)})', together(group, cmd), t)
    sys.exit(bad)

if __name__ == '__main__': main()
