//! A Lua 5.1 lexer and recursive-descent parser, enough for ModParser function entries.

use anyhow::{Result, anyhow, bail};

use super::ast::*;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Name(String),
    Str(String),
    Num(f64),
    Op(&'static str),
    Kw(&'static str),
    Eof,
}

const KEYWORDS: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local",
    "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];

const OPS: &[&str] = &[
    "...", "..", "==", "~=", "<=", ">=", "+", "-", "*", "/", "%", "^", "#", "<", ">", "=", "(",
    ")", "{", "}", "[", "]", ";", ":", ",", ".",
];

struct Lexer<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Lexer { src: src.as_bytes(), pos: 0 }
    }

    fn peek(&self, off: usize) -> u8 {
        self.src.get(self.pos + off).copied().unwrap_or(0)
    }

    /// `[[...]]` / `[==[...]==]` starting at `pos` (which is at `[`). Returns the content.
    fn long_bracket(&mut self) -> Option<String> {
        let start = self.pos;
        let mut p = self.pos + 1;
        let mut level = 0;
        while self.src.get(p) == Some(&b'=') {
            level += 1;
            p += 1;
        }
        if self.src.get(p) != Some(&b'[') {
            return None;
        }
        p += 1;
        let close: Vec<u8> = std::iter::once(b']')
            .chain(std::iter::repeat_n(b'=', level))
            .chain(std::iter::once(b']'))
            .collect();
        let rest = &self.src[p..];
        let end = rest.windows(close.len()).position(|w| w == close.as_slice())?;
        let mut content = &rest[..end];
        if content.first() == Some(&b'\n') {
            content = &content[1..];
        }
        self.pos = p + end + close.len();
        let _ = start;
        Some(String::from_utf8_lossy(content).into_owned())
    }

    fn skip_space_and_comments(&mut self) {
        loop {
            while self.peek(0).is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.peek(0) == b'-' && self.peek(1) == b'-' {
                self.pos += 2;
                if self.peek(0) == b'[' && self.long_bracket().is_some() {
                    continue;
                }
                while self.pos < self.src.len() && self.peek(0) != b'\n' {
                    self.pos += 1;
                }
                continue;
            }
            break;
        }
    }

    fn next(&mut self) -> Result<Tok> {
        self.skip_space_and_comments();
        if self.pos >= self.src.len() {
            return Ok(Tok::Eof);
        }
        let c = self.peek(0);
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = self.pos;
            while self.peek(0).is_ascii_alphanumeric() || self.peek(0) == b'_' {
                self.pos += 1;
            }
            let word = std::str::from_utf8(&self.src[start..self.pos])?;
            return Ok(match KEYWORDS.iter().find(|k| **k == word) {
                Some(k) => Tok::Kw(k),
                None => Tok::Name(word.to_string()),
            });
        }
        if c.is_ascii_digit() || (c == b'.' && self.peek(1).is_ascii_digit()) {
            let start = self.pos;
            if c == b'0' && (self.peek(1) == b'x' || self.peek(1) == b'X') {
                self.pos += 2;
                while self.peek(0).is_ascii_hexdigit() {
                    self.pos += 1;
                }
                let text = std::str::from_utf8(&self.src[start + 2..self.pos])?;
                return Ok(Tok::Num(i64::from_str_radix(text, 16)? as f64));
            }
            while self.peek(0).is_ascii_digit() || self.peek(0) == b'.' {
                self.pos += 1;
            }
            if self.peek(0) == b'e' || self.peek(0) == b'E' {
                self.pos += 1;
                if self.peek(0) == b'+' || self.peek(0) == b'-' {
                    self.pos += 1;
                }
                while self.peek(0).is_ascii_digit() {
                    self.pos += 1;
                }
            }
            let text = std::str::from_utf8(&self.src[start..self.pos])?;
            return Ok(Tok::Num(text.parse().map_err(|e| anyhow!("number {text:?}: {e}"))?));
        }
        if c == b'"' || c == b'\'' {
            return self.string(c);
        }
        if c == b'['
            && (self.peek(1) == b'[' || self.peek(1) == b'=')
            && let Some(s) = self.long_bracket()
        {
            return Ok(Tok::Str(s));
        }
        for op in OPS {
            if self.src[self.pos..].starts_with(op.as_bytes()) {
                self.pos += op.len();
                return Ok(Tok::Op(op));
            }
        }
        bail!("unexpected character {:?} at byte {}", c as char, self.pos)
    }

    fn string(&mut self, quote: u8) -> Result<Tok> {
        self.pos += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let c = self.peek(0);
            if self.pos >= self.src.len() || c == b'\n' {
                bail!("unfinished string");
            }
            self.pos += 1;
            if c == quote {
                break;
            }
            if c != b'\\' {
                out.push(c);
                continue;
            }
            let e = self.peek(0);
            self.pos += 1;
            match e {
                b'n' => out.push(b'\n'),
                b't' => out.push(b'\t'),
                b'r' => out.push(b'\r'),
                b'a' => out.push(7),
                b'b' => out.push(8),
                b'f' => out.push(12),
                b'v' => out.push(11),
                b'\\' | b'"' | b'\'' | b'\n' => out.push(e),
                b'x' => {
                    let h = std::str::from_utf8(&self.src[self.pos..self.pos + 2])?;
                    out.push(u8::from_str_radix(h, 16)?);
                    self.pos += 2;
                }
                d if d.is_ascii_digit() => {
                    let start = self.pos - 1;
                    while self.pos - start < 3 && self.peek(0).is_ascii_digit() {
                        self.pos += 1;
                    }
                    let v: u32 = std::str::from_utf8(&self.src[start..self.pos])?.parse()?;
                    out.push(u8::try_from(v)?);
                }
                other => bail!("unknown escape \\{}", other as char),
            }
        }
        Ok(Tok::Str(String::from_utf8(out)?))
    }
}

