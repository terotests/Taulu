"""Times of offline copies and SYNC with 20,000 rows on the server: bench/sync_speed.py rust blood"""
import os, subprocess, sys, tempfile, time
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'out')
def main(b):
    cmd=open(f'{OUT}/{b}/run').read().split(); d=tempfile.mkdtemp()
    def go(a,sql):
        open(d+'/input.sql','w').write(sql); t=time.time(); r=subprocess.run(cmd+a,cwd=d,capture_output=True,text=True); return time.time()-t,r.stdout.strip().split('\n')[-1]+r.stderr[-100:]
    rows=','.join(f"({i},'u{i%4}','r{i%7}',{i%100})" for i in range(20000))
    res=[go(['S'],f"CREATE TABLE s (id INT PRIMARY KEY, o TEXT, g TEXT, a INT); CREATE INDEX og ON s (g); CREATE ROLE r; CREATE USER u1 ROLE r; CREATE POLICY p ON s TO r USING (o = CURRENT_USER); CREATE TABLE np (id INT, x INT); INSERT INTO s VALUES {rows}; INSERT INTO np SELECT id, a FROM s;")]
    res.append(go(['A','--user','u1'],"SYNC 'S';"))
    res.append(go(['A'],"SELECT g, COUNT(*) AS n, SUM(a) AS t FROM s GROUP BY g;"))
    res.append(go(['A'],"SELECT COUNT(*) AS n FROM s WHERE id = 5;"))
    def ups(n): return 'BEGIN;'+''.join(f"UPDATE s SET a = a + 1 WHERE id = {4*i+1};" for i in range(n))+'COMMIT;'
    res.append(go(['A'],"UPDATE s SET a = 1 WHERE id = 1;")); res.append(go(['A'],"SYNC 'S';"))
    res.append(go(['A'],''.join(f"UPDATE s SET a = a + 1 WHERE id = {4*i+1};" for i in range(2000))))
    res.append(go(['A'],"SYNC 'S';"))
    res.append(go(['A'],''.join(f"DELETE FROM np WHERE id = {i};" for i in range(500)))); res.append(go(['A'],"SYNC 'S';"))
    n=["server load","first sync","stats offline","open copy","1 update","sync 1","2000 txns","sync 2000","500 del no key","sync 500"]
    print(f'{b:15}',' '.join(f'{x}={t*1000:.0f}ms[{o[:22]}]' for x,(t,o) in zip(n,res)))

for b in sys.argv[1:]: main(b)
