//! A small Lua-like runtime that the transpiled ModParser functions run on.
//!
//! Path of Building (PoB) parses mod text in Lua, and many entries of its pattern tables are
//! Lua functions. `pob-export codegen` turns those into Rust in `generated/functions.rs`; that
//! code works on [`LV`] values and calls the helpers here ([`add`], [`index`], [`call`],
//! [`builtin`], ...). Values follow Lua rules where the functions rely on them: truthiness,
//! numeric strings in arithmetic, `..` with LuaJIT's number format, and tables with an array
//! part. Results become typed mods by going through JSON, in the shape `pob-export` writes.
//!
//! Rust patterns used here:
//! - A Lua table is shared by reference, so [`Tab`] is `Rc<RefCell<LTable>>`. `Rc` lets many
//!   values own the same table, and `RefCell` allows changing it through those shared handles
//!   (borrow rules are checked at run time instead of compile time).
//! - A Lua function value is a [`Closure`] wrapping `Rc<dyn Fn ...>`: any Rust closure fits
//!   behind the `dyn Fn` trait object, and `Rc` makes it cheap to copy.
//! - `Rc` can't be shared between threads, so caches of `LV` values use `thread_local!`
//!   (one cache per thread) rather than a global `static`.

use std::cell::RefCell;
use std::rc::Rc;

use pob_lua_pattern::{Capture, Replacement};
use serde_json::{Map, Value};

use crate::helpers::{self, Level, TriggerOptions};
use crate::lua::tonumber;

/// A runtime error, at a point where PoB's Lua code would raise an error too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtError(pub String);

pub type RtResult<T> = Result<T, RtError>;

fn err<T>(msg: impl Into<String>) -> RtResult<T> {
    Err(RtError(msg.into()))
}

/// A Lua value.
///
/// Cloning is cheap: strings, tables and closures sit behind `Rc`, so a clone copies a pointer,
/// and a cloned table is the same table (as in Lua).
#[derive(Clone, Debug, Default)]
pub enum LV {
    #[default]
    Nil,
    Bool(bool),
    Num(f64),
    Str(Rc<str>),
    Table(Tab),
    /// A library function used as a value (e.g. `string.upper` passed to `gsub`).
    Fn(&'static str),
    /// A transpiled Lua function value (a closure).
    Closure(Closure),
}

/// The body of a Lua function value: arguments in, results out.
///
/// `dyn Fn` is a trait object: any closure with this signature, whatever it captured.
pub type ClosureFn = dyn Fn(&[LV]) -> RtResult<Vec<LV>>;

/// A callable Lua function value.
#[derive(Clone)]
pub struct Closure(pub Rc<ClosureFn>);

impl std::fmt::Debug for Closure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<function>")
    }
}

/// A transpiled function: `(upvalues, args) -> results`.
///
/// A plain `fn` pointer, unlike [`ClosureFn`]: it captures nothing, so its *upvalues* (the
/// outer variables a Lua function uses) are passed in as the first argument.
pub type Func = fn(&[LV], &[LV]) -> RtResult<Vec<LV>>;

