//! A Lua 5.1 syntax tree (AST) for the subset of Lua that ModParser function entries use.
//!
//! An *AST* (abstract syntax tree) is the parsed form of source code: `a + 1` becomes
//! `Expr::Bin(BinOp::Add, Name("a"), Num(1.0))`. Each Rust enum below lists the kinds of one
//! syntax element, and each variant carries its parts. [`Expr`] is an expression (produces a
//! value), [`Stat`] a statement (does something), [`Function`] a function's parameters and body.
//! The parser (`parser.rs`) builds these; the code generator (`emit.rs`) walks them.

/// A Lua expression.
///
/// An enum can't contain itself directly (its size would be infinite), so nested expressions sit
/// behind a `Box`, a pointer to a heap value. A `Vec` already stores its items on the heap.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Nil,
    True,
    False,
    /// A number literal. Lua 5.1 has only floating-point numbers.
    Num(f64),
    /// A string literal, with escapes already decoded.
    Str(String),
    /// `...`, the extra arguments of a vararg function.
    Vararg,
    /// A nested `function ... end`.
    Function(Box<Function>),
    /// A variable name.
    Name(String),
    /// `obj[key]`; `obj.name` is parsed as `obj["name"]`.
    Index(Box<Expr>, Box<Expr>),
    /// `f(args)`.
    Call(Box<Expr>, Vec<Expr>),
    /// `obj:name(args)`, a method call that passes `obj` as the first argument.
    Method(Box<Expr>, String, Vec<Expr>),
    /// A table constructor `{ ... }`.
    Table(Vec<Field>),
    /// A binary operation such as `a + b`.
    Bin(BinOp, Box<Expr>, Box<Expr>),
    /// A unary operation such as `not a`.
    Un(UnOp, Box<Expr>),
    /// `(e)`. Kept because parentheses cut a call's results down to the first one.
    Paren(Box<Expr>),
}

/// One field of a table constructor.
#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    /// A positional item: `{ x }`.
    Pos(Expr),
    /// A named field: `{ name = x }`.
    Named(String, Expr),
    /// A computed key: `{ [k] = x }`.
    Keyed(Expr, Expr),
}

/// A binary operator. `Copy` is derived because it is a small tag that is cheap to copy.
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

/// A unary operator: `not`, `-` (negation) and `#` (length).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UnOp {
    Not,
    Neg,
    Len,
}

/// A Lua statement. A block of code is a `Vec<Stat>`.
#[derive(Debug, Clone, PartialEq)]
pub enum Stat {
    /// `local a, b = x, y` (the value list may be empty).
    Local(Vec<String>, Vec<Expr>),
    /// `a, b.c = x, y`: assignment targets and values.
    Assign(Vec<Expr>, Vec<Expr>),
    /// A call used as a statement, its results thrown away.
    Call(Expr),
    /// `if`/`elseif` arms as (condition, body) pairs, plus the optional `else` body.
    If(Vec<(Expr, Vec<Stat>)>, Option<Vec<Stat>>),
    /// `for var = start, stop[, step] do body end`.
    NumFor(String, Expr, Expr, Option<Expr>, Vec<Stat>),
    /// `for names in exprs do body end`, e.g. `for k, v in pairs(t)`.
    GenFor(Vec<String>, Vec<Expr>, Vec<Stat>),
    While(Expr, Vec<Stat>),
    /// `repeat body until cond`.
    Repeat(Vec<Stat>, Expr),
    /// `do body end`, a block with its own scope.
    Do(Vec<Stat>),
    Return(Vec<Expr>),
    Break,
    /// `local function name(...) ... end`.
    LocalFunction(String, Function),
    /// A `function name() ... end` declaration. The parser skips its contents because the
    /// code generator doesn't support it.
    FunctionDecl,
}

/// A function expression: parameters (and whether it takes `...`), and its body.
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub params: Vec<String>,
    pub vararg: bool,
    pub body: Vec<Stat>,
}
