//! The types of a checked query, ready to run.
//!
//! A SELECT works on one row that has the columns of all its sources side by
//! side; `Col` is a position in it. After grouping the row has the grouped
//! columns and then the aggregates. Window values are put behind it, the first
//! one last.
use ranger::prelude::*;
use std::rc::Rc;

use crate::ast::{Bound, Fun, SetOp};
use crate::catalog::Catalog;
use crate::value::{Op, Ty, Value};

pub enum PExpr {
    Const(Constant),
    Col(int),
    Outer(OuterCol),
    Win(int),
    Call(PCall),
    Chain(PChain),
    Scalar(Box<PQuery>),
    Exists(Box<PQuery>),
    InQuery(PInQuery),
}

pub struct Constant {
    pub v: Value,
}

/// A column of an enclosing query; `level` counts from the outermost one.
pub struct OuterCol {
    pub level: int,
    pub col: int,
}

pub struct PCall {
    pub op: Op,
    pub args: Vec<PExpr>,
}

pub struct PChain {
    pub first: Box<PExpr>,
    pub steps: Vec<PStep>,
}

pub struct PStep {
    pub op: Op,
    pub e: PExpr,
}

pub struct PInQuery {
    pub x: Box<PExpr>,
    pub query: Box<PQuery>,
}

pub struct OutCol {
    pub name: string,
    pub ty: Ty,
}

/// `id` is where the result is kept when the query is not `correlated`.
/// `isolated`: a view or a WITH query, which sees no enclosing columns.
/// `recursive`: the parts are the first rows and the step, and `work` is where
/// the step finds the new rows.
pub struct PQuery {
    pub id: int,
    pub correlated: bool,
    pub isolated: bool,
    pub recursive: bool,
    pub work: int,
    pub cols: Vec<OutCol>,
    pub parts: Vec<PPart>,
    pub order: Vec<int>,
    pub desc: Vec<bool>,
    pub limit: int,
    pub offset: int,
}

pub struct PPart {
    pub op: SetOp,
    pub select: PSelect,
}

