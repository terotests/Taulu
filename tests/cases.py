"""Cases the random test does not reach. SETUP prints five results, then the case follows.
Each case: name, SQL, expected result of each statement (a list is a query: header, rows, count)."""
SETUP = "CREATE TABLE t (a INT, b TEXT, c INT); INSERT INTO t VALUES (1,'x',10),(2,'y',20),(3,NULL,NULL),(2,'z',5); CREATE TABLE u (a INT, d INT); INSERT INTO u VALUES (1,100),(2,200),(NULL,300); CREATE TABLE e (a INT, z TEXT);"
CASES = [ # name, sql, expected statement outputs (each list)
('index unique nulls',"CREATE UNIQUE INDEX ux ON t (a, b); INSERT INTO t VALUES (3, NULL, 1); INSERT INTO t VALUES (1, 'x', 0); UPDATE t SET a = a + 10; SELECT COUNT(*) AS k FROM t WHERE a = 11 AND b = 'x'",['ok','inserted 1','error: constraint','updated 5',['k','1','(1 rows)']]),
('index unique on dup data',"CREATE UNIQUE INDEX ux ON t (a); CREATE INDEX ux2 ON t (a); SELECT a FROM t WHERE a = 2 ORDER BY 1",['error: constraint','ok',['a','2','2','(2 rows)']]),
('index names shared',"CREATE INDEX t ON u (a); CREATE INDEX i1 ON u (a); CREATE TABLE i1 (x INT); DROP TABLE i1; DROP VIEW i1; DROP INDEX u; DROP INDEX i1; DROP INDEX i1",['error: table','ok','error: table','error: table','error: table','error: table','ok','error: table']),
('index dropped with table',"CREATE INDEX i1 ON e (a); DROP TABLE e; CREATE INDEX i1 ON u (d); SELECT d FROM u WHERE d = 200",['ok','ok','ok',['d','200','(1 rows)']]),
('index rollback',"BEGIN; CREATE UNIQUE INDEX i1 ON u (d); DROP TABLE t; ROLLBACK; INSERT INTO u VALUES (9, 100); SELECT COUNT(*) AS k FROM t WHERE a = 2",['ok','ok','ok','ok','inserted 1',['k','2','(1 rows)']]),
('index errors order',"CREATE INDEX u ON nosuch (zz); CREATE INDEX i1 ON nosuch (zz); CREATE INDEX i1 ON u (zz); CREATE INDEX i1 ON u ()",['error: table','error: table','error: column','error: syntax']),
('index null lookup',"CREATE INDEX i1 ON t (c); SELECT a FROM t WHERE c = NULL; SELECT t.a FROM u, t WHERE t.a = u.a AND t.c = u.d / 10 ORDER BY 1",['ok',['a','(0 rows)'],['a','1','2','(2 rows)']]),
('on sees sources so far',"SELECT q.c FROM t q JOIN e ON 1 = 0 JOIN u ON d = 100",[['c','(0 rows)']]),
('on name ambiguous only later',"SELECT COUNT(*) FROM t CROSS JOIN (SELECT 1 AS k) x JOIN u v ON c = k * 10 JOIN (SELECT 5 AS c) w ON w.c = 5",[['?','3','(1 rows)']]),
('agg of outer column only',"SELECT (SELECT SUM(t.a) FROM u) AS s FROM t WHERE c = 10",[['s','3','(1 rows)']]),
('having alone groups',"SELECT 1 FROM t HAVING 1",[['?','1','(1 rows)']]),
('having alone, no rows',"SELECT 7 AS k FROM e HAVING 1",[['k','7','(1 rows)']]),
('agg only in order by',"SELECT 1 AS k FROM t ORDER BY COUNT(*)",[['k','1','(1 rows)']]),
('ungrouped outer in subquery',"SELECT a, (SELECT MAX(d) FROM u WHERE u.a = t.c) FROM t GROUP BY a",['error: aggregate']),
('grouped outer in subquery',"SELECT a, (SELECT MAX(d) FROM u WHERE u.a = t.a) AS m FROM t GROUP BY a ORDER BY a",[['a|m','1|100','2|200','3|NULL','(3 rows)']]),
('order by alias beats column',"SELECT a, 0 - a AS c FROM t WHERE b IS NOT NULL AND b <> 'z' ORDER BY c",[['a|c','2|-2','1|-1','(2 rows)']]),
('alias not visible in order expr',"SELECT a AS k FROM t ORDER BY k + 1",['error: column']),
('alias not visible in where',"SELECT a AS k FROM t WHERE k = 1",['error: column']),
('order expr uses input column',"SELECT 0 - a AS a FROM t WHERE c > 5 ORDER BY a + 0",[['a','-1','-2','(2 rows)']]),
('derived cannot see sibling',"SELECT 1 FROM t, (SELECT t.a AS k) x",['error: table']),
('derived in subquery sees outer query',"SELECT a FROM t WHERE c = 10 AND EXISTS (SELECT 1 FROM u WHERE u.a = t.a)",[['a','1','(1 rows)']]),
('ddl rollback',"BEGIN; CREATE TABLE n (a INT); DROP TABLE t; SELECT * FROM t; INSERT INTO n VALUES (1); ROLLBACK; SELECT COUNT(*) AS k FROM t; SELECT * FROM n",['ok','ok','ok','error: table','inserted 1','ok',['k','4','(1 rows)'],'error: table']),
('rollback without begin keeps',"ROLLBACK; BEGIN; BEGIN; COMMIT; COMMIT",['error: transaction','ok','error: transaction','ok','error: transaction']),
('recreate after drop in txn',"BEGIN; DROP TABLE e; CREATE TABLE e (q INT); INSERT INTO e VALUES (5); ROLLBACK; SELECT * FROM e",['ok','ok','ok','inserted 1','ok',['a|z','(0 rows)']]),
('swap',"UPDATE u SET a = d, d = a; SELECT * FROM u ORDER BY d",['updated 3',['a|d','300|NULL','100|1','200|2','(3 rows)']]),
('in empty with null',"SELECT NULL IN (SELECT a FROM e) AS p, NULL NOT IN (SELECT a FROM e) AS q, 5 NOT IN (SELECT a FROM u) AS r, 1 NOT IN (SELECT a FROM u) AS s",[['p|q|r|s','0|1|NULL|0','(1 rows)']]),
('not binds looser',"SELECT NOT 1 = 2 AS p, NOT NULL IS NULL AS q, NOT NOT 5 AS r, NOT 0 AND 0 AS s",[['p|q|r|s','1|0|1|0','(1 rows)']]),
('double minus',"SELECT - -3 AS p, 2 - -3 AS q, -(-3) AS r, 2--3\n AS s",[['p|q|r|s','3|5|3|2','(1 rows)']]),
('concat over mul',"SELECT 'a' || 2 || -3 AS p, LENGTH(1 || 2) * 3 AS q",[['p|q','a2-3|6','(1 rows)']]),
('concat result in mul',"SELECT 2 * 3 || 4",['error: type']),
('unary over concat',"SELECT -1 || 'a' AS p",[['p','-1a','(1 rows)']]),
('between and or',"SELECT 1 BETWEEN 0 AND 2 AND 0 AS p, 5 NOT BETWEEN 1 AND 3 OR 0 AS q",[['p|q','0|1','(1 rows)']]),
('between null',"SELECT 5 BETWEEN NULL AND 3 AS p, 5 BETWEEN NULL AND 7 AS q",[['p|q','0|NULL','(1 rows)']]),
('32 bit',"SELECT 2147483647 AS p, -2147483647 - 1 AS q, 65535 * 32768 AS r, 2147483647 / -1 AS s, -2147483647 % 1000 AS v",[['p|q|r|s|v','2147483647|-2147483648|2147450880|-2147483647|-647','(1 rows)']]),
('avg truncation',"SELECT AVG(0 - c) AS p, SUM(c) AS q, AVG(c) AS r FROM t",[['p|q|r','-11|35|11','(1 rows)']]),
('union types',"SELECT NULL UNION SELECT 1 UNION SELECT 'a'",['error: type']),
('union null first',"SELECT NULL AS k UNION ALL SELECT 'a' UNION ALL SELECT NULL ORDER BY k DESC",[['k','a','NULL','NULL','(3 rows)']]),
('set ops left assoc',"SELECT 1 AS k UNION ALL SELECT 1 EXCEPT SELECT 2 UNION ALL SELECT 1 ORDER BY 1",[['k','1','1','(2 rows)']]),
('union all after union keeps dup',"SELECT 1 AS k UNION SELECT 1 UNION ALL SELECT 1 UNION ALL SELECT 1",[['k','1','1','1','(3 rows)']]),
('intersect nulls',"SELECT b FROM t INTERSECT SELECT NULL",[['b','NULL','(1 rows)']]),
('default type',"CREATE TABLE n (a INT DEFAULT 'x')",['error: type']),
('default negative',"CREATE TABLE n (a INT DEFAULT -5, b TEXT DEFAULT NULL); INSERT INTO n (b) VALUES ('k'); SELECT * FROM n",['ok','inserted 1',['a|b','-5|k','(1 rows)']]),
('insert arity second row',"INSERT INTO u VALUES (1, 2), (3); SELECT COUNT(*) AS k FROM u",['error: arity',['k','3','(1 rows)']]),
('unique in one insert',"CREATE TABLE n (a INT UNIQUE); INSERT INTO n VALUES (1), (NULL), (NULL), (1); INSERT INTO n VALUES (NULL), (NULL); UPDATE n SET a = 4; UPDATE n SET a = NULL",['ok','error: constraint','inserted 2','error: constraint','updated 2']),
('update shifts key',"CREATE TABLE n (a INT PRIMARY KEY); INSERT INTO n VALUES (1), (2), (3); UPDATE n SET a = a + 1; UPDATE n SET a = 4 - a + 2; SELECT * FROM n ORDER BY a",['ok','inserted 3','updated 3','updated 3',['a','2','3','4','(3 rows)']]),
('insert from self',"INSERT INTO u SELECT a, d + 1 FROM u; SELECT COUNT(*) AS k, MAX(d) AS m FROM u",['inserted 3',['k|m','6|301','(1 rows)']]),
('update own subquery',"UPDATE u SET d = (SELECT MAX(d) FROM u) + 1; SELECT DISTINCT d FROM u",['updated 3',['d','301','(1 rows)']]),
('delete own subquery',"DELETE FROM u WHERE d = (SELECT MAX(d) FROM u); SELECT COUNT(*) AS k FROM u",['deleted 1',['k','2','(1 rows)']]),
('type error in empty table',"SELECT z + 1 FROM e; SELECT a FROM e WHERE z; DELETE FROM e WHERE z = 1; UPDATE e SET a = 'q'",['error: type']*4),
('semicolon in text',"SELECT 'a;b--c' AS p; -- tail; 'x\nSELECT '''' AS q",[['p','a;b--c','(1 rows)'],['q',"'",'(1 rows)']]),
('empty statements',";; SELECT 1 AS p ;; -- only comment\n ;",[['p','1','(1 rows)']]),
('syntax then goes on',"SELECT ) 'a;b' ; SELECT 1 AS p",['error: syntax',['p','1','(1 rows)']]),
('like cases',"SELECT 'ABC' LIKE 'a_c' AS p, 'abc' LIKE 'a%c%' AS q, '' LIKE '%' AS r, '' LIKE '_' AS s, 'a%b' LIKE 'a%%b' AS v, NULL LIKE '%' AS w",[['p|q|r|s|v|w','1|1|1|0|1|NULL','(1 rows)']]),
('like hard',"SELECT 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' LIKE '%a%a%a%a%a%a%a%a%a%a%a%a%b' AS p",[['p','0','(1 rows)']]),
('case null base',"SELECT CASE NULL WHEN NULL THEN 1 ELSE 2 END AS p, CASE WHEN NULL THEN 1 END AS q",[['p|q','2|NULL','(1 rows)']]),
('substr past end',"SELECT SUBSTR('abc', 4, 2) || '|' || SUBSTR('abc', 2, 99) || SUBSTR('abc', 1, 0) AS p",[['p','|bc','(1 rows)']]),
('inner name hides',"SELECT (SELECT COUNT(*) FROM u WHERE a = 2) AS p FROM t WHERE c = 10",[['p','1','(1 rows)']]),
('two levels up',"SELECT a FROM t WHERE c = 10 AND EXISTS (SELECT 1 FROM u x WHERE EXISTS (SELECT 1 FROM u y WHERE y.d = t.c * 10 AND x.a = 2))",[['a','1','(1 rows)']]),
('left join where vs on',"SELECT t.a, u.d FROM t LEFT JOIN u ON u.a = t.a AND u.d > 150 WHERE t.c IS NOT NULL ORDER BY 1, 2; SELECT COUNT(*) AS k FROM t LEFT JOIN u ON u.a = t.a WHERE u.d > 150",[['a|d','1|NULL','2|200','2|200','(3 rows)'],['k','2','(1 rows)']]),
('left join empty',"SELECT t.a, e.* FROM t LEFT JOIN e ON 1 WHERE t.a = 1",[['a|a|z','1|NULL|NULL','(1 rows)']]),
('group by null one group',"SELECT b IS NULL AS p, COUNT(*) AS k FROM t GROUP BY b HAVING b IS NULL",[['p|k','1|1','(1 rows)']]),
('count distinct',"SELECT COUNT(DISTINCT a) AS p, COUNT(b) AS q, COUNT(*) AS r FROM t",[['p|q|r','3|3|4','(1 rows)']]),
('agg in where subquery ok',"SELECT a FROM t WHERE c = (SELECT MAX(c) FROM t)",[['a','2','(1 rows)']]),
('limit beyond',"SELECT a FROM u ORDER BY 1 LIMIT 5 OFFSET 2; SELECT a FROM u ORDER BY 1 LIMIT 0",[['a','2','(1 rows)'],['a','(0 rows)']]),
('limit in derived',"SELECT SUM(a) AS s FROM (SELECT a FROM t ORDER BY a DESC LIMIT 2) q",[['s','5','(1 rows)']]),
('keyword case',"sElEcT CoUnT(*) AS N fRoM T",[['n','4','(1 rows)']]),
('deep parens',"SELECT "+"("*300+"1"+")"*300+" AS p",[['p','1','(1 rows)']]),
('null plus text ctx',"SELECT (NULL + 1) || 'a' AS p, COALESCE(NULL, 'b') AS q",[['p|q','NULL|b','(1 rows)']]),
('null typed fits',"SELECT b FROM t WHERE b = NULLIF(NULL, NULL) OR b = CASE WHEN 1 THEN NULL END",[['b','(0 rows)']]),
('exists many cols',"SELECT EXISTS (SELECT a, b FROM t) AS p, EXISTS (SELECT * FROM e) AS q",[['p|q','1|0','(1 rows)']]),
('in set op',"SELECT a FROM t WHERE a IN (SELECT a FROM u EXCEPT SELECT 2) ORDER BY 1",[['a','1','(1 rows)']]),
('group join',"SELECT x.a, COUNT(y.a) AS k FROM t x LEFT JOIN u y ON x.a = y.a GROUP BY x.a ORDER BY x.a DESC",[['a|k','3|0','2|2','1|1','(3 rows)']]),
('having alias col',"SELECT a AS z, SUM(c) AS s FROM t GROUP BY a HAVING SUM(c) > 20",[['z|s','2|25','(1 rows)']]),
('insert reorder default',"CREATE TABLE n (a INT DEFAULT 7, b TEXT NOT NULL); INSERT INTO n (b, a) VALUES ('q', NULL); INSERT INTO n (a) VALUES (1); SELECT * FROM n",['ok','inserted 1','error: constraint',['a|b','NULL|q','(1 rows)']]),
('three way join 200',"CREATE TABLE g (k INT); INSERT INTO g VALUES "+', '.join(f'({i})' for i in range(150))+"; SELECT COUNT(*) AS n FROM g a, g b, g c WHERE a.k = b.k AND b.k = c.k",['ok','inserted 150',['n','150','(1 rows)']]),
('correlated 1000',"CREATE TABLE g (k INT); INSERT INTO g VALUES "+', '.join(f'({i})' for i in range(1000))+"; SELECT COUNT(*) AS n FROM g a WHERE (SELECT COUNT(*) FROM g b WHERE b.k < a.k) < 10",['ok','inserted 1000',['n','10','(1 rows)']]),
('big insert + join',"CREATE TABLE g (k INT PRIMARY KEY, v INT); INSERT INTO g VALUES "+', '.join(f'({i},{i%7})' for i in range(3000))+"; SELECT COUNT(*) AS n FROM g x JOIN g y ON x.k = y.k + 1 WHERE x.v = 0; SELECT v, COUNT(*) AS n FROM g GROUP BY v ORDER BY v LIMIT 1",['ok','inserted 3000',['n','428','(1 rows)'],['v|n','0|429','(1 rows)']]),
# round 1: WITH and views
('with name means the table inside itself',"WITH t AS (SELECT a + 1 AS k FROM t WHERE c > 5) SELECT k FROM t ORDER BY k",[['k','2','3','(2 rows)']]),
('with reads only earlier names',"WITH p AS (SELECT a AS k FROM u), u AS (SELECT 9 AS a) SELECT COUNT(*) AS n, MAX(k) AS m FROM p; WITH p AS (SELECT x FROM q), q AS (SELECT 1 AS x) SELECT 1",[['n|m','3|2','(1 rows)'],'error: table']),
('with in a union belongs to all',"WITH p AS (SELECT 1 AS k) SELECT k FROM p UNION SELECT k + 1 FROM p ORDER BY k",[['k','1','2','(2 rows)']]),
('with in an inner query hides the outer one',"WITH p AS (SELECT 1 AS k) SELECT k, (WITH p AS (SELECT k + 1 AS k FROM p) SELECT k FROM p) AS m FROM p",[['k|m','1|2','(1 rows)']]),
('outer with seen in from, in, exists',"WITH p AS (SELECT 2 AS k) SELECT z.k, 2 IN (SELECT k FROM p) AS i, EXISTS (SELECT * FROM p WHERE k = 3) AS e FROM (SELECT k FROM p) z",[['k|i|e','2|1|0','(1 rows)']]),
('with and limit, distinct, order',"WITH p AS (SELECT DISTINCT a AS k FROM t ORDER BY k DESC LIMIT 2) SELECT k FROM p ORDER BY 1",[['k','2','3','(2 rows)']]),
('unused with is checked',"WITH p AS (SELECT nope) SELECT 1; WITH p AS (SELECT a FROM nosuch) SELECT 1; WITH p AS (SELECT COUNT(COUNT(*)) FROM t) SELECT 1",['error: column','error: table','error: aggregate']),
('unnamed with column',"WITH p AS (SELECT 1 + 1) SELECT * FROM p; WITH p AS (SELECT 1, 2 AS k) SELECT k FROM p",[['?','2','(1 rows)'],['k','2','(1 rows)']]),
('with after insert',"INSERT INTO e (a) WITH p AS (SELECT a + 10 AS k FROM u WHERE a IS NOT NULL) SELECT k FROM p; SELECT a FROM e ORDER BY a",['inserted 2',['a','11','12','(2 rows)']]),
('with twice is syntax',"WITH p AS (SELECT 1) WITH q AS (SELECT 1) SELECT 1; SELECT 1 UNION WITH q AS (SELECT 1) SELECT 1; SELECT 1 AS with; CREATE TABLE view (a INT)",['error: syntax']*4),
('recursive count',"WITH RECURSIVE n (k) AS (SELECT 1 UNION ALL SELECT k + 1 FROM n WHERE k < 2000) SELECT COUNT(*) AS c, SUM(k) AS s FROM n",[['c|s','2000|2001000','(1 rows)']]),
('recursive union stops on a cycle',"WITH RECURSIVE n (k) AS (SELECT 1 UNION SELECT (k * 3) % 7 FROM n) SELECT COUNT(*) AS c, MAX(k) AS m FROM n",[['c|m','6|6','(1 rows)']]),
('recursive union null is one row',"WITH RECURSIVE n (k) AS (SELECT a FROM u WHERE a IS NULL UNION SELECT k + 1 FROM n) SELECT k FROM n",[['k','NULL','(1 rows)']]),
('recursive union drops duplicates of first',"WITH RECURSIVE n (k) AS (SELECT a FROM t UNION SELECT k FROM n) SELECT k FROM n ORDER BY k; WITH RECURSIVE n (k, d) AS (SELECT a, 0 FROM t UNION ALL SELECT k, d + 1 FROM n WHERE d < 1) SELECT COUNT(*) AS c FROM n",[['k','1','2','3','(3 rows)'],['c','8','(1 rows)']]),
('recursive step sees only new rows',"WITH RECURSIVE n (k, x) AS (SELECT 1, 1 UNION ALL SELECT k + 1, x * 2 FROM n WHERE k < 5) SELECT k, COUNT(*) AS c, MAX(x) AS x FROM n GROUP BY k ORDER BY k DESC LIMIT 2",[['k|c|x','5|1|16','4|1|8','(2 rows)']]),
('recursive tree',"CREATE TABLE g (id INT, up INT); INSERT INTO g VALUES (1, NULL), (2, 1), (3, 1), (4, 2), (5, 4), (6, 9); WITH RECURSIVE r (id, p) AS (SELECT id, '' || id FROM g WHERE up IS NULL UNION ALL SELECT g.id, p || '/' || g.id FROM r JOIN g ON g.up = r.id) SELECT p FROM r ORDER BY p; WITH RECURSIVE r AS (SELECT id FROM g WHERE id = 5 UNION SELECT g.up FROM g, r AS c WHERE g.id = c.id) SELECT * FROM r ORDER BY id",['ok','inserted 6',['p','1','1/2','1/2/4','1/2/4/5','1/3','(5 rows)'],['id','NULL','1','2','4','5','(5 rows)']]),
('recursive left join in step',"WITH RECURSIVE n (k, m) AS (SELECT 1, 0 UNION ALL SELECT k + 1, d FROM n LEFT JOIN u ON u.a = n.k + 1 WHERE k < 3) SELECT * FROM n ORDER BY k",[['k|m','1|0','2|200','3|NULL','(3 rows)']]),
('recursive word, nothing recursive',"WITH RECURSIVE p AS (SELECT 1 AS k), q AS (SELECT k + 1 AS k FROM p) SELECT k FROM q",[['k','2','(1 rows)']]),
('recursive in a subquery, per outer row',"SELECT a, (WITH RECURSIVE n (k) AS (SELECT 1 UNION ALL SELECT k + 1 FROM n WHERE k < 4) SELECT SUM(k) FROM n WHERE k <= u.a) AS s FROM u ORDER BY a",[['a|s','NULL|NULL','1|1','2|3','(3 rows)']]),
('recursive used twice',"WITH RECURSIVE n (k) AS (SELECT 1 UNION ALL SELECT k + 1 FROM n WHERE k < 3) SELECT COUNT(*) AS c FROM n x, n y WHERE x.k < y.k",[['c','3','(1 rows)']]),
('recursive cardinality in step',"WITH RECURSIVE n (k) AS (SELECT 1 UNION ALL SELECT (SELECT a FROM t) FROM n WHERE k < 3) SELECT k FROM n",['error: cardinality']),
('view sees data of the moment',"CREATE VIEW v AS SELECT a, d FROM u WHERE d > 100; INSERT INTO u VALUES (7, 700); SELECT COUNT(*) AS c FROM v; DELETE FROM u WHERE a = (SELECT MAX(a) FROM v); SELECT COUNT(*) AS c FROM v",['ok','inserted 1',['c','3','(1 rows)'],'deleted 1',['c','2','(1 rows)']]),
('view does not see with names',"CREATE VIEW v AS SELECT a FROM u; WITH u AS (SELECT 99 AS a) SELECT MAX(a) AS m FROM v; WITH v AS (SELECT 5 AS a) SELECT a FROM v",['ok',['m','2','(1 rows)'],['a','5','(1 rows)']]),
('view does not see outer columns',"CREATE VIEW v AS SELECT c FROM u",['error: column']),
('view on view, dropped below',"CREATE VIEW v AS SELECT a AS k FROM u; CREATE VIEW w (n) AS SELECT COUNT(k) FROM v; SELECT * FROM w; DROP VIEW v; SELECT * FROM w; SELECT w.n FROM t, w; CREATE VIEW x AS SELECT n FROM w; DROP VIEW w; DROP VIEW w",['ok','ok',['n','2','(1 rows)'],'ok','error: table','error: table','error: table','ok','error: table']),
('view comes back with its table',"CREATE VIEW v AS SELECT a AS k FROM u; DROP TABLE u; SELECT k FROM v; CREATE TABLE u (a INT); INSERT INTO u VALUES (4); SELECT k FROM v",['ok','ok','error: table','ok','inserted 1',['k','4','(1 rows)']]),
('view names are shared with tables',"CREATE VIEW t AS SELECT 1 AS k; CREATE VIEW v AS SELECT 1 AS k; CREATE TABLE v (a INT); CREATE VIEW v AS SELECT 2 AS k; DROP TABLE v; DROP VIEW t; DROP VIEW v; CREATE TABLE v (a INT)",['error: table','ok','error: table','error: table','error: table','error: table','ok','ok']),
('view cannot be written',"CREATE VIEW v AS SELECT a FROM u; INSERT INTO v VALUES (1); UPDATE v SET a = 1; DELETE FROM v; SELECT v.* FROM v WHERE v.a = 1",['ok','error: table','error: table','error: table',['a','1','(1 rows)']]),
('view and rollback',"BEGIN; CREATE VIEW v AS SELECT a FROM u; SELECT MAX(a) AS m FROM v; ROLLBACK; SELECT * FROM v; CREATE VIEW v AS SELECT 1 AS k; BEGIN; DROP VIEW v; DROP TABLE u; ROLLBACK; SELECT k FROM v",['ok','ok',['m','2','(1 rows)'],'ok','error: table','ok','ok','ok','ok','ok',['k','1','(1 rows)']]),
('view in one transaction with its table',"BEGIN; CREATE TABLE n (a INT); CREATE VIEW v AS SELECT a FROM n; INSERT INTO n VALUES (3); SELECT a FROM v; COMMIT; SELECT a FROM v",['ok','ok','ok','inserted 1',['a','3','(1 rows)'],'ok',['a','3','(1 rows)']]),
('view with with, order and limit',"CREATE VIEW v (top) AS WITH RECURSIVE n (k) AS (SELECT 1 UNION ALL SELECT k + 1 FROM n WHERE k < 9) SELECT k FROM n ORDER BY k DESC LIMIT 2; SELECT SUM(top) AS s FROM v; SELECT x.top, y.top FROM v x JOIN v y ON x.top = y.top + 1",['ok',['s','17','(1 rows)'],['top|top','9|8','(1 rows)']]),
('view arity and column names',"CREATE VIEW v (p, q) AS SELECT a FROM u; CREATE VIEW v (p) AS SELECT a FROM u; SELECT a FROM v; SELECT p FROM v ORDER BY p DESC LIMIT 1",['error: arity','ok','error: column',['p','2','(1 rows)']]),
('view used in dml',"CREATE VIEW v AS SELECT MAX(d) AS m FROM u; UPDATE u SET d = (SELECT m FROM v) + 1; SELECT DISTINCT d FROM u; INSERT INTO u SELECT 5, m FROM v; SELECT m FROM v WHERE m IN (SELECT d FROM u WHERE a = 5)",['ok','updated 3',['d','301','(1 rows)'],'inserted 1',['m','301','(1 rows)']]),
]
# round 2: window functions. wt: id, g, v
WT = "CREATE TABLE wt (id INT, g TEXT, v INT); INSERT INTO wt VALUES (1,'a',10),(2,'a',20),(3,'b',20),(4,'a',20),(5,'b',NULL),(6,NULL,5),(7,NULL,7); "
def w(name, sql, *want): CASES.append((name, WT + sql, ['ok', 'inserted 7', *want]))
w('window ranks', "SELECT id, ROW_NUMBER() OVER (ORDER BY id DESC) AS r, RANK() OVER (ORDER BY v) AS k, DENSE_RANK() OVER (ORDER BY v) AS d FROM wt ORDER BY id", ['id|r|k|d', '1|7|4|4', '2|6|5|5', '3|5|5|5', '4|4|5|5', '5|3|1|1', '6|2|2|2', '7|1|3|3', '(7 rows)'])
w('window without order: all are peers', "SELECT DISTINCT RANK() OVER () AS k, DENSE_RANK() OVER (PARTITION BY g) AS d, COUNT(*) OVER () AS c FROM wt", ['k|d|c', '1|1|7', '(1 rows)'])
w('window null partition is one', "SELECT id, SUM(v) OVER (PARTITION BY g) AS s FROM wt ORDER BY id", ['id|s', '1|50', '2|50', '3|20', '4|50', '5|20', '6|12', '7|12', '(7 rows)'])
w('window default frame takes the peers', "SELECT id, SUM(v) OVER (ORDER BY v) AS s, LAST_VALUE(v) OVER (ORDER BY v) AS l FROM wt WHERE g = 'a' ORDER BY id", ['id|s|l', '1|10|10', '2|50|20', '4|50|20', '(3 rows)'])
w('window rows frame', "SELECT id, SUM(id) OVER (ORDER BY id ROWS BETWEEN 1 PRECEDING AND 1 FOLLOWING) AS s, COUNT(*) OVER (ORDER BY id ROWS BETWEEN 2 PRECEDING AND 5 PRECEDING) AS e, MAX(id) OVER (ORDER BY id ROWS BETWEEN 2 FOLLOWING AND UNBOUNDED FOLLOWING) AS m FROM wt ORDER BY id", ['id|s|e|m', '1|3|0|7', '2|6|0|7', '3|9|0|7', '4|12|0|7', '5|15|0|7', '6|18|0|NULL', '7|13|0|NULL', '(7 rows)'])
w('window empty frame', "SELECT id, SUM(v) OVER (ORDER BY id ROWS BETWEEN 9 PRECEDING AND 8 PRECEDING) AS s, FIRST_VALUE(v) OVER (ORDER BY id ROWS BETWEEN 1 FOLLOWING AND 1 FOLLOWING) AS f FROM wt WHERE id > 5 ORDER BY 1", ['id|s|f', '6|NULL|7', '7|NULL|NULL', '(2 rows)'])
w('window ntile', "SELECT id, NTILE(3) OVER (ORDER BY id) AS n, NTILE(10) OVER (ORDER BY id) AS m FROM wt ORDER BY id", ['id|n|m', '1|1|1', '2|1|2', '3|1|3', '4|2|4', '5|2|5', '6|3|6', '7|3|7', '(7 rows)'])
w('window lag and lead', "SELECT id, LAG(id) OVER (ORDER BY id) AS a, LAG(v, 2, 0 - id) OVER (ORDER BY id) AS b, LEAD(g, 1, 'end') OVER (PARTITION BY g ORDER BY id) AS c, LEAD(id, 0) OVER (ORDER BY id) AS d FROM wt ORDER BY id", ['id|a|b|c|d', '1|NULL|-1|a|1', '2|1|-2|a|2', '3|2|10|b|3', '4|3|20|end|4', '5|4|20|end|5', '6|5|20|NULL|6', '7|6|NULL|end|7', '(7 rows)'])
w('window lag ignores the frame', "SELECT id, LAG(id) OVER (ORDER BY id ROWS BETWEEN CURRENT ROW AND CURRENT ROW) AS a, RANK() OVER (ORDER BY g ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS r FROM wt WHERE id < 4 ORDER BY id", ['id|a|r', '1|NULL|1', '2|1|1', '3|2|3', '(3 rows)'])
w('window over groups', "SELECT g, SUM(v) AS s, RANK() OVER (ORDER BY SUM(v) DESC) AS r, SUM(SUM(v)) OVER () AS t, SUM(COUNT(*)) OVER (ORDER BY g) AS c FROM wt GROUP BY g HAVING COUNT(*) > 1 ORDER BY r", ['g|s|r|t|c', 'a|50|1|82|5', 'b|20|2|82|7', 'NULL|12|3|82|2', '(3 rows)'])
w('window over one group of nothing', "SELECT COUNT(*) OVER () AS c, COUNT(*) AS n FROM wt WHERE 0; SELECT COUNT(*) OVER () AS c FROM wt WHERE 0", ['c|n', '1|0', '(1 rows)'], ['c', '(0 rows)'])
w('window before distinct and limit', "SELECT DISTINCT g, COUNT(*) OVER () AS c FROM wt ORDER BY g LIMIT 2", ['g|c', 'NULL|7', 'a|7', '(2 rows)'])
w('window in order by only', "SELECT id FROM wt WHERE g = 'a' ORDER BY ROW_NUMBER() OVER (ORDER BY id DESC)", ['id', '4', '2', '1', '(3 rows)'])
w('window in an expression', "SELECT id, id * 100 / SUM(id) OVER () AS p, CASE WHEN ROW_NUMBER() OVER (ORDER BY id) % 2 = 0 THEN 'even' ELSE 'odd' END AS e FROM wt WHERE id < 4 ORDER BY id", ['id|p|e', '1|16|odd', '2|33|even', '3|50|odd', '(3 rows)'])
w('window integer in order by is constant', "SELECT COUNT(*) OVER (ORDER BY 1) AS c FROM wt LIMIT 1; SELECT id AS z, RANK() OVER (ORDER BY z) FROM wt", ['c', '7', '(1 rows)'], 'error: column')
w('window in subquery, view and with', "CREATE VIEW v AS SELECT id, ROW_NUMBER() OVER (PARTITION BY g ORDER BY v DESC, id) AS r FROM wt; SELECT id FROM v WHERE r = 1 ORDER BY id; WITH p AS (SELECT id, LAG(id) OVER (ORDER BY id) AS q FROM wt) SELECT COUNT(*) AS c FROM p WHERE q IS NULL; SELECT id FROM wt WHERE id IN (SELECT MAX(id) OVER (PARTITION BY g) FROM wt) ORDER BY id", 'ok', ['id', '2', '3', '7', '(3 rows)'], ['c', '1', '(1 rows)'], ['id', '4', '5', '7', '(3 rows)'])
w('window in a correlated subquery', "SELECT id, (SELECT COUNT(*) OVER (ORDER BY x.id) + wt.id FROM wt x WHERE x.g = wt.g ORDER BY x.id DESC LIMIT 1) AS c FROM wt ORDER BY id", ['id|c', '1|4', '2|5', '3|5', '4|7', '5|7', '6|NULL', '7|NULL', '(7 rows)'])
w('window subquery as argument', "SELECT id, SUM((SELECT COUNT(*) FROM wt x WHERE x.id < wt.id)) OVER (ORDER BY id) AS s FROM wt WHERE id < 5 ORDER BY id", ['id|s', '1|0', '2|1', '3|3', '4|6', '(4 rows)'])
w('window errors', "SELECT id FROM wt WHERE RANK() OVER () = 1; SELECT 1 FROM wt x JOIN wt y ON COUNT(*) OVER () = 1; SELECT MAX(COUNT(*) OVER ()) FROM wt; SELECT SUM(id) OVER (ORDER BY COUNT(*)) FROM wt; SELECT g FROM wt GROUP BY g ORDER BY SUM(v) OVER (); SELECT RANK() FROM wt; SELECT UPPER(g) OVER () FROM wt; SELECT NTILE(id) OVER () FROM wt; SELECT MAX(id, 1) OVER () FROM wt; SELECT LAG(g, 1, 1) OVER () FROM wt; SELECT AVG(g) OVER () FROM wt", *['error: aggregate'] * 5, *['error: syntax'] * 3, 'error: arity', 'error: type', 'error: type')
w('window in update and delete', "UPDATE wt SET v = RANK() OVER (); DELETE FROM wt WHERE ROW_NUMBER() OVER () = 1; UPDATE wt SET v = (SELECT MAX(r) FROM (SELECT RANK() OVER (ORDER BY id) AS r FROM wt) z); SELECT DISTINCT v FROM wt", 'error: aggregate', 'error: aggregate', 'updated 7', ['v', '7', '(1 rows)'])
w('window large partition', "WITH RECURSIVE n (k) AS (SELECT 1 UNION ALL SELECT k + 1 FROM n WHERE k < 3000) SELECT MAX(s) AS s, MAX(r) AS r, MAX(d) AS d FROM (SELECT SUM(k) OVER (ORDER BY k) AS s, ROW_NUMBER() OVER (ORDER BY k DESC) AS r, k - LAG(k, 1, 0) OVER (ORDER BY k) AS d FROM n) z", ['s|r|d', '4501500|3000|1', '(1 rows)'])
# round 4: UTF-8 text, LIMIT that stops recursion
CASES += [
('utf8 length substr upper lower',"SELECT LENGTH('äö€😀') AS n, SUBSTR('äö€😀', 2, 2) AS s, UPPER('äa') AS u, LOWER('ÄA') AS l",[['n|s|u|l', '4|ö€|äA|Äa', '(1 rows)']]),
('utf8 like',"SELECT 'ä' LIKE 'Ä' AS p, 'ä' LIKE '_' AS q, 'aäb' LIKE 'a_b' AS r, '😀x' LIKE '_X' AS s, 'äöü' LIKE '%ö%' AS t",[['p|q|r|s|t', '0|1|1|1|1', '(1 rows)']]),
('utf8 order by code point',"SELECT v FROM (SELECT '😀' AS v UNION ALL SELECT '！' UNION ALL SELECT 'z' UNION ALL SELECT 'ä') x ORDER BY v",[['v', 'z', 'ä', '！', '😀', '(4 rows)']]),
('utf8 compare',"SELECT '😀' < '！' AS p, 'ä' > 'z' AS q, '😀' = '😀' AS r",[['p|q|r', '0|1|1', '(1 rows)']]),
('utf8 distinct',"SELECT COUNT(DISTINCT v) AS n FROM (SELECT 'ä' AS v UNION ALL SELECT 'ä' UNION ALL SELECT 'Ä') x",[['n', '2', '(1 rows)']]),
('utf8 concat length',"SELECT LENGTH('€' || 5 || '😀') AS n, SUBSTR('😀😀😀', 3, 5) AS s, SUBSTR('aé', 2, 1) AS t",[['n|s|t', '3|😀|é', '(1 rows)']]),
('utf8 unique',"CREATE TABLE w (k TEXT UNIQUE); INSERT INTO w VALUES ('ä'), ('a'), ('Ä'); INSERT INTO w VALUES ('ä'); SELECT k FROM w ORDER BY k",['ok', 'inserted 3', 'error: constraint', ['k', 'a', 'Ä', 'ä', '(3 rows)']]),
('utf8 max',"SELECT MAX(v) AS m, MIN(v) AS n FROM (SELECT '😀' AS v UNION ALL SELECT '！' UNION ALL SELECT 'ÿ') x",[['m|n', '😀|ÿ', '(1 rows)']]),
('utf8 group join',"CREATE TABLE w (k TEXT, v INT); INSERT INTO w VALUES ('ö', 1), ('ö', 2), ('o', 3); SELECT w.k, SUM(v) AS s FROM w JOIN (SELECT 'ö' AS k) x ON w.k = x.k GROUP BY w.k",['ok', 'inserted 3', ['k|s', 'ö|3', '(1 rows)']]),
('recursive inner limit offset','WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 3 OFFSET 2) SELECT n FROM r',[['n', '3', '4', '5', '(3 rows)']]),
('recursive inner limit 0','WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r LIMIT 0) SELECT n FROM r',[['n', '(0 rows)']]),
('recursive outer limit where offset','WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT n FROM r WHERE n % 3 = 0 LIMIT 3 OFFSET 1',[['n', '6', '9', '12', '(3 rows)']]),
('recursive outer limit alias','WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n * 2 FROM r) SELECT q.n AS n FROM r q LIMIT 4',[['n', '1', '2', '4', '8', '(4 rows)']]),
('recursive outer limit tree order',"WITH RECURSIVE r(s) AS (SELECT '' UNION ALL SELECT s || k FROM r, (SELECT 'a' AS k UNION ALL SELECT 'b') x) SELECT s FROM r LIMIT 7",[['s', '', 'a', 'b', 'aa', 'ab', 'ba', 'bb', '(7 rows)']]),
('recursive union outer limit','WITH RECURSIVE r(n) AS (SELECT 0 UNION SELECT n + 2 FROM r) SELECT n FROM r LIMIT 2 OFFSET 3',[['n', '6', '8', '(2 rows)']]),
('recursive limit in subquery','SELECT (WITH RECURSIVE r(n) AS (SELECT 5 UNION ALL SELECT n + 5 FROM r) SELECT n FROM r LIMIT 1 OFFSET 2) AS v',[['v', '15', '(1 rows)']]),
('recursive inner limit outer order','WITH RECURSIVE r(n) AS (SELECT 10 UNION ALL SELECT n - 1 FROM r LIMIT 4) SELECT n FROM r ORDER BY n',[['n', '7', '8', '9', '10', '(4 rows)']]),
('recursive limit into insert','INSERT INTO e (a) WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT n FROM r LIMIT 5; SELECT COUNT(*) AS k, SUM(a) AS s FROM e',['inserted 5', ['k|s', '5|15', '(1 rows)']]),
('recursive inner limit star','WITH RECURSIVE r(n, m) AS (SELECT 1, 1 UNION ALL SELECT m, n + m FROM r LIMIT 8) SELECT * FROM r',[['n|m', '1|1', '1|2', '2|3', '3|5', '5|8', '8|13', '13|21', '21|34', '(8 rows)']]),
]