/// A captured value (upvalue) of a transpiled entry, as the generated code describes it.
///
/// It is either JSON data, or a closure over another transpiled function with its own
/// captured values. [`up_value`] turns it into a live [`LV`].
pub enum Up {
    Json(&'static str),
    Closure(Func, &'static [Up]),
    /// An array of captured values (e.g. a list of closures).
    List(&'static [Up]),
}

/// The Lua value of a captured value.
pub fn up_value(u: &Up) -> LV {
    match u {
        Up::Json(j) => constant(j),
        Up::Closure(f, ups) => closure(*f, ups.iter().map(up_value).collect()),
        Up::List(items) => {
            let t = LTable { arr: items.iter().map(up_value).collect(), hash: Vec::new() };
            LV::Table(Rc::new(RefCell::new(t)))
        }
    }
}

/// A closure over a transpiled function and its captured values.
///
/// The `move` closure takes ownership of `up`, so the function value carries its upvalues
/// with it.
pub fn closure(f: Func, up: Vec<LV>) -> LV {
    LV::Closure(Closure(Rc::new(move |args: &[LV]| f(&up, args))))
}

/// A closure from Rust code (used for nested functions in transpiled code).
///
/// The `'static` bound means the closure may not borrow short-lived data: it must own
/// everything it captures, since the `LV` can live for any length of time.
pub fn closure_from(f: impl Fn(&[LV]) -> RtResult<Vec<LV>> + 'static) -> LV {
    LV::Closure(Closure(Rc::new(f)))
}

/// Calls a function value. Calling anything else is an error, as in Lua.
pub fn call(f: &LV, args: &[LV]) -> RtResult<Vec<LV>> {
    match f {
        LV::Closure(c) => (c.0)(args),
        LV::Fn(name) => builtin(name, args),
        other => err(format!("attempt to call {other:?}")),
    }
}

/// A shared, mutable Lua table (see the module docs for why it's `Rc<RefCell<..>>`).
pub type Tab = Rc<RefCell<LTable>>;

/// A key in a table's hash part. `nil` can't be a key, and functions or tables are never
/// used as keys by the ported code.
#[derive(Clone, Debug, PartialEq)]
pub enum LKey {
    Str(Rc<str>),
    Num(f64),
    Bool(bool),
}

/// A Lua table: the array part (`[1]`..`[n]`) and the other keys in insertion order.
///
/// The hash part is a plain `Vec` searched linearly. ModParser tables are small, and a `Vec`
/// keeps iteration order fixed.
#[derive(Debug, Default)]
pub struct LTable {
    pub arr: Vec<LV>,
    pub hash: Vec<(LKey, LV)>,
}

impl LTable {
    /// The 1-based array position for `k`, if it is a positive whole number.
    fn array_index(k: &LV) -> Option<usize> {
        match k {
            LV::Num(n) if n.fract() == 0.0 && *n >= 1.0 && *n < 1e15 => Some(*n as usize),
            _ => None,
        }
    }

    fn key(k: &LV) -> Option<LKey> {
        match k {
            LV::Str(s) => Some(LKey::Str(s.clone())),
            LV::Num(n) => Some(LKey::Num(*n)),
            LV::Bool(b) => Some(LKey::Bool(*b)),
            _ => None,
        }
    }

    /// `t[k]`: the value, or nil when the key is missing.
    pub fn get(&self, k: &LV) -> LV {
        if let Some(i) = Self::array_index(k)
            && i <= self.arr.len()
        {
            return self.arr[i - 1].clone();
        }
        match Self::key(k) {
            Some(key) => self
                .hash
                .iter()
                .find(|(hk, _)| *hk == key)
                .map(|(_, v)| v.clone())
                .unwrap_or(LV::Nil),
            None => LV::Nil,
        }
    }

    /// `t[k] = v`. Setting nil removes the key; setting `[n + 1]` grows the array part.
    pub fn set(&mut self, k: LV, v: LV) -> RtResult<()> {
        if let Some(i) = Self::array_index(&k) {
            if i <= self.arr.len() {
                self.arr[i - 1] = v;
                while matches!(self.arr.last(), Some(LV::Nil)) {
                    self.arr.pop();
                }
                return Ok(());
            }
            if i == self.arr.len() + 1 && !matches!(v, LV::Nil) {
                self.arr.push(v);
                // Move following integer keys from the hash into the array.
                loop {
                    let next = LKey::Num((self.arr.len() + 1) as f64);
                    match self.hash.iter().position(|(hk, _)| *hk == next) {
                        Some(p) => {
                            let (_, val) = self.hash.remove(p);
                            self.arr.push(val);
                        }
                        None => break,
                    }
                }
                return Ok(());
            }
        }
        let Some(key) = Self::key(&k) else { return err("table index is nil") };
        match self.hash.iter().position(|(hk, _)| *hk == key) {
            Some(p) if matches!(v, LV::Nil) => {
                self.hash.remove(p);
            }
            Some(p) => self.hash[p].1 = v,
            None if matches!(v, LV::Nil) => {}
            None => self.hash.push((key, v)),
        }
        Ok(())
    }

    /// `#t`: the length of the array part.
    pub fn len(&self) -> usize {
        self.arr.len()
    }

    pub fn is_empty(&self) -> bool {
        self.arr.is_empty() && self.hash.is_empty()
    }

    /// `pairs(t)`: the array part, then the other keys in insertion order.
    ///
    /// Real Lua visits hash keys in an unspecified order. A fixed order keeps our results
    /// repeatable.
    pub fn pairs(&self) -> Vec<(LV, LV)> {
        let mut out: Vec<(LV, LV)> = self
            .arr
            .iter()
            .enumerate()
            .filter(|(_, v)| !matches!(v, LV::Nil))
            .map(|(i, v)| (LV::Num((i + 1) as f64), v.clone()))
            .collect();
        out.extend(self.hash.iter().map(|(k, v)| {
            let k = match k {
                LKey::Str(s) => LV::Str(s.clone()),
                LKey::Num(n) => LV::Num(*n),
                LKey::Bool(b) => LV::Bool(*b),
            };
            (k, v.clone())
        }));
        out
    }
}

// ---- constructors ----

/// A Lua string value.
pub fn s(text: &str) -> LV {
    LV::Str(Rc::from(text))
}

/// A Lua number value.
pub fn num(n: f64) -> LV {
    LV::Num(n)
}

/// An empty table `{}`.
pub fn new_table() -> LV {
    LV::Table(Rc::new(RefCell::new(LTable::default())))
}

/// One item of a table constructor.
pub enum Item {
    /// A positional value.
    Pos(LV),
    /// A function call in the last positional slot: Lua inserts all of its results.
    Multi(Vec<LV>),
    /// `[k] = v` / `name = v`.
    Keyed(LV, LV),
}

/// A table constructor `{ ... }`. Keyed entries whose value is nil are skipped.
pub fn table(items: Vec<Item>) -> RtResult<LV> {
    let t = Rc::new(RefCell::new(LTable::default()));
    let mut n = 0.0;
    for item in items {
        match item {
            Item::Pos(v) => {
                n += 1.0;
                t.borrow_mut().set(LV::Num(n), v)?;
            }
            Item::Multi(vs) => {
                for v in vs {
                    n += 1.0;
                    t.borrow_mut().set(LV::Num(n), v)?;
                }
            }
            Item::Keyed(k, v) => {
                if !matches!(v, LV::Nil) {
                    t.borrow_mut().set(k, v)?;
                }
            }
        }
    }
    Ok(LV::Table(t))
}

// ---- argument helpers ----

/// Argument `i` (0-based), or nil.
pub fn arg(args: &[LV], i: usize) -> LV {
    args.get(i).cloned().unwrap_or(LV::Nil)
}

/// The first value of a call's results (single-value context).
pub fn first(vs: Vec<LV>) -> LV {
    vs.into_iter().next().unwrap_or(LV::Nil)
}

/// Pads or cuts a list of values to exactly `n`, as Lua does in `local a, b = f()`.
pub fn adjust(mut vs: Vec<LV>, n: usize) -> Vec<LV> {
    vs.resize(n, LV::Nil);
    vs
}

// ---- semantics ----

/// Lua truthiness: only `nil` and `false` are false.
pub fn truthy(v: &LV) -> bool {
    !matches!(v, LV::Nil | LV::Bool(false))
}

/// Formats a number the way LuaJIT's `tostring` does: `%.14g`, with whole numbers printed
/// without a fraction.
pub fn fmt_num(n: f64) -> String {
    if n.is_nan() {
        return "nan".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    // `%.14g`: 14 significant digits, switching to exponent form for very large or small values.
    let exp = n.abs().log10().floor() as i32;
    if !(-5..14).contains(&exp) {
        let s = format!("{:.13e}", n);
        let (mant, e) = s.split_once('e').unwrap_or((&s, "0"));
        let mant = mant.trim_end_matches('0').trim_end_matches('.');
        let e: i32 = e.parse().unwrap_or(0);
        return format!("{mant}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs());
    }
    let decimals = (13 - exp).max(0) as usize;
    let s = format!("{n:.decimals$}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// A number, or a string that converts to one (Lua's automatic coercion in arithmetic).
fn to_number(v: &LV) -> Option<f64> {
    match v {
        LV::Num(n) => Some(*n),
        LV::Str(s) => tonumber(s),
        _ => None,
    }
}

/// Shared body of the arithmetic operators: coerce both sides, then apply `f`.
fn arith(a: &LV, b: &LV, op: &str, f: impl Fn(f64, f64) -> f64) -> RtResult<LV> {
    match (to_number(a), to_number(b)) {
        (Some(x), Some(y)) => Ok(LV::Num(f(x, y))),
        _ => err(format!("attempt to perform arithmetic ({op}) on {a:?} and {b:?}")),
    }
}

pub fn add(a: &LV, b: &LV) -> RtResult<LV> {
    arith(a, b, "+", |x, y| x + y)
}
pub fn sub(a: &LV, b: &LV) -> RtResult<LV> {
    arith(a, b, "-", |x, y| x - y)
}
pub fn mul(a: &LV, b: &LV) -> RtResult<LV> {
    arith(a, b, "*", |x, y| x * y)
}
pub fn div(a: &LV, b: &LV) -> RtResult<LV> {
    arith(a, b, "/", |x, y| x / y)
}
/// Lua's `%`: the result takes the sign of `b` (unlike Rust's `%`).
pub fn modulo(a: &LV, b: &LV) -> RtResult<LV> {
    arith(a, b, "%", |x, y| x - (x / y).floor() * y)
}
pub fn pow(a: &LV, b: &LV) -> RtResult<LV> {
    arith(a, b, "^", f64::powf)
}
pub fn neg(a: &LV) -> RtResult<LV> {
    match to_number(a) {
        Some(x) => Ok(LV::Num(-x)),
        None => err(format!("attempt to negate {a:?}")),
    }
}

/// A string or number as text (what `..` accepts); `None` for other types.
pub fn tostr(v: &LV) -> Option<String> {
    match v {
        LV::Str(s) => Some(s.to_string()),
        LV::Num(n) => Some(fmt_num(*n)),
        _ => None,
    }
}

/// Lua's `a .. b`.
pub fn concat(a: &LV, b: &LV) -> RtResult<LV> {
    match (tostr(a), tostr(b)) {
        (Some(x), Some(y)) => Ok(s(&(x + &y))),
        _ => err(format!("attempt to concatenate {a:?} and {b:?}")),
    }
}

/// Lua's `==`. Tables and closures are equal only if they are the same object
/// (`Rc::ptr_eq` compares the pointers).
pub fn eq(a: &LV, b: &LV) -> bool {
    match (a, b) {
        (LV::Nil, LV::Nil) => true,
        (LV::Bool(x), LV::Bool(y)) => x == y,
        (LV::Num(x), LV::Num(y)) => x == y,
        (LV::Str(x), LV::Str(y)) => x == y,
        (LV::Table(x), LV::Table(y)) => Rc::ptr_eq(x, y),
        (LV::Fn(x), LV::Fn(y)) => x == y,
        (LV::Closure(x), LV::Closure(y)) => Rc::ptr_eq(&x.0, &y.0),
        _ => false,
    }
}

/// Lua's `<`: numbers with numbers, strings with strings (byte order); anything else errors.
pub fn lt(a: &LV, b: &LV) -> RtResult<bool> {
    match (a, b) {
        (LV::Num(x), LV::Num(y)) => Ok(x < y),
        (LV::Str(x), LV::Str(y)) => Ok(x.as_bytes() < y.as_bytes()),
        _ => err(format!("attempt to compare {a:?} with {b:?}")),
    }
}

/// Lua's `<=`, with the same rules as [`lt`].
pub fn le(a: &LV, b: &LV) -> RtResult<bool> {
    match (a, b) {
        (LV::Num(x), LV::Num(y)) => Ok(x <= y),
        (LV::Str(x), LV::Str(y)) => Ok(x.as_bytes() <= y.as_bytes()),
        _ => err(format!("attempt to compare {a:?} with {b:?}")),
    }
}

/// Lua's `#v` for strings (byte length) and tables.
pub fn len(v: &LV) -> RtResult<LV> {
    match v {
        LV::Str(s) => Ok(LV::Num(s.len() as f64)),
        LV::Table(t) => Ok(LV::Num(t.borrow().len() as f64)),
        _ => err(format!("attempt to get length of {v:?}")),
    }
}

/// Lua's `obj[key]`. `borrow()` gives shared read access to the table for this lookup only.
pub fn index(obj: &LV, key: &LV) -> RtResult<LV> {
    match obj {
        LV::Table(t) => Ok(t.borrow().get(key)),
        _ => err(format!("attempt to index {obj:?} with {key:?}")),
    }
}

/// Lua's `obj[key] = v`. `borrow_mut()` gets write access to the shared table.
pub fn setindex(obj: &LV, key: LV, v: LV) -> RtResult<()> {
    match obj {
        LV::Table(t) => t.borrow_mut().set(key, v),
        _ => err(format!("attempt to index {obj:?}")),
    }
}

/// `ipairs(t)`: (index, value) pairs up to the first nil.
///
/// It returns a `Vec` rather than an iterator, so the table isn't borrowed while the loop
/// body runs (the body may change the table).
pub fn ipairs(v: &LV) -> RtResult<Vec<(LV, LV)>> {
    match v {
        LV::Table(t) => Ok(t
            .borrow()
            .arr
            .iter()
            .take_while(|x| !matches!(x, LV::Nil))
            .enumerate()
            .map(|(i, x)| (LV::Num((i + 1) as f64), x.clone()))
            .collect()),
        _ => err(format!("bad argument to ipairs: {v:?}")),
    }
}

/// `pairs(t)`.
pub fn pairs(v: &LV) -> RtResult<Vec<(LV, LV)>> {
    match v {
        LV::Table(t) => Ok(t.borrow().pairs()),
        _ => err(format!("bad argument to pairs: {v:?}")),
    }
}

// ---- JSON bridges ----

/// A Lua value as JSON, in the same shape our exporter writes for PoB data: pure arrays as
/// arrays, other tables as objects (positional keys as "1", "2", ...).
pub fn to_json(v: &LV) -> Value {
    match v {
        LV::Nil | LV::Fn(_) | LV::Closure(_) => Value::Null,
        LV::Bool(b) => Value::Bool(*b),
        LV::Num(n) if n.is_infinite() => {
            Value::String(if *n > 0.0 { "inf" } else { "-inf" }.into())
        }
        // Whole numbers as JSON integers, like the exporter (flags must deserialize as `u64`).
        // The bound is 2^53, the largest range where every integer fits exactly in an `f64`.
        LV::Num(n) if n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15 => {
            Value::from(*n as i64)
        }
        LV::Num(n) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
        LV::Str(s) => Value::String(s.to_string()),
        LV::Table(t) => {
            let t = t.borrow();
            if t.hash.is_empty() {
                Value::Array(t.arr.iter().map(to_json).collect())
            } else {
                let mut m = Map::new();
                for (k, v) in t.pairs() {
                    let key = match &k {
                        LV::Str(s) => s.to_string(),
                        LV::Num(n) => fmt_num(*n),
                        LV::Bool(b) => b.to_string(),
                        _ => continue,
                    };
                    // Functions are left out, as PoB's JSON export does (e.g. the `func` of an
                    // `ExtraJewelFunc` value).
                    if matches!(v, LV::Fn(_) | LV::Closure(_)) {
                        continue;
                    }
                    m.insert(key, to_json(&v));
                }
                Value::Object(m)
            }
        }
    }
}

/// JSON (in the exporter's shape) as a Lua value; numeric object keys become number keys.
pub fn from_json(v: &Value) -> LV {
    match v {
        Value::Null => LV::Nil,
        Value::Bool(b) => LV::Bool(*b),
        Value::Number(n) => LV::Num(n.as_f64().unwrap_or(0.0)),
        Value::String(x) => s(x),
        Value::Array(a) => {
            let t = LTable { arr: a.iter().map(from_json).collect(), hash: Vec::new() };
            LV::Table(Rc::new(RefCell::new(t)))
        }
        Value::Object(o) => {
            let t = Rc::new(RefCell::new(LTable::default()));
            let mut numeric: Vec<(f64, &Value)> =
                o.iter().filter_map(|(k, x)| Some((k.parse::<f64>().ok()?, x))).collect();
            numeric.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (k, x) in numeric {
                let _ = t.borrow_mut().set(LV::Num(k), from_json(x));
            }
            for (k, x) in o.iter().filter(|(k, _)| k.parse::<f64>().is_err()) {
                // Mods serialized by `pob-mods` keep their tags under "tags". Lua mod tables
                // hold them at positions 1, 2, ..., so move them back.
                if k == "tags" && o.contains_key("name") && o.contains_key("type") {
                    if let Value::Array(tags) = x {
                        for (i, tag) in tags.iter().enumerate() {
                            let _ = t.borrow_mut().set(LV::Num((i + 1) as f64), from_json(tag));
                        }
                    }
                    continue;
                }
                // JSON keys are unique and these aren't numbers, so no lookup is needed (a
                // linear `set` per key made big tables quadratic to build).
                let v = from_json(x);
                if !matches!(v, LV::Nil) {
                    t.borrow_mut().hash.push((LKey::Str(Rc::from(k.as_str())), v));
                }
            }
            LV::Table(t)
        }
    }
}

/// Typed mods as a Lua array of mod tables.
fn mods_to_lv(mods: Vec<pob_mods::Mod>) -> LV {
    from_json(&serde_json::to_value(mods).expect("mods serialize"))
}

/// A helper's optional mod list as Lua results (`None` becomes `nil`).
fn opt_mods(mods: Option<Vec<pob_mods::Mod>>) -> Vec<LV> {
    vec![mods.map_or(LV::Nil, mods_to_lv)]
}

/// Typed tags from trailing table arguments, up to the first non-table. Tables that aren't
/// valid tags are skipped.
fn tags_from(args: &[LV]) -> Vec<pob_mods::Tag> {
    args.iter()
        .take_while(|a| matches!(a, LV::Table(_)))
        .filter_map(|a| serde_json::from_value(to_json(a)).ok())
        .collect()
}

fn str_arg(args: &[LV], i: usize) -> Option<String> {
    tostr(&arg(args, i))
}

/// A skill level argument for the helpers. `'static` works because this never borrows from
/// `v`: strings are converted to numbers first.
fn level(v: &LV) -> Level<'static> {
    match v {
        LV::Num(n) => Level::Num(*n),
        LV::Str(x) => tonumber(x).map_or(Level::None, Level::Num),
        _ => Level::None,
    }
}

// ---- builtins ----

/// `mod(name, type, value, ...)` (PoB's `modLib.createMod`), building a Lua mod table.
///
/// After the value: a string source, then number flags and keyword flags, each recognised by
/// its position and type; the remaining arguments are tags.
pub fn make_mod(args: &[LV]) -> RtResult<LV> {
    let t = Rc::new(RefCell::new(LTable::default()));
    {
        let mut m = t.borrow_mut();
        m.set(s("name"), arg(args, 0))?;
        m.set(s("type"), arg(args, 1))?;
        m.set(s("value"), arg(args, 2))?;
        let rest = &args[args.len().min(3)..];
        let (mut flags, mut kw, mut tag_start) = (LV::Num(0.0), LV::Num(0.0), 0);
        let mut source = LV::Nil;
        if let Some(LV::Str(x)) = rest.first() {
            source = LV::Str(x.clone());
            tag_start = 1;
        }
        if let Some(LV::Num(f)) = rest.get(1) {
            flags = LV::Num(*f);
            tag_start = 2;
        }
        if let Some(LV::Num(k)) = rest.get(2) {
            kw = LV::Num(*k);
            tag_start = 3;
        }
        m.set(s("flags"), flags)?;
        m.set(s("keywordFlags"), kw)?;
        m.set(s("source"), source)?;
        // Tags go at positions 1, 2, ... (a nil leaves a hole, as in Lua).
        for (i, tag) in rest.iter().skip(tag_start).enumerate() {
            m.set(LV::Num((i + 1) as f64), tag.clone())?;
        }
    }
    Ok(LV::Table(t))
}

/// A deep copy of a table (PoB's `copyTable`); other values are returned as is.
pub fn copy_table(v: &LV) -> LV {
    match v {
        LV::Table(t) => {
            let t = t.borrow();
            let copy = LTable {
                arr: t.arr.iter().map(copy_table).collect(),
                hash: t.hash.iter().map(|(k, x)| (k.clone(), copy_table(x))).collect(),
            };
            LV::Table(Rc::new(RefCell::new(copy)))
        }
        other => other.clone(),
    }
}

/// A string argument as bytes (numbers convert, as in Lua's string functions).
fn bytes_of(v: &LV) -> RtResult<Vec<u8>> {
    tostr(v).map(String::into_bytes).ok_or_else(|| RtError(format!("bad string argument {v:?}")))
}

/// Pattern captures as Lua values: strings, or numbers for position captures.
fn caps_to_lv(caps: &[Capture<'_>]) -> Vec<LV> {
    caps.iter()
        .map(|c| match c {
            Capture::Str(b) => s(&String::from_utf8_lossy(b)),
            Capture::Position(p) => LV::Num(*p as f64),
        })
        .collect()
}

/// An integer argument, or `default` when it is missing or not numeric.
fn int_arg(v: &LV, default: i64) -> i64 {
    match v {
        LV::Num(n) => *n as i64,
        LV::Str(x) => tonumber(x).map_or(default, |n| n as i64),
        _ => default,
    }
}

/// `s:method(...)` / `string.method(s, ...)` for the string functions the transpiled code
/// uses. `args[0]` is the string itself.
pub fn string_method(name: &str, args: &[LV]) -> RtResult<Vec<LV>> {
    let subject = bytes_of(&arg(args, 0))?;
    let text = || String::from_utf8_lossy(&subject).into_owned();
    match name {
        "lower" => Ok(vec![s(&String::from_utf8_lossy(&subject.to_ascii_lowercase()))]),
        "upper" => Ok(vec![s(&String::from_utf8_lossy(&subject.to_ascii_uppercase()))]),
        "len" => Ok(vec![LV::Num(subject.len() as f64)]),
        "rep" => Ok(vec![s(&text().repeat(int_arg(&arg(args, 1), 0).max(0) as usize))]),
        "sub" => {
            let n = subject.len() as i64;
            let mut i = int_arg(&arg(args, 1), 1);
            let mut j = int_arg(&arg(args, 2), -1);
            if i < 0 {
                i = (n + i + 1).max(1);
            } else if i == 0 {
                i = 1;
            }
            if j < 0 {
                j = n + j + 1;
            } else if j > n {
                j = n;
            }
            let out =
                if i > j { Vec::new() } else { subject[(i - 1) as usize..j as usize].to_vec() };
            Ok(vec![s(&String::from_utf8_lossy(&out))])
        }
        "match" => {
            let pat = bytes_of(&arg(args, 1))?;
            let init = int_arg(&arg(args, 2), 1);
            match pob_lua_pattern::match_(&subject, &pat, init) {
                Ok(Some(c)) => Ok(caps_to_lv(&c)),
                Ok(None) => Ok(vec![LV::Nil]),
                Err(e) => err(e.to_string()),
            }
        }
        "find" => {
            let pat = bytes_of(&arg(args, 1))?;
            let init = int_arg(&arg(args, 2), 1);
            let plain = truthy(&arg(args, 3));
            match pob_lua_pattern::find(&subject, &pat, init, plain) {
                Ok(Some(m)) => {
                    let mut out = vec![LV::Num((m.start + 1) as f64), LV::Num(m.end as f64)];
                    out.extend(caps_to_lv(&m.captures));
                    Ok(out)
                }
                Ok(None) => Ok(vec![LV::Nil]),
                Err(e) => err(e.to_string()),
            }
        }
        "gsub" => {
            let pat = bytes_of(&arg(args, 1))?;
            let max_n = match arg(args, 3) {
                LV::Nil => None,
                v => Some(int_arg(&v, 0).max(0) as usize),
            };
            // The replacement can be a string, a lookup table, or a library function, like
            // the three forms Lua's `gsub` accepts.
            let result = match arg(args, 2) {
                v @ (LV::Str(_) | LV::Num(_)) => {
                    let repl = bytes_of(&v)?;
                    pob_lua_pattern::gsub(&subject, &pat, Replacement::Str(&repl), max_n)
                }
                LV::Table(t) => {
                    let lookup = |c: &Capture<'_>| -> Option<Vec<u8>> {
                        let key = caps_to_lv(std::slice::from_ref(c)).remove(0);
                        tostr(&t.borrow().get(&key)).map(String::into_bytes)
                    };
                    pob_lua_pattern::gsub(&subject, &pat, Replacement::Table(&lookup), max_n)
                }
                LV::Fn(name) => {
                    let mut call = |caps: &[Capture<'_>]| -> Option<Vec<u8>> {
                        let args = caps_to_lv(caps);
                        builtin(name, &args)
                            .ok()
                            .map(first)
                            .filter(truthy)
                            .and_then(|v| tostr(&v))
                            .map(String::into_bytes)
                    };
                    pob_lua_pattern::gsub(&subject, &pat, Replacement::Fn(&mut call), max_n)
                }
                other => return err(format!("gsub replacement {other:?} is not supported")),
            };
            match result {
                Ok((out, n)) => Ok(vec![s(&String::from_utf8_lossy(&out)), LV::Num(n as f64)]),
                Err(e) => err(e.to_string()),
            }
        }
        "format" => format(args),
        _ => err(format!("string method {name} is not supported")),
    }
}

/// `string.format` for `%s`, `%d`, `%i` and `%%`.
fn format(args: &[LV]) -> RtResult<Vec<LV>> {
    let fmt = bytes_of(&arg(args, 0))?;
    let mut out = String::new();
    let mut next = 1;
    let mut i = 0;
    while i < fmt.len() {
        if fmt[i] == b'%' && i + 1 < fmt.len() {
            match fmt[i + 1] {
                b'%' => out.push('%'),
                b's' => {
                    out.push_str(&tostr(&arg(args, next)).unwrap_or_default());
                    next += 1;
                }
                b'd' | b'i' => {
                    out.push_str(&format!("{}", to_number(&arg(args, next)).unwrap_or(0.0) as i64));
                    next += 1;
                }
                other => return err(format!("string.format %{} is not supported", other as char)),
            }
            i += 2;
        } else {
            out.push(fmt[i] as char);
            i += 1;
        }
    }
    Ok(vec![s(&out)])
}

/// Calls a Lua global, library function or PoB helper by name.
///
/// The transpiler emits calls to names it can't resolve itself as `builtin("name", args)`.
/// Helpers that build mods (`extraSupport`, `explodeFunc`, ...) forward to the typed Rust
/// versions in [`crate::helpers`] and convert the result back to Lua tables.
pub fn builtin(name: &str, args: &[LV]) -> RtResult<Vec<LV>> {
    match name {
        "mod" => Ok(vec![make_mod(args)?]),
        "flag" => {
            let mut a = vec![arg(args, 0), s("FLAG"), LV::Bool(true)];
            a.extend(args.iter().skip(1).cloned());
            Ok(vec![make_mod(&a)?])
        }
        "tonumber" => Ok(vec![to_number(&arg(args, 0)).map_or(LV::Nil, LV::Num)]),
        "tostring" => Ok(vec![match arg(args, 0) {
            LV::Nil => s("nil"),
            LV::Bool(b) => s(if b { "true" } else { "false" }),
            v => tostr(&v).map_or(s("table"), |x| s(&x)),
        }]),
        "type" => Ok(vec![s(match arg(args, 0) {
            LV::Nil => "nil",
            LV::Bool(_) => "boolean",
            LV::Num(_) => "number",
            LV::Str(_) => "string",
            LV::Table(_) => "table",
            LV::Fn(_) | LV::Closure(_) => "function",
        })]),
        "unpack" | "table.unpack" => match arg(args, 0) {
            LV::Table(t) => Ok(t.borrow().arr.clone()),
            v => err(format!("unpack {v:?}")),
        },
        "select" => match arg(args, 0) {
            LV::Str(x) if &*x == "#" => Ok(vec![LV::Num((args.len() - 1) as f64)]),
            v => {
                let n = int_arg(&v, 1).max(1) as usize;
                Ok(args.iter().skip(n).cloned().collect())
            }
        },
        "t_insert" | "table.insert" => {
            let t = arg(args, 0);
            match args.len() {
                2 => {
                    let n = len(&t)?;
                    setindex(&t, add(&n, &LV::Num(1.0))?, arg(args, 1))?;
                }
                3 => {
                    let LV::Table(tab) = &t else { return err("table.insert on a non-table") };
                    let pos = int_arg(&arg(args, 1), 1).max(1) as usize;
                    let mut b = tab.borrow_mut();
                    let at = (pos - 1).min(b.arr.len());
                    b.arr.insert(at, arg(args, 2));
                }
                _ => return err("wrong number of arguments to insert"),
            }
            Ok(Vec::new())
        }
        "copyTable" => Ok(vec![copy_table(&arg(args, 0))]),
        "new" => match tostr(&arg(args, 0)).as_deref() {
            Some("ModList") => Ok(vec![new_mod_list(Vec::new())]),
            other => err(format!("new({other:?}) is not supported")),
        },
        "isValueInArray" => {
            let found = ipairs(&arg(args, 0))?.iter().any(|(_, v)| eq(v, &arg(args, 1)));
            Ok(vec![LV::Bool(found)])
        }
        // PoB's `modLib.createMod`: the same as `mod`.
        "modLib.createMod" => Ok(vec![make_mod(args)?]),
        // PoB's `round(val, dec)`: half up, to `dec` decimals when given.
        "round" => {
            let v = to_number(&arg(args, 0)).unwrap_or(f64::NAN);
            Ok(vec![LV::Num(match to_number(&arg(args, 1)) {
                Some(dec) => {
                    let p = 10f64.powf(dec);
                    (v * p + 0.5).floor() / p
                }
                None => (v + 0.5).floor(),
            })])
        }
        "math.floor" | "m_floor" => {
            Ok(vec![LV::Num(to_number(&arg(args, 0)).unwrap_or(f64::NAN).floor())])
        }
        "math.ceil" | "m_ceil" => {
            Ok(vec![LV::Num(to_number(&arg(args, 0)).unwrap_or(f64::NAN).ceil())])
        }
        "math.abs" => Ok(vec![LV::Num(to_number(&arg(args, 0)).unwrap_or(f64::NAN).abs())]),
        "math.min" | "m_min" => {
            let v: Option<Vec<f64>> = args.iter().map(to_number).collect();
            Ok(vec![v.and_then(|v| v.into_iter().reduce(f64::min)).map_or(LV::Nil, LV::Num)])
        }
        "math.max" | "m_max" => {
            let v: Option<Vec<f64>> = args.iter().map(to_number).collect();
            Ok(vec![v.and_then(|v| v.into_iter().reduce(f64::max)).map_or(LV::Nil, LV::Num)])
        }
        "bor" | "bit.bor" => {
            Ok(vec![
                LV::Num(args.iter().map(|a| int_arg(a, 0) as u32).fold(0, |x, y| x | y) as f64),
            ])
        }
        "band" | "bit.band" => Ok(vec![LV::Num(
            args.iter().map(|a| int_arg(a, 0) as u32).fold(u32::MAX, |x, y| x & y) as f64,
        )]),
        "bnot" | "bit.bnot" => Ok(vec![LV::Num((!(int_arg(&arg(args, 0), 0) as i32)) as f64)]),
        "firstToUpper" => {
            let text =
                str_arg(args, 0).ok_or_else(|| RtError("firstToUpper of a non-string".into()))?;
            Ok(vec![s(&helpers::first_to_upper(&text))])
        }
        "explodeFunc" => {
            let chance =
                to_number(&arg(args, 0)).ok_or_else(|| RtError("explode chance".into()))?;
            let amount = str_arg(args, 1).unwrap_or_default();
            let ty = str_arg(args, 2).unwrap_or_default();
            Ok(opt_mods(helpers::explode_func(
                chance,
                &amount,
                &ty,
                tags_from(&args[args.len().min(3)..]),
            )))
        }
        "grantedExtraSkill" => {
            let name = str_arg(args, 0).unwrap_or_default();
            Ok(opt_mods(helpers::granted_extra_skill(
                &name,
                level(&arg(args, 1)),
                truthy(&arg(args, 2)),
            )))
        }
        "triggerExtraSkill" => {
            let name = str_arg(args, 0).unwrap_or_default();
            let opts = arg(args, 2);
            let get = |k: &str| match &opts {
                LV::Table(t) => t.borrow().get(&s(k)),
                _ => LV::Nil,
            };
            let source = tostr(&get("sourceSkill"));
            let chance = tostr(&get("triggerChance"));
            let options = TriggerOptions {
                source_skill: source.as_deref(),
                no_supports: truthy(&get("noSupports")),
                trigger_chance: chance.as_deref(),
                ignore_hexproof: truthy(&get("ignoreHexproof")),
                on_crit: truthy(&get("onCrit")),
            };
            Ok(vec![mods_to_lv(helpers::trigger_extra_skill(&name, level(&arg(args, 1)), options))])
        }
        "extraSupport" => {
            let name = str_arg(args, 0).unwrap_or_default();
            let slot = str_arg(args, 2);
            Ok(opt_mods(helpers::extra_support(
                &name,
                level(&arg(args, 1)),
                slot.as_deref(),
                truthy(&arg(args, 3)),
            )))
        }
        "dealNoNonDamageType" => {
            let ty = str_arg(args, 0).unwrap_or_default();
            Ok(opt_mods(helpers::deal_no_non_damage_type(&ty, truthy(&arg(args, 1)))))
        }
        "timelessJewel" => {
            let n = to_number(&arg(args, 0)).unwrap_or(0.0);
            let name = str_arg(args, 2).unwrap_or_default();
            Ok(opt_mods(helpers::timeless_jewel(n, &name)))
        }
        "string.lower" | "string.upper" | "string.len" | "string.sub" | "string.match"
        | "string.find" | "string.gsub" | "string.format" | "string.rep" => {
            string_method(&name["string.".len()..], args)
        }
        _ => err(format!("function {name} is not supported")),
    }
}

/// `obj:method(...)`: string methods on strings, and PoB's `ModList` methods on mod lists
/// ([`new_mod_list`]).
pub fn method(obj: &LV, name: &str, args: &[LV]) -> RtResult<Vec<LV>> {
    match obj {
        LV::Str(_) | LV::Num(_) => {
            let mut all = vec![obj.clone()];
            all.extend_from_slice(args);
            string_method(name, &all)
        }
        LV::Table(t) if matches!(t.borrow().get(&s("__class")), LV::Str(c) if &*c == "ModList") => {
            mod_list_method(t, name, args)
        }
        // As in Lua: `obj:name(...)` calls the function stored in `obj.name`, passing `obj`
        // first. Objects built in Rust (such as the config tab for config options) store
        // closures this way.
        LV::Table(t) => {
            let f = t.borrow().get(&s(name));
            if matches!(f, LV::Closure(_) | LV::Fn(_)) {
                let mut all = vec![obj.clone()];
                all.extend_from_slice(args);
                call(&f, &all)
            } else {
                err(format!("method {name} on a table without it"))
            }
        }
        other => err(format!("method {name} on {other:?}")),
    }
}

/// A PoB `ModList` (a list of mods) as a Lua object: its mods in the array part, and
/// `__class = "ModList"` so [`method`] knows to dispatch to the mod-list methods.
pub fn new_mod_list(mods: Vec<LV>) -> LV {
    let t = LTable { arr: mods, hash: vec![(LKey::Str(Rc::from("__class")), s("ModList"))] };
    LV::Table(Rc::new(RefCell::new(t)))
}

/// A Lua mod table as a typed mod.
pub fn lv_to_mod(m: &LV) -> RtResult<pob_mods::Mod> {
    let mut json = to_json(m);
    crate::tables::normalize_lua_mods(&mut json);
    serde_json::from_value(json.clone()).map_err(|e| RtError(format!("not a mod: {json} ({e})")))
}

/// The mods of a mod list object.
pub fn mod_list_mods(list: &LV) -> RtResult<Vec<pob_mods::Mod>> {
    match list {
        LV::Table(t) => t.borrow().arr.iter().map(lv_to_mod).collect(),
        other => err(format!("not a mod list: {other:?}")),
    }
}

/// PoB's `modLib.compareModParams` on Lua mod tables (tags compared by their contents).
fn same_mod_params(a: &LV, b: &LV) -> bool {
    let (Ok(a), Ok(b)) = (lv_to_mod(a), lv_to_mod(b)) else { return false };
    a.same_params(&b)
}

/// The `ModList` methods the transpiled code calls (`NewMod`, `MergeMod`, `Sum`, ...).
fn mod_list_method(t: &Tab, name: &str, args: &[LV]) -> RtResult<Vec<LV>> {
    match name {
        // `new("ModList"):ModList()`: the constructor returns the object.
        "ModList" => Ok(vec![LV::Table(t.clone())]),
        "NewMod" => {
            let m = make_mod(args)?;
            t.borrow_mut().arr.push(m);
            Ok(Vec::new())
        }
        "AddMod" => {
            t.borrow_mut().arr.push(arg(args, 0));
            Ok(Vec::new())
        }
        "AddList" => {
            if let LV::Table(list) = arg(args, 0) {
                let items = list.borrow().arr.clone();
                t.borrow_mut().arr.extend(items);
            }
            Ok(Vec::new())
        }
        "MergeNewMod" | "MergeMod" => {
            let m = if name == "MergeNewMod" { make_mod(args)? } else { arg(args, 0) };
            let ty = index(&m, &s("type"))?;
            // BASE, INC and MORE mods with the same parameters add their values into one mod
            // (the existing one is copied first, so other references to it don't change).
            let additive = matches!(&ty, LV::Str(x) if matches!(&**x, "BASE" | "INC" | "MORE"));
            if additive {
                let existing = t.borrow().arr.iter().position(|e| same_mod_params(e, &m));
                if let Some(i) = existing {
                    let copy = copy_table(&t.borrow().arr[i]);
                    let sum = add(&index(&copy, &s("value"))?, &index(&m, &s("value"))?)?;
                    setindex(&copy, s("value"), sum)?;
                    t.borrow_mut().arr[i] = copy;
                    return Ok(Vec::new());
                }
            }
            t.borrow_mut().arr.push(m);
            Ok(Vec::new())
        }
        "Sum" => {
            // `Sum(modType, cfg, names...)`: converts the mods to typed ones and asks the
            // `pob-mods` query engine, so tag evaluation (`EvalMod`) works as in PoB. `cfg` is
            // ignored (passed as `None`).
            let ty = tostr(&arg(args, 0)).and_then(|x| pob_types::ModType::from_name(&x));
            let Some(ty) = ty else { return err("Sum: bad mod type") };
            let names: Vec<pob_types::ModName> = args
                .iter()
                .skip(2)
                .filter_map(|n| tostr(n).map(|x| pob_types::ModName::new(&x)))
                .collect();
            let mut list = pob_mods::ModList::new();
            for m in t.borrow().arr.iter() {
                pob_mods::ModStorage::add_mod(&mut list, lv_to_mod(m)?);
            }
            Ok(vec![LV::Num(list.query().sum(ty, None, &names))])
        }
        _ => err(format!("ModList method {name} is not supported")),
    }
}

/// A library function as a value (`string.upper`).
pub fn func(name: &'static str) -> LV {
    LV::Fn(name)
}

/// `for a, b in s:gmatch(pattern)`: the values of each match.
pub fn gmatch(subject: &LV, pattern: &LV) -> RtResult<Vec<Vec<LV>>> {
    let s = bytes_of(subject)?;
    let p = bytes_of(pattern)?;
    let mut out = Vec::new();
    for m in pob_lua_pattern::gmatch(&s, &p) {
        let m = m.map_err(|e| RtError(e.to_string()))?;
        out.push(caps_to_lv(&m.values(&s)));
    }
    Ok(out)
}

/// Module-level tables that the functions read (`gemIdLookup`, `conquerorList`, `dmgTypes`,
/// ...), built as Lua tables on first use.
pub fn module_table(name: &str) -> RtResult<LV> {
    use crate::generated::tables as t;
    // One cache per thread: `LV` holds `Rc`s, which can't be shared across threads.
    thread_local! {
        static CACHE: RefCell<std::collections::HashMap<String, LV>> = RefCell::new(Default::default());
    }
    if let Some(v) = CACHE.with(|c| c.borrow().get(name).cloned()) {
        return Ok(v);
    }
    let table = match name {
        "gemIdLookup" => &t::GEM_ID_LOOKUP,
        "conquerorList" => &t::CONQUEROR_LIST,
        "flagTypes" => &t::FLAG_TYPES,
        "suffixTypes" => &t::SUFFIX_TYPES,
        "penTypes" => &t::PEN_TYPES,
        "resourceTypes" => &t::RESOURCE_TYPES,
        "regenTypes" => &t::REGEN_TYPES,
        "degenTypes" => &t::DEGEN_TYPES,
        "costTypes" => &t::COST_TYPES,
        "baseCostTypes" => &t::BASE_COST_TYPES,
        "dmgTypes" => {
            let v = from_json(&serde_json::json!({
                "physical": "Physical", "lightning": "Lightning", "cold": "Cold", "fire": "Fire", "chaos": "Chaos"
            }));
            CACHE.with(|c| c.borrow_mut().insert(name.to_string(), v.clone()));
            return Ok(v);
        }
        "damageTypeList" => {
            let v = from_json(&serde_json::from_str(t::DAMAGE_TYPE_LIST).expect("valid JSON"));
            CACHE.with(|c| c.borrow_mut().insert(name.to_string(), v.clone()));
            return Ok(v);
        }
        _ => return err(format!("module table {name} is not available")),
    };
    let lv = new_table();
    for (k, v) in table.data {
        setindex(&lv, s(k), from_json(&serde_json::from_str(v).expect("valid JSON")))?;
    }
    CACHE.with(|c| c.borrow_mut().insert(name.to_string(), lv.clone()));
    Ok(lv)
}

/// A constant from JSON (the generated code embeds captured data as JSON strings).
pub fn constant(json: &str) -> LV {
    from_json(&serde_json::from_str(json).expect("valid JSON constant"))
}

/// A numeric `for` bound (`for i = a, b, c`): must be a number (or numeric string).
pub fn for_num(v: &LV) -> RtResult<f64> {
    to_number(v).ok_or_else(|| RtError(format!("'for' value must be a number: {v:?}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_format_like_luajit() {
        assert_eq!(fmt_num(10.0), "10");
        assert_eq!(fmt_num(-3.0), "-3");
        assert_eq!(fmt_num(0.5), "0.5");
        assert_eq!(fmt_num(1.0 / 3.0), "0.33333333333333");
        assert_eq!(fmt_num(2.5e-7), "2.5e-07");
        assert_eq!(fmt_num(1e20), "1e+20");
    }

    #[test]
    fn tables_behave_like_lua() {
        let t =
            table(vec![Item::Pos(num(1.0)), Item::Keyed(s("a"), num(2.0)), Item::Pos(num(3.0))])
                .unwrap();
        assert_eq!(len(&t).unwrap().clone().to_string_lossy(), "2");
        assert!(eq(&index(&t, &s("a")).unwrap(), &num(2.0)));
        setindex(&t, num(3.0), s("x")).unwrap();
        assert_eq!(len(&t).unwrap().to_string_lossy(), "3");
        // Keyed nil values are not stored.
        let t2 = table(vec![Item::Keyed(s("a"), LV::Nil)]).unwrap();
        assert!(matches!(&t2, LV::Table(x) if x.borrow().is_empty()));
    }

    #[test]
    fn mods_follow_create_mod() {
        let tag = table(vec![
            Item::Keyed(s("type"), s("Condition")),
            Item::Keyed(s("var"), s("LowLife")),
        ])
        .unwrap();
        let m = make_mod(&[s("Life"), s("BASE"), num(5.0), LV::Nil, tag]).unwrap();
        // A nil in the source position leaves a hole before the tag.
        let LV::Table(t) = &m else { panic!() };
        assert_eq!(t.borrow().len(), 0);
        let json = to_json(&m);
        assert_eq!(json["name"], "Life");
    }

    // A test-only helper method. An `impl` block can live in any module of the crate.
    impl LV {
        fn to_string_lossy(&self) -> String {
            tostr(self).unwrap_or_default()
        }
    }
}
