#!/usr/bin/env python3
"""A simulation of a server database and users who work offline on local copies and SYNC
(docs/rounds/6-security-sync.md), run on the builds in out/.

  tests/sync.py                     all builds: fixed scenarios, then random simulations
  tests/sync.py rust blood          these builds; the clients of a simulation use them in turn
  tests/sync.py -n 10 --steps 60    10 simulations of 60 steps each
  tests/sync.py --trace             print every step of the first failing simulation

A simulation: admin makes the server (tables, roles, users, policies); six users, each with
a local copy run by a build of their own, take turns. A turn is one process on the user's
copy: sometimes a SYNC first, then a transaction of random changes (or none) and a few
queries: the statistics a user would run offline. Now and then admin changes the server
directly (rows the users have copies of, or a policy), a copy loses its last SYNC as if
the process had stopped before the snapshot was written, or the server is away and SYNC
fails. At the end every user syncs at the same time (processes in parallel), then once
more each, and every copy must hold exactly what its user may read on the server.

The expected output of every statement comes from the model below (no SQL database
knows row-level security or sync).
"""
import argparse, glob, os, random, re, shutil, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
HERE = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, HERE)
from security import split, OUT
NOLOCK = {'ranger-js', 'rangerrs-js', 'ranger-java', 'rangerrs-java', 'blood-wasm', 'rust-wasm', 'rangerrs-wasm', 'ranger-wasm', 'rust-wasi', 'rangerrs-wasi', 'ranger-wasi'}

def go(cmd, args, sql, timeout=120):
    with tempfile.TemporaryDirectory() as d:
        open(d + '/input.sql', 'w', encoding='utf-8').write(sql)
        r = subprocess.run(cmd + args, cwd=d, capture_output=True, timeout=timeout)
    t = r.stdout.decode('utf-8', 'replace').split('\n'); t = t[:-1] if t[-1] == '' else t
    return split(t), r.returncode

# ---------------------------------------------------------------- the model
SALES, PRODUCTS = 'sales', 'products'
COLS = {SALES: 4, PRODUCTS: 3}
OWN = "CREATE POLICY own ON sales TO seller USING (seller = CURRENT_USER)"
SETUP = ["CREATE TABLE sales (id INT PRIMARY KEY, seller TEXT NOT NULL, region TEXT, amount INT)",
         "CREATE TABLE products (id INT PRIMARY KEY, name TEXT, price INT)",
         "CREATE ROLE seller", "CREATE ROLE north", "CREATE ROLE audit",
         "CREATE USER alice ROLE seller", "CREATE USER bob ROLE seller",
         "CREATE USER carol ROLE seller, north", "CREATE USER dave ROLE audit", OWN,
         "CREATE POLICY n ON sales FOR SELECT TO north USING (region = 'north')",
         "CREATE POLICY everything ON sales FOR SELECT TO audit USING (1)",
         "INSERT INTO sales VALUES (1, 'alice', 'north', 10), (2, 'bob', 'south', 20), (3, 'carol', 'north', 30), (4, 'alice', 'south', 40), (5, 'bob', 'north', 50)",
         "INSERT INTO products VALUES (1, 'tea', 3), (2, 'cake', 5), (3, 'bun', 2)"]
SETUP_OUT = ['ok'] * 12 + ['inserted 5', 'inserted 3']
ROLES = {'alice': {'seller'}, 'bob': {'seller'}, 'carol': {'seller', 'north'}, 'dave': {'audit'}}
PRED = {'own': lambda r, u: r[1] == u, 'n': lambda r, u: r[2] == 'north', 'everything': lambda r, u: True}
USERS = ['alice', 'bob', 'carol', 'dave', 'eve', 'admin']

class Db:
    """Rows of the two tables and the policies on sales: [(name, kind, roles)]."""
    def __init__(s):
        s.t = {SALES: [(1, 'alice', 'north', 10), (2, 'bob', 'south', 20), (3, 'carol', 'north', 30), (4, 'alice', 'south', 40), (5, 'bob', 'north', 50)],
               PRODUCTS: [(1, 'tea', 3), (2, 'cake', 5), (3, 'bun', 2)]}
        s.pol = [('own', 'ALL', {'seller'}), ('n', 'SELECT', {'north'}), ('everything', 'SELECT', {'audit'})]
    def copy(s):
        d = Db.__new__(Db); d.t = {k: list(v) for k, v in s.t.items()}; d.pol = list(s.pol); return d
    def may(s, t, row, u, write):
        if u == 'admin' or t != SALES or not s.pol: return True
        return any((k == 'ALL' or not write) and ROLES.get(u, set()) & roles and PRED[n](row, u) for n, k, roles in s.pol)
    def rows(s, t, u): return [r for r in s.t[t] if s.may(t, r, u, False)]
    def key(s, t, k): return any(r[0] == k for r in s.t[t])
    def snapshot(s, u):
        d = s.copy(); d.t = {t: s.rows(t, u) for t in s.t}; return d

