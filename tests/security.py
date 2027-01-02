#!/usr/bin/env python3
"""Tests users, roles and row-level security (docs/rounds/6-security-sync.md) on the builds in out/.

  tests/security.py                 all builds
  tests/security.py rust blood      these builds
  tests/security.py -n 200          200 random databases instead of 20
"""
import argparse, glob, os, random, re, subprocess, sys, tempfile
HERE = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, HERE)
OUT = os.path.join(HERE, '..', 'out')
RESULT = re.compile(r'ok|(inserted|updated|deleted) \d+|error: \w+|pushed \d+ rejected \d+')

def split(lines):
    """One list of lines per statement; a one-line result is a string."""
    res, cur = [], []
    for l in lines:
        if not cur and RESULT.fullmatch(l): res.append(l); continue
        cur.append(l)
        if re.fullmatch(r'\(\d+ rows\)', l): res.append(cur); cur = []
    return res + ([cur] if cur else [])

def go(cmd, args, sql, cwd=None, timeout=120):
    """Runs a script with these arguments; (results, exit code, raw lines)."""
    with tempfile.TemporaryDirectory() as d:
        open(d + '/input.sql', 'w', encoding='utf-8').write(sql)
        r = subprocess.run(cmd + args, cwd=d, capture_output=True, timeout=timeout)
    t = r.stdout.decode('utf-8', 'replace').split('\n'); t = t[:-1] if t[-1] == '' else t
    return split(t), r.returncode, t

SETUP = """CREATE TABLE sales (id INT PRIMARY KEY, seller TEXT NOT NULL, region TEXT, amount INT);
INSERT INTO sales VALUES (1, 'alice', 'north', 10), (2, 'bob', 'south', 20), (3, 'carol', 'north', 30), (4, 'alice', 'south', 40);
CREATE TABLE products (id INT PRIMARY KEY, name TEXT);
INSERT INTO products VALUES (1, 'tea'), (2, 'cake');
CREATE ROLE seller; CREATE ROLE north; CREATE ROLE audit;
CREATE USER alice ROLE seller; CREATE USER bob ROLE seller; CREATE USER carol ROLE seller, north; CREATE USER dave ROLE audit;
CREATE POLICY own ON sales TO seller USING (seller = CURRENT_USER);
CREATE POLICY n ON sales FOR SELECT TO north USING (region = 'north');
CREATE POLICY everything ON sales FOR SELECT TO audit USING (1);
"""
SETUP_OUT = ['ok', 'inserted 4', 'ok', 'inserted 2'] + ['ok'] * 10
N = lambda n: ['n', str(n), '(1 rows)']
IDS = lambda *i: ['id'] + [str(x) for x in i] + [f'({len(i)} rows)']

