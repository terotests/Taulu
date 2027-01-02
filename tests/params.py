#!/usr/bin/env python3
"""Tests `?` parameters and `taulu --api` (docs/rounds/10-api.md) on the builds in out/.

  tests/params.py                  all builds that have files
  tests/params.py rust -n 50       this build, 50 random scripts with their literals as parameters
"""
import argparse, glob, os, random, re, shutil, subprocess, sys, tempfile, time
HERE = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, HERE)
import gen, run as R, sync as S
OUT = os.path.join(HERE, '..', 'out')

def enc(v):
    if v is None: return b'N'
    if isinstance(v, int): return b'I%d' % v
    b = v.encode('utf-8'); return b'T%d:' % len(b) + b

def req(sql, *vals): return b' '.join([enc(sql)] + [enc(v) for v in vals]) + b'\n'

def dec(b, i):
    c = b[i:i + 1]
    if c == b'N': return None, i + 1
    if c == b'I':
        j = i + 1
        while j < len(b) and b[j:j + 1] not in b' \n': j += 1
        return int(b[i + 1:j]), j
    if c == b'T':
        j = b.index(b':', i); n = int(b[i + 1:j]); return b[j + 1:j + 1 + n].decode('utf-8'), j + 1 + n
    raise ValueError(f'value at {i}: {b[i:i + 30]!r}')

def values(b, i):
    """The values of one line from b[i]; (list, index after its newline)."""
    out = []
    while b[i:i + 1] != b'\n':
        v, i = dec(b, i); out.append(v)
        if b[i:i + 1] == b' ': i += 1
    return out, i + 1

def results(b):
    """The output of --api: a list of results, each ('line', text) or ('rows', names, rows)."""
    out, i = [], 0
    while i < len(b):
        j = b.index(b'\n', i); line = b[i:j].decode('utf-8', 'replace'); i = j + 1
        m = re.fullmatch(r'rows (\d+) (\d+)', line)
        if not m: out.append(('line', line)); continue
        names, i = values(b, i); rows = []
        for _ in range(int(m.group(2))):
            r, i = values(b, i); rows.append(r)
        if len(names) != int(m.group(1)) or any(len(r) != len(names) for r in rows): raise ValueError(f'rows {m.group(0)}: {names} {rows[:3]}')
        out.append(('rows', names, rows))
    return out

def printed(res):
    """A result as the lines the script mode prints for it."""
    if res[0] == 'line': return [res[1]]
    t = lambda v: 'NULL' if v is None else str(v)
    lines = ['|'.join(res[1])]
    for r in res[2]: lines += '|'.join(t(v) for v in r).split('\n')
    return lines + [f'({len(res[2])} rows)']

def api(cmd, args, data, timeout=300):
    """Runs requests; (results, exit code). A broken output is one result ('broken', text)."""
    with tempfile.TemporaryDirectory() as d:
        open(d + '/input.sql', 'wb').write(data)
        r = subprocess.run(cmd + ['--api'] + args, cwd=d, capture_output=True, timeout=timeout)
    try: return results(r.stdout), r.returncode
    except (ValueError, IndexError) as e: return [('broken', f'{e}: {r.stdout[-300:]!r} {r.stderr[-300:]!r}')], r.returncode

def script(cmd, args, sql):
    with tempfile.TemporaryDirectory() as d:
        open(d + '/input.sql', 'w', encoding='utf-8').write(sql)
        r = subprocess.run(cmd + args, cwd=d, capture_output=True, timeout=300)
    t = r.stdout.decode('utf-8', 'replace').split('\n'); return (t[:-1] if t[-1] == '' else t), r.returncode

# ---------------------------------------------------------------- literals to parameters
TOK = re.compile(r"\s+|--[^\n]*|'(?:[^']|'')*'|\d+|[A-Za-z_][A-Za-z0-9_]*|<>|<=|>=|!=|\|\||.", re.S)
ENDS = {'LIMIT', 'OFFSET', 'HAVING', 'UNION', 'EXCEPT', 'INTERSECT', 'WINDOW', 'FROM', 'WHERE', 'SELECT'}

