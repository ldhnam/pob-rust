//! Lua string functions as Path of Building's item code uses them (`match`, `find`, `gsub`),
//! on top of `pob-lua-pattern`, a byte-exact port of LuaJIT's pattern matcher. Keeping PoB's
//! patterns as they are, instead of rewriting them as Rust code, makes the port easy to check
//! line by line against the Lua.

use pob_lua_pattern::{Capture, Replacement};

/// The text of a capture.
pub(crate) fn cap(c: &Capture<'_>) -> String {
    c.to_str().into_owned()
}

/// Lua's `s:match(pat)`: the captures (or the whole match when the pattern has none).
///
/// A malformed pattern counts as no match; PoB's patterns here are all well formed.
pub(crate) fn lmatch(s: &str, pat: &str) -> Option<Vec<String>> {
    pob_lua_pattern::match_(s.as_bytes(), pat.as_bytes(), 1)
        .ok()
        .flatten()
        .map(|caps| caps.iter().map(cap).collect())
}

/// The first capture of [`lmatch`].
pub(crate) fn lmatch1(s: &str, pat: &str) -> Option<String> {
    lmatch(s, pat).and_then(|c| c.into_iter().next())
}

/// Whether `s:find(pat)` (or `s:find(pat, 1, true)` when `plain`) finds anything.
pub(crate) fn lfind(s: &str, pat: &str, plain: bool) -> bool {
    matches!(pob_lua_pattern::find(s.as_bytes(), pat.as_bytes(), 1, plain), Ok(Some(_)))
}

/// Where `s:find(pat, 1, plain)` matches, as Lua positions `(start, end)` (1-based, inclusive).
pub(crate) fn lfind_pos(s: &str, pat: &str, plain: bool) -> Option<(usize, usize)> {
    match pob_lua_pattern::find(s.as_bytes(), pat.as_bytes(), 1, plain) {
        Ok(Some(m)) => Some((m.start + 1, m.end)),
        _ => None,
    }
}

/// Lua's `s:gsub(pat, f, n)` with a function replacement. `f` gets the captures and returns
/// the replacement (`None` keeps the match).
pub(crate) fn gsub_fn(
    s: &str,
    pat: &str,
    max_n: Option<usize>,
    mut f: impl FnMut(&[Capture<'_>]) -> Option<String>,
) -> String {
    let mut repl = |caps: &[Capture<'_>]| f(caps).map(String::into_bytes);
    match pob_lua_pattern::gsub(s.as_bytes(), pat.as_bytes(), Replacement::Fn(&mut repl), max_n) {
        Ok((out, _)) => String::from_utf8_lossy(&out).into_owned(),
        Err(_) => s.to_string(),
    }
}

/// Lua's `s:gsub(pat, repl, n)` with a replacement string (`%1` etc. refer to captures).
pub(crate) fn gsub_str(s: &str, pat: &str, repl: &str, max_n: Option<usize>) -> String {
    match pob_lua_pattern::gsub(
        s.as_bytes(),
        pat.as_bytes(),
        Replacement::Str(repl.as_bytes()),
        max_n,
    ) {
        Ok((out, _)) => String::from_utf8_lossy(&out).into_owned(),
        Err(_) => s.to_string(),
    }
}

/// Lua's `tonumber` on text PoB's patterns captured (`None` if it isn't a number).
pub(crate) fn tonumber(s: &str) -> Option<f64> {
    pob_modparser::tonumber(s)
}

/// Lua's `for ... in s:gmatch(pat)`: each match's captures (or the whole match), as text.
/// Stops at a pattern error, like the Lua loop would raise one.
pub(crate) fn gmatch_all(s: &str, pat: &str) -> Vec<Vec<String>> {
    pob_lua_pattern::gmatch(s.as_bytes(), pat.as_bytes())
        .map_while(Result::ok)
        .map(|m| m.values(s.as_bytes()).iter().map(cap).collect())
        .collect()
}