pub struct Parser<'a> {
    lex: Lexer<'a>,
    tok: Tok,
    ahead: Option<Tok>,
}

impl<'a> Parser<'a> {
    pub fn new(src: &'a str) -> Result<Self> {
        let mut lex = Lexer::new(src);
        let tok = lex.next()?;
        Ok(Parser { lex, tok, ahead: None })
    }

    /// Byte offset just past the last token read (to find where a function ends).
    pub fn offset(&self) -> usize {
        self.lex.pos
    }

    fn bump(&mut self) -> Result<Tok> {
        let next = match self.ahead.take() {
            Some(t) => t,
            None => self.lex.next()?,
        };
        Ok(std::mem::replace(&mut self.tok, next))
    }

    fn peek2(&mut self) -> Result<&Tok> {
        if self.ahead.is_none() {
            self.ahead = Some(self.lex.next()?);
        }
        Ok(self.ahead.as_ref().expect("just set"))
    }

    fn is_op(&self, op: &str) -> bool {
        matches!(&self.tok, Tok::Op(o) if *o == op)
    }

    fn is_kw(&self, kw: &str) -> bool {
        matches!(&self.tok, Tok::Kw(k) if *k == kw)
    }

    fn expect_op(&mut self, op: &str) -> Result<()> {
        if !self.is_op(op) {
            bail!("expected {op:?}, found {:?}", self.tok);
        }
        self.bump()?;
        Ok(())
    }

    fn expect_kw(&mut self, kw: &str) -> Result<()> {
        if !self.is_kw(kw) {
            bail!("expected {kw:?}, found {:?}", self.tok);
        }
        self.bump()?;
        Ok(())
    }

    fn name(&mut self) -> Result<String> {
        match self.bump()? {
            Tok::Name(n) => Ok(n),
            other => bail!("expected a name, found {other:?}"),
        }
    }

    /// `function (params) body end`, starting at the `function` keyword.
    pub fn function_expr(&mut self) -> Result<Function> {
        self.expect_kw("function")?;
        self.function_body()
    }

