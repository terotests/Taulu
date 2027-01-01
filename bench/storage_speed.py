#!/usr/bin/env python3
"""Times the database file: the builds in out/ against the sqlite3 command line with a file.

  bench/storage_speed.py                 every native build
  bench/storage_speed.py rust blood --md

Wall time of the whole process, best of three, in ms; the file is made fresh for each run
where the workload writes. SQLite runs with its defaults (rollback journal, synchronous=FULL).
"""
import argparse, glob, os, subprocess, tempfile, time
HERE = os.path.dirname(os.path.abspath(__file__)); OUT = HERE + '/../out'
N = 70000
LOAD = ["CREATE TABLE t (id INT PRIMARY KEY, name TEXT NOT NULL, city TEXT, age INT);", "BEGIN;"] + \
    [f"INSERT INTO t VALUES " + ', '.join(f"({i}, 'name{i * 7919 % 1000003}', '{['Oulu', 'Turku', 'Tampere', 'Espoo'][i % 4]}', {18 + i % 70})" for i in range(j, j + 500)) + ';' for j in range(0, N, 500)] + ["COMMIT;"]
W = [ # name, does it start from the loaded file, statements
    ('load 70,000 rows, one commit', False, LOAD),
    ('open and count', True, ["SELECT COUNT(*) AS n FROM t;"]),
    ('1,000 single inserts, each a commit', True, [f"INSERT INTO t VALUES ({N + i}, 'x{i}', NULL, {i % 90});" for i in range(1000)]),
    ('100 transactions of 100 updates', True, [s for k in range(100) for s in ["BEGIN;"] + [f"UPDATE t SET age = age + 1 WHERE id = {k * 100 + i};" for i in range(100)] + ["COMMIT;"]]),
    ('update every row, one commit', True, ["UPDATE t SET age = age + 1;"]),
]

def timed(cmd, d, sql, base):
    best = None
    for _ in range(3):
        db = d + '/db'
        for f in glob.glob(db + '*'): os.remove(f)
        if base: open(db, 'wb').write(open(base, 'rb').read())
        open(d + '/input.sql', 'w').write(sql); t = time.time()
        subprocess.run(cmd(db), cwd=d, stdin=open(d + '/input.sql'), capture_output=True, timeout=600, check=True)
        t = (time.time() - t) * 1000; best = t if best is None else min(best, t)
    return best, os.path.getsize(db)

def main():
    a = argparse.ArgumentParser(); a.add_argument('builds', nargs='*'); a.add_argument('--md', action='store_true'); a = a.parse_args()
    builds = a.builds or sorted(os.path.basename(os.path.dirname(p)) for p in glob.glob(OUT + '/*/run') if 'wasm' not in p)
    cmds = {'SQLite': lambda db: ['sqlite3', db]}
    for b in builds:
        run = open(f'{OUT}/{b}/run').read().split(); cmds[b] = lambda db, run=run: run + [db]
    rows = {}; sizes = {}
    with tempfile.TemporaryDirectory() as d:
        for name, c in cmds.items():
            base = f'{d}/{name}.base'
            t, size = timed(c, d, '\n'.join(LOAD), None); os.rename(d + '/db', base); sizes[name] = size
            for w, start, stmts in W:
                rows.setdefault(w, {})[name] = t if not start else timed(c, d, '\n'.join(stmts), base)[0]
    names = list(cmds)
    f = lambda x: f'{x:.0f}' if x >= 10 else f'{x:.1f}'
    print('| Workload, ms | ' + ' | '.join(names) + ' |'); print('|' + ' --- |' * (len(names) + 1))
    for w in rows: print(f'| {w} | ' + ' | '.join(f(rows[w][n]) for n in names) + ' |')
    print('| file after loading, MB | ' + ' | '.join(f'{sizes[n] / 1e6:.1f}' for n in names) + ' |')
if __name__ == '__main__': main()