def lit(v): return 'NULL' if v is None else str(v) if isinstance(v, int) else "'" + v + "'"

class Stmt:
    """A changing statement: sql, and run(db, user) -> (result, ops) where ops are ('-'|'+', table, row)."""
    def __init__(s, sql, fn): s.sql, s.fn = sql, fn

def insert(t, row):
    def f(db, u):
        if not db.may(t, row, u, True): return 'error: permission', []
        if db.key(t, row[0]): return 'error: constraint', []
        db.t[t].append(row); return 'inserted 1', [('+', t, row)]
    return Stmt(f"INSERT INTO {t} VALUES ({', '.join(lit(v) for v in row)})", f)

def update(t, sql, where, change):
    def f(db, u):
        hit = [r for r in db.t[t] if db.may(t, r, u, False) and db.may(t, r, u, True) and where(r, u)]
        new = [change(r) for r in hit]
        if any(not db.may(t, r, u, True) for r in new): return 'error: permission', []
        rest = [r for r in db.t[t]]
        for r in hit: rest.remove(r)
        keys = [r[0] for r in rest + new]
        if len(keys) != len(set(keys)): return 'error: constraint', []
        db.t[t] = rest + new
        return f'updated {len(hit)}', [('-', t, r) for r in hit] + [('+', t, r) for r in new]
    return Stmt(sql, f)

def delete(t, sql, where):
    def f(db, u):
        hit = [r for r in db.t[t] if db.may(t, r, u, False) and db.may(t, r, u, True) and where(r, u)]
        for r in hit: db.t[t].remove(r)
        return f'deleted {len(hit)}', [('-', t, r) for r in hit]
    return Stmt(sql, f)

def random_change(r, u):
    x = r.randint(1, 9); k = r.randint(1, 5)
    me = u if u in ROLES or u in ('admin', 'eve') else 'alice'
    c = r.randrange(11)
    if c == 0: return insert(SALES, (x, me if r.random() < .8 else r.choice(['alice', 'bob', 'carol']), r.choice(['north', 'south']), k * 10))
    if c in (1, 2): return update(SALES, f"UPDATE sales SET amount = amount + {k} WHERE id = {x}", lambda w, u: w[0] == x, lambda w: (w[0], w[1], w[2], w[3] + k))
    if c == 3:
        to = r.choice(['alice', 'bob', 'carol', me])
        return update(SALES, f"UPDATE sales SET seller = '{to}' WHERE id = {x}", lambda w, u: w[0] == x, lambda w: (w[0], to, w[2], w[3]))
    if c == 4:
        g = r.choice(['north', 'south'])
        return update(SALES, f"UPDATE sales SET region = '{g}' WHERE amount > {k * 8}", lambda w, u: w[3] > k * 8, lambda w: (w[0], w[1], g, w[3]))
    if c == 5: return delete(SALES, f"DELETE FROM sales WHERE id = {x}", lambda w, u: w[0] == x)
    if c == 6: return delete(SALES, f"DELETE FROM sales WHERE region = 'south' AND amount < {k * 10}", lambda w, u: w[2] == 'south' and w[3] < k * 10)
    if c == 7: return insert(PRODUCTS, (x, r.choice(['pie', 'jam', 'tea']), k))
    if c in (8, 9): return update(PRODUCTS, f"UPDATE products SET price = price + 1 WHERE id = {x % 4 + 1}", lambda w, u: w[0] == x % 4 + 1, lambda w: (w[0], w[1], w[2] + 1))
    return delete(PRODUCTS, f"DELETE FROM products WHERE id = {x}", lambda w, u: w[0] == x)

def fmt(header, rows):
    return [header] + ['|'.join('NULL' if v is None else str(v) for v in row) for row in rows] + [f'({len(rows)} rows)']

QUERIES = {
  'rows': ("SELECT id, seller, region, amount FROM sales ORDER BY id", lambda c: fmt('id|seller|region|amount', sorted(c.db.rows(SALES, c.user))) ),
  'stats': ("SELECT region, COUNT(*) AS n, SUM(amount) AS s FROM sales GROUP BY region ORDER BY region",
            lambda c: fmt('region|n|s', [(g, len(v), sum(x[3] for x in v)) for g in sorted({x[2] for x in c.db.rows(SALES, c.user)}) for v in [[x for x in c.db.rows(SALES, c.user) if x[2] == g]]])),
  'products': ("SELECT id, name, price FROM products ORDER BY id", lambda c: fmt('id|name|price', sorted(c.db.t[PRODUCTS]))),
  'pending': ("SELECT n, sql FROM taulu_pending ORDER BY n", lambda c: fmt('n|sql', [(i + 1, p['sql']) for i, p in enumerate(c.pending)])),
  'rejected': ("SELECT n, reason, sql FROM taulu_rejected ORDER BY n", None),
}

