//! Differential tests: every call runs through real LuaJIT and through this crate, and the
//! results must be identical.
//!
//! LuaJIT comes from the `mlua` crate, the same build the project uses to run Path of
//! Building's Lua code for comparisons. `LUA_HELPERS` and the `ours_*` functions encode each
//! result as the same text (`S<hex>` for strings, `P<n>` for positions), so a plain string
//! comparison finds any difference. `check` runs every operation on one subject/pattern pair.

use mlua::{Lua, Value};
use pob_lua_pattern::{Capture, Replacement, find, gmatch, gsub, match_};

/// Lua helpers that call each string function under `pcall` and encode the result as text.
const LUA_HELPERS: &str = r##"
local function enc(v)
    if type(v) == "number" then return "P" .. tostring(v) end
    local t = {}
    for i = 1, #v do t[#t + 1] = string.format("%02x", v:byte(i)) end
    return "S" .. table.concat(t)
end
local function pack(ok, ...)
    if not ok then return "ERR" end
    local n = select("#", ...)
    if n == 1 and (...) == nil then return "nil" end
    local out = {}
    for i = 1, n do out[i] = enc((select(i, ...))) end
    return table.concat(out, "|")
end
function run_find(s, p, init, plain)
    return pack(pcall(string.find, s, p, init, plain))
