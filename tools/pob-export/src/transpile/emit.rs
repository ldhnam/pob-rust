//! Rust code generation for transpiled ModParser function entries.
//!
//! [`generate`] walks a parsed Lua [`Function`] and returns Rust source text. Each AST node is
//! turned into a Rust snippet with `format!`, and the snippets nest the same way the AST does: a
//! statement's text contains its expressions' text. The output calls `pob_modparser::lua_rt`
//! (imported as `rt`), and every Lua value is an `LV`, the runtime's dynamic value type.
//! Anything the generator can't translate returns `Err(reason)`, which makes the entry a stub.
//!
//! Lua locals become Rust variables named `l_<name>_<n>`; temporaries are `t<n>`. The counter
//! keeps names unique, so Lua's shadowing rules don't clash with Rust's.

use std::collections::{BTreeMap, HashMap};

use super::ast::*;

/// How an upvalue (a variable the Lua function captured from outside) is provided to the
/// generated code.
#[derive(Debug, Clone, PartialEq)]
pub enum Upvalue {
    /// A per-entry constant (string, number, boolean, nil or data table): `up[index]`.
    Constant(usize),
    /// A module-level table available from `rt::module_table(name)`.
    ModuleTable(String),
    /// A function available as `rt::builtin(name, ...)`.
    Builtin(String),
    /// Not available; using it makes the entry a stub.
    Unsupported(String),
}

/// Global constant tables folded at transpile time (`ModFlag.Attack` -> a number).
///
/// `type` makes a short alias for a longer type; it is not a new type.
pub type Constants = HashMap<String, BTreeMap<String, f64>>;

/// Plain-data `data.<name>` values (as JSON) that entries read, embedded as constants.
pub type DataValues = HashMap<String, String>;

/// Module-level tables the runtime provides by name.
pub const MODULE_TABLES: &[&str] = &[
    "gemIdLookup",
    "conquerorList",
    "flagTypes",
    "suffixTypes",
    "penTypes",
    "resourceTypes",
    "regenTypes",
    "degenTypes",
    "costTypes",
    "baseCostTypes",
    "dmgTypes",
    "damageTypeList",
];

/// Functions the runtime provides by name (as upvalues or globals).
pub const BUILTINS: &[&str] = &[
    "new",
    "mod",
    "flag",
    "tonumber",
    "tostring",
    "type",
    "unpack",
    "select",
    "t_insert",
    "copyTable",
    "isValueInArray",
    "bor",
    "band",
    "bnot",
    "m_floor",
    "m_ceil",
    "m_min",
    "m_max",
    "round",
    "firstToUpper",
    "explodeFunc",
    "grantedExtraSkill",
    "triggerExtraSkill",
    "extraSupport",
    "dealNoNonDamageType",
    "timelessJewel",
];

/// Library tables whose functions map to `rt::builtin("lib.fn", ...)`.
const LIBS: &[&str] = &["math", "string", "table", "bit", "modLib"];

/// Generates one Rust function named `fn_name`. `Err` carries why the entry stays a stub.
///
/// The function has the signature `fn(up: &[LV], args: &[LV]) -> RtResult<Vec<LV>>`: captured
/// values, call arguments, and the list of Lua return values.
pub fn generate(
    fn_name: &str,
    f: &Function,
    upvalues: &HashMap<String, Upvalue>,
    constants: &Constants,
    data_values: &DataValues,
) -> Result<String, String> {
    let mut g = Gen {
        scopes: vec![HashMap::new()],
        fn_base: 0,
        counter: 0,
        upvalues,
        constants,
        data_values,
        nparams: f.params.len(),
    };
    let mut out = format!("pub fn {fn_name}(up: &[LV], args: &[LV]) -> RtResult<Vec<LV>> {{\n");
    out.push_str("    let _ = up;\n");
    for (i, p) in f.params.iter().enumerate() {
        let id = g.declare(p);
        out.push_str(&format!("    let mut {id} = rt::arg(args, {i});\n"));
    }
    out.push_str(&g.block(&f.body)?);
    out.push_str("    Ok(Vec::new())\n}\n");
    Ok(out)
}

