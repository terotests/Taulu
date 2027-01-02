#!/usr/bin/env python3
"""Tests 64-bit integers, overflow and the nesting limit (docs/rounds/7-integers.md) on the builds in out/.

  tests/ints.py                 all builds
  tests/ints.py rust blood      these builds
  tests/ints.py -n 200          200 random scripts instead of 20

Python computes the expected values of the random arithmetic (its integers have no bounds,
so an overflow is a result outside the range); SQLite checks the table queries."""
import argparse, glob, os, random, re, sqlite3, subprocess, sys, tempfile
HERE = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, HERE)
OUT = os.path.join(HERE, '..', 'out')
RESULT = re.compile(r'ok|(inserted|updated|deleted) \d+|error: \w+')
MIN, MAX = -2**63, 2**63 - 1
OV = 'error: overflow'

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

SETUP = """CREATE TABLE n (id INT PRIMARY KEY, v INT, t TEXT);
INSERT INTO n VALUES (1, 9223372036854775807, 'max'), (2, -9223372036854775808, 'min'), (3, 9007199254740993, 'p53'), (4, 2147483648, 'p31'), (5, -4294967296, 'm32'), (6, NULL, 'null'), (7, 3, 'three');
CREATE INDEX nv ON n (v);
"""
SETUP_OUT = ['ok', 'inserted 7', 'ok']

