//! Unit tests for the matcher, mostly cases adapted from the Lua 5.1 test suite (`pm.lua`).
//!
//! The expected values are what LuaJIT returns. The small helpers below convert results to
//! Lua's 1-based positions so the asserts read like the Lua originals.

use super::*;

fn f(s: &str, p: &str) -> Option<String> {
    match_(s.as_bytes(), p.as_bytes(), 1).unwrap().map(|v| v[0].to_str().into_owned())
}

fn fnd(s: &str, p: &str, init: i64) -> Option<(usize, usize)> {
    find(s.as_bytes(), p.as_bytes(), init, false).unwrap().map(|m| (m.start + 1, m.end))
}

fn gs(s: &str, p: &str, r: &str) -> (String, usize) {
    str::gsub(s, p, r).unwrap()
}

#[test]
fn find_basics() {
    assert_eq!(fnd("", "", 1), Some((1, 0)));
    assert_eq!(fnd("alo", "", 1), Some((1, 0)));
    assert_eq!(fnd("a\0o a\0o a\0o", "a", 1), Some((1, 1)));
    assert_eq!(fnd("a\0o a\0o a\0o", "a\0o", 2), Some((5, 7)));
    assert_eq!(fnd("a\0o a\0o a\0o", "a\0o", 9), Some((9, 11)));
    assert_eq!(fnd("a\0a\0a\0a\0\0ab", "\0ab", 2), Some((9, 11)));
    assert_eq!(fnd("a\0a\0a\0a\0\0ab", "b", 1), Some((11, 11)));
    assert_eq!(fnd("a\0a\0a\0a\0\0ab", "b\0", 1), None);
    assert_eq!(fnd("", "\0", 1), None);
    assert_eq!(fnd("alo123alo", "12", 1), Some((4, 5)));
    assert_eq!(fnd("alo123alo", "^12", 1), None);
    // A start past the end searches at the end (Lua 5.1 / LuaJIT).
    assert_eq!(fnd("abc", "", 10), Some((4, 3)));
    assert_eq!(fnd("abc", "c", -1), Some((3, 3)));
}

#[test]
fn match_basics() {
    assert_eq!(f("aaab", "a*").as_deref(), Some("aaa"));
    assert_eq!(f("aaa", "^.*$").as_deref(), Some("aaa"));
    assert_eq!(f("aaa", "b*").as_deref(), Some(""));
    assert_eq!(f("aaa", "ab*a").as_deref(), Some("aa"));
    assert_eq!(f("aba", "ab*a").as_deref(), Some("aba"));
    assert_eq!(f("aaab", "a+").as_deref(), Some("aaa"));
    assert_eq!(f("aaa", "^.+$").as_deref(), Some("aaa"));
    assert_eq!(f("aaa", "b+"), None);
    assert_eq!(f("aaa", "ab+a"), None);
    assert_eq!(f("aba", "ab+a").as_deref(), Some("aba"));
    assert_eq!(f("a$a", ".$").as_deref(), Some("a"));
    assert_eq!(f("a$a", ".%$").as_deref(), Some("a$"));
    assert_eq!(f("a$a", ".$.").as_deref(), Some("a$a"));
    assert_eq!(f("a$a", "$$"), None);
    assert_eq!(f("a$b", "a$"), None);
    assert_eq!(f("a$a", "$").as_deref(), Some(""));
    assert_eq!(f("", "b*").as_deref(), Some(""));
    assert_eq!(f("aaa", "bb*"), None);
    assert_eq!(f("aaab", "a-").as_deref(), Some(""));
    assert_eq!(f("aaa", "^.-$").as_deref(), Some("aaa"));
    assert_eq!(f("aabaaabaaabaaaba", "b.*b").as_deref(), Some("baaabaaabaaab"));
    assert_eq!(f("aabaaabaaabaaaba", "b.-b").as_deref(), Some("baaab"));
    assert_eq!(f("alo xo", ".o$").as_deref(), Some("xo"));
    assert_eq!(f(" \n isto é assim", "%S%S*").as_deref(), Some("isto"));
    assert_eq!(f(" \n isto é assim", "%S*$").as_deref(), Some("assim"));
    assert_eq!(f(" \n isto é assim", "[a-z]*$").as_deref(), Some("assim"));
    assert_eq!(f("um caracter ? extra", "[^%sa-z]").as_deref(), Some("?"));
    assert_eq!(f("", "a?").as_deref(), Some(""));
    assert_eq!(f("á", "á?").as_deref(), Some("á"));
    assert_eq!(f("ábl", "á?b?l?").as_deref(), Some("ábl"));
    // UTF-8 "á" is two bytes, so `á?` needs its first byte (pm.lua is Latin-1).
    assert_eq!(f("  ábl", "á?b?l?").as_deref(), Some("ábl"));
    assert_eq!(f("aa", "^aa?a?a").as_deref(), Some("aa"));
    // `[^]]` is one byte: the first byte of "á" (not valid UTF-8 on its own).
    assert_eq!(match_("]]]áb".as_bytes(), b"[^]]", 1).unwrap().unwrap()[0], Capture::Str(&[0xc3]));
    assert_eq!(f("0alo alo", "%x*").as_deref(), Some("0a"));
    assert_eq!(f("alo alo", "%C+").as_deref(), Some("alo alo"));
}