/// Code generator state for one function (and the closures nested in it).
///
/// The `'a` references borrow lookup tables owned by the caller for the duration of `generate`.
struct Gen<'a> {
    /// A stack of scopes, innermost last. Each maps a Lua local name to its Rust variable name.
    scopes: Vec<HashMap<String, String>>,
    /// Index into `scopes` where the current (innermost) function's scopes start; locals below it
    /// are captured copies (read-only).
    fn_base: usize,
    /// Source of unique suffixes for variable names.
    counter: usize,
    upvalues: &'a HashMap<String, Upvalue>,
    constants: &'a Constants,
    data_values: &'a DataValues,
    /// Parameter count of the current function; `...` starts at this argument index.
    nparams: usize,
}

/// A Lua string literal as Rust code. `{s:?}` prints `s` as a quoted, escaped Rust string.
fn lit_str(s: &str) -> String {
    format!("rt::s({s:?})")
}

/// A Lua number literal as Rust code. `{n:?}` keeps the full precision, and `_f64` fixes the
/// type.
fn lit_num(n: f64) -> String {
    format!("rt::num({n:?}_f64)")
}

impl Gen<'_> {
    /// A fresh temporary variable name.
    fn tmp(&mut self) -> String {
        self.counter += 1;
        format!("t{}", self.counter)
    }

    /// Declares Lua local `name` in the innermost scope and returns its unique Rust name.
    fn declare(&mut self, name: &str) -> String {
        self.counter += 1;
        let clean: String =
            name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        let id = format!("l_{clean}_{}", self.counter);
        self.scopes.last_mut().expect("a scope").insert(name.to_string(), id.clone());
        id
    }

    /// The Rust name of the visible Lua local `name`, searching from the innermost scope out.
    fn local(&self, name: &str) -> Option<&String> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }

    /// Whether `name` is a local of the current function (assignable), not a captured copy.
    fn own_local(&self, name: &str) -> bool {
        self.scopes[self.fn_base..].iter().any(|s| s.contains_key(name))
    }

    /// A nested function as a Rust closure over copies of the visible locals and `up`.
    ///
    /// The closure is a `move` closure: it owns its copies, so it can outlive the current
    /// function. Because they are copies, the inner function can read outer locals but not
    /// assign to them (see [`Gen::own_local`]).
    fn closure(&mut self, f: &Function) -> Result<String, String> {
        let visible: Vec<String> = {
            // Inner scopes shadow outer ones; sorted so codegen output is stable.
            let mut seen = std::collections::HashSet::new();
            let mut ids = Vec::new();
            for scope in self.scopes.iter().rev() {
                for (name, id) in scope {
                    if seen.insert(name.clone()) {
                        ids.push(id.clone());
                    }
                }
            }
            ids.sort();
            ids
        };
        let saved_base = self.fn_base;
        let saved_np = self.nparams;
        self.scopes.push(HashMap::new());
        self.fn_base = self.scopes.len() - 1;
        self.nparams = f.params.len();
        let mut body = String::new();
        for (i, p) in f.params.iter().enumerate() {
            let id = self.declare(p);
            body.push_str(&format!("let mut {id} = rt::arg(args, {i});\n"));
        }
        // Restore the outer state before using `?`, so an error doesn't leave it half-changed.
        let inner = self.block(&f.body);
        self.scopes.pop();
        self.fn_base = saved_base;
        self.nparams = saved_np;
        body.push_str(&inner?);
        let captures: String =
            visible.iter().map(|id| format!("let {id} = {id}.clone(); ")).collect();
        Ok(format!(
            "{{ {captures}let up: Vec<LV> = up.to_vec(); rt::closure_from(move |args: &[LV]| -> RtResult<Vec<LV>> {{ let up: &[LV] = &up; let _ = up; {body} Ok(Vec::new()) }}) }}"
        ))
    }

    /// A list of statements in a new scope.
    fn block(&mut self, stats: &[Stat]) -> Result<String, String> {
        self.scopes.push(HashMap::new());
        let mut out = String::new();
        for s in stats {
            out.push_str(&self.stat(s)?);
        }
        self.scopes.pop();
        Ok(out)
    }

    /// One statement as Rust code (one or more lines).
    fn stat(&mut self, s: &Stat) -> Result<String, String> {
        Ok(match s {
            Stat::Local(names, exprs) => {
                // The common case `local x = e` needs no temporary. Otherwise `rt::adjust` pads
                // or cuts the values to the number of names, as Lua does.
                if names.len() == 1 && exprs.len() == 1 {
                    let v = self.expr(&exprs[0])?;
                    let id = self.declare(&names[0]);
                    format!("let mut {id} = {v};\n")
                } else {
                    let vals = self.expr_list(exprs)?;
                    let t = self.tmp();
                    let mut out = format!("let {t} = rt::adjust({vals}, {});\n", names.len());
                    for (i, n) in names.iter().enumerate() {
                        let id = self.declare(n);
                        out.push_str(&format!("let mut {id} = {t}[{i}].clone();\n"));
                    }
                    out
                }
            }
            Stat::Assign(targets, exprs) => {
                // Evaluate all values first, then assign, so `a, b = b, a` swaps correctly.
                let vals = self.expr_list(exprs)?;
                let t = self.tmp();
                let mut out = format!("let {t} = rt::adjust({vals}, {});\n", targets.len());
                for (i, target) in targets.iter().enumerate() {
                    match target {
                        Expr::Name(n) if self.own_local(n) => {
                            let id = self.local(n).expect("own local").clone();
                            out.push_str(&format!("{id} = {t}[{i}].clone();\n"));
                        }
                        Expr::Name(n) if self.local(n).is_some() => {
                            return Err(format!("assignment to captured upvalue `{n}`"));
                        }
                        Expr::Name(n) => return Err(format!("assignment to non-local `{n}`")),
                        Expr::Index(obj, key) => {
                            let o = self.expr(obj)?;
                            let k = self.expr(key)?;
                            out.push_str(&format!("rt::setindex(&{o}, {k}, {t}[{i}].clone())?;\n"));
                        }
                        other => return Err(format!("assignment target {other:?}")),
                    }
                }
                out
            }
            Stat::Call(e) => format!("let _ = {};\n", self.multi(e)?),
            Stat::If(arms, otherwise) => {
                let mut out = String::new();
                for (i, (cond, body)) in arms.iter().enumerate() {
                    let c = self.expr(cond)?;
                    let b = self.block(body)?;
                    out.push_str(&format!(
                        "{}if rt::truthy(&{c}) {{\n{b}}}",
                        if i == 0 { "" } else { " else " }
                    ));
                }
                if let Some(body) = otherwise {
                    let b = self.block(body)?;
                    out.push_str(&format!(" else {{\n{b}}}"));
                }
                out.push('\n');
                out
            }
            // Lua's numeric `for` becomes a `while` loop. The bounds and step are evaluated once,
            // and a negative step counts down.
            Stat::NumFor(var, start, stop, step, body) => {
                let (s, e) = (self.expr(start)?, self.expr(stop)?);
                let st = match step {
                    Some(x) => self.expr(x)?,
                    None => lit_num(1.0),
                };
                let (ts, te, tst, ti) = (self.tmp(), self.tmp(), self.tmp(), self.tmp());
                self.scopes.push(HashMap::new());
                let id = self.declare(var);
                let b = self.block(body)?;
                self.scopes.pop();
                format!(
                    "{{ let {ts} = rt::for_num(&{s})?; let {te} = rt::for_num(&{e})?; let {tst} = rt::for_num(&{st})?;\n\
                     let mut {ti} = {ts};\n\
                     while ({tst} > 0.0 && {ti} <= {te}) || ({tst} <= 0.0 && {ti} >= {te}) {{\n\
                     let mut {id} = rt::num({ti});\n{b}{ti} += {tst};\n}} }}\n"
                )
            }
            // `for ... in s:gmatch(pattern)` becomes a Rust `for` over the runtime's matches.
            Stat::GenFor(names, exprs, body) if matches!(&exprs[..], [Expr::Method(_, m, a)] if m == "gmatch" && a.len() == 1) =>
            {
                // `let ... else` destructures the slice; the match guard above ensures it fits.
                let [Expr::Method(obj, _, args)] = &exprs[..] else { unreachable!() };
                let (o, p) = (self.expr(obj)?, self.expr(&args[0])?);
                let tv = self.tmp();
                self.scopes.push(HashMap::new());
                let mut binds = String::new();
                for (i, n) in names.iter().enumerate() {
                    let id = self.declare(n);
                    binds.push_str(&format!(
                        "let mut {id} = {tv}.get({i}).cloned().unwrap_or(LV::Nil);\n"
                    ));
                }
                let b = self.block(body)?;
                self.scopes.pop();
                format!("for {tv} in rt::gmatch(&{o}, &{p})? {{\n{binds}{b}}}\n")
            }
            // Otherwise only `pairs(t)` and `ipairs(t)` (the real globals, not locals) work.
            Stat::GenFor(names, exprs, body) => {
                let iter = match &exprs[..] {
                    [Expr::Call(callee, args)] if args.len() == 1 => match &**callee {
                        Expr::Name(n)
                            if (n == "ipairs" || n == "pairs") && self.local(n).is_none() =>
                        {
                            let t = self.expr(&args[0])?;
                            format!("rt::{n}(&{t})?")
                        }
                        other => return Err(format!("generic for over {other:?}")),
                    },
                    other => return Err(format!("generic for over {other:?}")),
                };
                if names.len() > 2 {
                    return Err("generic for with more than two names".into());
                }
                let (tk, tv) = (self.tmp(), self.tmp());
                self.scopes.push(HashMap::new());
                let k = self.declare(&names[0]);
                let mut binds = format!("let mut {k} = {tk};\n");
                if let Some(vn) = names.get(1) {
                    let v = self.declare(vn);
                    binds.push_str(&format!("let mut {v} = {tv};\n"));
                } else {
                    binds.push_str(&format!("let _ = {tv};\n"));
                }
                let b = self.block(body)?;
                self.scopes.pop();
                format!("for ({tk}, {tv}) in {iter} {{\n{binds}{b}}}\n")
            }
            Stat::While(cond, body) => {
                let c = self.expr(cond)?;
                let b = self.block(body)?;
                format!("while rt::truthy(&{c}) {{\n{b}}}\n")
            }
            Stat::Repeat(body, cond) => {
                // One scope for body and condition: in Lua, `until` can see the body's locals.
                self.scopes.push(HashMap::new());
                let mut b = String::new();
                for s in body {
                    b.push_str(&self.stat(s)?);
                }
                let c = self.expr(cond)?;
                self.scopes.pop();
                format!("loop {{\n{b}if rt::truthy(&{c}) {{ break; }}\n}}\n")
            }
            Stat::Do(body) => format!("{{\n{}}}\n", self.block(body)?),
            Stat::Return(exprs) => format!("return Ok({});\n", self.expr_list(exprs)?),
            Stat::Break => "break;\n".into(),
            Stat::LocalFunction(name, f) => {
                // The closure captures copies taken before the assignment, so recursion isn't
                // supported (no entry needs it).
                let id = self.declare(name);
                let c = self.closure(f)?;
                format!("let mut {id} = LV::Nil;\n{id} = {c};\n")
            }
            Stat::FunctionDecl => return Err("a global function declaration".into()),
        })
    }

    /// A list of expressions as a `Vec<LV>`, the last one expanded if it's a call or `...`.
    fn expr_list(&mut self, exprs: &[Expr]) -> Result<String, String> {
        let Some((last, init)) = exprs.split_last() else { return Ok("Vec::<LV>::new()".into()) };
        let mut parts = Vec::new();
        for e in init {
            parts.push(self.expr(e)?);
        }
        if matches!(last, Expr::Call(..) | Expr::Method(..) | Expr::Vararg) {
            let m = self.multi(last)?;
            if parts.is_empty() {
                return Ok(m);
            }
            let t = self.tmp();
            return Ok(format!(
                "{{ let mut {t} = vec![{}]; {t}.extend({m}); {t} }}",
                parts.join(", ")
            ));
        }
        parts.push(self.expr(last)?);
        Ok(format!("vec![{}]", parts.join(", ")))
    }

    /// An expression producing all its values (`Vec<LV>`).
    fn multi(&mut self, e: &Expr) -> Result<String, String> {
        match e {
            Expr::Call(callee, args) => self.call(callee, args),
            Expr::Method(obj, name, args) => {
                let o = self.expr(obj)?;
                let rest = self.expr_list(args)?;
                let t = self.tmp();
                Ok(format!("{{ let {t} = {o}; rt::method(&{t}, {name:?}, &{rest})? }}"))
            }
            Expr::Vararg => {
                Ok(format!("args.get({}..).map(|a| a.to_vec()).unwrap_or_default()", self.nparams))
            }
            other => Ok(format!("vec![{}]", self.expr(other)?)),
        }
    }

    /// A function call producing all its results (`Vec<LV>`).
    ///
    /// Built-ins and library functions (`string.format`) become `rt::builtin("name", ...)`;
    /// calls of Lua values (locals, captured closures) go through `rt::call`.
    fn call(&mut self, callee: &Expr, args: &[Expr]) -> Result<String, String> {
        let name = match callee {
            Expr::Name(n) => {
                if self.local(n).is_some() {
                    let f = self.expr(callee)?;
                    let a = self.expr_list(args)?;
                    let t = self.tmp();
                    return Ok(format!("{{ let {t} = {f}; rt::call(&{t}, &{a})? }}"));
                }
                match self.upvalues.get(n) {
                    Some(Upvalue::Builtin(b)) => b.clone(),
                    Some(Upvalue::Unsupported(why)) => return Err(why.clone()),
                    Some(Upvalue::Constant(i)) => {
                        let a = self.expr_list(args)?;
                        return Ok(format!("rt::call(&up[{i}], &{a})?"));
                    }
                    Some(other) => return Err(format!("call of upvalue `{n}` ({other:?})")),
                    None if BUILTINS.contains(&n.as_str()) => n.clone(),
                    None => return Err(format!("call of global `{n}`")),
                }
            }
            Expr::Index(lib, func) => match (&**lib, &**func) {
                (Expr::Name(l), Expr::Str(f))
                    if LIBS.contains(&l.as_str())
                        && self.local(l).is_none()
                        && !self.upvalues.contains_key(l) =>
                {
                    format!("{l}.{f}")
                }
                _ => {
                    let f = self.expr(callee)?;
                    let a = self.expr_list(args)?;
                    let t = self.tmp();
                    return Ok(format!("{{ let {t} = {f}; rt::call(&{t}, &{a})? }}"));
                }
            },
            other => {
                let f = self.expr(other)?;
                let a = self.expr_list(args)?;
                let t = self.tmp();
                return Ok(format!("{{ let {t} = {f}; rt::call(&{t}, &{a})? }}"));
            }
        };
        let a = self.expr_list(args)?;
        Ok(format!("rt::builtin({name:?}, &{a})?"))
    }

    /// An expression producing exactly one value (`LV`). Calls keep only their first result.
    fn expr(&mut self, e: &Expr) -> Result<String, String> {
        Ok(match e {
            Expr::Nil => "LV::Nil".into(),
            Expr::True => "LV::Bool(true)".into(),
            Expr::False => "LV::Bool(false)".into(),
            Expr::Num(n) => lit_num(*n),
            Expr::Str(s) => lit_str(s),
            Expr::Vararg => format!("rt::arg(args, {})", self.nparams),
            Expr::Function(f) => self.closure(f)?,
            Expr::Name(n) => {
                if let Some(id) = self.local(n) {
                    format!("{id}.clone()")
                } else {
                    match self.upvalues.get(n) {
                        Some(Upvalue::Constant(i)) => format!("up[{i}].clone()"),
                        Some(Upvalue::ModuleTable(t)) => format!("rt::module_table({t:?})?"),
                        Some(Upvalue::Builtin(b)) => {
                            return Err(format!("function `{b}` used as a value"));
                        }
                        Some(Upvalue::Unsupported(why)) => return Err(why.clone()),
                        None => return Err(format!("global `{n}`")),
                    }
                }
            }
            Expr::Index(obj, key) => {
                // `&**obj` turns `&Box<Expr>` into `&Expr` so it can be matched as a pattern.
                // A global constant (`ModFlag.Attack`) is folded to its number.
                if let (Expr::Name(g), Expr::Str(k)) = (&**obj, &**key)
                    && self.local(g).is_none()
                    && !self.upvalues.contains_key(g)
                    && let Some(table) = self.constants.get(g)
                {
                    return Ok(table.get(k).map_or("LV::Nil".into(), |v| lit_num(*v)));
                }
                // `data.mapMods` (map affixes with functions): built by the generated
                // `map_mods()` in `config_apply.rs`, the only file that reads it.
                if let (Expr::Name(g), Expr::Str(k)) = (&**obj, &**key)
                    && g == "data"
                    && k == "mapMods"
                    && self.local(g).is_none()
                    && !self.upvalues.contains_key(g)
                {
                    return Ok("map_mods()?".into());
                }
                // `data.<name>` holding plain data: embedded as a constant.
                if let (Expr::Name(g), Expr::Str(k)) = (&**obj, &**key)
                    && g == "data"
                    && self.local(g).is_none()
                    && !self.upvalues.contains_key(g)
                {
                    return match self.data_values.get(k) {
                        Some(json) => Ok(format!("rt::constant({json:?})")),
                        None => Err(format!("`data.{k}` isn't plain data")),
                    };
                }
                // A library function used as a value (`string.upper`).
                if let (Expr::Name(l), Expr::Str(f)) = (&**obj, &**key)
                    && LIBS.contains(&l.as_str())
                    && self.local(l).is_none()
                    && !self.upvalues.contains_key(l)
                {
                    return Ok(format!("rt::func({:?})", format!("{l}.{f}")));
                }
                let o = self.expr(obj)?;
                let k = self.expr(key)?;
                format!("rt::index(&{o}, &{k})?")
            }
            Expr::Call(..) | Expr::Method(..) => format!("rt::first({})", self.multi(e)?),
            Expr::Table(fields) => {
                // As in Lua, a call or `...` as the last positional item expands to all its
                // values (`rt::Item::Multi`).
                let mut items = Vec::new();
                for (i, f) in fields.iter().enumerate() {
                    let last = i + 1 == fields.len();
                    items.push(match f {
                        Field::Pos(x)
                            if last
                                && matches!(
                                    x,
                                    Expr::Call(..) | Expr::Method(..) | Expr::Vararg
                                ) =>
                        {
                            format!("rt::Item::Multi({})", self.multi(x)?)
                        }
                        Field::Pos(x) => format!("rt::Item::Pos({})", self.expr(x)?),
                        Field::Named(n, x) => {
                            format!("rt::Item::Keyed({}, {})", lit_str(n), self.expr(x)?)
                        }
                        Field::Keyed(k, x) => {
                            let k = self.expr(k)?;
                            format!("rt::Item::Keyed({k}, {})", self.expr(x)?)
                        }
                    });
                }
                format!("rt::table(vec![{}])?", items.join(", "))
            }
            Expr::Bin(op, a, b) => {
                let (x, y) = (self.expr(a)?, self.expr(b)?);
                let (ta, tb) = (self.tmp(), self.tmp());
                match op {
                    // `and`/`or` short-circuit: `y` sits inside an `if`, so it runs only when
                    // needed, and the result is one of the operands, as in Lua.
                    BinOp::And => format!(
                        "{{ let {ta} = {x}; if rt::truthy(&{ta}) {{ {y} }} else {{ {ta} }} }}"
                    ),
                    BinOp::Or => format!(
                        "{{ let {ta} = {x}; if rt::truthy(&{ta}) {{ {ta} }} else {{ {y} }} }}"
                    ),
                    _ => {
                        let body = match op {
                            BinOp::Add => format!("rt::add(&{ta}, &{tb})?"),
                            BinOp::Sub => format!("rt::sub(&{ta}, &{tb})?"),
                            BinOp::Mul => format!("rt::mul(&{ta}, &{tb})?"),
                            BinOp::Div => format!("rt::div(&{ta}, &{tb})?"),
                            BinOp::Mod => format!("rt::modulo(&{ta}, &{tb})?"),
                            BinOp::Pow => format!("rt::pow(&{ta}, &{tb})?"),
                            BinOp::Concat => format!("rt::concat(&{ta}, &{tb})?"),
                            BinOp::Eq => format!("LV::Bool(rt::eq(&{ta}, &{tb}))"),
                            BinOp::Ne => format!("LV::Bool(!rt::eq(&{ta}, &{tb}))"),
                            BinOp::Lt => format!("LV::Bool(rt::lt(&{ta}, &{tb})?)"),
                            BinOp::Le => format!("LV::Bool(rt::le(&{ta}, &{tb})?)"),
                            // `a > b` is `b < a`, as Lua defines it.
                            BinOp::Gt => format!("LV::Bool(rt::lt(&{tb}, &{ta})?)"),
                            BinOp::Ge => format!("LV::Bool(rt::le(&{tb}, &{ta})?)"),
                            BinOp::And | BinOp::Or => unreachable!(),
                        };
                        format!("{{ let {ta} = {x}; let {tb} = {y}; {body} }}")
                    }
                }
            }
            Expr::Un(op, a) => {
                let x = self.expr(a)?;
                match op {
                    UnOp::Not => format!("LV::Bool(!rt::truthy(&{x}))"),
                    UnOp::Neg => format!("rt::neg(&{x})?"),
                    UnOp::Len => format!("rt::len(&{x})?"),
                }
            }
            Expr::Paren(x) => self.expr(x)?,
        })
    }
}