# name, statements after SETUP (run as admin until a SET USER), expected results of them
CASES = [
  ('a seller sees own rows', "SET USER alice; SELECT id FROM sales ORDER BY id", ['ok', IDS(1, 4)]),
  ('two roles add up', "SET USER carol; SELECT id FROM sales ORDER BY id", ['ok', IDS(1, 3)]),
  ('a select-all policy', "SET USER dave; SELECT id FROM sales ORDER BY id", ['ok', IDS(1, 2, 3, 4)]),
  ('an unknown user sees no rows', "SET USER eve; SELECT COUNT(*) AS n FROM sales", ['ok', N(0)]),
  ('a table without policies is open', "SET USER eve; SELECT COUNT(*) AS n FROM products", ['ok', N(2)]),
  ('admin sees everything', "SELECT COUNT(*) AS n FROM sales", [N(4)]),
  ('aggregates see only visible rows', "SET USER alice; SELECT SUM(amount) AS s FROM sales", ['ok', ['s', '50', '(1 rows)']]),
  ('subquery is filtered', "SET USER alice; SELECT name FROM products WHERE id IN (SELECT id FROM sales) ORDER BY name", ['ok', ['name', 'tea', '(1 rows)']]),
  ('key lookup is filtered', "SET USER bob; SELECT seller FROM sales WHERE id = 1", ['ok', ['seller', '(0 rows)']]),
  ('join is filtered', "SET USER alice; SELECT s.id, p.name FROM sales s JOIN products p ON p.id = s.id ORDER BY s.id", ['ok', ['id|name', '1|tea', '(1 rows)']]),
  ('left join keeps filtered rows out', "SET USER bob; SELECT p.id, s.seller FROM products p LEFT JOIN sales s ON s.id = p.id ORDER BY p.id", ['ok', ['id|seller', '1|NULL', '2|bob', '(2 rows)']]),
  ('a view runs as its user', "CREATE VIEW big AS SELECT id FROM sales WHERE amount > 15; SET USER alice; SELECT * FROM big", ['ok', 'ok', IDS(4)]),
  ('with and window see filtered rows', "SET USER alice; WITH s AS (SELECT id, amount FROM sales) SELECT id, SUM(amount) OVER (ORDER BY id) AS t FROM s ORDER BY id", ['ok', ['id|t', '1|10', '4|50', '(2 rows)']]),
  ('update changes only own rows', "SET USER alice; UPDATE sales SET amount = amount + 1; SELECT id, amount FROM sales ORDER BY id", ['ok', 'updated 2', ['id|amount', '1|11', '4|41', '(2 rows)']]),
  ('update skips rows read through a select policy', "SET USER carol; UPDATE sales SET amount = 0 WHERE region = 'north'; DELETE FROM sales WHERE id = 1; SELECT id, amount FROM sales ORDER BY id", ['ok', 'updated 1', 'deleted 0', ['id|amount', '1|10', '3|0', '(2 rows)']]),
  ('read-only role changes nothing', "SET USER dave; DELETE FROM sales; UPDATE sales SET amount = 1", ['ok', 'deleted 0', 'updated 0']),
  ('delete own', "SET USER alice; DELETE FROM sales; SET USER dave", ['ok', 'deleted 2', 'error: permission']),
  ('delete own, seen by admin', "SET USER bob; DELETE FROM sales WHERE amount > 0", ['ok', 'deleted 1']),
  ('insert for another user fails', "SET USER alice; INSERT INTO sales VALUES (5, 'bob', 'north', 1); SELECT COUNT(*) AS n FROM sales", ['ok', 'error: permission', N(2)]),
  ('insert own', "SET USER alice; INSERT INTO sales VALUES (5, 'alice', 'north', 1); SELECT id FROM sales ORDER BY id", ['ok', 'inserted 1', IDS(1, 4, 5)]),
  ('one bad row fails the statement', "SET USER alice; INSERT INTO sales VALUES (5, 'alice', 'x', 1), (6, 'bob', 'x', 1); SELECT COUNT(*) AS n FROM sales", ['ok', 'error: permission', N(2)]),
  ('insert select checks each row', "SET USER alice; INSERT INTO sales SELECT id + 10, 'bob', region, amount FROM sales", ['ok', 'error: permission']),
  ('update that gives a row away fails', "SET USER alice; UPDATE sales SET seller = 'bob' WHERE id = 1; SELECT id FROM sales ORDER BY id", ['ok', 'error: permission', IDS(1, 4)]),
  ('constraint sees hidden rows', "SET USER alice; INSERT INTO sales VALUES (2, 'alice', 'x', 1)", ['ok', 'error: constraint']),
  ('policy before constraint', "SET USER alice; INSERT INTO sales VALUES (2, 'bob', 'x', 1)", ['ok', 'error: permission']),
  ('read-only role cannot insert', "SET USER dave; INSERT INTO sales VALUES (9, 'dave', 'x', 1)", ['ok', 'error: permission']),
  ('anyone changes a table without policies', "SET USER eve; INSERT INTO products VALUES (3, 'pie'); UPDATE products SET name = 'x' WHERE id = 1; SELECT name FROM products ORDER BY id", ['ok', 'inserted 1', 'updated 1', ['name', 'x', 'cake', 'pie', '(3 rows)']]),
  ('insert select reads as the user', "SET USER alice; INSERT INTO products SELECT id + 10, seller FROM sales; SELECT COUNT(*) AS n FROM products", ['ok', 'inserted 2', N(4)]),
  ('update subquery reads as the user', "SET USER alice; UPDATE products SET name = 'x' WHERE id IN (SELECT id FROM sales)", ['ok', 'updated 1']),
  ('only admin creates and drops', "SET USER alice; CREATE TABLE x (a INT); DROP TABLE products; CREATE ROLE r; CREATE USER u; CREATE POLICY p ON products TO seller USING (1); DROP POLICY own ON sales; CREATE VIEW v AS SELECT 1; SET USER admin; SELECT COUNT(*) AS n FROM products",
   ['ok'] + ['error: permission'] * 8 + [N(2)]),
  ('permission comes before other errors', "SET USER bob; CREATE TABLE sales (a INT); DROP TABLE nope; DROP POLICY nope ON nope", ['ok'] + ['error: permission'] * 3),
  ('current user', "SELECT CURRENT_USER AS u; SET USER Bob; SELECT CURRENT_USER AS u, LENGTH(CURRENT_USER) AS l", [['u', 'admin', '(1 rows)'], 'ok', ['u|l', 'bob|3', '(1 rows)']]),
  ('current user is text', "SELECT CURRENT_USER + 1; SELECT CURRENT_USER || '!' AS u", ['error: type', ['u', 'admin!', '(1 rows)']]),
  ('names ignore case', "SET USER ALICE; SELECT COUNT(*) AS n FROM sales", ['ok', N(2)]),
  ('name errors', "CREATE ROLE seller; CREATE ROLE Seller; CREATE USER admin; CREATE USER alice; CREATE USER x ROLE nope; CREATE POLICY own ON sales TO seller USING (1); CREATE POLICY p ON nope TO seller USING (1); CREATE POLICY p ON sales TO nope USING (1); DROP POLICY nope ON sales; DROP POLICY own ON products",
   ['error: table'] * 10),
  ('roles have their own names, admin is taken', "CREATE ROLE sales; CREATE ROLE alice; CREATE USER seller; CREATE ROLE admin; CREATE ROLE Sales", ['ok', 'ok', 'ok', 'error: table', 'error: table']),
  ('a policy is not on a view', "CREATE VIEW v AS SELECT id FROM sales; CREATE POLICY p ON v TO seller USING (1)", ['ok', 'error: table']),
  ('condition errors', "CREATE POLICY p ON sales TO seller USING (nope = 1); CREATE POLICY p ON sales TO seller USING (seller); CREATE POLICY p ON sales TO seller USING (COUNT(*) > 0); CREATE POLICY p ON sales TO seller USING (id IN (SELECT id FROM products)); CREATE POLICY p ON sales TO seller USING (ROW_NUMBER() OVER () = 1); CREATE POLICY p ON sales TO seller USING (products.id = 1)",
   ['error: column', 'error: type', 'error: aggregate', 'error: syntax', 'error: aggregate', 'error: table']),
  ('qualified columns and functions in a condition', "CREATE POLICY up ON sales TO north USING (UPPER(sales.region) = 'SOUTH' AND amount > 30); SET USER carol; SELECT id FROM sales ORDER BY id; UPDATE sales SET amount = 1 WHERE id = 4; UPDATE sales SET amount = 99 WHERE id = 4; SELECT id, amount FROM sales ORDER BY id",
   ['ok', 'ok', IDS(1, 3, 4), 'error: permission', 'updated 1', ['id|amount', '1|10', '3|30', '4|99', '(3 rows)']]),
  ('same policy name on two tables', "CREATE POLICY own ON products TO seller USING (id = 1); SET USER bob; SELECT name FROM products", ['ok', 'ok', ['name', 'tea', '(1 rows)']]),
  ('set user in a transaction', "BEGIN; SET USER alice; ROLLBACK", ['ok', 'error: transaction', 'ok']),
  ('drop policy takes effect', "DROP POLICY own ON sales; SET USER alice; SELECT COUNT(*) AS n FROM sales", ['ok', 'ok', N(0)]),
  ('drop table drops its policies', "DROP TABLE sales; CREATE TABLE sales (id INT); INSERT INTO sales VALUES (1); SET USER alice; SELECT COUNT(*) AS n FROM sales", ['ok', 'ok', 'inserted 1', 'ok', N(1)]),
  ('rollback undoes a policy', "BEGIN; DROP POLICY own ON sales; CREATE POLICY own ON sales TO seller USING (0); ROLLBACK; SET USER alice; SELECT COUNT(*) AS n FROM sales", ['ok', 'ok', 'ok', 'ok', 'ok', N(2)]),
  ('rollback undoes a user and a role', "BEGIN; CREATE ROLE r; CREATE USER u ROLE r; ROLLBACK; CREATE ROLE r; CREATE USER u ROLE r", ['ok', 'ok', 'ok', 'ok', 'ok', 'ok']),
  ('a user with no roles', "CREATE USER zed; SET USER zed; SELECT COUNT(*) AS n FROM sales", ['ok', 'ok', N(0)]),
  ('the system tables are empty and read-only', "SELECT * FROM taulu_pending; SELECT * FROM taulu_rejected; INSERT INTO taulu_pending VALUES (1, 'x'); DELETE FROM taulu_rejected; CREATE TABLE taulu_rejected (a INT); DROP TABLE taulu_pending",
   [['n|sql', '(0 rows)'], ['n|reason|sql', '(0 rows)'], 'error: table', 'error: table', 'error: table', 'error: table']),
  ('sync needs a database file', "SYNC 'nowhere.taulu'", ['error: storage']),
]