CASES = [  # name, sql, expected results
    ('literals', "SELECT 2147483648 AS a, 9007199254740993 AS b, 9223372036854775807 AS c, -9223372036854775808 AS d, 007 AS e",
     [q('a|b|c|d|e', '2147483648|9007199254740993|9223372036854775807|-9223372036854775808|7')]),
    ('literal too big', "SELECT 9223372036854775808; SELECT 1 FROM n WHERE v = 99999999999999999999; SELECT - 9223372036854775809; SELECT 123456789012345678901234567890 FROM nosuch",
     [OV, OV, OV, OV]),
    ('overflow before later syntax error, syntax before later overflow', "SELECT 9223372036854775808 FROM; SELECT 1 FROM WHERE 9223372036854775808", [OV, 'error: syntax']),
    ('min through parentheses is too big', "SELECT -(9223372036854775808)", [OV]),
    ('32-bit edge', "SELECT 2147483647 + 1 AS a, -2147483648 - 1 AS b, 65536 * 65536 AS c, 4294967296 / 2 AS d",
     [q('a|b|c|d', '2147483648|-2147483649|4294967296|2147483648')]),
    ('53-bit edge', "SELECT 9007199254740992 + 1 AS a, 9007199254740993 * 3 AS b, 9007199254740993 - 9007199254740992 AS c, 9007199254740993 % 10 AS d, 9007199254740993 / 7 AS e",
     [q('a|b|c|d|e', '9007199254740993|27021597764222979|1|3|1286742750677284')]),
    ('64-bit edge', "SELECT 9223372036854775807 - 1 AS a, -9223372036854775807 - 1 AS b, -9223372036854775808 % -1 AS c, 4611686018427387904 * -2 AS d, 3037000499 * 3037000499 AS e",
     [q('a|b|c|d|e', '9223372036854775806|-9223372036854775808|0|-9223372036854775808|9223372030926249001')]),
    ('overflow in each operator', "SELECT 9223372036854775807 + 1; SELECT -9223372036854775808 - 1; SELECT 4611686018427387904 * 2; SELECT -9223372036854775808 / -1; SELECT -(-9223372036854775808); SELECT ABS(-9223372036854775808); SELECT -9223372036854775807 - 2; SELECT 3037000500 * 3037000500; SELECT -4611686018427387905 * 2",
     [OV] * 9),
    ('compare and sort', "SELECT id FROM n WHERE v > 2147483647 ORDER BY v; SELECT id FROM n ORDER BY v DESC; SELECT id FROM n WHERE v = 9007199254740993; SELECT id FROM n WHERE v = 9007199254740992",
     [q('id', 4, 3, 1), q('id', 1, 3, 4, 7, 5, 2, 6), q('id', 3), q('id')]),
    ('text form', "SELECT v || '' AS s, t FROM n WHERE id <= 5 ORDER BY id",
     [q('s|t', '9223372036854775807|max', '-9223372036854775808|min', '9007199254740993|p53', '2147483648|p31', '-4294967296|m32')]),
    ('group and distinct', "INSERT INTO n VALUES (8, 9007199254740993, 'again'), (9, 9007199254740992, 'other'); SELECT v, COUNT(*) AS k FROM n WHERE v > 9000000000000000 AND v < 9100000000000000 GROUP BY v ORDER BY v; SELECT COUNT(DISTINCT v) AS k FROM n",
     ['inserted 2', q('v|k', '9007199254740992|1', '9007199254740993|2'), q('k', 7)]),
    ('join and in', "SELECT a.id, b.id FROM n a JOIN n b ON a.v = b.v AND a.id <> b.id ORDER BY 1; SELECT id FROM n WHERE v IN (9007199254740993, -9223372036854775808, 5) ORDER BY id",
     [q('id|id'), q('id', 2, 3)]),
    ('sum and avg', "SELECT SUM(v) AS s, AVG(v) AS a FROM n WHERE id IN (3, 4, 5); SELECT SUM(v) FROM n WHERE id IN (1, 4); SELECT AVG(v) FROM n WHERE id IN (2, 5); SELECT SUM(v) AS s FROM n WHERE id IN (1, 2)",
     [q('s|a', '9007197107257345|3002399035752448'), OV, OV, q('s', -1)]),
    ('window sum', "SELECT id, SUM(v) OVER (ORDER BY id ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS s FROM n WHERE id IN (3, 4, 5) ORDER BY id; SELECT id, SUM(v) OVER (ORDER BY id) FROM n WHERE id IN (1, 4)",
     [q('id|s', '3|9007199254740993', '4|9007201402224641', '5|-2147483648'), OV]),
    ('huge positions', "SELECT SUBSTR('abc', 2, 9223372036854775807) AS a, SUBSTR('abc', 9223372036854775807, 1) AS b; SELECT id FROM n ORDER BY id LIMIT 9223372036854775807 OFFSET 5; SELECT id FROM n ORDER BY id LIMIT 2 OFFSET 9223372036854775807; SELECT id, COUNT(*) OVER (ORDER BY id ROWS BETWEEN 9223372036854775807 PRECEDING AND 9223372036854775807 FOLLOWING) AS k FROM n WHERE id < 3 ORDER BY id",
     [q('a|b', 'bc|'), q('id', 6, 7), q('id'), q('id|k', '1|2', '2|2')]),
    ('dml overflow changes nothing', "UPDATE n SET v = v + 1 WHERE id IN (3, 1); SELECT v FROM n WHERE id = 3; INSERT INTO n VALUES (20, 1, 'a'), (21, 9223372036854775807 * 2, 'b'); SELECT COUNT(*) AS k FROM n; DELETE FROM n WHERE v * 2 > 0; SELECT COUNT(*) AS k FROM n",
     [OV, q('v', 9007199254740993), OV, q('k', 7), OV, q('k', 7)]),
    ('overflow in transaction keeps it open', "BEGIN; UPDATE n SET v = 1 WHERE id = 7; UPDATE n SET v = v * 4 WHERE id = 1; COMMIT; SELECT v FROM n WHERE id = 7",
     ['ok', 'updated 1', OV, 'ok', q('v', 1)]),
    ('case and coalesce are lazy', "SELECT CASE WHEN id = 1 THEN 0 ELSE v * 2 END AS a FROM n WHERE id IN (1, 4) ORDER BY id; SELECT COALESCE(v, v * 2) AS a FROM n WHERE id = 1; SELECT CASE WHEN id = 1 THEN v * 2 ELSE 0 END FROM n WHERE id IN (1, 4)",
     [q('a', 0, 4294967296), q('a', '9223372036854775807'), OV]),
    ('overflow only in rows asked about', "SELECT v * 2 AS d FROM n WHERE id = 4; SELECT v * 2 FROM n",
     [q('d', 4294967296), OV]),
    ('default and unary minus', "CREATE TABLE d (a INT DEFAULT -9223372036854775808, b INT DEFAULT 9223372036854775807); INSERT INTO d VALUES (-5, 5); SELECT a, b, -a AS c FROM d ORDER BY a",
     ['ok', 'inserted 1', q('a|b|c', '-5|5|5')]),
    ('default used', "CREATE TABLE d (k INT, a INT DEFAULT -9223372036854775808); INSERT INTO d (k) VALUES (1); SELECT a FROM d; SELECT a - 1 FROM d",
     ['ok', 'inserted 1', q('a', '-9223372036854775808'), OV]),
]

def deep(n, pre, mid, post): return pre * n + mid + post * n