class Server:
    def __init__(s): s.db = Db(); s.copies = 0; s.done = {}   # (copy, seq) -> 'ok' | set of reasons
    def tryit(s, u, ops):
        """The reasons the first failing op can give (ops of one kind in a statement may come in
        any order), or None when the transaction is accepted."""
        db = s.db.copy(); i = 0
        while i < len(ops):
            j = i
            while j < len(ops) and ops[j][0] == ops[i][0] and ops[j][3] == ops[i][3]: j += 1
            why = set()
            for op, t, row, _ in ops[i:j]:
                if op == '-':
                    if row not in db.t[t]: why.add('conflict')
                    elif not db.may(t, row, u, True): why.add('permission')
                else:
                    if not db.may(t, row, u, True): why.add('permission')
                    elif db.key(t, row[0]): why.add('constraint')
            if why: return db, why
            for op, t, row, _ in ops[i:j]:
                if op == '-': db.t[t].remove(row)
                else: db.t[t].append(row)
            i = j
        return db, None

class Client:
    def __init__(s, user, build, path):
        s.user, s.build, s.path = user, build, path
        s.db = None; s.id = None; s.seq = 0; s.pending = []; s.rejected = []   # rejected: [(n, {reasons}, sql)]
    def state(s): return (s.db.copy() if s.db else None, s.id, s.seq, list(s.pending), list(s.rejected))
    def restore(s, st): s.db, s.id, s.seq, s.pending, s.rejected = st

def sync(server, c):
    """SYNC in the model: 'pushed A rejected B'."""
    if c.id is None: server.copies += 1; c.id = server.copies
    acc, rej = 0, []
    for i, p in enumerate(c.pending):
        k = (c.id, p['seq'])
        if k not in server.done:
            db, why = server.tryit(c.user, p['ops'])
            if why is None: server.db = db; server.done[k] = 'ok'
            else: server.done[k] = why
        if server.done[k] == 'ok': acc += 1
        else: rej.append((i + 1, server.done[k], p['sql']))
    c.pending = []; c.rejected = rej; c.db = server.db.snapshot(c.user)
    return f'pushed {acc} rejected {len(rej)}'

def rejected_out(c):
    """All the outputs the rejected table may give (reasons that depend on op order)."""
    outs = [[]]
    for n, why, sql in c.rejected: outs = [o + [(n, w, sql)] for o in outs for w in sorted(why)]
    return [fmt('n|reason|sql', o) for o in outs]

def turn(server, c, r, do_sync, server_away):
    """A turn of a client: (script, [expected result or list of alternatives], after) in the model."""
    stmts, exp = [], []
    if do_sync:
        stmts.append(f"SYNC '{server_away or server.path}'")
        exp.append('error: storage' if server_away else sync(server, c))
    if c.db is None: return stmts, exp
    kind = r.random()
    if kind < .7:
        txn = r.random() < .5; ch = [random_change(r, c.user) for _ in range(r.randint(1, 3) if txn else 1)]
        work = c.db.copy(); ops, sqls = [], []
        if txn: stmts.append('BEGIN'); exp.append('ok')
        for st in ch:
            res, o = st.fn(work, c.user); stmts.append(st.sql); exp.append(res)
            if o: ops += [x + (len(sqls),) for x in o]; sqls.append(st.sql)
        roll = txn and r.random() < .2
        if txn: stmts.append('ROLLBACK' if roll else 'COMMIT'); exp.append('ok')
        if not roll:
            c.db = work
            if txn and ops: c.seq += 1; c.pending.append({'seq': c.seq, 'sql': '; '.join(sqls), 'ops': ops})
            elif not txn:
                for st_ops in [ops] if ops else []: c.seq += 1; c.pending.append({'seq': c.seq, 'sql': sqls[0], 'ops': st_ops})
    for q in r.sample(list(QUERIES), r.randint(1, 3)):
        sql, f = QUERIES[q]; stmts.append(sql); exp.append(rejected_out(c) if q == 'rejected' else f(c))
    return stmts, exp

