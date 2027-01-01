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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowFn {
    RowNumber,
    Rank,
    DenseRank,
    Ntile(i64),
    /// LAG (negative) or LEAD: the distance to the other row.
    Shift(i64),
    FirstValue,
    LastValue,
    /// COUNT(*) is COUNT of a constant here.
    Agg(AggFn),
}

/// First and last row of a frame, relative to the current row; UNBOUNDED is
/// the lowest or highest number.
pub type RowsFrame = (i64, i64);

/// `function OVER (...)`.
pub struct Window {
    pub f: WindowFn,
    pub arg: Option<Expr>,
    /// The third argument of LAG and LEAD.
    pub default: Option<Expr>,
    pub partition: Vec<Expr>,
    /// Key and whether it is descending.
    pub order: Vec<(Expr, bool)>,
    pub frame: Option<RowsFrame>,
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
    Window(Box<Window>),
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
    /// Whether the test holds for a part of the expression at this query
    /// level (the insides of subqueries belong to the subquery).
    fn any(&self, test: fn(&Expr) -> bool) -> bool {
        let sub = |e: &Expr| e.any(test);
        let opt = |e: &Option<Box<Expr>>| e.as_ref().is_some_and(|e| e.any(test));
        test(self)
            || match self {
                Expr::Lit(_)
                | Expr::Col(..)
                | Expr::Scalar(_)
                | Expr::Exists(_)
                | Expr::CountStar => false,
                Expr::Neg(e) | Expr::Not(e) | Expr::IsNull(e, _) | Expr::InQuery(e, _, _) => sub(e),
                Expr::Bin(_, a, b) | Expr::Like(a, b, _) => sub(a) || sub(b),
                Expr::InList(e, list, _) => sub(e) || list.iter().any(sub),
                Expr::Between(a, b, c, _) => sub(a) || sub(b) || sub(c),
                Expr::Case(x, whens, other) => {
                    opt(x) || whens.iter().any(|(c, r)| sub(c) || sub(r)) || opt(other)
                }
                Expr::Func(_, args) | Expr::Agg(_, _, args) => args.iter().any(sub),
                Expr::Window(w) => {
                    w.arg.iter().chain(&w.default).chain(&w.partition).any(sub)
                        || w.order.iter().any(|(e, _)| sub(e))
                }
            }
    }

    pub fn has_agg(&self) -> bool {
        self.any(|e| matches!(e, Expr::CountStar | Expr::Agg(..)))
    }

    pub fn has_window(&self) -> bool {
        self.any(|e| matches!(e, Expr::Window(_)))
    }
}