#[test]
fn captures_and_positions() {
    let m = match_(b"alo xyzK", b"(%w+)K", 1).unwrap().unwrap();
    assert_eq!(m[0].to_str(), "xyz");
    let m = match_(b"254 K", b"(%d*)K", 1).unwrap().unwrap();
    assert_eq!(m[0].to_str(), "");
    let m = match_(b"alo ", b"(%w*)$", 1).unwrap().unwrap();
    assert_eq!(m[0].to_str(), "");
    assert!(match_(b"alo ", b"(%w+)$", 1).unwrap().is_none());
    let m = find(b"(\xe1lo)", b"%(\xe1", 1, false).unwrap().unwrap();
    assert_eq!((m.start, m.end), (0, 2));
    let m = match_(b"\xe2lo alo", b"^(((.).).* (%w*))$", 1).unwrap().unwrap();
    let v: Vec<String> = m.iter().map(|c| c.to_str().into_owned()).collect();
    assert_eq!(v[1..], ["\u{fffd}l".to_string(), "\u{fffd}".into(), "alo".into()]);
    let m = match_(b"0123456789", b"(.+(.?)())", 1).unwrap().unwrap();
    assert_eq!(m[0].to_str(), "0123456789");
    assert_eq!(m[1].to_str(), "");
    assert_eq!(m[2], Capture::Position(11));
    // Back references and balanced matches.
    assert_eq!(f("aloALO", "%l*").as_deref(), Some("alo"));
    // Matches empty at position 1: `"?` and `.-` both take nothing.
    let m = match_(b"x = \"a\" + \"bb\"", b"(\"?)(.-)%1", 1).unwrap().unwrap();
    assert_eq!((m[0].to_str(), m[1].to_str()), ("".into(), "".into()));
    let m = match_(b"\"a\" + \"bb\"", b"(\"?)(.-)%1", 1).unwrap().unwrap();
    assert_eq!((m[0].to_str(), m[1].to_str()), ("\"".into(), "a".into()));
    assert_eq!(f("(alo) (x) (y)", "%b()").as_deref(), Some("(alo)"));
    assert_eq!(f("((a)", "%b()").as_deref(), Some("(a)"));
    assert_eq!(f("((a", "%b()"), None);
}

