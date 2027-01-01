#!/usr/bin/env python3
"""Times the builds in out/ against the sqlite3 command line on the same scripts.

  bench/speed.py                    every build
  bench/speed.py rust ranger-js     only these
  bench/speed.py --md               the table as Markdown
  bench/speed.py -w index           only the workloads whose name has 'index'

Each program runs a whole script from a file: it parses, runs and prints, in memory. The
time of a query is that of a script that loads the tables and repeats it, minus a script that
only loads them, divided by the repeats: the best of several runs. The outputs must be the same as SQLite's.
"""
import argparse, glob, json, os, random, subprocess, tempfile, time
HERE = os.path.dirname(os.path.abspath(__file__)); OUT = HERE + '/../out'
CUST, ORD = 20000, 50000
r = random.Random(1)
def inserts(t, rows, n=500): return [f"INSERT INTO {t} VALUES " + ', '.join(rows[i:i + n]) + ';' for i in range(0, len(rows), n)]
CITIES = ['Oulu', 'Turku', 'Tampere', 'Espoo', 'Lahti', 'Kuopio', 'Pori', 'Vaasa']
SCHEMA = ["CREATE TABLE cust (id INT PRIMARY KEY, name TEXT NOT NULL, city TEXT, age INT);",
          "CREATE TABLE ord (id INT PRIMARY KEY, cust INT, item TEXT, qty INT, price INT);"]
crow = [f"({i}, 'name{r.randrange(10**6)}', '{r.choice(CITIES)}', {r.choice(['NULL', r.randrange(18, 90)])})" for i in range(1, CUST + 1)]
orow = [f"({i}, {r.randrange(1, CUST * 11 // 10)}, 'item{r.randrange(500)}', {r.randrange(1, 10)}, {r.randrange(1, 1000)})" for i in range(1, ORD + 1)]
LOAD = SCHEMA + inserts('cust', crow) + inserts('ord', orow)
W = [  # name, statements
    ('filter and sum', ["SELECT COUNT(*) AS n, SUM(qty * price) AS s FROM ord WHERE qty > 3 AND price % 7 <> 0;"] * 40),
    ('LIKE scan', ["SELECT COUNT(*) AS n FROM cust WHERE name LIKE '%99%';"] * 50),
    ('group by, 20,000 groups', ["SELECT COUNT(*) AS n, MAX(s) AS m FROM (SELECT cust, SUM(price) AS s FROM ord GROUP BY cust) x;"] * 10),
    ('join on a key', ["SELECT c.city, COUNT(*) AS n, SUM(o.price) AS s FROM ord o JOIN cust c ON c.id = o.cust GROUP BY c.city ORDER BY c.city;"] * 10),
    ('left join without a key', ["SELECT COUNT(*) AS n, COUNT(o.id) AS m FROM cust c LEFT JOIN ord o ON o.cust = c.id;"] * 10),
    ('correlated lookup', ["SELECT COUNT(*) AS n FROM ord o WHERE (SELECT age FROM cust c WHERE c.id = o.cust) > 60;"] * 10),
    ('IN (query)', ["SELECT COUNT(*) AS n FROM cust WHERE id IN (SELECT cust FROM ord WHERE price > 500);"] * 20),
    ('sort 50,000 rows', ["SELECT id FROM ord ORDER BY price DESC, item, id LIMIT 5 OFFSET 40000;"] * 10),
    ('window running sum', ["SELECT MAX(s) AS m, COUNT(*) AS n FROM (SELECT SUM(price) OVER (PARTITION BY cust ORDER BY id) AS s FROM ord) x;"] * 10),
    ('recursive, 50,000 steps', ["WITH RECURSIVE n (k) AS (SELECT 1 UNION ALL SELECT k + 1 FROM n WHERE k < 50000) SELECT COUNT(*) AS c FROM n;"] * 10),
    ('40,000 lookups by key', [f"SELECT name FROM cust WHERE id = {r.randrange(1, CUST)};" for _ in range(40000)]),
    ('correlated lookup, no index', ["SELECT COUNT(*) AS n FROM cust c WHERE (SELECT COUNT(*) FROM ord o WHERE o.cust = c.id AND o.qty > 5) > 1;"] * 5),
    ('same with CREATE INDEX', ["CREATE INDEX oc ON ord (cust);"] + ["SELECT COUNT(*) AS n FROM cust c WHERE (SELECT COUNT(*) FROM ord o WHERE o.cust = c.id AND o.qty > 5) > 1;"] * 5),
    ('20,000 lookups by indexed text', ["CREATE INDEX cn ON cust (name);"] + [f"SELECT id FROM cust WHERE name = {r.choice(crow).split(', ')[1]};" for _ in range(20000)]),
    ('2,000 updates by indexed column', ["CREATE INDEX oi ON ord (item);"] + [f"UPDATE ord SET qty = qty + 1 WHERE item = 'item{r.randrange(500)}';" for _ in range(2000)]),
    ('update every row', ["UPDATE ord SET price = price + 1;"] * 20),
    ('40,000 single inserts', ["BEGIN;"] + [f"INSERT INTO ord VALUES ({ORD + i}, {i}, 'x', 1, 1);" for i in range(1, 40001)] + ["COMMIT;"]),
]
def clean(text, lite):
    """only the rows: SQLite's shell prints neither counts nor ok"""
    L = text.split('\n')[:-1]
    return L if lite else [l for l in L if not (l == 'ok' or l[0] == '(' and l.endswith(' rows)') or l.startswith(('inserted ', 'updated ')))]
