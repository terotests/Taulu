//! The types of parsed statements, queries and expressions.
use ranger::prelude::*;
use std::rc::Rc;

use crate::value::{Op, Ty, Value};

/// Aggregates and window functions.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fun {
    Count,
    Sum,
    Avg,
    Min,
    Max,
    RowNumber,
    Rank,
    DenseRank,
    Ntile,
    Lag,
    Lead,
    FirstValue,
    LastValue,
}

pub enum Expr {
    Lit(Literal),
    Column(ColumnRef),
    /// CURRENT_USER
    User,
    /// `?`: the value given for parameter k of the statement, counted from 1
    Param(int),
    Call(Call),
    Chain(Chain),
    Scalar(Box<Query>),
    Exists(Box<Query>),
    InQuery(InQuery),
    Agg(AggCall),
    Window(Box<WinCall>),
}

pub struct Literal {
    pub v: Value,
}

/// `table` is empty for an unqualified name.
pub struct ColumnRef {
    pub table: string,
    pub name: string,
}

/// `AND`, `OR` and `||` take all operands of a chain at once.
pub struct Call {
    pub op: Op,
    pub args: Vec<Expr>,
}

/// A left-associative chain of `+ -` or of `* / %`.
pub struct Chain {
    pub first: Box<Expr>,
    pub steps: Vec<Step>,
}

pub struct Step {
    pub op: Op,
    pub e: Expr,
}

pub struct InQuery {
    pub x: Box<Expr>,
    pub query: Box<Query>,
}

pub struct AggCall {
    pub fun: Fun,
    pub star: bool,
    pub distinct: bool,
    pub args: Vec<Expr>,
}

/// `n` is the literal of NTILE, LAG and LEAD; `args` are the other arguments.
/// `extra` is true when the number of arguments does not fit the function.
pub struct WinCall {
    pub fun: Fun,
    pub args: Vec<Expr>,
    pub n: int,
    pub extra: bool,
    pub partition: Vec<Expr>,
    pub order: Vec<OrderKey>,
    pub framed: bool,
    pub start: Bound,
    pub end: Bound,
}

/// A row at `offset` from the current one, or an end of the partition:
/// `side` -1 is UNBOUNDED PRECEDING, 1 UNBOUNDED FOLLOWING.
#[derive(Clone, Copy)]
pub struct Bound {
    pub side: int,
    pub offset: int,
}

/// `bare` when the key is a single token: an output position or name.
pub struct OrderKey {
    pub e: Expr,
    pub bare: bool,
    pub desc: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SetOp {
    First,
    Union,
    UnionAll,
    Except,
    Intersect,
}

/// `limit` is -1 when there is none.
pub struct Query {
    pub recursive: bool,
    pub with: Vec<Cte>,
    pub parts: Vec<Part>,
    pub order: Vec<OrderKey>,
    pub limit: int,
    pub offset: int,
}

pub struct Cte {
    pub name: string,
    pub cols: Vec<string>,
    pub query: Box<Query>,
}

pub struct Part {
    pub op: SetOp,
    pub select: Select,
}

pub struct Select {
    pub distinct: bool,
    pub items: Vec<Item>,
    pub sources: Vec<Source>,
    pub cond: Option<Expr>,
    pub group: Vec<Expr>,
    pub having: Option<Expr>,
}

pub enum Item {
    Star,
    TableStar(string),
    Value(ItemExpr),
}

/// `alias` is empty when there is none.
pub struct ItemExpr {
    pub e: Expr,
    pub alias: string,
}

/// `name` is what the query calls the source; `left` marks a LEFT JOIN.
pub struct Source {
    pub table: string,
    pub query: Option<Box<Query>>,
    pub name: string,
    pub left: bool,
    pub on: Option<Expr>,
}

pub enum Statement {
    CreateTable(CreateTable),
    DropTable(string),
    CreateView(CreateView),
    DropView(string),
    CreateIndex(CreateIndex),
    DropIndex(string),
    CreateRole(string),
    CreateUser(CreateUser),
    CreatePolicy(CreatePolicy),
    DropPolicy(DropPolicy),
    SetUser(string),
    Sync(string),
    Vacuum,
    Insert(Insert),
    Update(Update),
    Delete(Delete),
    Begin,
    Commit,
    Rollback,
    Select(Box<Query>),
}

/// `checks` are the CHECK conditions of the columns and of the table, in the
/// order written, and `foreign` its foreign keys.
pub struct CreateTable {
    pub name: string,
    pub cols: Vec<ColumnDef>,
    pub checks: Vec<Rc<Expr>>,
    pub foreign: Vec<ForeignDef>,
}

/// `negative_text` is a default like `-'a'`, which has no type.
pub struct ColumnDef {
    pub name: string,
    pub ty: Ty,
    pub primary: bool,
    pub not_null: bool,
    pub unique: bool,
    pub default: Value,
    pub negative_text: bool,
}

/// What a foreign key does to the child rows of a parent row that is gone.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    NoAction,
    Restrict,
    Cascade,
    SetNull,
}

