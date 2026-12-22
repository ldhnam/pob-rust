//! Lua pattern matching (`string.find`, `string.match`, `string.gmatch`, `string.gsub`), ported
//! from LuaJIT's `lib_string.c`. Path of Building (PoB) runs on LuaJIT, so its mod-parsing
//! patterns only behave the same here if the matcher is a faithful copy.
//!
//! The public entry points are [`find`], [`match_`], [`gmatch`] and [`gsub`] (plus `_with`
//! variants that take [`MatchLimits`]). They all drive a private `State`, whose `do_match` walks
//! the pattern and the subject together and backtracks on failure, just like the C code.
//!
//! Matching works on bytes, like Lua strings. Positions are 0-based byte offsets in the Rust API
//! ([`Match::start`], [`Match::end`]); position captures (`()`) report Lua's 1-based position.
//!
//! Differences from LuaJIT, on purpose:
//! - Errors (malformed patterns) are returned as [`Error`] instead of raised.
//! - A step budget ([`MatchLimits::max_steps`]) stops pathological patterns, which would make
//!   LuaJIT backtrack for a very long time. LuaJIT's recursion limit (200) is kept as is.

// Not used by code: it keeps the dependencies' features the same in every build.
#[cfg(not(target_arch = "wasm32"))]
use shared_features as _;

use std::borrow::Cow;

/// LuaJIT's `LUA_MAXCAPTURES`.
pub const MAX_CAPTURES: usize = 32;
/// LuaJIT's `LJ_MAX_XLEVEL`: the deepest `match` recursion before "pattern too complex".
pub const MAX_DEPTH: usize = 200;
/// Default step budget per call (see [`MatchLimits`]).
pub const DEFAULT_MAX_STEPS: u64 = 10_000_000;

/// A malformed pattern or an exceeded limit (LuaJIT's error messages).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// "malformed pattern (ends with '%')"
    EndsWithEscape,
    /// "malformed pattern (missing ']')"
    MissingBracket,
    /// "missing '[' after '%f' in pattern"
    FrontierWithoutBracket,
    /// "unbalanced pattern" (`%b` without two characters)
    UnbalancedPattern,
    /// "invalid capture index"
    InvalidCaptureIndex,
    /// "invalid pattern capture" (a `)` with no open capture)
    InvalidPatternCapture,
    /// "unfinished capture"
    UnfinishedCapture,
    /// "too many captures"
    TooManyCaptures,
    /// "pattern too complex" (recursion deeper than [`MAX_DEPTH`])
    TooComplex,
    /// The step budget ran out (not in LuaJIT; see [`MatchLimits`]).
    StepLimit,
    /// `gsub` replacement value that is neither a string nor a number.
    InvalidReplacement,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Error::EndsWithEscape => "malformed pattern (ends with '%')",
            Error::MissingBracket => "malformed pattern (missing ']')",
            Error::FrontierWithoutBracket => "missing '[' after '%f' in pattern",
            Error::UnbalancedPattern => "unbalanced pattern",
            Error::InvalidCaptureIndex => "invalid capture index",
            Error::InvalidPatternCapture => "invalid pattern capture",
            Error::UnfinishedCapture => "unfinished capture",
            Error::TooManyCaptures => "too many captures",
            Error::TooComplex => "pattern too complex",
            Error::StepLimit => "pattern match step limit exceeded",
            Error::InvalidReplacement => "invalid replacement value",
        })
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Limits for one call.
#[derive(Debug, Clone, Copy)]
pub struct MatchLimits {
    /// Maximum number of matcher steps (calls of the inner `match` plus repetition attempts)
    /// for the whole call, across every start position.
    pub max_steps: u64,
}

impl Default for MatchLimits {
    fn default() -> Self {
        MatchLimits { max_steps: DEFAULT_MAX_STEPS }
    }
}

/// A captured value, as Lua returns it.
///
/// The lifetime `'s` ties the capture to the subject string: `Str` borrows bytes from it
/// instead of copying them, so a `Capture` can't outlive the text it points into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capture<'s> {
    /// A substring (bytes of the subject).
    Str(&'s [u8]),
    /// A position capture `()`: Lua's 1-based position.
    Position(usize),
}