def main():
    a = argparse.ArgumentParser(); a.add_argument('builds', nargs='*'); a.add_argument('--md', action='store_true'); a.add_argument('-n', type=int, default=3); a.add_argument('--json', action='store_true', help='print the workloads, for bench/wasm.mjs'); a.add_argument('-w', action='append', help='only workloads whose name has this text'); a = a.parse_args()
    global W
    if a.w: W = [x for x in W if any(k in x[0] for k in a.w)]
    if a.json: return print(json.dumps({'load': LOAD, 'workloads': W}))
    builds = a.builds or sorted(os.path.basename(os.path.dirname(p)) for p in glob.glob(OUT + '/*/run'))
    cmds = {'SQLite': ['sqlite3', '-batch', '-header', '-nullvalue', 'NULL', '-cmd', '.changes off', ':memory:', '.read input.sql']}
    cmds.update({b: open(f'{OUT}/{b}/run').read().split() for b in builds})
    res = {}
    with tempfile.TemporaryDirectory() as top:
        def best(cmd, name, stmts):
            d = f'{top}/{name}'.replace(' ', '_').replace(',', ''); os.makedirs(d, exist_ok=True)
            if not os.path.exists(d + '/input.sql'): open(d + '/input.sql', 'w').write('\n'.join(stmts) + '\n')
            m = 1e9; out = ''
            for _ in range(a.n):
                t = time.perf_counter()
                try: p = subprocess.run(cmd, cwd=d, capture_output=True, text=True, timeout=40)
                except subprocess.TimeoutExpired: return None, ''
                m = min(m, time.perf_counter() - t); out = p.stdout
                if p.returncode: return None, p.stderr[-200:]
                if m > 5: break
            return m, out
        want = {}
        for b, cmd in cmds.items():
            base, _ = best(cmd, 'load', LOAD); res[b] = [base]
            for name, st in W:
                t, out = best(cmd, name, LOAD + st); rows = clean(out, b == 'SQLite')
                if b == 'SQLite': want[name] = rows
                elif t and want[name] and sorted(rows) != sorted(want[name]):  # equal keys come in any order without ORDER BY
                    print(f'DIFFERENT {b} {name}: {rows[:3]} {want[name][:3]}')
                res[b].append(None if t is None or base is None else max(t - base, 0.0) / (len(st) if len(set(st)) == 1 else len(st) - 1 if len(set(st)) == 2 and st.count(st[-1]) > 1 else 1))
    names = ['load 70,000 rows'] + [n for n, _ in W]; f = lambda v: '–' if v is None else f'{v * 1000:,.1f}' if v < 0.01 else f'{v * 1000:,.0f}'
    print('| Workload, ms | ' + ' | '.join(res) + ' |\n|' + ' --- |' * (len(res) + 1))
    for i, n in enumerate(names): print(f'| {n} | ' + ' | '.join(f(v[i]) for v in res.values()) + ' |')
if __name__ == '__main__': main()