end
function run_match(s, p, init) return pack(pcall(string.match, s, p, init)) end
function run_gmatch(s, p)
    local ok, res = pcall(function()
        local out, n = {}, 0
        for a, b, c in string.gmatch(s, p) do
            n = n + 1
            if n > 100 then break end
            local parts = { enc(a) }
            if b ~= nil then parts[#parts + 1] = enc(b) end
            if c ~= nil then parts[#parts + 1] = enc(c) end
            out[#out + 1] = table.concat(parts, ",")
        end
        return table.concat(out, ";")
    end)
    return ok and res or "ERR"
end
function run_gsub(s, p, r, n) return pack(pcall(string.gsub, s, p, r, n)) end
"##;

/// Encodes bytes as `S` + hex, matching `enc` in `LUA_HELPERS`.
fn enc_bytes(b: &[u8]) -> String {
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("S{hex}")
}

fn enc_cap(c: &Capture<'_>) -> String {
    match c {
        Capture::Str(b) => enc_bytes(b),
        Capture::Position(p) => format!("P{p}"),
    }
}

fn ours_find(s: &[u8], p: &[u8], init: i64, plain: bool) -> String {
    match find(s, p, init, plain) {
        Err(_) => "ERR".into(),
        Ok(None) => "nil".into(),
        Ok(Some(m)) => {
            let mut parts = vec![format!("P{}", m.start + 1), format!("P{}", m.end)];
            parts.extend(m.captures.iter().map(enc_cap));
            parts.join("|")
        }
    }
}

fn ours_match(s: &[u8], p: &[u8], init: i64) -> String {
    match match_(s, p, init) {
        Err(_) => "ERR".into(),
        Ok(None) => "nil".into(),
        Ok(Some(v)) => v.iter().map(enc_cap).collect::<Vec<_>>().join("|"),
    }
}

fn ours_gmatch(s: &[u8], p: &[u8]) -> String {
    let mut out = Vec::new();
    for m in gmatch(s, p).take(100) {
        match m {
            Err(_) => return "ERR".into(),
            Ok(m) => {
                let vals = m.values(s);
                out.push(vals.iter().take(3).map(enc_cap).collect::<Vec<_>>().join(","));
            }
        }
    }
    out.join(";")
}

fn ours_gsub(s: &[u8], p: &[u8], r: &[u8], n: Option<usize>) -> String {
    match gsub(s, p, Replacement::Str(r), n) {
        Err(_) => "ERR".into(),
        Ok((out, count)) => format!("{}|P{count}", enc_bytes(&out)),
    }
}

/// A LuaJIT interpreter with `LUA_HELPERS` loaded: the reference ("oracle") we compare to.
struct Oracle {
    lua: Lua,
}

impl Oracle {
    fn new() -> Self {
        let lua = Lua::new();
        lua.load(LUA_HELPERS).exec().unwrap();
        Oracle { lua }
    }
    /// Calls the global Lua function `f`. `impl IntoLuaMulti` accepts any tuple of
    /// arguments `mlua` can convert to Lua values.
    fn call(&self, f: &str, args: impl mlua::IntoLuaMulti) -> String {
        let func: mlua::Function = self.lua.globals().get(f).unwrap();
        func.call::<String>(args).unwrap()
    }
    fn bytes(&self, b: &[u8]) -> Value {
        Value::String(self.lua.create_string(b).unwrap())
    }
}

/// Checks one subject/pattern pair with every operation.
fn check(o: &Oracle, s: &[u8], p: &[u8], failures: &mut Vec<String>) {
    let show = |x: &[u8]| String::from_utf8_lossy(x).escape_debug().to_string();
    for init in [1i64, 2, -1, 0, 100] {
        let lua = o.call("run_find", (o.bytes(s), o.bytes(p), init, false));
        let ours = ours_find(s, p, init, false);
        if lua != ours {
            failures.push(format!(
                "find({:?}, {:?}, {init}): lua {lua} ours {ours}",
                show(s),
                show(p)
            ));
        }
        let lua = o.call("run_match", (o.bytes(s), o.bytes(p), init));
        let ours = ours_match(s, p, init);
        if lua != ours {
            failures.push(format!(
                "match({:?}, {:?}, {init}): lua {lua} ours {ours}",
                show(s),
                show(p)
            ));
        }
    }
    let lua = o.call("run_find", (o.bytes(s), o.bytes(p), 1, true));
    let ours = ours_find(s, p, 1, true);
    if lua != ours {
        failures.push(format!("find plain({:?}, {:?}): lua {lua} ours {ours}", show(s), show(p)));
    }
    let lua = o.call("run_gmatch", (o.bytes(s), o.bytes(p)));
    let ours = ours_gmatch(s, p);
    if lua != ours {
        failures.push(format!("gmatch({:?}, {:?}): lua {lua} ours {ours}", show(s), show(p)));
    }
    for (r, n) in [(&b"<%0>"[..], None), (b"%1-%%", Some(2)), (b"x", None)] {
        let lua = match n {
            Some(n) => o.call("run_gsub", (o.bytes(s), o.bytes(p), o.bytes(r), n)),
            None => o.call("run_gsub", (o.bytes(s), o.bytes(p), o.bytes(r), Value::Nil)),
        };
        let ours = ours_gsub(s, p, r, n);
        if lua != ours {
            failures.push(format!(
                "gsub({:?}, {:?}, {:?}, {n:?}): lua {lua} ours {ours}",
                show(s),
                show(p),
                show(r)
            ));
        }
    }
}

#[test]
fn hand_picked_cases_match_luajit() {
    let o = Oracle::new();
    let subjects: &[&[u8]] = &[
        b"",
        b"a",
        b"aaab",
        b"alo xyzK",
        b"  alo alo  ",
        b"(alo) (x) (y)",
        b"x = \"a\" + \"bb\"",
        b"01abc45de3",
        b"a$a",
        b"[[]] [][]",
        b"a\0b\0c",
        b"\xe1lo",
        b"+10 to maximum Life",
        b"15% increased Fire Damage",
        b"Adds 3 to 7 Physical Damage to Attacks",
        b"Minions have 10% increased Movement Speed",
        b"   leading and trailing   ",
    ];
    let patterns: &[&[u8]] = &[
        b"",
        b"a",
        b"a*",
        b"a+",
        b"a-",
        b"a?",
        b".",
        b".*",
        b".-",
        b"^a",
        b"a$",
        b"^$",
        b"%a+",
        b"%d+",
        b"%s*(.-)%s*$",
        b"(%w+)",
        b"()",
        b"(a)(b)",
        b"(\"?)(.-)%1",
        b"%b()",
        b"%f[%w]%w+",
        b"%f[%W]",
        b"[a-c]+",
        b"[^%s]+",
        b"[%]]",
        b"[%a_][%w_]*",
        b"%$",
        b"%%",
        b"[",
        b"(",
        b")",
        b"%",
        b"%1",
        b"%z",
        b"%Z+",
        b"a\0",
        b"\0",
        b"^(%d+)%% increased (.+)$",
        b"adds (%d+) to (%d+) (%a+) damage",
        b"^([%+%-]?%d+) to maximum (%a+)",
        b"(%d+)%%",
        b"%a+ (%a+)",
        b"[%+%-]%d+",
        b"^%s+",
        b"%s+$",
        b"(a*(.)%w(%s*))",
        b"%g+",
        b"%p",
        b"%x+",
        b"%c",
        b"%u%l+",
        b"[^]]",
        b"[]]",
        b"[^%a]",
        b"%f[%a]",
        b"%f[^%z]",
        b"a%f[%z]",
    ];
    let mut failures = Vec::new();
    for s in subjects {
        for p in patterns {
            check(&o, s, p, &mut failures);
        }
    }
    assert!(
        failures.is_empty(),
        "{} differences:\n{}",
        failures.len(),
        failures[..failures.len().min(30)].join("\n")
    );
}

/// Deterministic pseudo-random numbers (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    /// Picks one item. The `'a` lifetime says the result borrows from the items' data, not
    /// from the outer slice.
    fn pick<'a>(&mut self, items: &[&'a [u8]]) -> &'a [u8] {
        items[self.below(items.len())]
    }
}