impl<'s> Capture<'s> {
    /// The captured text, or the position as text, the way Lua would convert it to a string.
    ///
    /// Text is lossy if a capture split a UTF-8 sequence. `Cow` ("clone on write") lets valid
    /// UTF-8 be returned as a borrowed `&str` and only allocates a `String` when it must.
    pub fn to_str(&self) -> Cow<'s, str> {
        match self {
            Capture::Str(b) => String::from_utf8_lossy(b),
            Capture::Position(p) => Cow::Owned(p.to_string()),
        }
    }

    /// The captured bytes, if this is a substring capture.
    pub fn as_bytes(&self) -> Option<&'s [u8]> {
        match self {
            Capture::Str(b) => Some(b),
            Capture::Position(_) => None,
        }
    }
}

/// A successful match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match<'s> {
    /// Byte offset where the match starts (Lua's start position minus 1).
    pub start: usize,
    /// Byte offset just past the match (Lua's end position).
    pub end: usize,
    /// The pattern's captures (empty if it has none).
    pub captures: Vec<Capture<'s>>,
}

impl<'s> Match<'s> {
    /// What `string.match` returns: the captures, or the whole match if there are none.
    pub fn values(&self, subject: &'s [u8]) -> Vec<Capture<'s>> {
        if self.captures.is_empty() {
            vec![Capture::Str(&subject[self.start..self.end])]
        } else {
            self.captures.clone()
        }
    }
}

const ESC: u8 = b'%';
const SPECIALS: &[u8] = b"^$*+?.([%-";

/// The state of one capture slot while matching: still open, a position capture, or closed
/// with a known length.
#[derive(Clone, Copy)]
enum CapLen {
    Unfinished,
    Position,
    Len(usize),
}

/// The matcher's working state for one call (LuaJIT's `MatchState`).
///
/// `'s` is the lifetime of the subject and `'p` of the pattern. They are separate so a
/// result can borrow from the subject without also holding on to the pattern.
struct State<'s, 'p> {
    src: &'s [u8],
    pat: &'p [u8],
    level: usize,
    depth: usize,
    steps: u64,
    max_steps: u64,
    capture: [(usize, CapLen); MAX_CAPTURES],
}

/// Tests byte `c` against a `%a`-style class letter `cl`, using LuaJIT's ASCII-only rules
/// (bytes >= 128 are in no class).
///
/// An upper-case letter means the complement (`%D` is "not a digit"). Returns `None` when
/// `cl` isn't a class letter.
fn char_class(c: u8, cl: u8) -> Option<bool> {
    let t = match cl.to_ascii_lowercase() {
        b'a' => c.is_ascii_alphabetic(),
        b'c' => c < 32 || c == 127,
        b'd' => c.is_ascii_digit(),
        b'g' => c.is_ascii_graphic(),
        b'l' => c.is_ascii_lowercase(),
        b'p' => c.is_ascii_punctuation(),
        b's' => matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'),
        b'u' => c.is_ascii_uppercase(),
        b'w' => c.is_ascii_alphanumeric(),
        b'x' => c.is_ascii_hexdigit(),
        _ => return None,
    };
    Some(if cl.is_ascii_lowercase() { t } else { !t })
}

/// LuaJIT's `match_class(c, cl)`: matches `%a`-style classes, `%z`/`%Z` (the NUL byte), or
/// a literal escaped character such as `%.`.
///
/// `cl & 0xc0 == 0x40` is a quick "is this a letter-range byte" check copied from the C code.
fn match_class(c: u8, cl: u8) -> bool {
    if (cl & 0xc0) == 0x40 {
        if let Some(t) = char_class(c, cl) {
            return t;
        }
        if cl == b'z' {
            return c == 0;
        }
        if cl == b'Z' {
            return c != 0;
        }
    }
    cl == c
}

impl<'s, 'p> State<'s, 'p> {
    fn new(src: &'s [u8], pat: &'p [u8], limits: MatchLimits) -> Self {
        State {
            src,
            pat,
            level: 0,
            depth: 0,
            steps: 0,
            max_steps: limits.max_steps,
            capture: [(0, CapLen::Unfinished); MAX_CAPTURES],
        }
    }

    /// The pattern byte at `p`, or 0 past the end.
    ///
    /// C strings end in a NUL byte and LuaJIT reads it as a stop marker, so returning 0 here
    /// lets the ported code keep the same checks.
    fn p(&self, p: usize) -> u8 {
        self.pat.get(p).copied().unwrap_or(0)
    }