    fn function_body(&mut self) -> Result<Function> {
        self.expect_op("(")?;
        let mut params = Vec::new();
        let mut vararg = false;
        if !self.is_op(")") {
            loop {
                if self.is_op("...") {
                    self.bump()?;
                    vararg = true;
                    break;
                }
                params.push(self.name()?);
                if !self.is_op(",") {
                    break;
                }
                self.bump()?;
            }
        }
        self.expect_op(")")?;
        let body = self.block()?;
        self.expect_kw("end")?;
        Ok(Function { params, vararg, body })
    }

    fn block_end(&self) -> bool {
        matches!(&self.tok, Tok::Eof)
            || ["end", "else", "elseif", "until"].iter().any(|k| self.is_kw(k))
    }

    fn block(&mut self) -> Result<Vec<Stat>> {
        let mut out = Vec::new();
        while !self.block_end() {
            if self.is_op(";") {
                self.bump()?;
                continue;
            }
            let is_return = self.is_kw("return");
            out.push(self.statement()?);
            if is_return {
                while self.is_op(";") {
                    self.bump()?;
                }
                break;
            }
        }
        Ok(out)
    }

    fn statement(&mut self) -> Result<Stat> {
        if self.is_kw("local") {
            self.bump()?;
            if self.is_kw("function") {
                self.bump()?;
                self.name()?;
                self.function_body()?;
                return Ok(Stat::FunctionDecl);
            }
            let mut names = vec![self.name()?];
            while self.is_op(",") {
                self.bump()?;
                names.push(self.name()?);
            }
            let exprs = if self.is_op("=") {
                self.bump()?;
                self.expr_list()?
            } else {
                Vec::new()
            };
            return Ok(Stat::Local(names, exprs));
        }
        if self.is_kw("function") {
            self.bump()?;
            self.name()?;
            while self.is_op(".") || self.is_op(":") {
                self.bump()?;
                self.name()?;
            }
            self.function_body()?;
            return Ok(Stat::FunctionDecl);
        }
        if self.is_kw("return") {
            self.bump()?;
            let exprs =
                if self.block_end() || self.is_op(";") { Vec::new() } else { self.expr_list()? };
            return Ok(Stat::Return(exprs));
        }
        if self.is_kw("break") {
            self.bump()?;
            return Ok(Stat::Break);
        }
        if self.is_kw("do") {
            self.bump()?;
            let b = self.block()?;
            self.expect_kw("end")?;
            return Ok(Stat::Do(b));
        }
        if self.is_kw("while") {
            self.bump()?;
            let cond = self.expr()?;
            self.expect_kw("do")?;
            let b = self.block()?;
            self.expect_kw("end")?;
            return Ok(Stat::While(cond, b));
        }
        if self.is_kw("repeat") {
            self.bump()?;
            let b = self.block()?;
            self.expect_kw("until")?;
            let cond = self.expr()?;
            return Ok(Stat::Repeat(b, cond));
        }
        if self.is_kw("if") {
            self.bump()?;
            let mut arms = Vec::new();
            let cond = self.expr()?;
            self.expect_kw("then")?;
            arms.push((cond, self.block()?));
            let mut otherwise = None;
            loop {
                if self.is_kw("elseif") {
                    self.bump()?;
                    let cond = self.expr()?;
                    self.expect_kw("then")?;
                    arms.push((cond, self.block()?));
                } else if self.is_kw("else") {
                    self.bump()?;
                    otherwise = Some(self.block()?);
                } else {
                    break;
                }
            }
            self.expect_kw("end")?;
            return Ok(Stat::If(arms, otherwise));
        }
        if self.is_kw("for") {
            self.bump()?;
            let first = self.name()?;
            if self.is_op("=") {
                self.bump()?;
                let start = self.expr()?;
                self.expect_op(",")?;
                let stop = self.expr()?;
                let step = if self.is_op(",") {
                    self.bump()?;
                    Some(self.expr()?)
                } else {
                    None
                };
                self.expect_kw("do")?;
                let b = self.block()?;
                self.expect_kw("end")?;
                return Ok(Stat::NumFor(first, start, stop, step, b));
            }
            let mut names = vec![first];
            while self.is_op(",") {
                self.bump()?;
                names.push(self.name()?);
            }
            self.expect_kw("in")?;
            let exprs = self.expr_list()?;
            self.expect_kw("do")?;
            let b = self.block()?;
            self.expect_kw("end")?;
            return Ok(Stat::GenFor(names, exprs, b));
        }
        // Assignment or call statement.
        let e = self.suffixed()?;
        if self.is_op("=") || self.is_op(",") {
            let mut targets = vec![e];
            while self.is_op(",") {
                self.bump()?;
                targets.push(self.suffixed()?);
            }
            self.expect_op("=")?;
            let exprs = self.expr_list()?;
            return Ok(Stat::Assign(targets, exprs));
        }
        match e {
            Expr::Call(..) | Expr::Method(..) => Ok(Stat::Call(e)),
            other => bail!("expression statement {other:?}"),
        }
    }

