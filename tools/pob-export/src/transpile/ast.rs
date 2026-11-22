//! A Lua 5.1 AST for the subset ModParser function entries use.

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Nil,
    True,
    False,
    Num(f64),
    Str(String),
    Vararg,
    /// A nested `function ... end`.
    Function(Box<Function>),
    Name(String),
    Index(Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    Method(Box<Expr>, String, Vec<Expr>),
    Table(Vec<Field>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    Un(UnOp, Box<Expr>),
    Paren(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    Pos(Expr),
    Named(String, Expr),
    Keyed(Expr, Expr),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinOp {
    Or,
    And,
    Lt,
    Gt,
    Le,
    Ge,
    Ne,
    Eq,
    Concat,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UnOp {
    Not,
    Neg,
    Len,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stat {
    Local(Vec<String>, Vec<Expr>),
    Assign(Vec<Expr>, Vec<Expr>),
    Call(Expr),
    If(Vec<(Expr, Vec<Stat>)>, Option<Vec<Stat>>),
    NumFor(String, Expr, Expr, Option<Expr>, Vec<Stat>),
    GenFor(Vec<String>, Vec<Expr>, Vec<Stat>),
    While(Expr, Vec<Stat>),
    Repeat(Vec<Stat>, Expr),
    Do(Vec<Stat>),
    Return(Vec<Expr>),
    Break,
    /// `local function name(...) ... end`.
    LocalFunction(String, Function),
    /// `function name()` declarations (not supported by the code generator).
    FunctionDecl,
}

/// A function expression: parameters (and whether it takes `...`), and its body.
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub params: Vec<String>,
    pub vararg: bool,
    pub body: Vec<Stat>,
}