    /// Counts one matcher step and fails once the budget in [`MatchLimits`] is used up.
    fn step(&mut self) -> Result<()> {
        self.steps += 1;
        if self.steps > self.max_steps { Err(Error::StepLimit) } else { Ok(()) }
    }

    /// Turns a back-reference digit (`'1'`..`'9'`) into a capture index, failing if that
    /// capture doesn't exist or is still open.
    fn check_capture(&self, l: u8) -> Result<usize> {
        let l = l.wrapping_sub(b'1') as usize;
        if l >= self.level || matches!(self.capture[l].1, CapLen::Unfinished) {
            return Err(Error::InvalidCaptureIndex);
        }
        Ok(l)
    }

    /// The most recent capture that is still open, which a `)` closes.
    fn capture_to_close(&self) -> Result<usize> {
        (0..self.level)
            .rev()
            .find(|&l| matches!(self.capture[l].1, CapLen::Unfinished))
            .ok_or(Error::InvalidPatternCapture)
    }

    /// LuaJIT's `classend`: the pattern index just past the single-character class at `p`
    /// (a plain byte, a `%x` escape, or a `[...]` set).
    fn class_end(&self, mut p: usize) -> Result<usize> {
        let c = self.p(p);
        p += 1;
        match c {
            ESC => {
                if self.p(p) == 0 {
                    return Err(Error::EndsWithEscape);
                }
                Ok(p + 1)
            }
            b'[' => {
                if self.p(p) == b'^' {
                    p += 1;
                }
                loop {
                    // Look for the closing `]`.
                    if self.p(p) == 0 {
                        return Err(Error::MissingBracket);
                    }
                    let c = self.p(p);
                    p += 1;
                    if c == ESC && self.p(p) != 0 {
                        p += 1; // skip escapes (e.g. `%]`)
                    }
                    if self.p(p) == b']' {
                        break;
                    }
                }
                Ok(p + 1)
            }
            _ => Ok(p),
        }
    }

    /// LuaJIT's `matchbracketclass`: does byte `c` match the `[...]` set that starts at `p`
    /// and ends at `ec` (the index of the closing `]`)? Handles `^` negation, `%` classes and
    /// `a-z` ranges.
    fn match_bracket_class(&self, c: u8, mut p: usize, ec: usize) -> bool {
        let mut sig = true;
        if self.p(p + 1) == b'^' {
            sig = false;
            p += 1;
        }
        loop {
            p += 1;
            if p >= ec {
                break;
            }
            if self.p(p) == ESC {
                p += 1;
                if match_class(c, self.p(p)) {
                    return sig;
                }
            } else if self.p(p + 1) == b'-' && p + 2 < ec {
                p += 2;
                if self.p(p - 2) <= c && c <= self.p(p) {
                    return sig;
                }
            } else if self.p(p) == c {
                return sig;
            }
        }
        !sig
    }

    /// LuaJIT's `singlematch`: does byte `c` match the single pattern item from `p` to `ep`?
    fn single_match(&self, c: u8, p: usize, ep: usize) -> bool {
        match self.p(p) {
            b'.' => true,
            ESC => match_class(c, self.p(p + 1)),
            b'[' => self.match_bracket_class(c, p, ep - 1),
            pc => pc == c,
        }
    }

    /// [`Self::single_match`] at subject position `s` (false at the end of the subject).
    fn single_at(&self, s: usize, p: usize, ep: usize) -> bool {
        s < self.src.len() && self.single_match(self.src[s], p, ep)
    }

    /// `%bxy`: matches a balanced run from `x` to its matching `y` (like brackets), returning
    /// the subject position just past it.
    fn match_balance(&self, s: usize, p: usize) -> Result<Option<usize>> {
        if self.p(p) == 0 || self.p(p + 1) == 0 {
            return Err(Error::UnbalancedPattern);
        }
        if s >= self.src.len() || self.src[s] != self.p(p) {
            return Ok(None);
        }
        let (b, e) = (self.p(p), self.p(p + 1));
        let mut cont = 1;
        let mut s = s;
        loop {
            s += 1;
            if s >= self.src.len() {
                return Ok(None); // string ends out of balance
            }
            if self.src[s] == e {
                cont -= 1;
                if cont == 0 {
                    return Ok(Some(s + 1));
                }
            } else if self.src[s] == b {
                cont += 1;
            }
        }
    }