T = "CREATE TABLE t (a INT PRIMARY KEY, o TEXT); CREATE ROLE r; CREATE USER u ROLE r; CREATE POLICY p ON t TO r USING (o = CURRENT_USER); INSERT INTO t VALUES (1, 'u'), (2, 'v')"
# name, [(arguments, script, expected)] run one after another on one file; $ is the file
FILES = [
  ('policies survive in the file', [(['$'], T, ['ok'] * 4 + ['inserted 2']),
                                    (['$', '--user', 'u'], "SELECT a FROM t; SELECT CURRENT_USER AS w", [['a', '1', '(1 rows)'], ['w', 'u', '(1 rows)']]),
                                    (['--user', 'v', '$'], "SELECT a FROM t; INSERT INTO t VALUES (3, 'u'); INSERT INTO t VALUES (3, 'v')", [['a', '(0 rows)'], 'error: permission', 'error: permission']),
                                    (['$'], "DROP POLICY p ON t", ['ok']),
                                    (['$', '--user', 'v'], "SELECT a FROM t ORDER BY a; INSERT INTO t VALUES (3, 'u')", [['a', '1', '2', '(2 rows)'], 'inserted 1'])]),
  ('user without a file', [(['--user', 'u'], T + "; SELECT CURRENT_USER AS w", ['error: permission'] * 4 + ['error: table', ['w', 'u', '(1 rows)']])]),
]

