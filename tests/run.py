#!/usr/bin/env python3
"""Runs the builds in out/ against the spec.

  tests/run.py                       all builds, 20 random scripts
  tests/run.py -n 200 rust blood     these builds, 200 random scripts
  tests/run.py --show                print the first wrong answer of each build
"""
import argparse, collections, glob, os, re, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
from multiprocessing import Pool
HERE = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, HERE)
import gen, cases
OUT = os.path.join(HERE, '..', 'out')

def run(cmd, sql, timeout=60):
    with tempfile.TemporaryDirectory() as d:
        open(d + '/input.sql', 'w', encoding='utf-8').write(sql); t = time.time()
        try: r = subprocess.run(cmd, cwd=d, capture_output=True, timeout=timeout)
        except subprocess.TimeoutExpired: return [], 'timeout', timeout
    text = r.stdout.decode('utf-8', 'replace'); lines = text.split('\n')
    return lines[:-1] if lines[-1] == '' else lines, '' if r.returncode == 0 else f'exit {r.returncode}: {r.stderr[-300:].decode("latin1")}', time.time() - t

def split(lines):
    """One list of lines per statement."""
    res, cur = [], []
    for l in lines:
        if not cur and re.fullmatch(r'ok|(inserted|updated|deleted) \d+|error: \w+', l): res.append([l]); continue
        cur.append(l)
        if re.fullmatch(r'\(\d+ rows\)', l): res.append(cur); cur = []
    return res + ([cur] if cur else [])

def same(got, want, ordered):
    if got == want: return True
    return not ordered and len(got) > 1 and got[0] == want[0] and got[-1] == want[-1] and sorted(got[1:-1]) == sorted(want[1:-1])

def tests(seeds):
    """(name, sql, [(statement, expected lines, ordered)])"""
    yield 'example', open(HERE + '/example.sql', encoding='utf-8').read(), [('', g, False) for g in split(open(HERE + '/example.txt', encoding='utf-8').read().rstrip('\n').split('\n'))]
    for name, sql, want in cases.CASES:
        yield name, cases.SETUP + '\n' + sql + ';\n', [None] * 5 + [(sql, w if isinstance(w, list) else [w], True) for w in want]
    with Pool() as p:
        for seed, out in zip(seeds, p.map(script, seeds)):
            yield f'random {seed}', gen.script(out), [(o['sql'], o['exp'], o['ordered']) for o in out]
def script(seed): return gen.G(seed).run(40)

def main():
    a = argparse.ArgumentParser(); a.add_argument('builds', nargs='*'); a.add_argument('-n', type=int, default=20)
    a.add_argument('--seed', type=int, default=0); a.add_argument('--show', action='store_true'); a = a.parse_args()
    builds = a.builds or sorted(os.path.basename(os.path.dirname(p)) for p in glob.glob(OUT + '/*/run'))
    if not builds: sys.exit('nothing in out/: run scripts/build.sh first')
    T = list(tests(range(a.seed, a.seed + a.n))); bad = collections.defaultdict(list); slow = collections.Counter()
    cmds = {b: open(f'{OUT}/{b}/run').read().split() for b in builds}
    def one(x):
        b, (name, sql, want) = x; got, err, t = run(cmds[b], sql); got = split(got); slow[b] = max(slow[b], t)
        for i, w in enumerate(want):
            if w and not (i < len(got) and same(got[i], w[1], w[2])):
                bad[b].append((name, w[0], w[1], got[i] if i < len(got) else 'nothing', err)); return
        if err or len(got) != len(want): bad[b].append((name, '', len(want), len(got), err))
    with ThreadPoolExecutor(os.cpu_count()) as ex: list(ex.map(one, [(b, t) for t in T for b in builds]))
    n = sum(len(t[2]) for t in T)
    for b in builds:
        print(f'{"FAIL" if bad[b] else "ok  "} {b:16} {len(T) - len(bad[b])}/{len(T)} scripts ({n} statements), slowest {slow[b]:.2f} s')
        for name, sql, want, got, err in bad[b][:None if a.show else 3]:
            print(f'     {name}: {sql[:300]}\n       want {str(want)[:300]}\n       got  {str(got)[:300]} {err}')
    sys.exit(any(bad.values()))
if __name__ == '__main__': main()