    /// Greedy repetition (`*` and `+`): take as many matching bytes as possible, then give
    /// them back one at a time until the rest of the pattern matches.
    fn max_expand(&mut self, s: usize, p: usize, ep: usize) -> Result<Option<usize>> {
        let mut i = 0;
        while self.single_at(s + i, p, ep) {
            i += 1;
        }
        // Try the rest of the pattern with the most repetitions first.
        loop {
            self.step()?;
            if let Some(res) = self.do_match(s + i, ep + 1)? {
                return Ok(Some(res));
            }
            if i == 0 {
                return Ok(None);
            }
            i -= 1;
        }
    }

    /// Lazy repetition (`-`): try the rest of the pattern first and take one more byte only
    /// when that fails.
    fn min_expand(&mut self, mut s: usize, p: usize, ep: usize) -> Result<Option<usize>> {
        loop {
            self.step()?;
            if let Some(res) = self.do_match(s, ep + 1)? {
                return Ok(Some(res));
            } else if self.single_at(s, p, ep) {
                s += 1; // try with one more repetition
            } else {
                return Ok(None);
            }
        }
    }

    /// Opens a capture at `(` and matches the rest; removes it again if that fails.
    fn start_capture(&mut self, s: usize, p: usize, what: CapLen) -> Result<Option<usize>> {
        let level = self.level;
        if level >= MAX_CAPTURES {
            return Err(Error::TooManyCaptures);
        }
        self.capture[level] = (s, what);
        self.level = level + 1;
        let res = self.do_match(s, p)?;
        if res.is_none() {
            self.level -= 1; // undo capture
        }
        Ok(res)
    }

    /// Closes the newest open capture at `)` and matches the rest; reopens it if that fails.
    fn end_capture(&mut self, s: usize, p: usize) -> Result<Option<usize>> {
        let l = self.capture_to_close()?;
        self.capture[l].1 = CapLen::Len(s - self.capture[l].0); // close capture
        let res = self.do_match(s, p)?;
        if res.is_none() {
            self.capture[l].1 = CapLen::Unfinished; // undo capture
        }
        Ok(res)
    }

    /// A back reference `%1`..`%9`: the subject must repeat that capture's text here.
    fn match_capture(&self, s: usize, l: u8) -> Result<Option<usize>> {
        let l = self.check_capture(l)?;
        let (init, len) = match self.capture[l] {
            (init, CapLen::Len(len)) => (init, len),
            // A position capture has no text; LuaJIT compares `(size_t)-2` bytes, which never
            // fits, so it fails.
            _ => return Ok(None),
        };
        if self.src.len() - s >= len && self.src[init..init + len] == self.src[s..s + len] {
            Ok(Some(s + len))
        } else {
            Ok(None)
        }
    }