def fuzz(seed):
    """A random database with random policies, and random queries and deletes of a user who sees part of
    it. The generator's SQLite holds only the rows the policies let through, so it knows the answers.
    Returns (admin's script, its results, the user's statements, admin's view of the tables after)."""
    import gen
    r = random.Random(seed); g = gen.G(seed)
    for _ in range(3): g.create()
    for _ in range(4):
        try: g.insert(r.randint(4, 8))
        except gen.sqlite3.OperationalError: g.tags = set(); g.ctes = []
    for _ in range(2):
        try: g.step(r.choice(['view', 'index']))
        except gen.sqlite3.OperationalError: g.tags = set(); g.ctes = []
    first = [(o['sql'], o['exp']) for o in g.out]; g.out = []; hidden = {}; frozen = set()
    first += [(f'CREATE ROLE {x}', ['ok']) for x in ('r1', 'r2', 'other')] + [('CREATE USER u ROLE r1, r2', ['ok'])]
    for t, x in g.tabs.items():
        if r.random() < .2: continue
        conds = []; write = []
        for k in range(r.randint(1, 3)):
            c = r.choice(x['cols']); n = c['n'] if r.random() < .6 else t + '.' + c['n']
            if c['t'] == 'INT': e = r.choice([f'{n} > {r.randint(0, 9)}', f'{n} % 2 = 0', f'{n} IS NULL', f'ABS({n}) < 6 OR NULL', f'NOT {n} BETWEEN 2 AND 7', f'{n}', f'{n} IN (1, 3, 5, NULL)'])
            else: e = r.choice([f"{n} LIKE 'a%'", f"LENGTH({n}) < 3", f'{n} > CURRENT_USER', f'COALESCE({n}, CURRENT_USER) = CURRENT_USER', f"CASE WHEN {n} = 'b' THEN 0 ELSE 1 END", f'{n} IS NOT NULL'])
            role = r.choice(['r1', 'r1', 'R2', 'other', 'other, r2']); kind = r.choice(['', ' FOR ALL', ' FOR SELECT'])
            first.append((f'CREATE POLICY p{k} ON {t}{kind} TO {role} USING ({e})', ['ok']))
            if role != 'other':
                conds.append(e)
                if kind != ' FOR SELECT': write.append(e)
        q = lambda l: ' OR '.join(f'(({e}) IS TRUE)' for e in l).replace('CURRENT_USER', "'u'") or '0'
        hidden[t] = g.q(f'SELECT * FROM {t} WHERE NOT ({q(conds)})')
        g.db.execute(f'DELETE FROM {t} WHERE NOT ({q(conds)})')
        if g.q(f'SELECT * FROM {t} WHERE NOT ({q(write)})'): frozen.add(t)
    tries = 0
    while len(g.out) < 25 and tries < 400:  # sel gives up after 50 queries that cannot be used (big numbers)
        tries += 1
        try:
            if r.random() < .8: g.sel()
            else:
                n = len(g.out); keep = {t: g.rows(t) for t in g.tabs}; g.delete()
                # a row that may be read but not deleted is not in the model: leave such tables alone
                if len(g.out) > n and any(re.match(rf'DELETE\s+FROM\s+{t}\b', g.out[-1]['sql'], re.I) for t in frozen):
                    for t, v in keep.items(): g.put(t, v)
                    del g.out[n:]
        except gen.sqlite3.OperationalError: g.tags = set(); g.ctes = []
    after = {t: g.rows(t) + hidden.get(t, []) for t in g.tabs}
    return first, g.out, after