#[test]
fn random_patterns_match_luajit() {
    let o = Oracle::new();
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let atoms: &[&[u8]] = &[
        b"a", b"b", b"c", b" ", b"1", b".", b"%a", b"%d", b"%s", b"%w", b"%l", b"%u", b"%p", b"%x",
        b"%A", b"%D", b"%S", b"%W", b"%z", b"%%", b"%.", b"%(", b"[ab]", b"[^a]", b"[a-c]",
        b"[%d_]", b"[^%s]", b"%bab", b"%b()", b"%f[%w]", b"%f[%s]", b"%1", b"%2", b"\0", b"\xe1",
    ];
    let quants: &[&[u8]] = &[b"", b"", b"", b"*", b"+", b"-", b"?"];
    let subject_chars: &[u8] = b"aabbc 1()%.\0\xe1";
    let mut failures = Vec::new();
    for _ in 0..3000 {
        let mut p = Vec::new();
        if rng.below(5) == 0 {
            p.push(b'^');
        }
        let mut open = 0;
        for _ in 0..rng.below(7) {
            match rng.below(10) {
                0 => {
                    p.push(b'(');
                    open += 1;
                }
                1 if open > 0 => {
                    p.push(b')');
                    open -= 1;
                }
                2 => p.extend_from_slice(b"()"),
                _ => {
                    p.extend_from_slice(rng.pick(atoms));
                    p.extend_from_slice(rng.pick(quants));
                }
            }
        }
        // Mostly well-formed: close captures, sometimes leave them open.
        if rng.below(4) != 0 {
            p.extend(std::iter::repeat_n(b')', open));
        }
        if rng.below(6) == 0 {
            p.push(b'$');
        }
        let s: Vec<u8> =
            (0..rng.below(12)).map(|_| subject_chars[rng.below(subject_chars.len())]).collect();
        check(&o, &s, &p, &mut failures);
        if failures.len() > 30 {
            break;
        }
    }
    assert!(failures.is_empty(), "{} differences:\n{}", failures.len(), failures.join("\n"));
}