def admin_turn(server, r):
    x = r.randint(1, 9); k = r.randint(1, 4); c = r.randrange(4)
    if c == 0: st = update(SALES, f"UPDATE sales SET amount = amount + {k * 100} WHERE id = {x}", lambda w, u: w[0] == x, lambda w: (w[0], w[1], w[2], w[3] + k * 100))
    elif c == 1: st = insert(SALES, (x, r.choice(['alice', 'bob', 'carol']), r.choice(['north', 'south']), k))
    elif c == 2: st = delete(PRODUCTS, f"DELETE FROM products WHERE id = {x % 4 + 1}", lambda w, u: w[0] == x % 4 + 1)
    else:
        if any(p[0] == 'own' for p in server.db.pol):
            server.db.pol = [p for p in server.db.pol if p[0] != 'own']; return ["DROP POLICY own ON sales"], ['ok']
        server.db.pol.append(('own', 'ALL', {'seller'})); return [OWN], ['ok']
    res, _ = st.fn(server.db, 'admin'); return [st.sql], [res]

def matches(got, exp):
    bad = []
    for i, e in enumerate(exp):
        g = got[i] if i < len(got) else 'nothing'
        if not (g in e if isinstance(e, list) and e and isinstance(e[0], list) else g == e): bad.append((i, e, g))
    if len(got) > len(exp): bad.append((len(exp), 'nothing more', got[len(exp):]))
    return bad

def simulate(seed, builds, steps, trace=False):
    r = random.Random(seed); log = []
    with tempfile.TemporaryDirectory() as d:
        server = Server(); server.path = d + '/server.taulu'
        cmd = {b: open(f'{OUT}/{b}/run').read().split() for b in builds}
        got, code = go(cmd[builds[0]], [server.path], ';\n'.join(SETUP) + ';\n')
        if got != SETUP_OUT: return f'setup by {builds[0]}: {got}'
        cl = [Client(u, builds[(i + seed) % len(builds)], f'{d}/{u}.taulu') for i, u in enumerate(USERS)]
        def run(c, stmts, exp, what):
            args = [c.path] + ([] if c.user == 'admin' else ['--user', c.user])
            got, code = go(cmd[c.build], args, ''.join(x + ';\n' for x in stmts))
            log.append(f'{what} ({c.build}): ' + ' | '.join(stmts))
            bad = matches(got, exp)
            if bad:
                i, e, g = bad[0]
                return f'{what} by {c.build}, statement {i}: {stmts[i] if i < len(stmts) else ""}\n       want {e}\n       got  {g} (exit {code})'
        for step in range(steps):
            p = r.random()
            if p < .1:
                stmts, exp = admin_turn(server, r); b = r.choice(builds)
                got, code = go(cmd[b], [server.path], ''.join(x + ';\n' for x in stmts)); log.append(f'admin on server ({b}): {stmts}')
                if matches(got, exp): return f'step {step}, admin on server by {b}: {stmts}\n       want {exp}\n       got  {got}'
                continue
            c = r.choice(cl)
            if p < .16 and c.id is not None:   # the process stops after the server took the push, before the snapshot
                saved = c.state(); shutil.copy(c.path, c.path + '.old')
                stmts = [f"SYNC '{server.path}'"]; exp = [sync(server, c)]
                e = run(c, stmts, exp, f'step {step}, {c.user} syncs')
                if e: return e
                shutil.copy(c.path + '.old', c.path); c.restore(saved); log.append(f'  {c.user}: copy put back as before the SYNC')
                continue
            away = None
            if p < .2: away = d + '/gone.taulu'
            stmts, exp = turn(server, c, r, c.db is None or away or r.random() < .3, away)
            e = run(c, stmts, exp, f'step {step}, {c.user}')
            if e: return e
        # everyone syncs at once; the server file says in which order the pushes came
        par = [c for c in cl if c.build not in NOLOCK and c.id is not None]
        if len(par) > 1:
            start = os.path.getsize(server.path)
            with ThreadPoolExecutor(len(par)) as ex:
                outs = list(ex.map(lambda c: go(cmd[c.build], [c.path] + ([] if c.user == 'admin' else ['--user', c.user]), f"SYNC '{server.path}';\n"), par))
            order = pushed_order(server.path, start)
            byid = {c.id: c for c in par}; seen = []
            for cid in order:
                if cid in byid and cid not in seen: seen.append(cid)
            for c in par:
                if c.id not in seen: seen.append(c.id)
            for cid in seen:
                c = byid[cid]; want = sync(server, c); got = outs[par.index(c)][0]
                log.append(f'parallel: {c.user} ({c.build}) SYNC')
                if got != [want]: return f'parallel SYNC of {c.user} by {c.build}: want {want}, got {got}'
        for c in cl:
            stmts = [f"SYNC '{server.path}'", QUERIES['rows'][0], QUERIES['products'][0], QUERIES['pending'][0]]
            exp = [sync(server, c), QUERIES['rows'][1](c), QUERIES['products'][1](c), QUERIES['pending'][1](c)]
            e = run(c, stmts, exp, f'final, {c.user}')
            if e: return e
            want = fmt('id|seller|region|amount', sorted(server.db.rows(SALES, c.user)))
            b = open(c.path, 'rb').read(); b = b[b.rindex(b'\nB I'):]   # the last snapshot, as bytes
            if b.count(b'\n+ sales ') != len(server.db.rows(SALES, c.user)): return f'final, {c.user} by {c.build}: the file of the copy holds other rows than the user may read'
            if QUERIES['rows'][1](c) != want: return f'model: copy of {c.user} differs from the server'
        got, _ = go(cmd[builds[0]], [server.path], QUERIES['rows'][0] + ';\n')
        if got != [fmt('id|seller|region|amount', sorted(server.db.t[SALES]))]: return f'server at the end: {got}'
    return None

