//! The types of parsed statements, queries and expressions. Names are in lower case.

use crate::value::{Error, Value};
use std::rc::Rc;

/// The static type of an expression or a column; `Any` is untyped (only NULL).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Int,
    Text,
    Any,
}

impl Type {
    /// The one type of both, if they have one.
    pub fn unify(self, other: Type) -> Result<Type, Error> {
        match (self, other) {
            (Type::Any, t) | (t, Type::Any) => Ok(t),
            (a, b) if a == b => Ok(a),
            _ => Err(Error::Type),
        }
    }

    pub fn expect(self, wanted: Type) -> Result<(), Error> {
        self.unify(wanted).map(|_| ())
    }

    /// Unifies the columns of two queries.
    pub fn unify_all(into: &mut [Type], from: &[Type]) -> Result<(), Error> {
        if into.len() != from.len() {
            return Err(Error::Arity);
        }
        for (a, b) in into.iter_mut().zip(from) {
            *a = a.unify(*b)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Statement {
    CreateTable { name: String, columns: Vec<ColumnDef> },
    DropTable(String),
    CreateView { name: String, columns: Option<Vec<String>>, query: Rc<Query> },
    DropView(String),
    /// `CREATE [UNIQUE] INDEX name ON table (column, ...)`.
    CreateIndex { name: String, table: String, columns: Vec<String>, unique: bool },
    DropIndex(String),
    Insert { table: String, columns: Option<Vec<String>>, source: InsertSource },
    Update { table: String, set: Vec<(String, Expr)>, filter: Option<Expr> },
    Delete { table: String, filter: Option<Expr> },
    Begin,
    Commit,
    Rollback,
    Query(Query),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ColumnDef {
    pub name: String,
    pub ty: Type,
    pub primary: bool,
    pub not_null: bool,
    pub unique: bool,
    /// The literal and whether a `-` stands before it.
    pub default: Option<(Value, bool)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InsertSource {
    Values(Vec<Vec<Expr>>),
    Query(Box<Query>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    pub recursive: bool,
    pub with: Vec<With>,
    pub first: Select,
    pub rest: Vec<(SetOp, Select)>,
    pub order: Vec<OrderKey>,
    pub limit: Option<i64>,
    pub offset: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct With {
    pub name: String,
    pub columns: Option<Vec<String>>,
    pub query: Query,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetOp {
    Union,
    UnionAll,
    Except,
    Intersect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OrderKey {
    pub expr: Expr,
    pub desc: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Select {
    pub distinct: bool,
    pub items: Vec<Item>,
    pub from: Vec<Join>,
    pub filter: Option<Expr>,
    pub group: Vec<Expr>,
    pub having: Option<Expr>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Star,
    TableStar(String),
    Expr(Expr, Option<String>),
}

/// A source with how it is joined to the ones before it; the first is `Inner`
/// without a condition, as are `,` and CROSS JOIN.
#[derive(Clone, Debug, PartialEq)]
pub struct Join {
    pub left: bool,
    pub source: Source,
    pub on: Option<Expr>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Named { name: String, alias: Option<String> },
    Query { query: Box<Query>, alias: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Func {
    Length,
    Upper,
    Lower,
    Substr,
    Abs,
    Coalesce,
    Nullif,
}

impl Func {
    pub fn takes(self, args: usize) -> bool {
        match self {
            Func::Length | Func::Upper | Func::Lower | Func::Abs => args == 1,
            Func::Substr => args == 3,
            Func::Nullif => args == 2,
            Func::Coalesce => args >= 2,
        }
    }

    /// The type of a call whose arguments have the types.
    pub fn result(self, args: &[Type]) -> Result<Type, Error> {
        match self {
            Func::Length | Func::Upper | Func::Lower | Func::Substr => {
                args[0].expect(Type::Text)?;
                args[1..].iter().try_for_each(|t| t.expect(Type::Int))?;
                Ok(if self == Func::Length { Type::Int } else { Type::Text })
            }
            Func::Abs => args[0].expect(Type::Int).map(|_| Type::Int),
            Func::Coalesce => args.iter().try_fold(Type::Any, |a, b| a.unify(*b)),
            Func::Nullif => args[0].unify(args[1]).map(|_| args[0]),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agg {
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

impl Agg {
    /// The type of an aggregate over an argument of the type.
    pub fn result(self, arg: Type) -> Result<Type, Error> {
        match self {
            Agg::Count => Ok(Type::Int),
            Agg::Sum | Agg::Avg => arg.expect(Type::Int).map(|_| Type::Int),
            Agg::Min | Agg::Max => Ok(arg),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinFunc {
    RowNumber,
    Rank,
    DenseRank,
    Ntile,
    Lag,
    Lead,
    FirstValue,
    LastValue,
    Agg(Agg),
}

impl WinFunc {
    pub fn takes(self, args: usize, star: bool) -> bool {
        match self {
            WinFunc::RowNumber | WinFunc::Rank | WinFunc::DenseRank => args == 0,
            WinFunc::Ntile | WinFunc::FirstValue | WinFunc::LastValue => args == 1,
            WinFunc::Lag | WinFunc::Lead => (1..=3).contains(&args),
            WinFunc::Agg(_) => args == !star as usize,
        }
    }

    pub fn result(self, args: &[Type]) -> Result<Type, Error> {
        let first = args.first().copied().unwrap_or(Type::Any);
        match self {
            WinFunc::RowNumber | WinFunc::Rank | WinFunc::DenseRank | WinFunc::Ntile => {
                Ok(Type::Int)
            }
            WinFunc::Lag | WinFunc::Lead => args.get(2).map_or(Ok(first), |d| first.unify(*d)),
            WinFunc::FirstValue | WinFunc::LastValue => Ok(first),
            WinFunc::Agg(agg) => agg.result(first),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bound {
    UnboundedPreceding,
    Preceding(i64),
    CurrentRow,
    Following(i64),
    UnboundedFollowing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Over {
    pub partition: Vec<Expr>,
    pub order: Vec<OrderKey>,
    pub frame: Option<(Bound, Bound)>,
}

/// The `bool` of IsNull, In…, Between and Like says whether NOT stands in it.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Literal(Value),
    Column(Option<String>, String),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    IsNull(Box<Expr>, bool),
    InList(Box<Expr>, Vec<Expr>, bool),
    InQuery(Box<Expr>, Box<Query>, bool),
    Between(Box<Expr>, Box<Expr>, Box<Expr>, bool),
    Like(Box<Expr>, Box<Expr>, bool),
    Case { operand: Option<Box<Expr>>, whens: Vec<(Expr, Expr)>, other: Option<Box<Expr>> },
    Scalar(Box<Query>),
    Exists(Box<Query>),
    Call(Func, Vec<Expr>),
    /// `star` is `COUNT(*)`, which has no arguments.
    Aggregate { func: Agg, args: Vec<Expr>, star: bool, distinct: bool },
    Window { func: WinFunc, args: Vec<Expr>, star: bool, over: Box<Over> },
}

impl Expr {
    /// Whether the expression has an aggregate, or with `windows` a window
    /// function, that belongs to the query the expression is written in.
    pub fn has_aggregate(&self, windows: bool) -> bool {
        let any = |list: &[Expr]| list.iter().any(|e| e.has_aggregate(windows));
        match self {
            Expr::Literal(_) | Expr::Column(..) | Expr::Scalar(_) | Expr::Exists(_) => false,
            Expr::Neg(a) | Expr::Not(a) | Expr::IsNull(a, _) | Expr::InQuery(a, _, _) => {
                a.has_aggregate(windows)
            }
            Expr::And(a, b) | Expr::Or(a, b) | Expr::Binary(_, a, b) | Expr::Like(a, b, _) => {
                a.has_aggregate(windows) || b.has_aggregate(windows)
            }
            Expr::InList(a, list, _) => a.has_aggregate(windows) || any(list),
            Expr::Between(a, b, c, _) => [a, b, c].iter().any(|e| e.has_aggregate(windows)),
            Expr::Case { operand, whens, other } => {
                operand.iter().chain(other).any(|e| e.has_aggregate(windows))
                    || whens.iter().any(|(w, t)| w.has_aggregate(windows) || t.has_aggregate(windows))
            }
            Expr::Call(_, args) => any(args),
            Expr::Aggregate { .. } => true,
            Expr::Window { args, over, .. } => {
                windows
                    || any(args)
                    || any(&over.partition)
                    || over.order.iter().any(|k| k.expr.has_aggregate(windows))
            }
        }
    }
}
