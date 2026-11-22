//! Upstream's `scan(line, patternList, plain)`: the earliest, then longest, then longest-pattern
//! match from a table, with the matched text cut out of the line.

use pob_lua_pattern::{Capture, find};

use crate::tables::{Entry, PatternTable};

/// A cheap necessary condition for a pattern to match: a literal it must start with (anchored
/// patterns) or contain. Derived conservatively from the pattern text.
#[derive(Debug, Clone)]
pub struct Prefilter {
    anchored: bool,
    literal: Vec<u8>,
}

impl Prefilter {
    pub fn new(pattern: &[u8], plain: bool) -> Prefilter {
        if plain {
            return Prefilter { anchored: false, literal: pattern.to_vec() };
        }
        let anchored = pattern.first() == Some(&b'^');
        let mut i = usize::from(anchored);
        let mut literal = Vec::new();
        while i < pattern.len() {
            let c = pattern[i];
            let (lit, len) = match c {
                b'%' => match pattern.get(i + 1) {
                    Some(&n) if !n.is_ascii_alphanumeric() => (n, 2),
                    _ => break,
                },
                b'^' | b'$' | b'*' | b'+' | b'?' | b'.' | b'(' | b')' | b'[' | b'-' => break,
                _ => (c, 1),
            };
            match pattern.get(i + len) {
                // The item is optional: stop before it.
                Some(b'*' | b'?' | b'-') => break,
                // At least one: keep it, then stop.
                Some(b'+') => {
                    literal.push(lit);
                    break;
                }
                _ => {
                    literal.push(lit);
                    i += len;
                }
            }
        }
        Prefilter { anchored, literal }
    }

    /// Whether the pattern can possibly match `line` (already lower case).
    pub fn may_match(&self, line: &[u8]) -> bool {
        if self.literal.is_empty() {
            return true;
        }
        if self.anchored {
            line.starts_with(&self.literal)
        } else {
            line.len() >= self.literal.len()
                && line.windows(self.literal.len()).any(|w| w == self.literal.as_slice())
        }
    }
}

/// The first five captures of a match, as Lua strings.
pub type Caps = Vec<Option<String>>;

/// The best match so far in `scan`.
struct Best {
    start: usize,
    end: usize,
    plen: usize,
    idx: usize,
    caps: Caps,
}

/// What `scan` found.
pub struct Found<'t, T> {
    pub value: &'t Entry<T>,
    pub pattern: &'static str,
    /// The line with the match cut out.
    pub rest: Vec<u8>,
    /// The first five captures, as Lua strings (positions become their decimal text).
    pub caps: Caps,
    /// Another pattern tied exactly (same start, end and pattern length); upstream's choice then
    /// depends on `pairs` order.
    pub ambiguous: bool,
}

/// `scan(line, patternList, plain)`. Returns `None` when nothing matches.
pub fn scan<'t, T>(line: &[u8], table: &'t PatternTable<T>) -> Option<Found<'t, T>> {
    let lower = line.to_ascii_lowercase();
    let mut best: Option<Best> = None;
    let mut ambiguous = false;
    for (idx, e) in table.entries.iter().enumerate() {
        if !e.prefilter.may_match(&lower) {
            continue;
        }
        let m = match find(&lower, e.pattern.as_bytes(), 1, table.plain) {
            Ok(Some(m)) => m,
            // Upstream would raise on a malformed pattern; every exported pattern compiles.
            Ok(None) | Err(_) => continue,
        };
        // Lua positions: index = start + 1, endIndex = end.
        let (start, end, plen) = (m.start + 1, m.end, e.pattern.len());
        let better = match &best {
            None => true,
            Some(b) => {
                if (start, end, plen) == (b.start, b.end, b.plen) {
                    ambiguous = true;
                }
                start < b.start
                    || (start == b.start && (end > b.end || (end == b.end && plen > b.plen)))
            }
        };
        if better {
            if best.as_ref().is_some_and(|b| (start, end, plen) != (b.start, b.end, b.plen)) {
                ambiguous = false;
            }
            let caps = (0..5)
                .map(|i| {
                    m.captures.get(i).map(|c| match c {
                        Capture::Str(b) => String::from_utf8_lossy(b).into_owned(),
                        Capture::Position(p) => p.to_string(),
                    })
                })
                .collect();
            best = Some(Best { start, end, plen, idx, caps });
        }
    }
    let Best { start, end, idx, caps, .. } = best?;
    let mut rest = line[..start - 1].to_vec();
    rest.extend_from_slice(&line[end.min(line.len())..]);
    let e = &table.entries[idx];
    Some(Found { value: &e.value, pattern: e.pattern, rest, caps, ambiguous })
}

#[cfg(test)]
mod tests {
    use super::Prefilter;

    #[test]
    fn prefilter_literals() {
        let p = |s: &str| Prefilter::new(s.as_bytes(), false);
        assert!(p("^(%d+)%% increased").may_match(b"10% increased life"));
        assert!(p("^adds (%d+)").may_match(b"adds 3 to 5"));
        assert!(!p("^adds (%d+)").may_match(b"gain 3"));
        // An optional last literal isn't required.
        assert!(p("^hits?").may_match(b"hit"));
        assert!(p("^%+(%d+)").may_match(b"+5"));
        assert!(Prefilter::new(b"a.b", true).may_match(b"xa.by"));
        assert!(!Prefilter::new(b"a.b", true).may_match(b"axb"));
        assert!(p("[%d]+ to").may_match(b"anything"));
    }
}
