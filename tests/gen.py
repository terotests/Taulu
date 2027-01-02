"""Random scripts with their expected output. SQLite computes the values of queries; constraints,
transactions and errors are modelled here. Only the tests use SQLite, never the engine."""
import re, random, sqlite3, sys, copy, time
import collections
MSG=collections.Counter()
I,T='INT','TEXT'; T_=T
TXT=['','a','b','ab','Ab','B','abc','x y',"it's",'a;b','a--b','10','9','zz','ABC','_','a%','ä','Ä','äö€','😀','！','é x','a_ö','%ß','ÿ','Ω']
class Db:
  """SQLite with a time limit per statement: a generated query that would run for long (a join
  of big recursive results) fails as interrupted, and the generator tries another one."""
  def __init__(s):
    s.db=sqlite3.connect(':memory:',isolation_level=None); s.t=0
    s.db.set_progress_handler(lambda: time.monotonic()-s.t>2, 100000)
  def execute(s,*a):
    s.t=time.monotonic(); return s.db.execute(*a)
  def executemany(s,*a):
    s.t=time.monotonic(); return s.db.executemany(*a)
  def __getattr__(s,k): return getattr(s.db,k)
class G:
  def __init__(s,seed):
    s.r=random.Random(seed); s.tabs={}; s.out=[]; s.db=Db(); s.snap=None; s.n=0; s.tags=set(); s.views={}; s.ctes=[]; s.idx={}
  # ---- schema/state
  def rel(s):
    """what FROM can name now: {name: [(column, type)]}"""
    d={t:[(c['n'],c['t']) for c in x['cols']] for t,x in s.tabs.items()}; d.update({v:x['cols'] for v,x in s.views.items()})
    for l in s.ctes: d.update(l)
    return d
  def pick(s):
    d=s.rel(); new=[n for n in d if n not in s.tabs or any(n in l for l in s.ctes)]
    t=s.r.choice(new) if new and s.r.random()<.5 else s.r.choice(list(d))
    if any(t in l for l in s.ctes): s.tags.add('with')
    elif t in s.views: s.tags.add('view')
    return t,d[t]
  def q(s,sql):
    return [tuple(r) for r in s.db.execute(sql).fetchall()]
  def put(s,t,rows):
    s.db.execute(f'DELETE FROM {t}')
    k=len(s.tabs[t]['cols'])
    s.db.executemany(f"INSERT INTO {t} VALUES ({','.join('?'*k)})",rows)
  def rows(s,t): return s.q(f'SELECT * FROM {t} ORDER BY rowid')
  def ok_rows(s,t,rows):
    for i,c in enumerate(s.tabs[t]['cols']):
      vs=[r[i] for r in rows]
      if c['nn'] and None in vs: return False
      nn=[v for v in vs if v is not None]
      if c['uq'] and len(set(nn))!=len(nn): return False
    for x in s.idx.values():
      if x['t']!=t or not x['u']: continue
      ix=[[c['n'] for c in s.tabs[t]['cols']].index(n) for n in x['c']]
      ks=[tuple(r[i] for i in ix) for r in rows]; ks=[k for k in ks if None not in k]
      if len(set(ks))!=len(ks): return False
    return True
  def state(s): return {t:(copy.deepcopy(d),s.rows(t)) for t,d in s.tabs.items()},dict(s.views),copy.deepcopy(s.idx)
  def restore(s,st):
    for v in s.views: s.db.execute(f'DROP VIEW {v}')
    for t in list(s.tabs): s.db.execute(f'DROP TABLE {t}')
    s.tabs={}; s.views=dict(st[1])
    for t,(d,rows) in st[0].items(): s.mk(t,d); s.put(t,rows)
    s.idx=copy.deepcopy(st[2])
    for n,x in s.idx.items(): s.db.execute(s.ixsql(n,x))
    for v in s.views.values(): s.db.execute(s.sq(v['sql']))
  def mk(s,t,d):
    s.tabs[t]=d; s.db.execute(f"CREATE TABLE {t} ({', '.join(c['n']+' '+c['t'] for c in d['cols'])})")
  # ---- text noise
  def kw(s,sql):
    return sql
  def emit(s,sql,exp,kind,ordered=True):
    s.out.append(dict(sql=sql,exp=exp,kind=kind,ordered=ordered,tags=sorted(s.tags))); s.tags=set()
  def lit(s,t,null=.08):
    r=s.r
    if r.random()<null: return 'NULL'
    if t==I:
      v=r.choice([0,1,2,3,4,5,7,10,12,25]) if r.random()<.93 else r.choice([2147483647,2147483648,4294967296,3000000000,1099511627776,1125899906842623,98765432109])
      return f'-{v}' if r.random()<.2 and v else str(v)
    return "'"+r.choice(TXT).replace("'","''")+"'"
  # ---- expressions. scope: list of levels, each list of (qual,col,type); amb = names needing qualifier
  def col(s,sc,t):
    lv=0
    if len(sc)>1 and s.r.random()<.45: lv=s.r.randrange(1,len(sc))
    c=[x for x in sc[lv] if x[2]==t]
    if not c: 
      if lv: lv=0; c=[x for x in sc[0] if x[2]==t]
      if not c: return None
    if lv: s.tags.add('correlated')
    x=s.r.choice(c)
    bare=sum(y[1]==x[1] for y in sc[lv])==1 and not any(y[1]==x[1] for l in sc[:lv] for y in l)
    hid=any(y[0]==x[0] for l in sc[:lv] for y in l)
    if hid and not bare: return None
    if x[0] is None: return x[1] if bare else None
    return x[1] if bare and (hid or s.r.random()<.5) else f'{x[0]}.{x[1]}'
  def P(s,e): return f'({e})'
  # returns (text, prec) ; prec 9 atom
  def w(s,ep,need): return ep[0] if ep[1]>=need else f'({ep[0]})'
  def ex(s,sc,t,d,agg=None):
    """agg: inner scope for aggregates when grouped"""
    r=s.r
    if agg is not None and r.random()<(.45 if d else .6):
      a=s.agg(agg,t,d)
      if a: return (a,9)
    if d<=0 or r.random()<.25:
      c=s.col(sc,t) if r.random()<.8 else None
      if c: return (c,9)
      l=s.lit(t); return (l,8 if l[0]=='-' else 9)
    d-=1; e=lambda ty: s.ex(sc,ty,d,agg)
    def lhsok(x): return x
    if t==I:
      k=r.choices(['add','mul','div','neg','len','abs','coal','nullif','case','sub','bool','par'],[5,1,3,1,2,1,2,1,3,2,2,1])[0]
      if k=='add':
        o=r.choice('+-'); b=s.w(e(I),5.5 if True else 5); return (f'{s.w(e(I),5)} {o} {b}',5)
      if k=='mul': return (f"{s.w(e(I),6)} * {r.choice(['2','3','-1'])}",6)
      if k=='div': s.tags.add('div'); return (f"{s.w(e(I),6)} {r.choice('/%')} {s.w(e(I),6.5)}",6)
      if k=='neg':
        b=s.w(e(I),9); return (f'-{b}',8) 
      if k=='len': return (f'LENGTH({e(T)[0]})',9)
      if k=='abs': return (f'ABS({e(I)[0]})',9)
      if k=='bool': return (f'({s.cond(sc,d,agg)[0]})',9)
      if k=='par': return (f'({e(I)[0]})',9)
    else:
      k=r.choices(['cat','up','sub2','coal','nullif','case','sub'],[4,2,2,2,1,3,1])[0]
      if k=='cat':
        s.tags.add('concat'); a=s.w(e(r.choice([I,T,T])),7); b=s.w(e(r.choice([I,T,T])),7.5); return (f'{a} || {b}',7)
      if k=='up': return (f"{r.choice(['UPPER','LOWER'])}({e(T)[0]})",9)
      if k=='sub2': s.tags.add('substr'); return (f'SUBSTR({e(T)[0]}, {r.randint(1,4)}, {r.randint(0,3)})',9)
    if k=='coal': return (f"COALESCE({', '.join(e(t)[0] for _ in range(r.randint(2,3)))})",9)
    if k=='nullif': return (f'NULLIF({e(t)[0]}, {e(t)[0]})',9)
    if k=='case':
      s.tags.add('case')
      if r.random()<.5:
        b=''.join(f' WHEN {s.cond(sc,d,agg)[0]} THEN {e(t)[0]}' for _ in range(r.randint(1,2)))
      else:
        ty=r.choice([I,T]); b=' '+e(ty)[0]+''.join(f' WHEN {e(ty)[0]} THEN {e(t)[0]}' for _ in range(r.randint(1,2)))
      return (f"CASE{b}{' ELSE '+e(t)[0] if r.random()<.6 else ''} END",9)
    if k=='sub':
      x=s.scalar(sc,t,d)
      if x: return (x,9)
    return s.ex(sc,t,0,agg)
  def agg(s,inner,t,d):
    r=s.r; s.tags.add('aggregate'); d=min(d,1)
    if t==I:
      k=r.choice(['COUNT(*)','COUNT','CD','SUM','AVG','MIN','MAX'])
      if k=='COUNT(*)': return k
      if k=='COUNT': return f'COUNT({s.ex(inner,r.choice([I,T]),d)[0]})'
      if k=='CD': s.tags.add('count distinct'); return f'COUNT(DISTINCT {s.ex(inner,r.choice([I,T]),d)[0]})'
      return f'{k}({s.ex(inner,I,d)[0]})'
    return f"{r.choice(['MIN','MAX'])}({s.ex(inner,T,d)[0]})"
  def scalar(s,sc,t,d):
    if s.r.random()>=.06 or len(s.ctes)>1: return s.scalar0(sc,t,d)
    w=s.cte(False)
    try: q=s.scalar0(sc,t,d)
    finally: s.ctes.pop()
    return '('+w+q[1:]
  def scalar0(s,sc,t,d):
    s.tags.add('scalar subquery')
    src,lv=s.frm(1 if s.r.random()<.8 else 2)
    if s.r.random()<.75:
      a=s.agg([lv],t,1); wh=f' WHERE {s.cond([lv]+sc,1)[0]}' if s.r.random()<.75 else ''
      return f'(SELECT {a} FROM {src}{wh})'
    e=s.ex([lv]+sc,t,1)[0]
    wh=f' WHERE {s.cond([lv]+sc,1)[0]}' if s.r.random()<.6 else ''
    # total: order by the value itself
    return f"(SELECT {e} AS v FROM {src}{wh} ORDER BY v{s.r.choice(['',' DESC'])} LIMIT 1)"
  def cond(s,sc,d,agg=None):
    r=s.r
    if d>0 and r.random()<.35:
      k=r.choice(['AND','OR','NOT','AND','OR'])
      a=s.cond(sc,d-1,agg); 
      if k=='NOT': s.tags.add('not'); return (f'NOT {s.w(a,3)}',3)
      b=s.cond(sc,d-1,agg); p=2 if k=='AND' else 1
      return (f'{s.w(a,p)} {k} {s.w(b,p+.5)}',p)
    dd=min(d,1); ty=r.choice([I,I,T]); e=lambda t=ty: s.w(s.ex(sc,t,dd,agg),5)
    n='NOT ' if r.random()<.35 else ''
    k=r.choices(['cmp','null','in','btw','like','insub','exists','intx'],[8,2,2,2,2,2 if d else 0,2 if d else 0,1])[0]
    if k=='cmp': return (f"{e()} {r.choice(['=','<>','!=','<','<=','>','>=','='])} {e()}",4)
    if k=='null': s.tags.add('is null'); return (f'{e()} IS {n}NULL',4)
    if k=='in': s.tags.add('in list'); return (f"{e()} {n}IN ({', '.join(s.ex(sc,ty,0,agg)[0] for _ in range(r.randint(1,4)))})",4)
    if k=='btw': s.tags.add('between'); return (f'{e()} {n}BETWEEN {e()} AND {e()}',4)
    if k=='like':
      s.tags.add('like'); p=r.choice(['a%','%b','_','%','_b%','%B%','a_','','%a%b%','%-%',"%'%",'__']).replace("'","''"); return (f"{e(T)} {n}LIKE '{p}'",4)
    if k=='intx': return s.ex(sc,I,0,agg)
    src,lv=s.frm(1); nsc=[lv]+sc
    wh=f' WHERE {s.cond(nsc,d-1)[0]}' if r.random()<.8 else ''
    if k=='insub': s.tags.add('in subquery'); return (f'{e()} {n}IN (SELECT {s.ex(nsc,ty,dd)[0]} FROM {src}{wh})',4)
    s.tags.add('exists')
    return (f"{'NOT ' if n else ''}EXISTS (SELECT {r.choice(['1','*'])} FROM {src}{wh})", 3 if n else 9)
  # ---- FROM
  def src(s,derive=True):
    s.n+=1; a=f"{s.r.choice('pqrst')}{s.n}"
    if derive and s.r.random()<.18:
      s.tags.add('derived table'); q,cols=s.core(1,alias=True)
      return f'({q}) AS {a}',[(a,c,t) for c,t in cols]
    t,C=s.pick()
    return f"{t} {s.r.choice(['','AS '])}{a}",[(a,c,y) for c,y in C]
  def frm(s,n):
    if n==1 and s.r.random()<.5:
      # unaliased
      t,C=s.pick(); return t,[(t,c,y) for c,y in C]
    x,lv=s.src()
    for _ in range(n-1):
      y,l2=s.src(); k=s.r.choices([',','CROSS JOIN','JOIN','INNER JOIN','LEFT JOIN','LEFT OUTER JOIN'],[1,1,4,1,4,1])[0]
      # SQLite binds ',' like JOIN, left-associative
      lv=lv+l2
      if k==',': x+=f', {y}'
      elif k=='CROSS JOIN': x+=f' CROSS JOIN {y}'
      else:
        if 'LEFT' in k: s.tags.add('left join')
        a=s.r.choice([z for z in lv if z not in l2]); m=[z for z in l2 if z[2]==a[2]]
        if m and s.r.random()<.8:
          b=s.r.choice(m); on=f'{a[0]}.{a[1]} = {b[0]}.{b[1]}'
          if s.r.random()<.3: on+=f' AND {s.w(s.cond([lv+[(z[0]+'__x',z[1],'?') for z in lv]],0),2.5)}'
        else: on=s.cond([lv+[(z[0]+'__x',z[1],'?') for z in lv]],1)[0]
        x+=f' {k} {y} ON {on}'
    return x,lv
  def core(s,d,alias=False,types=None,noord=True):
    """SELECT core; returns text, [(name,type)]"""
    r=s.r
    src,lv=s.frm(r.choices([1,2,3],[6,4,1])[0] if d>0 else 1); sc=[lv]
    wh=f' WHERE {s.cond(sc,2)[0]}' if r.random()<.6 else ''
    grouped=r.random()<.35; g=hv=''; isc=sc; ag=None
    if grouped:
      s.tags.add('grouped'); ag=sc
      if r.random()<.75:
        gc=r.sample(lv,min(len(lv),r.randint(1,2))); gt=[]; keep=[]
        for c in gc:
          b=sum(y[1]==c[1] for y in lv)==1
          gt.append(c[1] if b and r.random()<.5 else f'{c[0]}.{c[1]}')
        g=' GROUP BY '+', '.join(gt); isc=[[(c[0],c[1],c[2]) for c in gc]]
        # a bare name must be unique over the whole level
        s_lv=lv; isc=[[c for c in gc]]
        if any(sum(y[1]==c[1] for y in lv)>1 for c in gc): isc=[[(c[0],c[1],c[2]) for c in gc]+[]] ; s.noamb=False
      else: isc=[[]]; s.tags.add('no group by')
      if r.random()<.35: s.tags.add('having'); hv=' HAVING '+s.cqual(isc,lv,lambda z:s.cond(z,1,ag)[0])
    n=len(types) if types else r.randint(1,4); items=[]; cols=[]
    if not grouped and not types and not alias and r.random()<.12:
      items=['*']; cols=[(c[1],c[2]) for c in lv]
    else:
      for i in range(n):
        t=types[i] if types else r.choice([I,T]); 
        if r.random()<.09:
          e=s.win(isc,lv,grouped,ag,t); nm='?'
          if alias or r.random()<.6: nm=f'c{i+1}'; e+=r.choice([' AS ',' '])+nm
          items.append(e); cols.append((nm,t)); continue
        e=s.cqual(isc,lv,lambda z:s.ex(z,t,r.randint(0,2),ag)[0]) if grouped else s.ex(sc,t,r.randint(0,2))[0]
        nm=e.split('.')[-1] if all(ch.isalnum() or ch in '_.' for ch in e) and not e[0].isdigit() and e!='NULL' else '?'
        if alias or e[0]=='(' or r.random()<.5: nm=f'c{i+1}'; e+=r.choice([' AS ',' '])+nm
        items.append(e); cols.append((nm,t))
    di='DISTINCT ' if r.random()<.15 else ''
    if di: s.tags.add('distinct')
    s.last=dict(isc=isc,ag=ag,lv=lv,di=bool(di),grouped=grouped)
    return f"SELECT {di}{', '.join(items)} FROM {src}{wh}{g}{hv}",cols
  def win(s,isc,lv,grouped,ag,t):
    """a window function of type t, sometimes inside a larger expression"""
    r=s.r; s.tags.add('window'); sc=isc if grouped else [lv]
    e=lambda ty,d=1: s.cqual(isc,lv,lambda z:s.ex(z,ty,d,ag)[0]) if grouped else s.ex(sc,ty,d)[0]
    al=[f'{c[0]}.{c[1]}' if c[0] else c[1] for c in (isc[0] if grouped else lv) if c[2]!='?']
    k=r.choice(['ROW_NUMBER','RANK','DENSE_RANK','NTILE','LAG','LEAD','FIRST_VALUE','LAST_VALUE','COUNT','SUM','AVG','MIN','MAX','SUM','COUNT']) if t==I else r.choice(['LAG','LEAD','FIRST_VALUE','LAST_VALUE','MIN','MAX'])
    s.tags.add('w '+k)
    if k in('ROW_NUMBER','RANK','DENSE_RANK'): f=k+'()'
    elif k=='NTILE': f=f'NTILE({r.randint(1,5)})'
    elif k in('LAG','LEAD'):
      f=f'{k}({e(t)}'
      if r.random()<.6: f+=f', {r.randint(0,3)}'+(f', {e(t,0)}' if r.random()<.6 else '')
      f+=')'
    elif k=='COUNT': f='COUNT(*)' if r.random()<.4 else f'COUNT({e(r.choice([I,T]))})'
    else: f=f'{k}({e(t)})'
    o=[]
    if r.random()<.55: o.append('PARTITION BY '+', '.join(r.choice(al) if al and r.random()<.7 else e(r.choice([I,T])) for _ in range(r.choice([1,1,2]))))
    frame=''
    if r.random()<.4:
      B=['UNBOUNDED PRECEDING','P','CURRENT ROW','F','UNBOUNDED FOLLOWING']; i=r.randint(0,3); j=r.randint(max(i,1),4)
      b=lambda x: f"{r.randint(0,3)} {'PRECEDING' if x=='P' else 'FOLLOWING'}" if len(x)==1 else x
      frame=f'ROWS BETWEEN {b(B[i])} AND {b(B[j])}'; s.tags.add('frame')
    need=frame or k in('ROW_NUMBER','NTILE','LAG','LEAD','FIRST_VALUE','LAST_VALUE')
    keys=[r.choice(al) if al and r.random()<.6 else e(r.choice([I,T])) for _ in range(r.choice([1,1,2]))] if need or r.random()<.7 else []
    if need: r.shuffle(al); keys+=al
    if keys: o.append('ORDER BY '+', '.join(x+r.choice(['',' ASC',' DESC']) for x in keys))
    if frame: o.append(frame)
    f=f"{f} OVER ({' '.join(o)})"
    if r.random()<.3:
      f=r.choice([f'COALESCE({f}, {s.lit(t,0)})',f"CASE WHEN {f} IS NULL THEN {s.lit(t,0)} ELSE {s.lit(t,0)} END"]+([f'{f} - {r.randint(1,3)}',f'({f} > {r.randint(0,4)})'] if t==I else [f"{f} || '!'",f'UPPER({f})']))
    return f
  def cqual(s,isc,lv,f):
    # force qualifiers for grouped columns whose bare name is ambiguous in the full level
    amb=[c for c in isc[0] if sum(y[1]==c[1] for y in lv)>1]
    if not amb: return f(isc)
    z=[[c for c in isc[0]]+[(c[0]+'__x',c[1],'?') for c in amb]]
    return f(z)
  def cte(s,top=True):
    """opens a WITH list; the caller pops s.ctes"""
    r=s.r; here={}; s.ctes.append(here); parts=[]; rec=False
    for _ in range(r.choice([1,1,2,3]) if top else 1):
      s.n+=1; free=[t for t in s.tabs if t not in here and not any(re.search(rf'\b{t}\b',x) for x in parts)]
      nm=r.choice(free) if free and r.random()<.12 else f"{r.choice('uvw')}{s.n}"
      if r.random()<.3: q,cols=s.recursive(nm); rec=True
      else:
        q,cols=s.core(0 if r.random()<.5 else 1,alias=True); 
        if r.random()<.25: q+=f' ORDER BY {", ".join(str(i+1) for i in range(len(cols)))} LIMIT {r.randint(1,4)}'
      cl=''
      if r.random()<.35:
        if 'n' != cols[0][0]: cols=[(f'k{i+1}',t) for i,(c,t) in enumerate(cols)]
        cl=f" ({', '.join(c for c,_ in cols)})"
      parts.append(f"{nm}{cl} AS ({q})"); here[nm]=cols
      # SQLite does not check a name that is never used, the spec does
      s.q(s.sq(f"WITH RECURSIVE {', '.join(parts)} SELECT 1 FROM {nm} LIMIT 1")) if len(s.ctes)==1 else s.nested(parts,nm)
    return f"WITH {'RECURSIVE ' if rec or r.random()<.1 else ''}{', '.join(parts)} "
  def nested(s,parts,nm):
    outer=[f"{n} AS (SELECT {', '.join(('1' if t==I else chr(39)*2)+' AS '+c for c,t in C)})" for l in s.ctes[:-1] for n,C in l.items()]
    s.q(s.sq(f"WITH {', '.join(outer)} SELECT (WITH RECURSIVE {', '.join(parts)} SELECT 1 FROM {nm} LIMIT 1)"))
  def recursive(s,nm):
    r=s.r; s.tags.add('recursive'); u=r.choice(['UNION','UNION ALL']); k=r.random(); d=s.rel(); s.n+=1; a=f'z{s.n}'
    T=[(t,[c for c,y in C if y==I],C) for t,C in d.items() if t!=nm and any(y==I for _,y in C)]
    if k<.35 or not T: 
      q=f"SELECT {s.lit(I,0)} AS n, {s.lit(T_,0)} AS p {u} SELECT n + {r.randint(1,3)}, p || {r.choice(['n',chr(39)+'x'+chr(39),'LENGTH(p)'])} FROM {nm} WHERE n < {r.randint(3,12)}"
      return q,[('n',I),('p',T_)]
    t,ic,C=r.choice(T); i=r.choice(ic)
    if k<.55: return f"SELECT {i} AS n FROM {t} UNION SELECT (n * {r.randint(1,3)} + {r.randint(0,4)}) % {r.choice([5,7,9])} FROM {nm}{r.choice(['',' WHERE n IS NOT NULL',f' {a} WHERE {a}.n < 6'])}",[('n',I)]
    j=r.choice(ic); cnd=f'{a}.{j} = {nm}.n + {r.randint(1,2)}' if r.random()<.6 else f'{a}.{j} {r.choice(["<",">"])} {nm}.n'
    jn=f"{nm} JOIN {t} {a} ON {cnd}" if r.random()<.7 else f"{t} {a}, {nm}"
    wh=f'{nm}.d < {r.randint(1,2)}'+('' if 'JOIN' in jn else f' AND {cnd}')
    return f"SELECT {i} AS n, 0 AS d FROM {t} {u} SELECT {a}.{i}, d + 1 FROM {jn} WHERE {wh}",[('n',I),('d',I)]
  def query(s):
    if s.r.random()>=.25: return s.query0()
    w=s.cte()
    try: q,o=s.query0()
    finally: s.ctes.pop()
    return w+q,o
  def query0(s):
    r=s.r; k=r.random()
    if k<.03: 
      e=s.ex([[]],r.choice([I,T]),3)[0]; return f'SELECT {e} AS v',True
    if k<.17:
      s.tags.add('set operation'); ty=[r.choice([I,T]) for _ in range(r.randint(1,3))]
      q,cols=s.core(0,alias=True,types=ty)
      for _ in range(r.randint(1,2)): q+=f" {r.choice(['UNION','UNION ALL','EXCEPT','INTERSECT'])} {s.core(0,types=ty)[0]}"
      dist=True
    else: q,cols=s.core(1); dist=s.last['di']
    if r.random()<.45: return q,False
    s.tags.add('order by'); keys=[]
    nm=[c[0] for c in cols]
    L=s.last
    if not dist and r.random()<.4:
      e=(s.win(L['isc'],L['lv'],L['grouped'],L['ag'],I),9) if r.random()<.15 else s.cqual(L['isc'],L['lv'],lambda z:s.ex(z,r.choice([I,T]),1,L['ag'])) if L['grouped'] else s.ex([L['lv']],r.choice([I,T]),1)
      # a bare name or number would mean an output column
      t=e[0]
      if not (t.lower() in nm or t.strip('()- ').isdigit() or t=='NULL' or (len(nm)and any(x!='?' and x in t.replace('(',' ').replace(')',' ').replace(',',' ').split() for x in nm))): keys.append(t); s.tags.add('order by expression')
    idx=list(range(len(cols))); r.shuffle(idx)
    for i in idx:
      if nm[i]!='?' and nm.count(nm[i])==1 and r.random()<.5: keys.append(nm[i])
      else: keys.append(str(i+1))
    keys=[x+r.choice(['',' ASC',' DESC']) for x in keys]
    q+=' ORDER BY '+', '.join(keys)
    if r.random()<.35:
      s.tags.add('limit'); q+=f' LIMIT {r.randint(0,6)}'
      if r.random()<.5: q+=f' OFFSET {r.randint(0,4)}'
    return q,True
  # ---- rendering results
  def sq(s,sql): # AVG -> integer division
    out='';i=0
    while True:
      j=sql.find('AVG(',i)
      if j<0: return out+sql[i:]
      k=j+4;dep=1;st=False
      while dep:
        ch=sql[k]
        if ch=="'": st=not st
        elif not st: dep+= (ch=='(')-(ch==')')
        k+=1
      a=s.sq(sql[j+4:k-1]); w=''
      if sql.startswith(' OVER (',k):
        m=k+7;dep=1;st=False
        while dep:
          ch=sql[m]
          if ch=="'": st=not st
          elif not st: dep+= (ch=='(')-(ch==')')
          m+=1
        w=s.sq(sql[k:m]); k=m
      out+=sql[i:j]+f'(SUM({a}){w}/COUNT({a}){w})'; i=k
  def big(s,rows): return any(isinstance(v,int) and abs(v)>=2**50 or isinstance(v,float) for r in rows for v in r)  # room for *3 and + at depth 2 without overflow
  def noise(s,sql):
    r=s.r
    if r.random()<.25:
      o='';st=False
      for ch in sql:
        if ch=="'": st=not st
        o+= ch if st else (ch.lower() if r.random()<.8 else ch.upper())
      sql=o
    if r.random()<.15:
      st=False;o=''
      for ch in sql:
        if ch=="'": st=not st
        o+= ('\n  ' if r.random()<.3 else (' -- note; it\'s\n' if r.random()<.05 else ' ')) if ch==' ' and not st else ch
      sql=o
    return sql
  def sel(s):
    for _ in range(50):
      s.tags=set()
      try:
        q,o=s.query(); cur=s.db.execute(s.sq(q)); rows=[tuple(x) for x in cur.fetchall()]; cols=[c[0].lower() for c in cur.description]
      except (IndexError,ValueError): s.ctes=[]; continue
      except sqlite3.OperationalError as x: s.ctes=[]; MSG[re.sub(r': \w+','',str(x))]+=1; continue
      if s.big(rows) or len(rows)>60: continue
      if not rows and s.r.random()<.75: continue
      hdr=[c if re.fullmatch(r'[a-z_]\w*',c) and c!='null' else '?' for c in cols]
      s.emit(s.noise(q),['|'.join(hdr)]+['|'.join('NULL' if v is None else str(v) for v in x) for x in rows]+[f'({len(rows)} rows)'],'select',o); return
  # ---- statements
  def create(s):
    r=s.r; names=[t for t in ['items','users','orders','tags','logs'] if t not in s.tabs]
    if not names: return
    t=r.choice(names); k=r.randint(2,4); cn=r.sample(['id','name','qty','kind','note','ref'],k); cols=[];txt=[]
    for i,c in enumerate(cn):
      ty=r.choice([I,T]) if i else I; pk=i==0 and r.random()<.5; nn=r.random()<.12; uq=r.random()<.12; df=None; p=[]
      if pk: p.append('PRIMARY KEY')
      if nn: p.append('NOT NULL')
      if uq: p.append('UNIQUE')
      if r.random()<.25: df=s.lit(ty,0); p.append('DEFAULT '+df)
      r.shuffle(p); txt.append(' '.join([c,ty]+p)); cols.append(dict(n=c,t=ty,nn=nn or pk,uq=uq or pk,df=df))
    s.mk(t,dict(cols=cols)); s.emit(s.noise(f"CREATE TABLE {t} ({', '.join(txt)})"),['ok'],'create')
  def insert(s,many=None):
    r=s.r; t=r.choice(list(s.tabs)); C=s.tabs[t]['cols']; old=s.rows(t)
    idx=list(range(len(C)))
    if r.random()<.4: idx=r.sample(idx,r.randint(1,len(C))) 
    cl=f" ({', '.join(C[i]['n'] for i in idx)})" if idx!=list(range(len(C))) or r.random()<.2 else ''
    if old and r.random()<.15 and not many:
      s.tags.add('insert select'); q,_=s.core(0,types=[C[i]['t'] for i in idx]); body=' '+q; vals=s.q(s.sq(q))
      if len(vals)>25 or s.big(vals): s.tags=set(); return
    else:
      rows=[]
      for _ in range(many or r.randint(1,4)):
        v=[]
        for i in idx:
          c=C[i]
          if c['uq'] and c['t']==I and r.random()<.93: s.n+=1; v.append(str(s.n%97 if r.random()<.5 else s.n))
          elif r.random()<.12: v.append(s.ex([[]],c['t'],2)[0])
          else: v.append(s.lit(c['t'],.02 if c['nn'] else .15))
        rows.append('('+', '.join(v)+')')
      body=' VALUES '+', '.join(rows); vals=[s.q(s.sq(f'SELECT {x[1:-1]}'))[0] for x in rows]
      if s.big(vals): s.tags=set(); return
    full=[]
    for v in vals:
      f=[s.q('SELECT '+c['df'])[0][0] if c['df'] else None for c in C]
      for i,x in zip(idx,v): f[i]=x
      full.append(tuple(f))
    sql=s.noise(f'INSERT INTO {t}{cl}{body}')
    if s.ok_rows(t,old+full): s.put(t,old+full); s.emit(sql,[f'inserted {len(full)}'],'insert')
    else: s.emit(sql,['error: constraint'],'constraint')
  def view(s):
    r=s.r
    if s.views and r.random()<.35:
      v=r.choice(list(s.views)); s.dropview(v); return
    nm=[v for v in ['v_one','v_two','big','totals'] if v not in s.views]
    if not nm: return
    v=r.choice(nm); s.tags=set(); q=''
    if r.random()<.2: q=s.cte(); 
    try: b,cols=s.core(1,alias=True)
    finally: 
      if q: s.ctes.pop()
    q+=b; cl=''
    if r.random()<.3: cols=[(f'm{i+1}',t) for i,(c,t) in enumerate(cols)]; cl=f" ({', '.join(c for c,_ in cols)})"
    sql=f'CREATE VIEW {v}{cl} AS {q}'
    rows=s.q(s.sq(q))
    if len(rows)>40 or s.big(rows): return
    s.db.execute(s.sq(sql)); s.views[v]=dict(cols=cols,sql=sql); s.emit(s.noise(sql),['ok'],'view')
  def dropview(s,v):
    dep=s.deps(v); s.db.execute(f'DROP VIEW {v}'); del s.views[v]; s.emit(f'DROP VIEW {v}',['ok'],'view'); s.orphans(dep)
  def deps(s,n): return [v for v,x in s.views.items() if v!=n and re.search(rf'\b{n}\b',x['sql'])]
  def orphans(s,dep):
    # a broken view answers with an error until it is dropped
    for v in dep:
      if v in s.views:
        names=s.rel(); body=s.views[v]['sql']
        try: s.db.execute(f'SELECT * FROM {v}'); alive=True
        except sqlite3.OperationalError: alive=False
        if not alive: s.tags={'err view'}; s.emit(f'SELECT 1 FROM {v}',['error: table'],'error')
        s.dropview(v)
  def update(s):
    r=s.r; t=r.choice(list(s.tabs)); C=s.tabs[t]['cols']; lv=[[(t,c['n'],c['t']) for c in C]]
    ix=r.sample(range(len(C)),r.randint(1,min(2,len(C)))); es=[]
    for i in ix:
      if C[i]['uq'] and C[i]['t']==I and r.random()<.8: es.append(f"{C[i]['n']} + {r.randint(1,3)}")
      else: es.append(s.ex(lv,C[i]['t'],2)[0])
    wh=s.cond(lv,2)[0] if r.random()<.75 else None
    res=s.q(s.sq(f"SELECT rowid, {', '.join(es)} FROM {t}"+(f' WHERE {wh}' if wh else '')))
    if s.big(res): s.tags=set(); return
    al={x[0]:x[1:] for x in res}; new=[]
    for x in s.q(f'SELECT rowid,* FROM {t} ORDER BY rowid'):
      y=list(x[1:])
      if x[0] in al:
        for i,v in zip(ix,al[x[0]]): y[i]=v
      new.append(tuple(y))
    sql=s.noise(f"UPDATE {t} SET {', '.join(C[i]['n']+' = '+e for i,e in zip(ix,es))}"+(f' WHERE {wh}' if wh else ''))
    if s.ok_rows(t,new): s.put(t,new); s.emit(sql,[f'updated {len(res)}'],'update')
    else: s.emit(sql,['error: constraint'],'constraint')
  def delete(s):
    r=s.r; t=r.choice(list(s.tabs)); lv=[[(t,c['n'],c['t']) for c in s.tabs[t]['cols']]]; n=len(s.rows(t))
    for _ in range(6):
      s.tags=set(); wh=s.cond(lv,2)[0]; ids={x[0] for x in s.q(s.sq(f'SELECT rowid FROM {t} WHERE {wh}'))}
      if len(ids)<=max(1,n//2): break
    else: return
    s.put(t,[x[1:] for x in s.q(f'SELECT rowid,* FROM {t} ORDER BY rowid') if x[0] not in ids])
    s.emit(s.noise(f'DELETE FROM {t} WHERE {wh}'),[f'deleted {len(ids)}'],'delete')
  def ixsql(s,n,x): return f"CREATE {'UNIQUE ' if x['u'] else ''}INDEX {n} ON {x['t']} ({', '.join(x['c'])})"
  def index(s):
    r=s.r
    if s.idx and r.random()<.3:
      n=r.choice(list(s.idx)); s.db.execute(f'DROP INDEX {n}'); del s.idx[n]; s.emit(s.noise(f'DROP INDEX {n}'),['ok'],'index'); return
    nm=[n for n in ['ix_a','ix_b','ix_c','by_kind','k2'] if n not in s.idx]
    if not nm: return
    n=r.choice(nm); t=r.choice(list(s.tabs)); C=[c['n'] for c in s.tabs[t]['cols']]
    x=dict(t=t,c=r.sample(C,r.choice([1,1,1,2,2,3]) if len(C)>2 else r.randint(1,len(C))),u=r.random()<.35)
    old=s.idx; s.idx={**old,n:x}; ok=s.ok_rows(t,s.rows(t)); sql=s.noise(s.ixsql(n,x))
    if not ok: s.idx=old; s.tags={'err index unique'}; s.emit(sql,['error: constraint'],'constraint'); return
    s.db.execute(s.ixsql(n,x)); s.tags.add('index'+(' unique' if x['u'] else '')); s.emit(sql,['ok'],'index')
  def dump(s,t):
    C=s.tabs[t]['cols']; rows=s.rows(t)
    s.emit(f'SELECT * FROM {t}',['|'.join(c['n'] for c in C)]+['|'.join('NULL' if v is None else str(v) for v in x) for x in rows]+[f'({len(rows)} rows)'],'state',False)
  def bad(s):
    r=s.r; t=r.choice(list(s.tabs)); C=s.tabs[t]['cols']; c=r.choice(C); n=c['n']; o="'x'" if c['t']==I else '5'; i=C[0]['n']; n2=C[1]['n']; L=len(C)
    nr=len(s.rows(t)); E=[
     ('table',f'SELECT * FROM nosuch'),('table',f'SELECT zz.{n} FROM {t}'),('table',f'SELECT zz.* FROM {t}'),('table',f'CREATE TABLE {t} (a INT)'),('table','DROP TABLE nosuch'),('table',f'SELECT {t}.{n} FROM {t} AS al'),('table',f'SELECT (SELECT MAX(a) FROM nosuch) FROM {t}'),('table','DELETE FROM nosuch'),
     ('column',f'SELECT nope FROM {t}'),('column',f'SELECT {n} FROM {t} a, {t} b'),('column',f'UPDATE {t} SET nope = 1'),('column',f'SELECT a.nope FROM {t} a'),('column',f'INSERT INTO {t} (nope) VALUES (1)'),('column',f'SELECT 1 FROM {t} WHERE EXISTS (SELECT 1 FROM {t} x WHERE nope = 1)'),('column','SELECT nope'),('column',f'SELECT a.{n} FROM {t} a JOIN {t} b ON {n} = b.{n}'),
     ('type',f'SELECT * FROM {t} WHERE {n} = {o}'),('type',f"SELECT {i} + 'a' FROM {t}"),('type',f'SELECT 1 FROM {t} WHERE {n} IN ({o}, NULL)'),('type',f'SELECT {n} FROM {t} UNION SELECT {o}'),('type',f'UPDATE {t} SET {n} = {o} WHERE 0'),('type',f'SELECT LENGTH({i}) FROM {t}'),('type',f'SELECT COALESCE({n}, {o}) FROM {t}'),('type',f'SELECT CASE WHEN 1 THEN {n} ELSE {o} END FROM {t}'),('type',f"SELECT 1 FROM {t} WHERE 'a'"),('type',f'SELECT SUM(UPPER(\'a\')) FROM {t}'),('type',f"SELECT 1 WHERE 0 AND 1 = 'a'"),('type',f'SELECT {i} LIKE \'a\' FROM {t}'),('type',f'SELECT {i} FROM {t} WHERE {n} BETWEEN {o} AND NULL'),('type',f'SELECT {n} FROM {t} WHERE {n} IN (SELECT {o} FROM {t})'),
     ('aggregate',f'SELECT {n} FROM {t} WHERE COUNT(*) > 1'),('aggregate',f'SELECT {n}, COUNT(*) FROM {t}'),('aggregate',f'SELECT {n2} FROM {t} GROUP BY {i}'),('aggregate',f'SELECT SUM(COUNT(*)) FROM {t}'),('aggregate',f'SELECT {i} FROM {t} GROUP BY {i} ORDER BY LENGTH({n2} || 1)'),('aggregate',f'SELECT {i} FROM {t} HAVING 1'),('aggregate',f'SELECT COUNT(*) FROM {t} HAVING {i} > 0'),
     ('arity',f'SELECT {i} FROM {t} UNION SELECT {i}, {i} FROM {t}'),('arity',f"INSERT INTO {t} VALUES ({', '.join(['NULL']*(L+1))})"),('arity',f'SELECT {i} FROM {t} ORDER BY 2'),('arity',f'SELECT {i} IN (SELECT * FROM {t}) FROM {t}'),('arity',f"SELECT LENGTH('a', 'b')"),('arity',f'SELECT (SELECT {i}, {i} FROM {t})'),('arity',f'INSERT INTO {t} ({i}) SELECT {i}, {i} FROM {t}'),('arity','SELECT COALESCE(1)'),
     ('syntax',f'SELECT FROM {t}'),('syntax',f'SELECT {n} FROM {t} WHERE'),('syntax',f'SELECT ({n} FROM {t}'),('syntax',f'SELEC {n} FROM {t}'),('syntax',f'SELECT {n}, FROM {t}'),('syntax',f'INSERT INTO {t} VALUES 1'),('syntax',f'SELECT {n} FROM {t} LIMIT'),('syntax',f'UPDATE {t} {n} = 1'),('syntax',f'SELECT 1 +'),('syntax',f'SELECT CASE END FROM {t}'),('syntax',f'SELECT {n} FROM {t} ORDER {n}'),('syntax','SELECT 1 2'),('syntax',f'CREATE TABLE q (a FLOAT)'),('syntax',f'DELETE {t}'),('syntax',f'SELECT {n} FROM {t} JOIN {t} b'),
    ]
    E+=[('table',f'WITH w AS (SELECT 1 AS x), w AS (SELECT 2 AS x) SELECT x FROM w'),('table',f'WITH w AS (SELECT x FROM w) SELECT x FROM w'),('table',f'CREATE VIEW {t} AS SELECT 1 AS x'),('table',f'DROP VIEW {t}'),('table','CREATE VIEW vbad AS SELECT * FROM nosuch'),('table','SELECT (WITH w AS (SELECT 1 AS x) SELECT x FROM w) FROM w'),
     ('column',f'WITH w (x) AS (SELECT {i} FROM {t}) SELECT {i} FROM w'),('column',f'SELECT (WITH w AS (SELECT {i} AS x) SELECT x FROM w) FROM {t}'),('column',f'CREATE VIEW vbad AS SELECT nope FROM {t}'),
     ('arity',f'WITH w (x, y) AS (SELECT {i} FROM {t}) SELECT x FROM w'),('arity',f'CREATE VIEW vbad (x) AS SELECT {i}, {i} FROM {t}'),('arity','WITH RECURSIVE w (x) AS (SELECT 1 UNION ALL SELECT x, x FROM w) SELECT x FROM w'),
     ('type',f"WITH w AS (SELECT 1 + 'a' AS x) SELECT 1"),('type',"WITH RECURSIVE w (x) AS (SELECT 1 UNION ALL SELECT 'a' FROM w WHERE x < 1) SELECT x FROM w"),('type',f"WITH w AS (SELECT {i} AS x FROM {t}) SELECT x || 'a' + 1 FROM w"),
     ('aggregate',f'CREATE VIEW vbad AS SELECT {n}, COUNT(*) AS k FROM {t}'),
     ('syntax',f'WITH w AS SELECT 1 SELECT 1'),('syntax',f'WITH w AS (SELECT 1)'),('syntax',f'SELECT 1 UNION WITH w AS (SELECT 1) SELECT 1'),('syntax',f'CREATE VIEW vbad SELECT 1'),('syntax','WITH RECURSIVE SELECT 1')]
    E+=[('aggregate',f'SELECT 1 FROM {t} WHERE ROW_NUMBER() OVER () = 1'),('aggregate',f'SELECT COUNT(*) FROM {t} GROUP BY {i} HAVING RANK() OVER (ORDER BY {i}) = 1'),('aggregate',f'SELECT SUM(COUNT(*) OVER ()) FROM {t}'),('aggregate',f'SELECT LAG(ROW_NUMBER() OVER ()) OVER () FROM {t}'),('aggregate',f'SELECT RANK() OVER (ORDER BY RANK() OVER ()) FROM {t}'),('aggregate',f'SELECT COUNT(*), LAG({n}) OVER (ORDER BY 1) FROM {t}'),
     ('arity',f'SELECT ROW_NUMBER(1) OVER () FROM {t}'),('arity',f'SELECT LAG() OVER (ORDER BY {i}) FROM {t}'),('arity',f'SELECT FIRST_VALUE({i}, {i}) OVER () FROM {t}'),('arity',f'SELECT LEAD({i}, 1, {i}, 2) OVER (ORDER BY {i}) FROM {t}'),
     ('type',f"SELECT SUM('a') OVER () FROM {t}"),('type',f'SELECT LAG({n}, 1, {o}) OVER (ORDER BY {i}) FROM {t}'),('type',f"SELECT RANK() OVER (ORDER BY {i} + 'a') FROM {t}"),
     ('column',f'SELECT {i} AS zz1, RANK() OVER (ORDER BY zz1) FROM {t}'),('column',f'SELECT COUNT(*) OVER (PARTITION BY nope) FROM {t}'),
     ('syntax',f'SELECT ROW_NUMBER() FROM {t}'),('syntax',f'SELECT ABS({i}) OVER () FROM {t}'),('syntax',f'SELECT COUNT(DISTINCT {i}) OVER () FROM {t}'),('syntax',f'SELECT RANK() OVER FROM {t}'),('syntax',f'SELECT LAG({i}, {i}) OVER (ORDER BY {i}) FROM {t}'),('syntax',f'SELECT SUM({i}) OVER (ORDER BY {i} ROWS 1 PRECEDING AND CURRENT ROW) FROM {t}'),('syntax',f'SELECT SUM({i}) OVER (ORDER BY {i} PARTITION BY {i}) FROM {t}')]
    if s.views:
      v=r.choice(list(s.views)); E+=[('table',f'DROP TABLE {v}'),('table',f'DELETE FROM {v}'),('table',f'CREATE TABLE {v} (a INT)'),('table',f'CREATE VIEW {v} AS SELECT 1 AS x'),('table',f'INSERT INTO {v} SELECT * FROM {v}'),('table',f'UPDATE {v} SET {s.views[v]["cols"][0][0]} = NULL')]*2
    ix=list(s.idx) or ['ix_zz']; E+=[('table',f'CREATE INDEX {t} ON {t} ({n})'),('table',f'CREATE INDEX ix_new ON nosuch ({n})'),('table','DROP INDEX nosuch'),('table',f'DROP INDEX {t}'),('column',f'CREATE INDEX ix_new ON {t} (nope)'),('column',f'CREATE UNIQUE INDEX ix_new ON {t} ({n}, nope)'),
     ('syntax',f'CREATE INDEX ON {t} ({n})'),('syntax',f'CREATE INDEX ix_new {t} ({n})'),('syntax',f'CREATE INDEX ix_new ON {t} ()'),('syntax',f'CREATE INDEX ix_new ON {t}'),('syntax','DROP INDEX'),('syntax',f'CREATE UNIQUE ix_new ON {t} ({n})')]
    if s.idx: q=r.choice(ix); E+=[('table',f'CREATE INDEX {q} ON {t} ({n})'),('table',f'DROP TABLE {q}'),('table',f'DROP VIEW {q}'),('table',f'CREATE TABLE {q} (a INT)')]*2
    if s.views: E+=[('table',f'CREATE INDEX ix_new ON {r.choice(list(s.views))} (x)')]
    if nr>1: E+=[('cardinality',f'SELECT (SELECT {n} FROM {t})')]*3+[('cardinality',f'UPDATE {t} SET {n} = (SELECT {n} FROM {t})')]*2
    E+=[('transaction','BEGIN')]*3 if s.snap is not None else [('transaction',r.choice(['COMMIT','ROLLBACK']))]*3
    ks=sorted({k for k,_ in E}); k=r.choice(ks); q=r.choice([q for kk,q in E if kk==k]); s.tags={'err '+k}
    s.emit(s.noise(q) if k!='syntax' else q,[f'error: {k}'],'error')
  def txn(s):
    if s.snap is None:
      s.snap=s.state(); s.emit('BEGIN',['ok'],'txn')
    elif s.r.random()<.35: s.snap=None; s.emit('COMMIT',['ok'],'txn')
    else:
      s.restore(s.snap); s.snap=None; s.emit('ROLLBACK',['ok'],'txn')
      for t in s.tabs: s.dump(t)
  def run(s,n):
    for _ in range(s.r.randint(2,3)): s.create()
    for _ in range(3):
      try: s.insert(s.r.randint(3,6))
      except sqlite3.OperationalError: s.tags=set(); s.ctes=[]
    while len(s.out)<n:
      k=s.r.choices(['sel','ins','upd','del','bad','txn','create','drop','view','index'],[60,7,7,4,14,3,1,1,5,4])[0]
      s.ctes=[]
      try: s.step(k)
      except sqlite3.OperationalError as x: MSG['dml '+re.sub(r': \w+','',str(x))]+=1; s.tags=set()
    for t in s.tabs: s.dump(t)
    return s.out
  def step(s,k):
      if k=='sel': s.sel()
      elif k=='ins': s.insert()
      elif k=='upd': s.update()
      elif k=='del': s.delete()
      elif k=='bad': s.bad()
      elif k=='txn': s.txn()
      elif k=='create': s.create()
      elif k=='view': s.view()
      elif k=='index': s.index()
      elif len(s.tabs)>2:
        t=s.r.choice(list(s.tabs)); dep=s.deps(t); s.db.execute(f'DROP TABLE {t}'); del s.tabs[t]; s.idx={n:x for n,x in s.idx.items() if x['t']!=t}; s.emit(f'DROP TABLE {t}',['ok'],'drop'); s.orphans(dep)
def script(out): return '\n'.join(o['sql']+';' for o in out)+'\n'
if __name__=='__main__':
  import collections; c=collections.Counter(); e=collections.Counter()
  for sd in range(int(sys.argv[1])):
    try: o=G(sd).run(40)
    except Exception as x: e[repr(x)[:150]]+=1; continue
    for a in o: c[a['kind']]+=1
  print(MSG.most_common(9)); print(c); print(e.most_common(12))