    /// LuaJIT's `match(ms, s, p)`: matches the pattern from `p` against the subject from `s`.
    ///
    /// Returns the subject position where the match ends, or `None`. This wrapper tracks
    /// recursion depth and the step budget; [`Self::match_inner`] does the work.
    fn do_match(&mut self, s: usize, p: usize) -> Result<Option<usize>> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Error::TooComplex);
        }
        self.step()?;
        let res = self.match_inner(s, p);
        self.depth -= 1;
        res
    }

    /// The body of LuaJIT's `match`. The C code uses `goto init` for tail calls; here that
    /// becomes `continue` in a loop.
    fn match_inner(&mut self, mut s: usize, mut p: usize) -> Result<Option<usize>> {
        loop {
            match self.p(p) {
                b'(' => {
                    // Start a capture (a position capture if it's `()`).
                    return if self.p(p + 1) == b')' {
                        self.start_capture(s, p + 2, CapLen::Position)
                    } else {
                        self.start_capture(s, p + 1, CapLen::Unfinished)
                    };
                }
                b')' => return self.end_capture(s, p + 1),
                ESC if self.p(p + 1) == b'b' => match self.match_balance(s, p + 2)? {
                    Some(next) => {
                        s = next;
                        p += 4;
                        continue;
                    }
                    None => return Ok(None),
                },
                ESC if self.p(p + 1) == b'f' => {
                    p += 2;
                    if self.p(p) != b'[' {
                        return Err(Error::FrontierWithoutBracket);
                    }
                    let ep = self.class_end(p)?;
                    let previous = if s == 0 { 0 } else { self.src[s - 1] };
                    let current = self.src.get(s).copied().unwrap_or(0);
                    if self.match_bracket_class(previous, p, ep - 1)
                        || !self.match_bracket_class(current, p, ep - 1)
                    {
                        return Ok(None);
                    }
                    p = ep;
                    continue;
                }
                ESC if self.p(p + 1).is_ascii_digit() => {
                    // Back reference `%1`..`%9` (`%0` is an invalid index and errors).
                    match self.match_capture(s, self.p(p + 1))? {
                        Some(next) => {
                            s = next;
                            p += 2;
                            continue;
                        }
                        None => return Ok(None),
                    }
                }
                0 => return Ok(Some(s)), // end of pattern: match succeeded
                b'$' if self.p(p + 1) == 0 => {
                    return Ok((s == self.src.len()).then_some(s));
                }
                _ => {
                    // A single-character pattern item, maybe with a repetition suffix.
                    let ep = self.class_end(p)?;
                    let m = self.single_at(s, p, ep);
                    match self.p(ep) {
                        b'?' => {
                            // `if a && let ...` (a let chain) runs the body only when both
                            // the condition holds and the pattern matches.
                            if m && let Some(res) = self.do_match(s + 1, ep + 1)? {
                                return Ok(Some(res));
                            }
                            p = ep + 1;
                            continue;
                        }
                        b'*' => return self.max_expand(s, p, ep),
                        b'+' => return if m { self.max_expand(s + 1, p, ep) } else { Ok(None) },
                        b'-' => return self.min_expand(s, p, ep),
                        _ => {
                            if m {
                                s += 1;
                                p = ep;
                                continue;
                            }
                            return Ok(None);
                        }
                    }
                }
            }
        }
    }

    /// The captures of the last match (LuaJIT's `push_captures` without the whole-match
    /// fallback).
    fn captures(&self) -> Result<Vec<Capture<'s>>> {
        (0..self.level).map(|i| self.capture_value(i)).collect()
    }

    /// The value of capture `i`, or an error if it was never closed.
    fn capture_value(&self, i: usize) -> Result<Capture<'s>> {
        match self.capture[i] {
            (_, CapLen::Unfinished) => Err(Error::UnfinishedCapture),
            (init, CapLen::Position) => Ok(Capture::Position(init + 1)),
            (init, CapLen::Len(len)) => Ok(Capture::Str(&self.src[init..init + len])),
        }
    }
}

/// The pattern up to its first NUL (LuaJIT reads patterns as C strings).
fn pattern_bytes(pat: &[u8]) -> &[u8] {
    pat.iter().position(|&b| b == 0).map_or(pat, |i| &pat[..i])
}

/// Lua's start index (1-based, negative from the end) as a byte offset, clamped to the subject
/// (Lua 5.1 behaviour: a start past the end searches at the end).
fn start_offset(len: usize, init: i64) -> usize {
    let start = if init < 0 { init + len as i64 } else { init - 1 };
    (start.max(0) as usize).min(len)
}

/// Lua's `string.find(s, pattern, init, plain)`.
///
/// `init` is Lua's 1-based start (pass 1 for the default). Searches literally when `plain` is
/// set or when the pattern has no special characters.
pub fn find<'s>(s: &'s [u8], pat: &[u8], init: i64, plain: bool) -> Result<Option<Match<'s>>> {
    find_with(s, pat, init, plain, MatchLimits::default())
}

/// [`find`] with explicit limits.
pub fn find_with<'s>(
    s: &'s [u8],
    pat: &[u8],
    init: i64,
    plain: bool,
    limits: MatchLimits,
) -> Result<Option<Match<'s>>> {
    let st = start_offset(s.len(), init);
    let pat_c = pattern_bytes(pat);
    // `lj_str_haspattern` scans the whole pattern, past any NUL.
    if plain || !pat.iter().any(|c| SPECIALS.contains(c)) {
        // Fixed string search (LuaJIT `lj_str_find`, which uses the full pattern length).
        let found = if pat.is_empty() {
            Some(st)
        } else {
            s[st..].windows(pat.len()).position(|w| w == pat).map(|i| st + i)
        };
        return Ok(found.map(|start| Match {
            start,
            end: start + pat.len(),
            captures: Vec::new(),
        }));
    }
    search(s, pat_c, st, limits)
}