/// `FOREIGN KEY (cols) REFERENCES parent [(parent_cols)] [ON DELETE a] [ON UPDATE a]`,
/// or the same as a column constraint with the one column. `parent_cols` is
/// empty when the parent's PRIMARY KEY is meant.
pub struct ForeignDef {
    pub cols: Vec<string>,
    pub parent: string,
    pub parent_cols: Vec<string>,
    pub on_delete: Action,
    pub on_update: Action,
}

pub struct CreateView {
    pub name: string,
    pub cols: Vec<string>,
    pub query: Rc<Query>,
}

/// `CREATE [UNIQUE] INDEX name ON table (cols)`.
pub struct CreateIndex {
    pub name: string,
    pub table: string,
    pub cols: Vec<string>,
    pub unique: bool,
}

/// `CREATE USER name [ROLE role, ...]`.
pub struct CreateUser {
    pub name: string,
    pub roles: Vec<string>,
}

/// `CREATE POLICY name ON table [FOR SELECT | FOR ALL] TO roles USING (cond)`;
/// `all` is false for FOR SELECT.
pub struct CreatePolicy {
    pub name: string,
    pub table: string,
    pub all: bool,
    pub roles: Vec<string>,
    pub cond: Rc<Expr>,
}

pub struct DropPolicy {
    pub name: string,
    pub table: string,
}

pub struct ValueList {
    pub items: Vec<Expr>,
}

pub struct Insert {
    pub table: string,
    pub cols: Vec<string>,
    pub rows: Vec<ValueList>,
    pub query: Option<Box<Query>>,
}

pub struct Update {
    pub table: string,
    pub sets: Vec<Assign>,
    pub cond: Option<Expr>,
}

pub struct Assign {
    pub col: string,
    pub e: Expr,
}

pub struct Delete {
    pub table: string,
    pub cond: Option<Expr>,
}

// ---- making and reading expressions

pub fn lit(v: Value) -> Expr {
    Expr::Lit(Literal { v: v })
}

pub fn call(op: Op, args: Vec<Expr>) -> Expr {
    Expr::Call(Call { op: op, args: args })
}

/// NOT e, or just e.
pub fn negate(e: Expr, no: bool) -> Expr {
    if no {
        call(Op::Not, vec![e])
    } else {
        e
    }
}

/// Larger than any number of rows or characters: a count or position given
/// as an INT is cut to it, and computing with it cannot overflow.
pub const MOST: int = 1000000000;

/// `n` cut to `-1..=MOST`.
pub fn position(n: long) -> int {
    if n > MOST {
        MOST
    } else if n < 0 {
        -1
    } else {
        n as int
    }
}

/// The value of an integer literal, cut to `MOST`; -1 for anything else.
pub fn int_literal(e: &Expr) -> int {
    match e {
        Expr::Lit(l) => match &l.v {
            Value::Int(n) => position(*n),
            _ => -1,
        },
        _ => -1,
    }
}

// ---- operators and functions by name

/// The precedence of a prefix NOT, of the comparisons, which do not chain, and of `||`.
pub const NOT_LEVEL: int = 3;
pub const COMPARE_LEVEL: int = 4;
pub const CONCAT_LEVEL: int = 7;