def parametrize(sql, r):
    """sql with some of its literals as `?`, and their values; literals that must stay literals stay."""
    toks = TOK.findall(sql); words = [t.upper() for t in toks]
    if not words or next((w for w in words if w.strip() and not w.startswith('--')), '') not in ('SELECT', 'INSERT', 'UPDATE', 'DELETE', 'WITH'): return sql, []
    out, vals, depth, keep = [], [], 0, []   # keep: stack of depths where literals stay (ORDER/GROUP BY, NTILE…)
    sig = lambda k: next((words[x] for x in range(k, len(toks)) if toks[x].strip() and not toks[x].startswith('--')), '')
    prev = []
    for k, t in enumerate(toks):
        w = words[k]
        if not t.strip() or t.startswith('--'): out.append(t); continue
        if w == '(':
            depth += 1
            if prev[-1:] and prev[-1] in ('NTILE', 'LAG', 'LEAD'): keep.append(depth)
        if w == 'BY' and prev[-1:] and prev[-1] in ('ORDER', 'GROUP', 'PARTITION'): keep.append(depth)
        while keep and (w in ENDS and keep[-1] == depth or w in (')', ';') and keep[-1] >= depth + (w == ')')):
            if w == ')' and keep[-1] > depth: break
            keep.pop()
        lit = re.fullmatch(r"\d+", t) and int(t) < 2 ** 63 or t.startswith("'")
        stay = keep or (prev[-1:] and prev[-1] in ('LIMIT', 'OFFSET', 'DEFAULT')) or sig(k + 1) in ('PRECEDING', 'FOLLOWING')
        if lit and not stay and r.random() < .7:
            vals.append(int(t) if t[0] != "'" else t[1:-1].replace("''", "'")); out.append('?')
        else: out.append(t)
        if w == ')':
            if keep and keep[-1] == depth: keep.pop()
            depth -= 1
        prev.append(w)
    return ''.join(out), vals

def random_api(seed, cmd, file):
    """A generated script (tests/gen.py, with SQLite's answers) as requests, its literals as parameters."""
    r = random.Random(seed); out = gen.G(seed).run(40); data = b''; sent = []
    for o in out:
        sql, vals = (o['sql'], []) if o['kind'] == 'error' and o['exp'] == ['error: syntax'] else parametrize(o['sql'], r)
        data += req(sql, *vals); sent.append((sql, vals))
    with tempfile.TemporaryDirectory() as d:
        got, code = api(cmd, [d + '/t.taulu'] if file else [], data)
    if got and got[0][0] == 'broken': return got[0][1]
    for i, o in enumerate(out):
        g = printed(got[i]) if i < len(got) else ['nothing']
        if not R.same(g, o['exp'], o['ordered']): return f'{sent[i][0][:200]!r} {sent[i][1]}\n       want {o["exp"]}\n       got  {g} (exit {code})'