/// Lua's `string.match(s, pattern, init)`: the captures, or the whole match.
pub fn match_<'s>(s: &'s [u8], pat: &[u8], init: i64) -> Result<Option<Vec<Capture<'s>>>> {
    let st = start_offset(s.len(), init);
    Ok(search(s, pattern_bytes(pat), st, MatchLimits::default())?.map(|m| m.values(s)))
}

/// The search loop shared by `find` and `match`: tries each start position (only the first when
/// the pattern starts with `^`).
fn search<'s>(
    s: &'s [u8],
    pat: &[u8],
    st: usize,
    limits: MatchLimits,
) -> Result<Option<Match<'s>>> {
    let (pat, anchor) = match pat.first() {
        Some(b'^') => (&pat[1..], true),
        _ => (pat, false),
    };
    let mut state = State::new(s, pat, limits);
    let mut start = st;
    loop {
        state.level = 0;
        state.depth = 0;
        if let Some(end) = state.do_match(start, 0)? {
            return Ok(Some(Match { start, end, captures: state.captures()? }));
        }
        if start >= s.len() || anchor {
            return Ok(None);
        }
        start += 1;
    }
}

/// Lua's `string.gmatch(s, pattern)`: an iterator over successive matches.
///
/// As in Lua 5.1, a leading `^` is not an anchor here.
pub fn gmatch<'s, 'p>(s: &'s [u8], pat: &'p [u8]) -> GMatch<'s, 'p> {
    GMatch { s, pat: pattern_bytes(pat), pos: 0, limits: MatchLimits::default(), done: false }
}

/// Iterator returned by [`gmatch`]. Yields what `string.match` would for each match.
pub struct GMatch<'s, 'p> {
    s: &'s [u8],
    pat: &'p [u8],
    pos: usize,
    limits: MatchLimits,
    done: bool,
}

// `'_` means "some lifetime we don't need to name": the items only borrow from the subject
// (`'s`), not from the pattern.
impl<'s> Iterator for GMatch<'s, '_> {
    type Item = Result<Match<'s>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let mut state = State::new(self.s, self.pat, self.limits);
        let mut src = self.pos;
        while src <= self.s.len() {
            state.level = 0;
            state.depth = 0;
            match state.do_match(src, 0) {
                Err(e) => {
                    self.done = true;
                    return Some(Err(e));
                }
                Ok(Some(e)) => {
                    // Ensure progress for an empty match.
                    self.pos = if e == src { e + 1 } else { e };
                    return Some(state.captures().map(|captures| Match {
                        start: src,
                        end: e,
                        captures,
                    }));
                }
                Ok(None) => src += 1,
            }
        }
        self.done = true;
        None
    }
}

/// What `gsub` replaces each match with.
///
/// The callback variants are trait objects (`dyn Fn`/`dyn FnMut`), so any closure fits
/// without making `gsub` generic. `FnMut` allows the closure to change its own state.
pub enum Replacement<'r> {
    /// A string with `%0`-`%9` capture references (`%x` for any other `x` gives `x`).
    Str(&'r [u8]),
    /// A function of the match's values (captures, or the whole match). `None` keeps the
    /// original text (Lua's `nil`/`false`).
    Fn(&'r mut dyn FnMut(&[Capture<'_>]) -> Option<Vec<u8>>),
    /// A table lookup by the first capture (or the whole match). `None` keeps the original.
    Table(&'r dyn Fn(&Capture<'_>) -> Option<Vec<u8>>),
}

/// Lua's `string.gsub(s, pattern, repl, n)`: the result and the number of matches replaced.
///
/// `max_n = None` replaces every match.
pub fn gsub(
    s: &[u8],
    pat: &[u8],
    repl: Replacement<'_>,
    max_n: Option<usize>,
) -> Result<(Vec<u8>, usize)> {
    gsub_with(s, pat, repl, max_n, MatchLimits::default())
}