/// The steps of a SELECT: `sources`, joined in the order of `sequence`, then the
/// conditions of `filter`, groups, `having`, windows, and `items`. The items
/// after the output columns are sort keys.
pub struct PSelect {
    pub width: int,
    pub sources: Vec<PSource>,
    pub sequence: Vec<int>,
    pub filter: Vec<PExpr>,
    pub grouped: bool,
    pub one_group: bool,
    pub keys: Vec<int>,
    pub aggs: Vec<PAgg>,
    pub having: Vec<PExpr>,
    pub windows: Vec<PWindow>,
    pub items: Vec<PExpr>,
    pub distinct: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SourceKind {
    Table,
    Query,
    Work,
}

/// A source and how its rows are joined to the rows so far.
///
/// `filter` sees only the source's own row. `pairs` are equalities between the
/// rows so far and the source; they are looked up in key index `key` of the
/// table when that is not -1 (`key_pairs` give its columns their values), else
/// in a hash table. `on` is the rest of the
/// condition, `after` what WHERE says about the row of a LEFT JOIN. The rows or
/// the hash table of a `fixed` source are made once per statement, under `id`.
pub struct PSource {
    pub id: int,
    pub kind: SourceKind,
    /// The table or the place of the new rows.
    pub number: int,
    pub query: Option<Rc<PQuery>>,
    pub at: int,
    pub width: int,
    pub left: bool,
    pub filter: Vec<PExpr>,
    pub pairs: Vec<KeyPair>,
    pub key: int,
    pub key_pairs: Vec<int>,
    pub on: Vec<PExpr>,
    pub after: Vec<PExpr>,
    pub fixed: bool,
}

/// `left` is over the rows so far, `right` over the source's own row.
/// With an index of the table the rows are found by the pairs
/// `key_pairs`, one for each column of the index.
pub struct KeyPair {
    pub left: PExpr,
    pub right: PExpr,
}

/// `args` is empty for COUNT(*).
pub struct PAgg {
    pub fun: Fun,
    pub distinct: bool,
    pub args: Vec<PExpr>,
}

/// `peers`: the frame ends at the last peer of the current row.
pub struct PWindow {
    pub fun: Fun,
    pub args: Vec<PExpr>,
    pub n: int,
    pub partition: Vec<PExpr>,
    pub order: Vec<PExpr>,
    pub desc: Vec<bool>,
    pub start: Bound,
    pub end: Bound,
    pub peers: bool,
}

/// The policies of a table as far as they concern one user. When it is
/// `secured`, a row exists for the user when one of the conditions of `read` is
/// true for it, and the user may change or add it when one of `change` is.
pub struct Guard {
    pub secured: bool,
    pub read: Vec<PExpr>,
    pub change: Vec<PExpr>,
}

/// The user a statement runs as, and the guards of the tables by their number;
/// a table behind the end of the list is open to the user.
pub struct Access {
    pub user: string,
    pub guards: Vec<Guard>,
}

/// A checked CREATE INDEX: the table and the columns of the index.
pub struct PIndex {
    pub table: int,
    pub cols: Vec<int>,
}

/// `map[i]` is the column that gets the i-th value. The finished rows must
/// pass `check`.
pub struct PInsert {
    pub table: int,
    pub map: Vec<int>,
    pub rows: Vec<PValues>,
    pub query: Option<PQuery>,
    pub check: Vec<PExpr>,
}

pub struct PValues {
    pub items: Vec<PExpr>,
}

/// The rows of an UPDATE or DELETE are those of a SELECT from the table. The
/// new rows must pass `check`.
pub struct PChange {
    pub table: int,
    pub select: PSelect,
    pub sets: Vec<PAssign>,
    pub check: Vec<PExpr>,
}

pub struct PAssign {
    pub col: int,
    pub e: PExpr,
}

/// What an expression uses: positions in the row, and whether it has columns
/// of enclosing queries or subqueries.
pub struct Uses {
    pub cols: Vec<int>,
    pub outer: bool,
    pub query: bool,
}

pub fn uses(e: &PExpr) -> Uses {
    let mut u = Uses { cols: vec![], outer: false, query: false };
    add_uses(e, &mut u);
    u
}

fn add_uses(e: &PExpr, u: &mut Uses) {
    match e {
        PExpr::Const(_) => {}
        PExpr::Col(i) => u.cols.push(*i),
        PExpr::Outer(_) => u.outer = true,
        PExpr::Call(c) => {
            for a in c.args.iter() {
                add_uses(a, u);
            }
        }
        PExpr::Chain(c) => {
            add_uses(&c.first, u);
            for s in c.steps.iter() {
                add_uses(&s.e, u);
            }
        }
        _ => u.query = true,
    }
}

/// A copy of an expression without subqueries, its columns moved by `by`.
pub fn moved(e: &PExpr, by: int) -> PExpr {
    match e {
        PExpr::Const(c) => PExpr::Const(Constant { v: c.v.clone() }),
        PExpr::Col(i) => PExpr::Col(*i + by),
        PExpr::Outer(o) => PExpr::Outer(OuterCol { level: o.level, col: o.col }),
        PExpr::Call(c) => {
            let mut args: Vec<PExpr> = Vec::new();
            for a in c.args.iter() {
                args.push(moved(a, by));
            }
            PExpr::Call(PCall { op: c.op, args: args })
        }
        PExpr::Chain(c) => {
            let mut steps: Vec<PStep> = Vec::new();
            for s in c.steps.iter() {
                steps.push(PStep { op: s.op, e: moved(&s.e, by) });
            }
            PExpr::Chain(PChain { first: Box::new(moved(&c.first, by)), steps: steps })
        }
        _ => PExpr::Const(Constant { v: Value::Null }),
    }
}

/// The guard as conditions that a row must pass, all of them: none for an open table.
pub fn guard_conditions(access: &Access, table: int, change: bool) -> Vec<PExpr> {
    let mut out: Vec<PExpr> = Vec::new();
    if table as usize >= access.guards.len() {
        return out;
    }
    let guard = &access.guards[table as usize];
    if !guard.secured {
        return out;
    }
    let mut any: Vec<PExpr> = Vec::new();
    for e in (if change { &guard.change } else { &guard.read }).iter() {
        any.push(moved(e, 0));
    }
    if any.len() == 0 {
        out.push(PExpr::Const(Constant { v: Value::Int(0) }));
    } else {
        out.push(PExpr::Call(PCall { op: Op::Or, args: any }));
    }
    out
}

pub fn empty_select() -> PSelect {
    PSelect { width: 0, sources: vec![], sequence: vec![], filter: vec![], grouped: false, one_group: false, keys: vec![], aggs: vec![], having: vec![], windows: vec![], items: vec![], distinct: false }
}

// ---- the order of the joins and the place of each condition

/// One of the conditions that ON and WHERE join with AND. `join` is the source
/// of the LEFT JOIN it belongs to, or -1.
pub struct Cond {
    pub e: PExpr,
    pub join: int,
}

/// The number of the source that has a column of the joined row.
fn source_of(sel: &PSelect, col: int) -> int {
    for i in 0..sel.sources.len() {
        if col >= sel.sources[i].at && col < sel.sources[i].at + sel.sources[i].width {
            return i as int;
        }
    }
    -1
}

fn uses_source(sel: &PSelect, u: &Uses, s: int) -> bool {
    for c in u.cols.iter() {
        if source_of(sel, *c) == s {
            return true;
        }
    }
    false
}

fn only_source(sel: &PSelect, u: &Uses, s: int) -> bool {
    for c in u.cols.iter() {
        if source_of(sel, *c) != s {
            return false;
        }
    }
    u.cols.len() > 0
}

/// For `x = y` with one side of source `s` alone and the other without it: the
/// position of that side. Otherwise -1.
fn own_side(sel: &PSelect, e: &PExpr, s: int) -> int {
    match e {
        PExpr::Call(c) => {
            if c.op != Op::Eq {
                return -1;
            }
            let a = uses(&c.args[0]);
            let b = uses(&c.args[1]);
            if a.query || b.query {
                -1
            } else if only_source(sel, &a, s) && !uses_source(sel, &b, s) {
                0
            } else if only_source(sel, &b, s) && !uses_source(sel, &a, s) {
                1
            } else {
                -1
            }
        }
        _ => -1,
    }
}

fn argument(e: &PExpr, i: int, by: int) -> PExpr {
    match e {
        PExpr::Call(c) => moved(&c.args[i as usize], by),
        _ => moved(e, by),
    }
}

/// Is `own` a column of the source that is in an index?
fn key_for(cat: &Catalog, src: &PSource, own: &PExpr) -> bool {
    if src.kind != SourceKind::Table {
        return false;
    }
    match own {
        PExpr::Col(c) => cat.tables[src.number as usize].indexed(*c),
        _ => false,
    }
}

/// The pair whose own side is column `col` of the source, or -1.
fn pair_on(src: &PSource, col: int) -> int {
    for i in 0..src.pairs.len() {
        if let PExpr::Col(c) = &src.pairs[i].right {
            if *c == col {
                return i as int;
            }
        }
    }
    -1
}

/// Picks the index that finds the fewest rows among those whose every column
/// has a pair: a UNIQUE one first, then the one with the most columns.
fn choose_key(cat: &Catalog, src: &mut PSource) {
    if src.kind != SourceKind::Table {
        return;
    }
    let t = &cat.tables[src.number as usize];
    let mut best: int = 0;
    for k in 0..t.keys.len() {
        let index = &t.keys[k];
        if !index.live {
            continue;
        }
        let mut map: Vec<int> = Vec::new();
        for c in index.cols.iter() {
            let p = pair_on(src, *c);
            if p < 0 {
                break;
            }
            map.push(p);
        }
        let mut points = index.cols.len() as int;
        if index.unique {
            points += 1000;
        }
        if map.len() == index.cols.len() && points > best {
            best = points;
            src.key = k as int;
            src.key_pairs = map;
        }
    }
}

/// How good it is to join source `s` next: by an equality with what is there
/// (best with a key), or as the start of the joins.
fn score(cat: &Catalog, sel: &PSelect, conds: &Vec<Cond>, placed: &Vec<bool>, start: bool, s: usize) -> int {
    let mut best: int = if start && sel.sources[s].kind == SourceKind::Work { 2 } else { 1 };
    for c in conds.iter() {
        let side = if c.join < 0 { own_side(sel, &c.e, s as int) } else { -1 };
        if side >= 0 {
            let other = uses(&argument(&c.e, 1 - side, 0));
            let mut ready = true;
            for col in other.cols.iter() {
                if !placed[source_of(sel, *col) as usize] {
                    ready = false;
                }
            }
            if ready && (start || other.cols.len() > 0) {
                let own = argument(&c.e, side, -sel.sources[s].at);
                let points: int = if key_for(cat, &sel.sources[s], &own) { 4 } else { 3 };
                if points > best {
                    best = points;
                }
            }
        }
    }
    best
}

/// The sources before the first LEFT JOIN may be joined in any order.
fn sequence(cat: &Catalog, sel: &PSelect, conds: &Vec<Cond>) -> Vec<int> {
    let n = sel.sources.len();
    let mut free: usize = 0;
    while free < n && !sel.sources[free].left {
        free += 1;
    }
    let mut placed: Vec<bool> = vec![false; n];
    let mut seq: Vec<int> = Vec::new();
    while seq.len() < free {
        let mut best: int = 0;
        let mut pick: usize = 0;
        for s in 0..free {
            if !placed[s] {
                let p = score(cat, sel, conds, &placed, seq.len() == 0, s);
                if p > best {
                    best = p;
                    pick = s;
                }
            }
        }
        placed[pick] = true;
        seq.push(pick as int);
    }
    for s in free..n {
        seq.push(s as int);
    }
    seq
}

/// Orders the joins and gives every condition to the first step that can judge
/// it. Conditions with subqueries stay where they are written.
pub fn arrange(cat: &Catalog, sel: &mut PSelect, conds: Vec<Cond>) {
    sel.sequence = sequence(cat, sel, &conds);
    for c in conds {
        let u = uses(&c.e);
        let mut target = c.join;
        if target < 0 && !u.query {
            for s in sel.sequence.iter() {
                if target < 0 || uses_source(sel, &u, *s) {
                    target = *s;
                }
            }
        }
        if target < 0 {
            sel.filter.push(c.e);
            continue;
        }
        let side = own_side(sel, &c.e, target);
        let own = only_source(sel, &u, target);
        let none = u.cols.len() == 0;
        let t = target as usize;
        let at = sel.sources[t].at;
        if u.query {
            sel.sources[t].on.push(c.e);
        } else if c.join < 0 && sel.sources[t].left {
            sel.sources[t].after.push(c.e);
        } else if side >= 0 {
            let pair = KeyPair { left: argument(&c.e, 1 - side, 0), right: argument(&c.e, side, -at) };
            sel.sources[t].pairs.push(pair);
        } else if own || (none && c.join < 0) {
            sel.sources[t].filter.push(moved(&c.e, -at));
        } else {
            sel.sources[t].on.push(c.e);
        }
    }
    for s in 0..sel.sources.len() {
        finish_source(cat, &mut sel.sources[s]);
    }
}

fn finish_source(cat: &Catalog, src: &mut PSource) {
    choose_key(cat, src);
    let mut pairs: Vec<KeyPair> = Vec::new();
    for i in 0..src.pairs.len() {
        let left = moved(&src.pairs[i].left, 0);
        let right = moved(&src.pairs[i].right, 0);
        let u = uses(&left);
        if src.key < 0 && u.cols.len() == 0 && !u.outer {
            // a comparison with a constant needs no hash table
            src.filter.push(PExpr::Call(PCall { op: Op::Eq, args: vec![left, right] }));
        } else {
            pairs.push(KeyPair { left: left, right: right });
        }
    }
    src.pairs = pairs;
    if src.key < 0 && src.pairs.len() > 0 {
        // what uses an enclosing row is judged on the rows found in the hash
        // table, so that the table is made once for all of them
        let mut filter: Vec<PExpr> = Vec::new();
        for i in 0..src.filter.len() {
            if uses(&src.filter[i]).outer {
                src.on.push(moved(&src.filter[i], src.at));
            } else {
                filter.push(moved(&src.filter[i], 0));
            }
        }
        src.filter = filter;
    }
    src.fixed = src.kind != SourceKind::Work;
    if let Some(q) = &src.query {
        if q.correlated {
            src.fixed = false;
        }
    }
    for i in 0..src.filter.len() {
        if uses(&src.filter[i]).outer {
            src.fixed = false;
        }
    }
    for i in 0..src.pairs.len() {
        if uses(&src.pairs[i].right).outer {
            src.fixed = false;
        }
    }
}

// ---- the types of expressions

/// A checked expression with its type.
pub struct Typed {
    pub e: PExpr,
    pub ty: Ty,
}

pub fn fail(kind: &str) -> string {
    kind.to_string()
}

/// The common type of two; `Any` fits everywhere.
pub fn unify(a: Ty, b: Ty) -> Result<Ty, string> {
    if a == Ty::Any {
        Ok(b)
    } else if b == Ty::Any || a == b {
        Ok(a)
    } else {
        Err(fail("type"))
    }
}

pub fn typed(e: PExpr, ty: Ty) -> Typed {
    Typed { e: e, ty: ty }
}

fn need_count(args: &Vec<Typed>, n: usize) -> Result<bool, string> {
    if args.len() == n {
        Ok(true)
    } else {
        Err(fail("arity"))
    }
}

/// Arguments `from`, `from + step`, ... have one type, which is the result.
fn one_type(args: &Vec<Typed>, from: usize, step: usize) -> Result<Ty, string> {
    let mut ty = Ty::Any;
    let mut i = from;
    while i < args.len() {
        ty = unify(ty, args[i].ty)?;
        i += step;
    }
    Ok(ty)
}

fn all_of(args: &Vec<Typed>, ty: Ty) -> Result<bool, string> {
    for a in args.iter() {
        unify(a.ty, ty)?;
    }
    Ok(true)
}

/// Checks the operands and gives the type of the result.
pub fn call_type(op: Op, args: &Vec<Typed>) -> Result<Ty, string> {
    match op {
        Op::Concat => Ok(Ty::Text),
        Op::IsNull => Ok(Ty::Int),
        Op::Neg | Op::Not | Op::And | Op::Or => {
            all_of(args, Ty::Int)?;
            Ok(Ty::Int)
        }
        Op::Abs => {
            need_count(args, 1)?;
            all_of(args, Ty::Int)?;
            Ok(Ty::Int)
        }
        Op::Like => {
            all_of(args, Ty::Text)?;
            Ok(Ty::Int)
        }
        Op::Length => {
            need_count(args, 1)?;
            all_of(args, Ty::Text)?;
            Ok(Ty::Int)
        }
        Op::Upper | Op::Lower => {
            need_count(args, 1)?;
            all_of(args, Ty::Text)?;
            Ok(Ty::Text)
        }
        Op::Substr => {
            need_count(args, 3)?;
            unify(args[0].ty, Ty::Text)?;
            unify(args[1].ty, Ty::Int)?;
            unify(args[2].ty, Ty::Int)?;
            Ok(Ty::Text)
        }
        Op::Coalesce => {
            if args.len() < 2 {
                return Err(fail("arity"));
            }
            one_type(args, 0, 1)
        }
        Op::Nullif => {
            need_count(args, 2)?;
            one_type(args, 0, 1)?;
            Ok(args[0].ty)
        }
        Op::CaseWhen => case_type(args, 0),
        Op::CaseOf => case_type(args, 1),
        _ => {
            one_type(args, 0, 1)?;
            Ok(Ty::Int)
        }
    }
}

/// `first` is the place of the first WHEN: 1 when a value is compared, else 0.
fn case_type(args: &Vec<Typed>, first: usize) -> Result<Ty, string> {
    let mut when = if first == 0 { Ty::Int } else { args[0].ty };
    let mut result = Ty::Any;
    let mut i = first;
    while i < args.len() {
        if i + 1 < args.len() {
            when = unify(when, args[i].ty)?;
            result = unify(result, args[i + 1].ty)?;
        } else {
            result = unify(result, args[i].ty)?;
        }
        i += 2;
    }
    Ok(result)
}

/// The type of an aggregate or window function.
pub fn function_type(fun: Fun, args: &Vec<Typed>) -> Result<Ty, string> {
    match fun {
        Fun::Sum | Fun::Avg => {
            all_of(args, Ty::Int)?;
            Ok(Ty::Int)
        }
        Fun::Min | Fun::Max | Fun::FirstValue | Fun::LastValue | Fun::Lag | Fun::Lead => one_type(args, 0, 1),
        _ => Ok(Ty::Int),
    }
}