DEPTH = [  # name, sql, expected result: a value, 'syntax'
    ('parentheses 390', 'SELECT ' + deep(390, '(', '7', ')') + ' AS v', q('v', 7)),
    ('parentheses 600', 'SELECT ' + deep(600, '(', '7', ')'), 'error: syntax'),
    ('parentheses 20000', 'SELECT ' + deep(20000, '(', '7', ')'), 'error: syntax'),
    ('chain 390', 'SELECT 1' + ' + 1' * 389 + ' AS v', q('v', 390)),
    ('chain 600', 'SELECT 1' + ' + 1' * 599, 'error: syntax'),
    ('chain 20000', 'SELECT 1' + ' * 1' * 19999, 'error: syntax'),
    ('not 390', 'SELECT ' + 'NOT ' * 390 + '0 AS v', q('v', 0)),
    ('not 20000', 'SELECT ' + 'NOT ' * 20000 + '0', 'error: syntax'),
    ('minus 390', 'SELECT ' + '- ' * 390 + '5 AS v', q('v', 5)),
    ('minus 20000', 'SELECT ' + '- ' * 20000 + '5', 'error: syntax'),
    ('and 390', 'SELECT COUNT(*) AS k FROM n WHERE ' + ' AND '.join(['id > 0'] * 390), q('k', 7)),
    ('and 20000', 'SELECT COUNT(*) FROM n WHERE ' + ' AND '.join(['id > 0'] * 20000), 'error: syntax'),
    ('subqueries 120', 'SELECT ' + deep(120, '(SELECT ', '3', ')') + ' AS v', q('v', 3)),
    ('subqueries 5000', 'SELECT ' + deep(5000, '(SELECT ', '3', ')'), 'error: syntax'),
    ('union 390', 'SELECT COUNT(*) AS k FROM (' + ' UNION ALL '.join(['SELECT 1 AS x'] * 390) + ') s', q('k', 390)),
    ('union 20000', 'SELECT COUNT(*) FROM (' + ' UNION ALL '.join(['SELECT 1 AS x'] * 20000) + ') s', 'error: syntax'),
    ('function 390', 'SELECT ' + deep(390, 'ABS(', '-4', ')') + ' AS v', q('v', 4)),
    ('function 20000', 'SELECT ' + deep(20000, 'ABS(', '-4', ')'), 'error: syntax'),
    ('case 20000', 'SELECT ' + 'CASE WHEN 1 THEN ' * 20000 + '1' + ' END' * 20000, 'error: syntax'),
    ('in update 20000', 'UPDATE n SET v = ' + deep(20000, '(', '1', ')'), 'error: syntax'),
]

FILES = [  # the database file keeps every value exactly
    ('file', [
        ("CREATE TABLE f (a INT); INSERT INTO f VALUES (9223372036854775807), (-9223372036854775808), (9007199254740993), (-2147483649)", ['ok', 'inserted 4']),
        ("UPDATE f SET a = a - 1 WHERE a > 0", ['updated 2']),
        ("SELECT a FROM f ORDER BY a", [q('a', '-9223372036854775808', '-2147483649', '9007199254740992', '9223372036854775806')]),
    ]),
]

# ---- random arithmetic, evaluated in Python
BIG = [0, 1, 2, 3, 7, 10, 2147483647, 2147483648, 4294967296, 3037000499, 3037000500, 9007199254740993,
       4611686018427387904, 9223372036854775807, 2**62 + 12345, 123456789012345678]

def expr(r, d):
    """(sql, value); value None means NULL, 'ov' overflow, 'amb' a NULL beside an overflow
    (whether the other operand is evaluated then is open)"""
    if d <= 0 or r.random() < .2:
        v = r.choice(BIG)
        if r.random() < .3 and v: return f'-{v}', -v
        return str(v), v
    k = r.choice(['+', '-', '*', '*', '/', '%', 'neg', 'abs'])
    a, x = expr(r, d - 1)
    if k in ('neg', 'abs'):
        t = f'-({a})' if k == 'neg' else f'ABS({a})'
        if x in (None, 'ov', 'amb'): return t, x
        return t, ov(-x if k == 'neg' else abs(x))
    b, y = expr(r, d - 1); t = f'({a}) {k} ({b})'
    if 'amb' in (x, y) or ('ov' in (x, y) and None in (x, y)): return t, 'amb'
    if 'ov' in (x, y): return t, 'ov'
    if None in (x, y): return t, None
    if k == '+': v = x + y
    elif k == '-': v = x - y
    elif k == '*': v = x * y
    elif y == 0: return t, None
    elif k == '/': v = abs(x) // abs(y) * (1 if (x < 0) == (y < 0) else -1)
    else: v = abs(x) % abs(y) * (1 if x >= 0 else -1)
    return t, ov(v)