/// [`gsub`] with explicit limits.
pub fn gsub_with(
    s: &[u8],
    pat: &[u8],
    mut repl: Replacement<'_>,
    max_n: Option<usize>,
    limits: MatchLimits,
) -> Result<(Vec<u8>, usize)> {
    let pat = pattern_bytes(pat);
    let (pat, anchor) = match pat.first() {
        Some(b'^') => (&pat[1..], true),
        _ => (pat, false),
    };
    let max_n = max_n.unwrap_or(s.len() + 1);
    let mut state = State::new(s, pat, limits);
    let mut out = Vec::with_capacity(s.len());
    let mut src = 0;
    let mut n = 0;
    while n < max_n {
        state.level = 0;
        state.depth = 0;
        let e = state.do_match(src, 0)?;
        if let Some(e) = e {
            n += 1;
            add_value(&state, &mut out, src, e, &mut repl)?;
        }
        match e {
            Some(e) if e > src => src = e, // Non-empty match: continue after it.
            _ if src < s.len() => {
                out.push(s[src]);
                src += 1;
            }
            _ => break,
        }
        if anchor {
            break;
        }
    }
    out.extend_from_slice(&s[src..]);
    Ok((out, n))
}

/// LuaJIT's `add_value`: appends the replacement for the match `s[start..end]` to `out`.
fn add_value(
    state: &State<'_, '_>,
    out: &mut Vec<u8>,
    start: usize,
    end: usize,
    repl: &mut Replacement<'_>,
) -> Result<()> {
    let whole = &state.src[start..end];
    // Like LuaJIT's `push_onecapture(i)`: capture `i`, or the whole match when the pattern has
    // no captures.
    let one = |i: usize| -> Result<Capture<'_>> {
        if i >= state.level {
            if i == 0 { Ok(Capture::Str(whole)) } else { Err(Error::InvalidCaptureIndex) }
        } else {
            state.capture_value(i)
        }
    };
    let value: Option<Vec<u8>> = match repl {
        Replacement::Str(news) => {
            let mut i = 0;
            while i < news.len() {
                let c = news[i];
                if c != ESC {
                    out.push(c);
                } else {
                    i += 1; // Skip the `%`.
                    let d = news.get(i).copied().unwrap_or(0);
                    if !d.is_ascii_digit() {
                        // `%x` gives `x`; a trailing `%` adds the string's NUL terminator.
                        out.push(d);
                    } else if d == b'0' {
                        out.extend_from_slice(whole);
                    } else {
                        match one((d - b'1') as usize)? {
                            Capture::Str(b) => out.extend_from_slice(b),
                            Capture::Position(p) => out.extend_from_slice(p.to_string().as_bytes()),
                        }
                    }
                }
                i += 1;
            }
            return Ok(());
        }
        Replacement::Fn(f) => {
            let values =
                if state.level == 0 { vec![Capture::Str(whole)] } else { state.captures()? };
            f(&values)
        }
        Replacement::Table(t) => t(&one(0)?),
    };
    out.extend_from_slice(value.as_deref().unwrap_or(whole));
    Ok(())
}

/// Convenience wrappers over `&str` (patterns and subjects as text).
pub mod str {
    use super::*;

    /// `string.find` on text: the 0-based byte range of the match and its captures as text.
    pub fn find(s: &str, pat: &str) -> Result<Option<(usize, usize, Vec<String>)>> {
        Ok(super::find(s.as_bytes(), pat.as_bytes(), 1, false)?.map(|m| {
            (m.start, m.end, m.captures.iter().map(|c| c.to_str().into_owned()).collect())
        }))
    }

    /// `string.match` on text: the captures (or whole match) as text.
    pub fn match_(s: &str, pat: &str) -> Result<Option<Vec<String>>> {
        Ok(super::match_(s.as_bytes(), pat.as_bytes(), 1)?
            .map(|v| v.iter().map(|c| c.to_str().into_owned()).collect()))
    }

    /// `string.gsub` with a string replacement on text (lossy if bytes were split).
    pub fn gsub(s: &str, pat: &str, repl: &str) -> Result<(String, usize)> {
        let (out, n) =
            super::gsub(s.as_bytes(), pat.as_bytes(), Replacement::Str(repl.as_bytes()), None)?;
        Ok((String::from_utf8_lossy(&out).into_owned(), n))
    }
}

// `#[cfg(test)]` compiles the unit tests in `tests.rs` only for `cargo test`.
#[cfg(test)]
mod tests;