    fn expr_list(&mut self) -> Result<Vec<Expr>> {
        let mut out = vec![self.expr()?];
        while self.is_op(",") {
            self.bump()?;
            out.push(self.expr()?);
        }
        Ok(out)
    }

    pub fn expr(&mut self) -> Result<Expr> {
        self.sub_expr(0)
    }

    fn binop(&self) -> Option<(BinOp, u8, u8)> {
        // (op, left priority, right priority), as in Lua 5.1's lparser.c.
        let (op, l, r) = match &self.tok {
            Tok::Kw("or") => (BinOp::Or, 1, 1),
            Tok::Kw("and") => (BinOp::And, 2, 2),
            Tok::Op("<") => (BinOp::Lt, 3, 3),
            Tok::Op(">") => (BinOp::Gt, 3, 3),
            Tok::Op("<=") => (BinOp::Le, 3, 3),
            Tok::Op(">=") => (BinOp::Ge, 3, 3),
            Tok::Op("~=") => (BinOp::Ne, 3, 3),
            Tok::Op("==") => (BinOp::Eq, 3, 3),
            Tok::Op("..") => (BinOp::Concat, 5, 4),
            Tok::Op("+") => (BinOp::Add, 6, 6),
            Tok::Op("-") => (BinOp::Sub, 6, 6),
            Tok::Op("*") => (BinOp::Mul, 7, 7),
            Tok::Op("/") => (BinOp::Div, 7, 7),
            Tok::Op("%") => (BinOp::Mod, 7, 7),
            Tok::Op("^") => (BinOp::Pow, 10, 9),
            _ => return None,
        };
        Some((op, l, r))
    }

    const UNARY_PRIORITY: u8 = 8;