def ov(v): return 'ov' if not MIN <= v <= MAX else v

def fuzz(seed):
    """A script of arithmetic, comparisons and stored values, with its expected results."""
    r = random.Random(seed); sql, want = [], []
    db = sqlite3.connect(':memory:')
    sql.append('CREATE TABLE w (id INT PRIMARY KEY, v INT)'); want.append('ok'); db.execute('CREATE TABLE w (id INT PRIMARY KEY, v INT)')
    vals = {}
    for i in range(1, 9):
        v = r.choice(BIG) * r.choice([1, -1])
        vals[i] = v; sql.append(f'INSERT INTO w VALUES ({i}, {v})'); want.append('inserted 1'); db.execute(f'INSERT INTO w VALUES ({i}, {v})')
    n = 0
    while n < 25:
        e, v = expr(r, r.randint(1, 4))
        if v in (None, 'amb'): continue
        n += 1
        sql.append(f'SELECT {e} AS v'); want.append(OV if v == 'ov' else q('v', v))
    for _ in range(10):  # table queries, checked by SQLite
        c = r.choice(['=', '<', '>', '<=', '>=', '<>']); k = r.choice(BIG) * r.choice([1, -1])
        s = r.choice([f'SELECT id FROM w WHERE v {c} {k} ORDER BY id', f'SELECT id, v FROM w ORDER BY v, id',
                      f'SELECT v, COUNT(*) FROM w GROUP BY v ORDER BY v', f'SELECT MIN(v), MAX(v) FROM w',
                      f'SELECT id FROM w WHERE v IN ({k}, {r.choice(BIG)}) ORDER BY id'])
        rows = db.execute(s).fetchall()
        head = {'SELECT id F': 'id', 'SELECT id, ': 'id|v', 'SELECT v, C': 'v|?', 'SELECT MIN(': '?|?'}[s[:11]]
        sql.append(s); want.append([head] + ['|'.join('NULL' if x is None else str(x) for x in row) for row in rows] + [f'({len(rows)} rows)'])
    for _ in range(4):  # updates that may overflow; stored values checked after
        i = r.randint(1, 8); m = r.choice([2, 3, -1, 1000003])
        nv = vals[i] * m
        sql.append(f'UPDATE w SET v = v * {m} WHERE id = {i}')
        if MIN <= nv <= MAX: vals[i] = nv; want.append('updated 1'); db.execute(f'UPDATE w SET v = {nv} WHERE id = {i}')
        else: want.append(OV)
    sql.append('SELECT id, v FROM w ORDER BY id'); want.append(q('id|v', *[f'{i}|{vals[i]}' for i in sorted(vals)]))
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
        for name, sql, want in DEPTH:
            got, code = go(cmd, [], SETUP + sql + ';\nSELECT 1 AS alive;\n')
            exp = SETUP_OUT + [want, q('alive', 1)]
            if got != exp or code != 0: fails.append(f'{name}:\n       want {exp[3:]}\n       got  {str(got[3:])[:300]} (exit {code})')
        if files:
            for name, steps in FILES:
                with tempfile.TemporaryDirectory() as d:
                    for i, (sql, want) in enumerate(steps):
                        got, code = go(cmd, [d + '/t.taulu'], sql + ';\n')
                        if got != want: fails.append(f'{name}, step {i}:\n       want {want}\n       got  {got} (exit {code})'); break
        for k in range(a.n):
            sql, want = fuzz(k); got, code = go(cmd, [], sql)
            for i, w in enumerate(want):
                g = got[i] if i < len(got) else 'nothing'
                if g != w:
                    fails.append(f'random {k}: {sql.split(";")[i].strip()[:300]}\n       want {w}\n       got  {g} (exit {code})'); break
        n = len(CASES) + len(DEPTH) + (len(FILES) if files else 0) + a.n
        print(f"{'ok  ' if not fails else 'FAIL'} {b:16} {n - len(fails)}/{n} cases")
        for f in fails[:6]: print('     ', f)
        bad += bool(fails)
    sys.exit(1 if bad else 0)

if __name__ == '__main__': main()