# ---------------------------------------------------------------- fixed cases
def L(*lines): return [('line', x) for x in lines]
def rows(names, *rs): return ('rows', list(names), [list(x) for x in rs])
T = "CREATE TABLE t (a INT PRIMARY KEY, b TEXT)"
FIXED = [  # name, requests, expected results
    ('example of the spec', [req(T), req("INSERT INTO t VALUES (?, ?)", 1, "it's"), req("SELECT a, b, ? AS c FROM t;", None), req("SELECT ? FROM t", 1, 2)],
     L('ok', 'inserted 1') + [rows('abc', [1, "it's", None])] + L('error: parameter')),
    ('a value is never SQL', [req(T), req("INSERT INTO t VALUES (?, ?)", 1, "x'); DROP TABLE t; --"), req("SELECT b FROM t WHERE b = ?", "x'); DROP TABLE t; --"), req("SELECT COUNT(*) AS n FROM t WHERE b = ?", "' OR 1 = 1 --")],
     L('ok', 'inserted 1') + [rows('b', ["x'); DROP TABLE t; --"]), rows('n', [0])]),
    ('counts of values', [req("SELECT ?, ?", 1), req("SELECT ?", 1, 2), req("SELECT 1", 5), req("SELECT ? + ?", 2, 3)],
     L('error: parameter') * 3 + [rows('?', [5])]),
    ('types and overflow', [req("SELECT ? + 1", 'a'), req("SELECT ? + 1", 9223372036854775807), req("SELECT ? AS x", -9223372036854775808), req("SELECT ? AS x, ? IS NULL AS y", None, None),
                            req("SELECT LENGTH(?) AS n, UPPER(?) AS u", 'äö€😀', 'abc'), req("SELECT ? AS t", 'a\nb c\n')],
     L('error: type', 'error: overflow') + [rows('x', [-9223372036854775808]), rows('xy', [None, 1]), rows('nu', [4, 'ABC']), rows('t', ['a\nb c\n'])]),
    ('kept statements and literal places', [req(T), req("CREATE VIEW v AS SELECT a FROM t WHERE a = ?", 1), req("CREATE TABLE u (a INT CHECK (a > ?))", 1), req("CREATE TABLE u (a INT DEFAULT ?)", 1),
                                           req("SELECT a FROM t LIMIT ?", 1), req("CREATE ROLE r"), req("CREATE POLICY p ON t TO r USING (a = ?)", 1), req("SELECT COUNT(*) AS n FROM v")],
     L('ok', 'error: parameter', 'error: parameter', 'error: syntax', 'error: syntax', 'ok', 'error: parameter', 'error: table')),
    ('where a parameter may stand', [req(T), req("INSERT INTO t VALUES (1, 'b'), (2, 'a'), (3, NULL)"),
        req("SELECT a FROM t WHERE a IN (?, ?) AND b LIKE ? ORDER BY a", 1, 2, '%'), req("UPDATE t SET b = ? WHERE a BETWEEN ? AND ?", 'z', 2, 3),
        req("SELECT b FROM t ORDER BY ?, a", 1), req("SELECT CASE ? WHEN 1 THEN 'one' ELSE b END AS c FROM t WHERE a = (SELECT MAX(a) - ? FROM t)", 1, 2),
        req("WITH w AS (SELECT ? AS k) SELECT k FROM w", 'q'), req("DELETE FROM t WHERE b = ?", 'z'), req("SELECT a, b FROM t")],
     L('ok', 'inserted 3') + [rows('a', [1], [2])] + L('updated 2') + [rows('b', ['b'], ['z'], ['z']), rows('c', ['one']), rows('k', ['q'])] + L('deleted 2') + [rows('ab', [1, 'b'])]),
    ('one statement per request', [req("SELECT 1; SELECT 2"), req(""), req("  -- only a comment\n"), req(" SELECT 7 AS x ; -- end\n"), b'not a request\n', b'T8:SELECT 1 J\n', req("SELECT 8 AS y")],
     L('error: syntax') * 3 + [rows('x', [7])] + L('error: syntax', 'error: syntax') + [rows('y', [8])]),
    ('a session keeps its state', [req(T), req("BEGIN"), req("INSERT INTO t VALUES (?, ?)", 1, None), req("BEGIN"), req("ROLLBACK"), req("SELECT COUNT(*) AS n FROM t"),
                                   req("CREATE ROLE r"), req("SET USER bob"), req("SELECT CURRENT_USER AS u"), req("CREATE TABLE z (a INT)")],
     L('ok', 'ok', 'inserted 1', 'error: transaction', 'ok') + [rows('n', [0])] + L('ok', 'ok') + [rows('u', ['bob'])] + L('error: permission')),
]