def pushed_order(path, start):
    """The copy ids of the W ops in the server file after byte start, in order."""
    b = open(path, 'rb').read(); i = max(start, b.index(b'\n') + 1); ids = []
    while i < len(b):
        j = b.index(b'\n', i); h = b[i:j].split(); n = int(h[1]); pay = b[j + 1:j + 1 + n]; i = j + 1 + n
        if pay.startswith(b'W I'): ids.append(int(pay[3:pay.index(b' ', 3)]))
    return ids

# ---------------------------------------------------------------- fixed scenarios, expected by hand
def fixed(cmd, builds):
    """Scenarios with hand-written expectations; builds take turns. Returns the first failure or None."""
    B = lambda i: cmd[builds[i % len(builds)]]
    fails = []
    def sc(name, steps):
        with tempfile.TemporaryDirectory() as d:
            S = d + '/server.taulu'
            got, _ = go(B(0), [S], ';\n'.join(SETUP) + ';\n')
            if got != SETUP_OUT: fails.append(f'{name}: setup {got}'); return
            for i, (who, sql, want) in enumerate(steps):
                if callable(who): who(d); continue
                f = S if who == 'server' else d + '/' + who.split('@')[0] + '.taulu'
                user = 'admin' if who == 'server' else who.split('@')[-1]
                args = [f] + ([] if user == 'admin' else ['--user', user])
                got, code = go(B(i), args, sql.replace('$S', S).replace('$A', d + '/alice.taulu') + ';\n')
                if got != want and not (isinstance(want, tuple) and (got, code) == want):
                    fails.append(f'{name}, step {i} ({who}, {builds[i % len(builds)]}): {sql[:120]}\n       want {want}\n       got  {got} (exit {code})'); return
    IDS = lambda *i: ['id'] + [str(x) for x in i] + [f'({len(i)} rows)']
    sc('a copy holds what its user may read', [
        ('alice', "SYNC '$S'; SELECT id FROM sales ORDER BY id; SELECT COUNT(*) AS n FROM products; SELECT COUNT(*) AS n FROM taulu_pending",
         ['pushed 0 rejected 0', IDS(1, 4), ['n', '3', '(1 rows)'], ['n', '0', '(1 rows)']]),
        ('carol', "SYNC '$S'; SELECT id FROM sales ORDER BY id", ['pushed 0 rejected 0', IDS(1, 3, 5)]),
        ('eve', "SYNC '$S'; SELECT id FROM sales", ['pushed 0 rejected 0', ['id', '(0 rows)']]),
        ('dave', "SYNC '$S'; SELECT id FROM sales ORDER BY id", ['pushed 0 rejected 0', IDS(1, 2, 3, 4, 5)]),
        ('alice', "SELECT CURRENT_USER AS u", [['u', 'alice', '(1 rows)']]),
    ])
    sc('offline changes are pending, then pushed', [
        ('alice', "SYNC '$S'", ['pushed 0 rejected 0']),
        ('alice', "INSERT INTO sales VALUES (6, 'alice', 'south', 5); BEGIN; UPDATE sales SET amount = amount + 1 WHERE id = 1; UPDATE products SET price = 9 WHERE id = 7; DELETE FROM products WHERE id = 3; COMMIT; BEGIN; DELETE FROM sales; ROLLBACK; INSERT INTO sales VALUES (1, 'alice', 'x', 1); SELECT n, sql FROM taulu_pending ORDER BY n",
         ['inserted 1', 'ok', 'updated 1', 'updated 0', 'deleted 1', 'ok', 'ok', 'deleted 3', 'ok', 'error: constraint',
          ['n|sql', "1|INSERT INTO sales VALUES (6, 'alice', 'south', 5)", '2|UPDATE sales SET amount = amount + 1 WHERE id = 1; DELETE FROM products WHERE id = 3', '(2 rows)']]),
        ('server', "SELECT COUNT(*) AS n FROM sales", [['n', '5', '(1 rows)']]),
        ('alice', "SELECT region, SUM(amount) AS s FROM sales GROUP BY region ORDER BY region", [['region|s', 'north|11', 'south|45', '(2 rows)']]),
        ('alice', "SYNC '$S'; SELECT COUNT(*) AS n FROM taulu_pending; SELECT * FROM taulu_rejected", ['pushed 2 rejected 0', ['n', '0', '(1 rows)'], ['n|reason|sql', '(0 rows)']]),
        ('server', "SELECT id, amount FROM sales ORDER BY id; SELECT id FROM products ORDER BY id", [['id|amount', '1|11', '2|20', '3|30', '4|40', '5|50', '6|5', '(6 rows)'], IDS(1, 2)]),
    ])
    rej = lambda *rows: ['n|reason|sql'] + list(rows) + [f'({len(rows)} rows)']
    sc('the first change stands', [
        ('alice', "SYNC '$S'", ['pushed 0 rejected 0']), ('bob', "SYNC '$S'", ['pushed 0 rejected 0']),
        ('alice', "UPDATE products SET name = 'green tea' WHERE id = 1", ['updated 1']),
        ('bob', "UPDATE products SET name = 'black tea' WHERE id = 1; UPDATE products SET price = 1 WHERE id = 2", ['updated 1', 'updated 1']),
        ('alice', "SYNC '$S'", ['pushed 1 rejected 0']),
        ('bob', "SYNC '$S'; SELECT * FROM taulu_rejected; SELECT name, price FROM products ORDER BY id",
         ['pushed 1 rejected 1', rej("1|conflict|UPDATE products SET name = 'black tea' WHERE id = 1"), ['name|price', 'green tea|3', 'cake|1', 'bun|2', '(3 rows)']]),
        ('bob', "SYNC '$S'; SELECT COUNT(*) AS n FROM taulu_rejected", ['pushed 0 rejected 0', ['n', '0', '(1 rows)']]),
    ])
    sc('a transaction is taken whole or not at all', [
        ('alice', "SYNC '$S'", ['pushed 0 rejected 0']),
        ('server', "UPDATE sales SET amount = 99 WHERE id = 4", ['updated 1']),
        ('alice', "BEGIN; INSERT INTO sales VALUES (7, 'alice', 'north', 1); UPDATE sales SET amount = 0 WHERE id = 4; COMMIT; UPDATE sales SET amount = 12 WHERE id = 1",
         ['ok', 'inserted 1', 'updated 1', 'ok', 'updated 1']),
        ('alice', "SYNC '$S'; SELECT n, reason FROM taulu_rejected; SELECT id, amount FROM sales ORDER BY id",
         ['pushed 1 rejected 1', ['n|reason', '1|conflict', '(1 rows)'], ['id|amount', '1|12', '4|99', '(2 rows)']]),
    ])
    sc('two users insert the same key', [
        ('alice', "SYNC '$S'", ['pushed 0 rejected 0']), ('bob', "SYNC '$S'", ['pushed 0 rejected 0']),
        ('alice', "INSERT INTO sales VALUES (8, 'alice', 'north', 1)", ['inserted 1']),
        ('bob', "INSERT INTO sales VALUES (8, 'bob', 'north', 2); INSERT INTO sales VALUES (2, 'bob', 'x', 1)", ['inserted 1', 'error: constraint']),
        ('alice', "SYNC '$S'", ['pushed 1 rejected 0']),
        ('bob', "SYNC '$S'; SELECT n, reason FROM taulu_rejected; SELECT id FROM sales ORDER BY id", ['pushed 0 rejected 1', ['n|reason', '1|constraint', '(1 rows)'], IDS(2, 5)]),
    ])
    sc('a policy dropped while offline', [
        ('alice', "SYNC '$S'", ['pushed 0 rejected 0']),
        ('alice', "INSERT INTO sales VALUES (9, 'alice', 'north', 1); UPDATE products SET price = 0 WHERE id = 1", ['inserted 1', 'updated 1']),
        ('server', "DROP POLICY own ON sales", ['ok']),
        ('alice', "SYNC '$S'; SELECT n, reason FROM taulu_rejected; SELECT COUNT(*) AS n FROM sales; INSERT INTO sales VALUES (10, 'alice', 'north', 1)",
         ['pushed 1 rejected 1', ['n|reason', '1|permission', '(1 rows)'], ['n', '0', '(1 rows)'], 'error: permission']),
        ('server', "CREATE POLICY own ON sales TO seller USING (seller = CURRENT_USER)", ['ok']),
        ('alice', "SYNC '$S'; SELECT id FROM sales ORDER BY id", ['pushed 0 rejected 0', IDS(1, 4)]),
    ])
    sc('new rows on the server reach the copies that may read them', [
        ('carol', "SYNC '$S'", ['pushed 0 rejected 0']), ('bob', "SYNC '$S'", ['pushed 0 rejected 0']),
        ('bob', "INSERT INTO sales VALUES (11, 'bob', 'north', 7); INSERT INTO sales VALUES (12, 'bob', 'south', 7)", ['inserted 1', 'inserted 1']),
        ('bob', "SYNC '$S'", ['pushed 2 rejected 0']),
        ('carol', "SELECT id FROM sales ORDER BY id; SYNC '$S'; SELECT id FROM sales ORDER BY id", [IDS(1, 3, 5), 'pushed 0 rejected 0', IDS(1, 3, 5, 11)]),
    ])
    keep = lambda d: shutil.copy(d + '/alice.taulu', d + '/old.taulu')
    back = lambda d: (shutil.copy(d + '/server.taulu', d + '/server.before'), shutil.copy(d + '/old.taulu', d + '/alice.taulu'))
    same = lambda d: (None if open(d + '/server.taulu', 'rb').read() == open(d + '/server.before', 'rb').read() else fails.append('each transaction once: the server changed when the old copy synced again'))
    sc('each transaction once', [
        ('alice', "SYNC '$S'", ['pushed 0 rejected 0']), ('bob', "SYNC '$S'", ['pushed 0 rejected 0']),
        ('bob', "UPDATE sales SET amount = 1 WHERE id = 2", ['updated 1']), ('bob', "SYNC '$S'", ['pushed 1 rejected 0']),
        ('server', "UPDATE sales SET amount = 5 WHERE id = 4", ['updated 1']),
        ('alice', "UPDATE sales SET amount = amount + 1 WHERE id = 1; UPDATE sales SET amount = 6 WHERE id = 4; INSERT INTO sales VALUES (13, 'alice', 'north', 1)", ['updated 1', 'updated 1', 'inserted 1']),
        (keep, '', None), ('alice', "SYNC '$S'", ['pushed 2 rejected 1']),
        (back, '', None),
        ('alice', "SELECT COUNT(*) AS n FROM taulu_pending; SYNC '$S'; SELECT n, reason FROM taulu_rejected; SELECT id, amount FROM sales ORDER BY id",
         [['n', '3', '(1 rows)'], 'pushed 2 rejected 1', ['n|reason', '2|conflict', '(1 rows)'], ['id|amount', '1|11', '4|5', '13|1', '(3 rows)']]),
        (same, '', None),
    ])
    sc('offline while the server is away', [
        ('alice', "SYNC '$S'", ['pushed 0 rejected 0']),
        (lambda d: os.rename(d + '/server.taulu', d + '/away.taulu'), '', None),
        ('alice', "INSERT INTO sales VALUES (14, 'alice', 'north', 3); SYNC '$S'; SELECT COUNT(*) AS n FROM taulu_pending; SELECT SUM(amount) AS s FROM sales",
         ['inserted 1', 'error: storage', ['n', '1', '(1 rows)'], ['s', '53', '(1 rows)']]),
        (lambda d: os.rename(d + '/away.taulu', d + '/server.taulu'), '', None),
        ('alice', "SYNC '$S'", ['pushed 1 rejected 0']),
    ])
    sc('what a copy may not do', [
        ('alice', "SYNC '$S'", ['pushed 0 rejected 0']),
        ('alice', "CREATE TABLE x (a INT); DROP TABLE products; CREATE ROLE r; SET USER bob; BEGIN; SYNC '$S'; ROLLBACK",
         ['error: permission'] * 4 + ['ok', 'error: transaction', 'ok']),
        ('alice@bob', "SELECT 1", (['error: permission'], 1)),
        ('admincopy@admin', "SYNC '$S'; CREATE TABLE x (a INT); SELECT COUNT(*) AS n FROM sales", ['pushed 0 rejected 0', 'error: permission', ['n', '5', '(1 rows)']]),
        ('server', "SYNC '$S'", ['error: storage']),
        ('bob', "SYNC '$A'", ['error: storage']),
        ('bob', "SYNC '$S'", ['pushed 0 rejected 0']),
    ])
    sc('a copy with its last snapshot torn', [
        ('alice', "SYNC '$S'", ['pushed 0 rejected 0']),
        ('alice', "INSERT INTO sales VALUES (15, 'alice', 'north', 1)", ['inserted 1']),
        (keep, '', None), ('alice', "SYNC '$S'", ['pushed 1 rejected 0']),
        (lambda d: open(d + '/alice.taulu', 'ab').write(b'R 999 1\nB I1 T5:alice I1\n'), '', None),
        ('alice', "SELECT id FROM sales ORDER BY id; SELECT COUNT(*) AS n FROM taulu_pending", [IDS(1, 4, 15), ['n', '0', '(1 rows)']]),
        (lambda d: open(d + '/alice.taulu', 'r+b').truncate(os.path.getsize(d + '/alice.taulu') - 40), '', None),
        ('alice', "SELECT COUNT(*) AS n FROM taulu_pending; SYNC '$S'; SELECT id FROM sales ORDER BY id", [['n', '1', '(1 rows)'], 'pushed 1 rejected 0', IDS(1, 4, 15)]),
    ])
    return fails