    fn sub_expr(&mut self, limit: u8) -> Result<Expr> {
        let mut left = if self.is_kw("not") || self.is_op("-") || self.is_op("#") {
            let op = match self.bump()? {
                Tok::Kw("not") => UnOp::Not,
                Tok::Op("-") => UnOp::Neg,
                _ => UnOp::Len,
            };
            Expr::Un(op, Box::new(self.sub_expr(Self::UNARY_PRIORITY)?))
        } else {
            self.simple()?
        };
        while let Some((op, l, r)) = self.binop() {
            if l <= limit {
                break;
            }
            self.bump()?;
            let right = self.sub_expr(r)?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn simple(&mut self) -> Result<Expr> {
        let e = match &self.tok {
            Tok::Num(n) => {
                let n = *n;
                self.bump()?;
                Expr::Num(n)
            }
            Tok::Str(_) => match self.bump()? {
                Tok::Str(s) => Expr::Str(s),
                _ => unreachable!(),
            },
            Tok::Kw("nil") => {
                self.bump()?;
                Expr::Nil
            }
            Tok::Kw("true") => {
                self.bump()?;
                Expr::True
            }
            Tok::Kw("false") => {
                self.bump()?;
                Expr::False
            }
            Tok::Op("...") => {
                self.bump()?;
                Expr::Vararg
            }
            Tok::Op("{") => self.table()?,
            Tok::Kw("function") => {
                self.function_expr()?;
                Expr::Function
            }
            _ => return self.suffixed(),
        };
        Ok(e)
    }

    fn primary(&mut self) -> Result<Expr> {
        if self.is_op("(") {
            self.bump()?;
            let e = self.expr()?;
            self.expect_op(")")?;
            return Ok(Expr::Paren(Box::new(e)));
        }
        Ok(Expr::Name(self.name()?))
    }

    fn suffixed(&mut self) -> Result<Expr> {
        let mut e = self.primary()?;
        loop {
            if self.is_op(".") {
                self.bump()?;
                e = Expr::Index(Box::new(e), Box::new(Expr::Str(self.name()?)));
            } else if self.is_op("[") {
                self.bump()?;
                let k = self.expr()?;
                self.expect_op("]")?;
                e = Expr::Index(Box::new(e), Box::new(k));
            } else if self.is_op(":") {
                self.bump()?;
                let m = self.name()?;
                let args = self.call_args()?;
                e = Expr::Method(Box::new(e), m, args);
            } else if self.is_op("(") || self.is_op("{") || matches!(self.tok, Tok::Str(_)) {
                let args = self.call_args()?;
                e = Expr::Call(Box::new(e), args);
            } else {
                return Ok(e);
            }
        }
    }

    fn call_args(&mut self) -> Result<Vec<Expr>> {
        if let Tok::Str(_) = &self.tok {
            return match self.bump()? {
                Tok::Str(s) => Ok(vec![Expr::Str(s)]),
                _ => unreachable!(),
            };
        }
        if self.is_op("{") {
            return Ok(vec![self.table()?]);
        }
        self.expect_op("(")?;
        if self.is_op(")") {
            self.bump()?;
            return Ok(Vec::new());
        }
        let args = self.expr_list()?;
        self.expect_op(")")?;
        Ok(args)
    }

    fn table(&mut self) -> Result<Expr> {
        self.expect_op("{")?;
        let mut fields = Vec::new();
        while !self.is_op("}") {
            if self.is_op("[") {
                self.bump()?;
                let k = self.expr()?;
                self.expect_op("]")?;
                self.expect_op("=")?;
                fields.push(Field::Keyed(k, self.expr()?));
            } else if matches!(self.tok, Tok::Name(_)) && matches!(self.peek2()?, Tok::Op("=")) {
                let n = self.name()?;
                self.expect_op("=")?;
                fields.push(Field::Named(n, self.expr()?));
            } else {
                fields.push(Field::Pos(self.expr()?));
            }
            if self.is_op(",") || self.is_op(";") {
                self.bump()?;
            } else {
                break;
            }
        }
        self.expect_op("}")?;
        Ok(Expr::Table(fields))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_typical_entries() {
        let src = r#"function(num) return { mod("Damage", "INC", num, nil, ModFlag.Attack, { type = "Condition", var = "LowLife" }) } end"#;
        let f = Parser::new(src).unwrap().function_expr().unwrap();
        assert_eq!(f.params, ["num"]);
        assert!(matches!(&f.body[..], [Stat::Return(e)] if matches!(&e[..], [Expr::Table(_)])));
        let src = "function(_, a, b) -- comment\n local x = a:lower() .. \"s\" if x == 'y' then return nil elseif not b then x = #x else end return { x } end";
        let f = Parser::new(src).unwrap().function_expr().unwrap();
        assert_eq!(f.body.len(), 3);
        // Operator precedence: -x^2 is -(x^2); a .. b .. c is right associative.
        let e = Parser::new("-x^2").unwrap().expr().unwrap();
        assert!(matches!(e, Expr::Un(UnOp::Neg, b) if matches!(*b, Expr::Bin(BinOp::Pow, ..))));
        let e = Parser::new("1 + 2 * 3 == 7 and x or y").unwrap().expr().unwrap();
        assert!(matches!(e, Expr::Bin(BinOp::Or, ..)));
    }
}