def fixed(cmd):
    bad = []
    for name, reqs, want in FIXED:
        for file in (False, True):
            with tempfile.TemporaryDirectory() as d:
                got, code = api(cmd, [d + '/t.taulu'] if file else [], b''.join(reqs))
            if got != want or code:
                k = next((i for i in range(max(len(got), len(want))) if i >= len(got) or i >= len(want) or got[i] != want[i]), 0)
                bad.append(f'{name}{" (file)" if file else ""}: result {k}\n       want {want[k] if k < len(want) else "nothing"}\n       got  {got[k] if k < len(got) else "nothing"} (exit {code})'); break
    got, code = script(cmd, [], "SELECT ?;\nSELECT 1 AS x;\nCREATE TABLE t (a INT);\nINSERT INTO t VALUES (?);\n")
    if got != ['error: parameter', 'x', '1', '(1 rows)', 'ok', 'error: parameter']: bad.append(f'? in a script: {got}')
    with tempfile.TemporaryDirectory() as d:
        db = d + '/t.taulu'
        # a session left with an open transaction changes nothing; files are shared with the script mode
        got, _ = api(cmd, [db], req(T) + req("INSERT INTO t VALUES (?, ?)", 1, 'a\nb') + req("BEGIN") + req("INSERT INTO t VALUES (2, 'x')"))
        got2, _ = script(cmd, [db], "SELECT a, b FROM t;\nINSERT INTO t VALUES (3, NULL);\n")
        got3, _ = api(cmd, [db, '--user', 'nobody'], req("SELECT a FROM t ORDER BY a") + req("SELECT CURRENT_USER AS u"))
        if got != L('ok', 'inserted 1', 'ok', 'inserted 1') or got2 != ['a|b', '1|a', 'b', '(1 rows)', 'inserted 1'] or got3 != [rows('a', [1], [3]), rows('u', ['nobody'])]:
            bad.append(f'files: {got} / {got2} / {got3}')
        open(db, 'wb').write(b'not a database\n')
        got, code = api(cmd, [db], req("SELECT 1"))
        if got != L('error: storage') or code != 1: bad.append(f'not a database: {got}, exit {code}')
    return bad

def pending(cmd):
    """taulu_pending keeps the statement with its values as literals."""
    with tempfile.TemporaryDirectory() as d:
        srv = d + '/server.taulu'; script(cmd, [srv], ';\n'.join(S.SETUP) + ';\n')
        got, code = api(cmd, [d + '/a.taulu', '--user', 'alice'], req(f"SYNC '{srv}'") + req("INSERT INTO sales VALUES (?, ?, ?, ?)", 6, 'alice', "it's", -3) +
                        req("UPDATE sales SET region = ? WHERE id = ? AND amount = ?", None, 6, -3) + req("SELECT n, sql FROM taulu_pending ORDER BY n") + req(f"SYNC '{srv}'"))
        want = L('pushed 0 rejected 0', 'inserted 1', 'updated 1') + [rows(['n', 'sql'], [1, "INSERT INTO sales VALUES (6, 'alice', 'it''s', -3)"], [2, "UPDATE sales SET region = NULL WHERE id = 6 AND amount = -3"])] + L('pushed 2 rejected 0')
        if got != want: return [f'pending: {got}\n       want {want}']
        got, _ = script(cmd, [srv], "SELECT id, region, amount FROM sales WHERE id = 6;\n")
        if got != ['id|region|amount', '6|NULL|-3', '(1 rows)']: return [f'server after: {got}']
    return []

def main():
    ap = argparse.ArgumentParser(); ap.add_argument('builds', nargs='*'); ap.add_argument('-n', type=int, default=20); a = ap.parse_args()
    builds = a.builds or sorted(b for b in (os.path.basename(os.path.dirname(p)) for p in glob.glob(OUT + '/*/run')) if not b.endswith('-wasm'))
    bad = False
    for b in builds:
        cmd = open(f'{OUT}/{b}/run').read().split(); t = time.time()
        e = fixed(cmd) + pending(cmd) + [f'random {s}: {x}' for s in range(a.n) for x in [random_api(s, cmd, s % 2 == 1)] if x]
        print(f'{"FAIL" if e else "ok  "} {b:16} {time.time() - t:.1f} s'); bad |= bool(e)
        for x in e[:3]: print('     ' + x)
    sys.exit(bad)

if __name__ == '__main__': main()