#[test]
fn frontier() {
    assert_eq!(gs("aaa aa a aaa a", "%f[%w]%a", "x"), ("xaa xa x xaa x".into(), 5));
    assert_eq!(gs("[[]] [][] [[[[", "%f[[].", "x"), ("x[]] x]x] x[[[".into(), 4));
    assert_eq!(gs("01abc45de3", "%f[%d]", "."), (".01abc.45de.3".into(), 3));
    assert_eq!(gs("01abc45 de3x", "%f[%D]%w", "."), ("01.bc45 de3.".into(), 2));
    assert_eq!(gs("function", "%f[\x01-\x7f]%a", "x"), ("xunction".into(), 1));
    assert_eq!(gs("function", "%f[^\x01-\x7f]", "x"), ("functionx".into(), 1));
    assert_eq!(fnd("a", "%f[a]", 1), Some((1, 0)));
    assert_eq!(fnd("a", "%f[^%z]", 1), Some((1, 0)));
    assert_eq!(fnd("a", "%f[^%l]", 1), Some((2, 1)));
    assert_eq!(fnd("aba", "%f[a%z]", 1), Some((3, 2)));
    assert_eq!(fnd("aba", "%f[%z]", 1), Some((4, 3)));
    assert_eq!(fnd("aba", "%f[%l%z]", 1), None);
    assert_eq!(fnd("aba", "%f[^%l%z]", 1), None);
}

#[test]
fn gsub_basics() {
    assert_eq!(gs("ülo ülo", "ü", "x"), ("xlo xlo".into(), 2));
    assert_eq!(gs("alo úlo  ", " +$", ""), ("alo úlo".into(), 1));
    assert_eq!(gs("  alo alo  ", "^%s*(.-)%s*$", "%1"), ("alo alo".into(), 1));
    assert_eq!(gs("alo  alo  \n 123\n ", "%s+", " "), ("alo alo 123 ".into(), 3));
    assert_eq!(gs("abc", "%w", "%1%0"), ("aabbcc".into(), 3));
    assert_eq!(gs("abc", "%w+", "%0%1"), ("abcabc".into(), 1));
    assert_eq!(gs("áéí", "$", "\0óú").0.as_bytes(), "áéí\0óú".as_bytes());
    assert_eq!(gs("", "^", "r"), ("r".into(), 1));
    assert_eq!(gs("", "$", "r"), ("r".into(), 1));
    assert_eq!(gs("um (dois) tres (quatro)", "(%(%w+%))", "%%1"), ("um %1 tres %1".into(), 2));
    // Positions as replacement text, and the n limit.
    assert_eq!(gs("abc", "()", "%1"), ("1a2b3c4".into(), 4));
    let (out, n) = gsub(b"abc d", b"%w", Replacement::Str(b"x"), Some(2)).unwrap();
    assert_eq!((out.as_slice(), n), (&b"xxc d"[..], 2));
    // Function and table replacements; nil keeps the match.
    let mut up = |c: &[Capture<'_>]| -> Option<Vec<u8>> {
        let b = c[0].as_bytes()?;
        (b != b"skip").then(|| b.to_ascii_uppercase())
    };
    let (out, n) = gsub(b"hello skip world", b"%a+", Replacement::Fn(&mut up), None).unwrap();
    assert_eq!((String::from_utf8(out).unwrap(), n), ("HELLO skip WORLD".into(), 3));
    let table =
        |c: &Capture<'_>| -> Option<Vec<u8>> { (c.as_bytes()? == b"a").then(|| b"1".to_vec()) };
    let (out, _) = gsub(b"a b a", b"%a", Replacement::Table(&table), None).unwrap();
    assert_eq!(out, b"1 b 1");
}

#[test]
fn gmatch_basics() {
    let words: Vec<String> = gmatch(b"first second word", b"%a+")
        .map(|m| m.unwrap().values(b"first second word")[0].to_str().into_owned())
        .collect();
    assert_eq!(words, ["first", "second", "word"]);
    // Empty matches still advance; `^` is not an anchor in gmatch.
    assert_eq!(gmatch(b"abc", b"()").count(), 4);
    assert_eq!(gmatch(b"^a^a", b"^a").count(), 2);
    let pairs: Vec<(String, String)> = gmatch(b"k1=v1, k2=v2", b"(%w+)=(%w+)")
        .map(|m| {
            let m = m.unwrap();
            (m.captures[0].to_str().into_owned(), m.captures[1].to_str().into_owned())
        })
        .collect();
    assert_eq!(pairs, [("k1".into(), "v1".into()), ("k2".into(), "v2".into())]);
}

