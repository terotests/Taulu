use crate::value::{Ty, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Concat,
    Mul,
    Div,
    Rem,
    Add,
    Sub,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AggFn {
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

pub enum Expr {
    Lit(Value),
    Col(Option<String>, String),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    IsNull(Box<Expr>, bool),
    InList(Box<Expr>, Vec<Expr>, bool),
    InQuery(Box<Expr>, Box<Query>, bool),
    Between(Box<Expr>, Box<Expr>, Box<Expr>, bool),
    Like(Box<Expr>, Box<Expr>, bool),
    Case(Option<Box<Expr>>, Vec<(Expr, Expr)>, Option<Box<Expr>>),
    Scalar(Box<Query>),
    Exists(Box<Query>),
    Func(Func, Vec<Expr>),
    CountStar,
    /// Function, DISTINCT, arguments.
    Agg(AggFn, bool, Vec<Expr>),
}

pub enum Item {
    Star,
    TableStar(String),
    Expr(Expr, Option<String>),
}

pub enum SourceKind {
    Table(String),
    Query(Query),
}

pub struct Source {
    pub kind: SourceKind,
    pub name: String,
    pub left: bool,
    pub on: Option<Expr>,
}

pub struct Select {
    pub distinct: bool,
    pub items: Vec<Item>,
    pub from: Vec<Source>,
    pub filter: Option<Expr>,
    pub group: Vec<Expr>,
    pub having: Option<Expr>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SetOp {
    Union,
    UnionAll,
    Except,
    Intersect,
}

pub enum Key {
    Pos(i64),
    /// A single unqualified name.
    Name(String),
    Expr(Expr),
}

/// A named query: an entry of WITH, or a view.
pub struct Named {
    pub name: String,
    pub columns: Option<Vec<String>>,
    pub query: Query,
}

pub struct Query {
    pub with: Vec<Named>,
    /// Whether the WITH list is RECURSIVE.
    pub recursive: bool,
    pub first: Select,
    pub rest: Vec<(SetOp, Select)>,
    /// Key and whether it is descending.
    pub order: Vec<(Key, bool)>,
    pub limit: Option<usize>,
    pub offset: usize,
}

pub struct ColumnDef {
    pub name: String,
    pub ty: Ty,
    pub not_null: bool,
    pub unique: bool,
    pub default: Value,
}

pub enum InsertSource {
    Values(Vec<Vec<Expr>>),
    Query(Query),
}

pub enum Stmt {
    Create(String, Vec<ColumnDef>),
    Drop(String),
    CreateView(Named),
    DropView(String),
    Insert(String, Option<Vec<String>>, InsertSource),
    Update(String, Vec<(String, Expr)>, Option<Expr>),
    Delete(String, Option<Expr>),
    Begin,
    Commit,
    Rollback,
    Query(Query),
}

impl Expr {
    /// Whether an aggregate of this query level occurs in the expression
    /// (those inside subqueries belong to the subquery).
    pub fn has_agg(&self) -> bool {
        match self {
            Expr::CountStar | Expr::Agg(..) => true,
            Expr::Lit(_) | Expr::Col(..) | Expr::Scalar(_) | Expr::Exists(_) => false,
            Expr::Neg(e) | Expr::Not(e) | Expr::IsNull(e, _) | Expr::InQuery(e, _, _) => {
                e.has_agg()
            }
            Expr::Bin(_, a, b) | Expr::Like(a, b, _) => a.has_agg() || b.has_agg(),
            Expr::InList(e, list, _) => e.has_agg() || list.iter().any(Expr::has_agg),
            Expr::Between(a, b, c, _) => a.has_agg() || b.has_agg() || c.has_agg(),
            Expr::Case(x, whens, other) => {
                x.as_ref().is_some_and(|e| e.has_agg())
                    || whens.iter().any(|(c, r)| c.has_agg() || r.has_agg())
                    || other.as_ref().is_some_and(|e| e.has_agg())
            }
            Expr::Func(_, args) => args.iter().any(Expr::has_agg),
        }
    }
}