def killed(cmd, seed):
    """SYNC processes killed at a random moment (kill -9), again and again: in the end the server has
    each of the user's transactions exactly once, and the copy says what happened to them."""
    r = random.Random(seed)
    with tempfile.TemporaryDirectory() as d:
        S, A = d + '/server.taulu', d + '/alice.taulu'; kills = 0; total = 0
        got, _ = go(cmd, [S], ';\n'.join(SETUP) + ";\nCREATE TABLE log (who TEXT, n INT);\nCREATE TABLE c (id INT PRIMARY KEY, n INT);\nINSERT INTO c VALUES (1, 0);\n")
        go(cmd, [A, '--user', 'alice'], f"SYNC '{S}';")
        open(d + '/input.sql', 'w').write(f"SYNC '{S}';\n")
        t = time.time(); subprocess.run(cmd + [A], cwd=d, capture_output=True); took = time.time() - t
        for turn in range(12):
            k = r.randint(1, 30)
            # no key on log: a transaction applied twice would show as a row too many
            got, _ = go(cmd, [A], ''.join(f"BEGIN; INSERT INTO log VALUES ('alice', {total + i}); UPDATE c SET n = n + 1; COMMIT;" for i in range(k))); total += k
            open(d + '/input.sql', 'w').write(f"SYNC '{S}';\n")
            for _ in range(r.randint(0, 3)):
                p = subprocess.Popen(cmd + [A], cwd=d, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); time.sleep(r.random() * took * 1.2)
                if p.poll() is None: p.kill(); kills += 1
                p.wait()
        got, _ = go(cmd, [A], f"SYNC '{S}'; SELECT COUNT(*) AS n FROM taulu_rejected; SELECT COUNT(*) AS n FROM log; SELECT n FROM c;")
        one = lambda n: ['n', str(n), '(1 rows)']
        if got[1:] != [one(0), one(total), one(total)]: return f'copy after {kills} kills: want 0, {total}, {total}, got {got}'
        got, _ = go(cmd, [S], "SELECT COUNT(*) AS n FROM log; SELECT COUNT(DISTINCT n) AS n FROM log; SELECT n FROM c;")
        if got != [one(total)] * 3: return f'server after {kills} kills: want {total} three times, got {got}'