/// The operator of a binary symbol or word; `Not` when it is none.
pub fn binary_op(s: &str) -> Op {
    match s {
        "||" => Op::Concat,
        "*" => Op::Mul,
        "/" => Op::Div,
        "%" => Op::Mod,
        "+" => Op::Add,
        "-" => Op::Sub,
        "=" => Op::Eq,
        "<>" => Op::Ne,
        "!=" => Op::Ne,
        "<" => Op::Lt,
        "<=" => Op::Le,
        ">" => Op::Gt,
        ">=" => Op::Ge,
        "and" => Op::And,
        "or" => Op::Or,
        _ => Op::Not,
    }
}

pub fn level_of(op: Op) -> int {
    match op {
        Op::Or => 1,
        Op::And => 2,
        Op::Add | Op::Sub => 5,
        Op::Mul | Op::Div | Op::Mod => 6,
        Op::Concat => CONCAT_LEVEL,
        Op::Not => 0,
        _ => COMPARE_LEVEL,
    }
}

/// The scalar function of that name; `Not` when it is an aggregate or window function.
pub fn scalar_function(name: &str) -> Op {
    match name {
        "length" => Op::Length,
        "upper" => Op::Upper,
        "lower" => Op::Lower,
        "substr" => Op::Substr,
        "abs" => Op::Abs,
        "coalesce" => Op::Coalesce,
        "nullif" => Op::Nullif,
        _ => Op::Not,
    }
}

pub fn function_kind(name: &str) -> Fun {
    match name {
        "count" => Fun::Count,
        "sum" => Fun::Sum,
        "avg" => Fun::Avg,
        "min" => Fun::Min,
        "max" => Fun::Max,
        "row_number" => Fun::RowNumber,
        "rank" => Fun::Rank,
        "dense_rank" => Fun::DenseRank,
        "ntile" => Fun::Ntile,
        "lag" => Fun::Lag,
        "lead" => Fun::Lead,
        "first_value" => Fun::FirstValue,
        _ => Fun::LastValue,
    }
}

pub fn is_window_only(f: Fun) -> bool {
    match f {
        Fun::Count | Fun::Sum | Fun::Avg | Fun::Min | Fun::Max => false,
        _ => true,
    }
}

fn any_aggregate(list: &Vec<Expr>, windows: bool) -> bool {
    for e in list.iter() {
        if has_aggregate(e, windows) {
            return true;
        }
    }
    false
}

/// Does the expression contain an aggregate of its own query? With `windows`
/// a window function counts as one too.
pub fn has_aggregate(e: &Expr, windows: bool) -> bool {
    match e {
        Expr::Agg(_) => true,
        Expr::Call(c) => any_aggregate(&c.args, windows),
        Expr::Chain(c) => {
            if has_aggregate(&c.first, windows) {
                return true;
            }
            for s in c.steps.iter() {
                if has_aggregate(&s.e, windows) {
                    return true;
                }
            }
            false
        }
        Expr::InQuery(q) => has_aggregate(&q.x, windows),
        Expr::Window(w) => {
            if windows || any_aggregate(&w.args, windows) || any_aggregate(&w.partition, windows) {
                return true;
            }
            for k in w.order.iter() {
                if has_aggregate(&k.e, windows) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

fn any_query(list: &Vec<Expr>) -> bool {
    for e in list.iter() {
        if has_query(e) {
            return true;
        }
    }
    false
}

/// Does the expression contain a subquery?
pub fn has_query(e: &Expr) -> bool {
    match e {
        Expr::Scalar(_) | Expr::Exists(_) | Expr::InQuery(_) => true,
        Expr::Call(c) => any_query(&c.args),
        Expr::Chain(c) => {
            if has_query(&c.first) {
                return true;
            }
            for s in c.steps.iter() {
                if has_query(&s.e) {
                    return true;
                }
            }
            false
        }
        Expr::Agg(a) => any_query(&a.args),
        Expr::Window(w) => {
            if any_query(&w.args) || any_query(&w.partition) {
                return true;
            }
            for k in w.order.iter() {
                if has_query(&k.e) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}