def run_fuzz(cmd, seed):
    import run as R
    first, mine, after = fuzz(seed)
    with tempfile.TemporaryDirectory() as d:
        db = d + '/t.taulu'
        steps = [([db], first, True), ([db, '--user', 'u'], [(o['sql'], o['exp']) for o in mine], False),
                 ([db], [(f'SELECT * FROM {t}', ['|'.join(['NULL' if v is None else str(v) for v in w]) for w in rows]) for t, rows in after.items()], None)]
        for k, (args, st, _) in enumerate(steps):
            _, code, raw = go(cmd, args, ''.join(x + ';\n' for x, _ in st)); got = R.split(raw)
            for i, (sql, want) in enumerate(st):
                x = got[i] if i < len(got) else ['nothing']
                good = sorted(x[1:-1]) == sorted(want) if k == 2 else R.same(x, want, mine[i]['ordered'] if k == 1 else True)
                if not good: return f'random {seed}, {["admin", "user", "admin after"][k]}: {sql[:300]}\n       want {want}\n       got  {x} (exit {code})'

def main():
    ap = argparse.ArgumentParser(); ap.add_argument('builds', nargs='*'); ap.add_argument('-n', type=int, default=20); a = ap.parse_args()
    builds = a.builds or sorted(b for b in (os.path.basename(os.path.dirname(p)) for p in glob.glob(OUT + '/*/run')) if not b.endswith('-wasm'))  # those have no files and no arguments
    bad = 0
    for b in builds:
        cmd = open(f'{OUT}/{b}/run').read().split(); fails = []
        for name, sql, want in CASES:
            got, code, _ = go(cmd, [], SETUP + sql + ';\n')
            if got[:len(SETUP_OUT)] != SETUP_OUT: fails.append(f'{name}: setup gave {got[:len(SETUP_OUT)]}'); continue
            got = got[len(SETUP_OUT):]
            if got != want: fails.append(f'{name}:\n       want {want}\n       got  {got} (exit {code})')
        for name, steps in FILES:
            with tempfile.TemporaryDirectory() as d:
                for i, (args, sql, want) in enumerate(steps):
                    got, code, _ = go(cmd, [d + '/t.taulu' if x == '$' else x for x in args], sql + ';\n')
                    if got != want: fails.append(f'{name}, step {i}:\n       want {want}\n       got  {got} (exit {code})'); break
        for k in range(a.n):
            e = run_fuzz(cmd, k)
            if e: fails.append(e)
        n = len(CASES) + len(FILES) + a.n
        print(f"{'ok  ' if not fails else 'FAIL'} {b:16} {n - len(fails)}/{n} cases")
        for f in fails[:6]: print('     ', f)
        bad += bool(fails)
    sys.exit(1 if bad else 0)

if __name__ == '__main__': main()