def main():
    ap = argparse.ArgumentParser(); ap.add_argument('builds', nargs='*'); ap.add_argument('-n', type=int, default=6)
    ap.add_argument('--steps', type=int, default=40); ap.add_argument('--trace', action='store_true'); a = ap.parse_args()
    builds = a.builds or sorted(b for b in (os.path.basename(os.path.dirname(p)) for p in glob.glob(OUT + '/*/run')) if not b.endswith('-wasm'))
    cmd = {b: open(f'{OUT}/{b}/run').read().split() for b in builds}
    bad = 0
    for b in builds:
        f = fixed(cmd, [b])
        print(f"{'ok  ' if not f else 'FAIL'} {b:16} fixed scenarios, one build"); bad += bool(f)
        for x in f[:3]: print('     ', x)
    if len(builds) > 1:
        f = fixed(cmd, builds); print(f"{'ok  ' if not f else 'FAIL'} {'mixed':16} fixed scenarios, builds in turn"); bad += bool(f)
        for x in f[:3]: print('     ', x)
    for b in builds:
        t = time.time(); errs = [(s, simulate(s, [b], a.steps)) for s in range(a.n)]; errs = [x for x in errs if x[1]]
        print(f"{'ok  ' if not errs else 'FAIL'} {b:16} {a.n - len(errs)}/{a.n} simulations of {a.steps} steps, {time.time() - t:.0f} s"); bad += bool(errs)
        for s, e in errs[:2]: print(f'      seed {s}: {e}')
    for b in builds:
        t = time.time(); errs = [x for x in (killed(cmd[b], s) for s in range(max(1, a.n // 2))) if x]
        print(f"{'ok  ' if not errs else 'FAIL'} {b:16} SYNC killed at random moments, {time.time() - t:.0f} s"); bad += bool(errs)
        for e in errs[:2]: print('     ', e)
    if len(builds) > 1:
        errs = [(s, simulate(100 + s, builds, a.steps)) for s in range(a.n)]; errs = [x for x in errs if x[1]]
        print(f"{'ok  ' if not errs else 'FAIL'} {'mixed':16} {a.n - len(errs)}/{a.n} simulations, six users on {len(builds)} builds"); bad += bool(errs)
        for s, e in errs[:3]: print(f'      seed {100 + s}: {e}')
    sys.exit(1 if bad else 0)

if __name__ == '__main__': main()
