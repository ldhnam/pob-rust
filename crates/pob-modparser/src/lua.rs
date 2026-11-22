//! Lua's string-to-number conversion, which the mod parser relies on.
//!
//! [`tonumber`] decides when a captured piece of text counts as a number, so it must accept
//! exactly what LuaJIT accepts.

/// LuaJIT's `tonumber(s)` for the strings mod text produces.
///
/// Accepts optional surrounding whitespace, an optional sign, then decimal digits with an
/// optional fraction and exponent, or `0x` hex. The words `inf` and `nan` are not numbers in
/// Lua, so they return `None` (Rust's `str::parse::<f64>` would accept them).
pub fn tonumber(s: &str) -> Option<f64> {
    let t = s.trim_matches(|c: char| c.is_ascii_whitespace());
    let (neg, body) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    if let Some(hex) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let v = u64::from_str_radix(hex, 16).ok()? as f64;
        return Some(if neg { -v } else { v });
    }
    let bytes = body.as_bytes();
    let mut i = 0;
    // Counts the digits starting at `*i` and moves `i` past them. Taking `i` as `&mut` lets
    // the closure advance the caller's position.
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < bytes.len() && bytes[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - start
    };
    let int = digits(&mut i);
    let mut frac = 0;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        frac = digits(&mut i);
    }
    if int + frac == 0 {
        return None;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return None;
        }
    }
    if i != bytes.len() {
        return None;
    }
    // The syntax was checked above, so Rust's parser now only does the conversion.
    let v: f64 = body.parse().ok()?;
    Some(if neg { -v } else { v })
}

#[cfg(test)]
mod tests {
    use super::tonumber;

    #[test]
    fn lua_tonumber() {
        assert_eq!(tonumber("10"), Some(10.0));
        assert_eq!(tonumber("+10"), Some(10.0));
        assert_eq!(tonumber("-1.5"), Some(-1.5));
        assert_eq!(tonumber(".5"), Some(0.5));
        assert_eq!(tonumber("5."), Some(5.0));
        assert_eq!(tonumber(" 7 "), Some(7.0));
        assert_eq!(tonumber("1e3"), Some(1000.0));
        assert_eq!(tonumber("0x10"), Some(16.0));
        for bad in ["", "+", ".", "inf", "nan", "1.2.3", "10%", "abc", "1e"] {
            assert_eq!(tonumber(bad), None, "{bad:?}");
        }
    }
}