#[test]
fn malformed_patterns_are_errors() {
    let err = |p: &str| match_(b"alo", p.as_bytes(), 1).unwrap_err();
    assert_eq!(err("[a"), Error::MissingBracket);
    assert_eq!(err("[]"), Error::MissingBracket);
    assert_eq!(err("[^]"), Error::MissingBracket);
    assert_eq!(err("[a%]"), Error::MissingBracket);
    assert_eq!(err("[a%"), Error::MissingBracket);
    assert_eq!(err("%"), Error::EndsWithEscape);
    assert_eq!(err("(."), Error::UnfinishedCapture);
    assert_eq!(err(".)"), Error::InvalidPatternCapture);
    assert_eq!(err("%1"), Error::InvalidCaptureIndex);
    assert_eq!(err("%0"), Error::InvalidCaptureIndex);
    assert_eq!(err("%b"), Error::UnbalancedPattern);
    assert_eq!(err("%ba"), Error::UnbalancedPattern);
    assert_eq!(err("%f"), Error::FrontierWithoutBracket);
    assert_eq!(err(&"(".repeat(33)), Error::TooManyCaptures);
}

#[test]
fn limits_stop_pathological_patterns() {
    // Deep recursion: LuaJIT's "pattern too complex".
    let s = "a".repeat(300);
    let p = "a?".repeat(300);
    assert_eq!(match_(s.as_bytes(), p.as_bytes(), 1).unwrap_err(), Error::TooComplex);
    // Exponential backtracking: the step budget ends it quickly.
    let s = "a".repeat(40);
    let p = format!("{}b", "a-".repeat(20));
    let limits = MatchLimits { max_steps: 100_000 };
    assert_eq!(
        find_with(s.as_bytes(), p.as_bytes(), 1, false, limits).unwrap_err(),
        Error::StepLimit
    );
}

#[test]
fn plain_find() {
    let m = find(b"a.b", b".", 1, true).unwrap().unwrap();
    assert_eq!((m.start, m.end), (1, 2));
    // `+` is special, so this is a pattern ("one or more a, then b") and finds nothing...
    assert!(find(b"a+b", b"a+b", 1, false).unwrap().is_none());
    // ...unless searched plainly.
    assert_eq!(find(b"xa+b", b"a+b", 1, true).unwrap().unwrap().start, 1);
    // No special characters: a plain search even without the flag.
    assert_eq!(find(b"hello", b"ll", 1, false).unwrap().unwrap().start, 2);
}

/// A stable stand-in for the fuzz target (`fuzz/fuzz_targets/lua_pattern.rs`): random bytes as
/// pattern, subject and replacement never panic and stay within the step budget.
#[test]
fn random_bytes_never_panic() {
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    // A `move` closure takes ownership of `x`, so each call updates its own copy of the state.
    let mut next = move || {
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    let alphabet = b"ab()[]%^$*+-?.zZf1 \0\xff";
    let limits = MatchLimits { max_steps: 50_000 };
    for _ in 0..20_000 {
        let mut bytes = |n: u64| -> Vec<u8> {
            (0..next() % n).map(|_| alphabet[(next() % alphabet.len() as u64) as usize]).collect()
        };
        let (p, s, r) = (bytes(12), bytes(16), bytes(6));
        let _ = find_with(&s, &p, (next() % 5) as i64 - 2, next() % 2 == 0, limits);
        let _ = match_(&s, &p, 1);
        for m in gmatch(&s, &p).take(32) {
            if m.is_err() {
                break;
            }
        }
        let _ = gsub_with(&s, &p, Replacement::Str(&r), Some(32), limits);
    }
}
