//! Port of the Lua function `scan(line, patternList, plain)` from Path of Building (PoB).
//!
//! [`scan`] tries every pattern of a table against a line and keeps the match that starts
//! earliest, then the longest one, then the one with the longest pattern text; the matched text
//! is cut out of the line. Running thousands of patterns per line is slow, so two filters skip
//! patterns that can't match: each pattern has a [`Prefilter`] (a literal it must contain), and
//! a table's [`LiteralIndex`] finds all those literals in a line in one pass (Aho-Corasick).

use pob_lua_pattern::{Capture, find};

use crate::tables::{Entry, PatternTable};

/// A cheap necessary condition for a pattern to match: the longest literal run the pattern
/// requires (anywhere in it), and whether that run must start the line.
///
/// It is derived conservatively from the pattern text. Lua patterns have no alternation
/// (`a|b`), so every item outside a `*`, `?` or `-` repetition must appear, and consecutive
/// literal items appear next to each other.
#[derive(Debug, Clone)]
pub struct Prefilter {
    anchored: bool,
    literal: Vec<u8>,
}

impl Prefilter {
    /// The prefilter for `pattern`. A plain-text pattern is its own literal.
    pub fn new(pattern: &[u8], plain: bool) -> Prefilter {
        if plain {
            return Prefilter { anchored: false, literal: pattern.to_vec() };
        }
        let anchored = pattern.first() == Some(&b'^');
        let mut i = usize::from(anchored);
        // Literal runs, each with whether it starts right after the `^` anchor.
        let mut runs: Vec<(bool, Vec<u8>)> = Vec::new();
        let mut run: Vec<u8> = Vec::new();
        let mut run_at_start = anchored;
        // Ends the current run and saves it. The closure borrows `runs` mutably, so `run` and
        // `run_at_start` are passed in as arguments instead of being captured too.
        let mut flush = |run: &mut Vec<u8>, at_start: &mut bool| {
            if !run.is_empty() {
                runs.push((*at_start, std::mem::take(run)));
            }
            *at_start = false;
        };
        while i < pattern.len() {
            let c = pattern[i];
            // One item: a literal byte, or `None` for a class/set/anchor/capture marker.
            let (lit, len) = match c {
                b'%' => match pattern.get(i + 1) {
                    Some(&n) if !n.is_ascii_alphanumeric() => (Some(n), 2),
                    // `%bxy` and `%f[set]` match spans we can't predict: stop here.
                    Some(b'b' | b'f') | None => break,
                    Some(_) => (None, 2),
                },
                b'[' => {
                    // Skip the set: `]` right after `[` or `[^` is a member; `%x` escapes.
                    let mut j = i + 1;
                    if pattern.get(j) == Some(&b'^') {
                        j += 1;
                    }
                    if pattern.get(j) == Some(&b']') {
                        j += 1;
                    }
                    while j < pattern.len() && pattern[j] != b']' {
                        j += if pattern[j] == b'%' { 2 } else { 1 };
                    }
                    if j >= pattern.len() {
                        break;
                    }
                    (None, j + 1 - i)
                }
                b'.' => (None, 1),
                // Capture markers and a stray anchor: zero width, but end the run (conservative).
                b'(' | b')' | b'^' | b'$' => {
                    flush(&mut run, &mut run_at_start);
                    i += 1;
                    continue;
                }
                _ => (Some(c), 1),
            };
            match (pattern.get(i + len), lit) {
                // An optional item: it ends the run and isn't part of it.
                (Some(b'*' | b'?' | b'-'), _) => {
                    flush(&mut run, &mut run_at_start);
                    i += len + 1;
                }
                // At least one: the first occurrence is required, then the run ends.
                (Some(b'+'), Some(l)) => {
                    run.push(l);
                    flush(&mut run, &mut run_at_start);
                    i += len + 1;
                }
                (Some(b'+'), None) => {
                    flush(&mut run, &mut run_at_start);
                    i += len + 1;
                }
                (_, Some(l)) => {
                    run.push(l);
                    i += len;
                }
                (_, None) => {
                    flush(&mut run, &mut run_at_start);
                    i += len;
                }
            }
        }
        flush(&mut run, &mut run_at_start);
        // The longest run; on a tie the earliest (an anchored first run is the cheapest check).
        // `max_by_key` returns the last of equal maxima, so reversing first picks the earliest.
        let (anchored, literal) =
            runs.into_iter().rev().max_by_key(|(_, r)| r.len()).unwrap_or((false, Vec::new()));
        Prefilter { anchored, literal }
    }

    /// The required literal (empty when the pattern has none).
    pub fn literal(&self) -> &[u8] {
        &self.literal
    }

    /// Whether the pattern can possibly match `line` (already lower case).
    ///
    /// Scans use [`LiteralIndex`] instead; this simpler version is the reference the tests
    /// check against. `#[cfg(test)]` compiles it only for tests.
    #[cfg(test)]
    pub fn may_match(&self, line: &[u8]) -> bool {
        if self.literal.is_empty() {
            return true;
        }
        if self.anchored {
            line.starts_with(&self.literal)
        } else {
            line.windows(self.literal.len()).any(|w| w == self.literal.as_slice())
        }
    }

    /// [`Prefilter::may_match`] once the literal is known to occur somewhere in `line`.
    fn may_match_given_present(&self, line: &[u8]) -> bool {
        !self.anchored || line.starts_with(&self.literal)
    }
}

/// All of a table's prefilter literals in one Aho-Corasick automaton, so a scan finds which
/// literals a line contains in a single pass instead of searching for each pattern's own.
///
/// Aho-Corasick is a classic algorithm that searches for many strings at once; the
/// `aho_corasick` crate builds it as a DFA (a state machine) for speed.
#[derive(Debug)]
pub struct LiteralIndex {
    automaton: Option<aho_corasick::AhoCorasick>,
    /// The literal id of each entry's prefilter (`None`: no literal, always a candidate).
    entry_literal: Vec<Option<u32>>,
    literals: usize,
}

impl LiteralIndex {
    /// Builds the index from each entry's prefilter, in entry order. Equal literals share one
    /// id, so the automaton holds each literal once.
    ///
    /// `'a` is the lifetime of the borrowed prefilters; the literal slices borrow from them
    /// while the automaton is built.
    pub fn new<'a>(prefilters: impl IntoIterator<Item = &'a Prefilter>) -> LiteralIndex {
        let mut ids: std::collections::HashMap<&'a [u8], u32> = std::collections::HashMap::new();
        let mut literals: Vec<&'a [u8]> = Vec::new();
        let entry_literal = prefilters
            .into_iter()
            .map(|p| {
                let lit = p.literal();
                (!lit.is_empty()).then(|| {
                    *ids.entry(lit).or_insert_with(|| {
                        literals.push(lit);
                        u32::try_from(literals.len() - 1).expect("fewer than 2^32 literals")
                    })
                })
            })
            .collect();
        let automaton = (!literals.is_empty()).then(|| {
            aho_corasick::AhoCorasick::builder()
                .kind(Some(aho_corasick::AhoCorasickKind::DFA))
                .build(&literals)
                .expect("literal automaton builds")
        });
        LiteralIndex { automaton, entry_literal, literals: literals.len() }
    }

    /// Which literals occur in `line` (already lower case), for [`LiteralIndex::candidate`].
    /// Overlapping search is needed so a literal inside another one is also reported.
    pub fn present(&self, line: &[u8]) -> Vec<bool> {
        let mut present = vec![false; self.literals];
        if let Some(ac) = &self.automaton {
            for m in ac.find_overlapping_iter(line) {
                present[m.pattern().as_usize()] = true;
            }
        }
        present
    }

    /// Whether entry `idx` (with prefilter `pre`) can match `line`, given [`LiteralIndex::present`].
    pub fn candidate(&self, present: &[bool], idx: usize, pre: &Prefilter, line: &[u8]) -> bool {
        match self.entry_literal[idx] {
            None => true,
            Some(id) => present[id as usize] && pre.may_match_given_present(line),
        }
    }
}

/// The first five captures of a match, as Lua strings (`None` for a capture that's missing).
pub type Caps = Vec<Option<String>>;

/// The best match so far in `scan`, in Lua's 1-based positions.
struct Best {
    start: usize,
    end: usize,
    plen: usize,
    idx: usize,
    caps: Caps,
}

/// What `scan` found. `'t` is the lifetime of the table the value is borrowed from.
pub struct Found<'t, T> {
    pub value: &'t Entry<T>,
    pub pattern: &'static str,
    /// The line with the match cut out.
    pub rest: Vec<u8>,
    /// The first five captures, as Lua strings (positions become their decimal text).
    pub caps: Caps,
    /// Another pattern tied exactly (same start, end and pattern length); PoB's choice then
    /// depends on `pairs` order.
    pub ambiguous: bool,
}

/// `scan(line, patternList, plain)`. Returns `None` when nothing matches.
///
/// Matching runs on a lower-case copy of the line, but `rest` is cut from the original text.
pub fn scan<'t, T>(line: &[u8], table: &'t PatternTable<T>) -> Option<Found<'t, T>> {
    let lower = line.to_ascii_lowercase();
    let present = table.index.present(&lower);
    let mut best: Option<Best> = None;
    let mut ambiguous = false;
    for (idx, e) in table.entries.iter().enumerate() {
        if !table.index.candidate(&present, idx, &e.prefilter, &lower) {
            continue;
        }
        let m = match find(&lower, e.pattern.as_bytes(), 1, table.plain) {
            Ok(Some(m)) => m,
            // PoB would raise an error on a malformed pattern; every exported pattern compiles
            // (checked by a test), so skipping is safe.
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
            // A strictly better match clears an earlier tie.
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
    use crate::tables::{PatternTable, tables};

    /// Every pattern that matches a line must be a candidate: the index only skips patterns that
    /// can't match. Checked on a sample of ModCache lines (PoB's cache of parsed mod text).
    #[test]
    fn literal_index_never_skips_a_match() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/modcache.json");
        let text = std::fs::read_to_string(path).expect("modcache.json");
        let cache: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&text).expect("modcache.json parses");
        let lines: Vec<Vec<u8>> =
            cache.keys().step_by(41).map(|l| l.to_ascii_lowercase().into_bytes()).collect();
        fn check<T>(t: &PatternTable<T>, lines: &[Vec<u8>]) -> usize {
            let mut matched = 0;
            for line in lines {
                let present = t.index.present(line);
                for (idx, e) in t.entries.iter().enumerate() {
                    let hit = pob_lua_pattern::find(line, e.pattern.as_bytes(), 1, t.plain)
                        .is_ok_and(|m| m.is_some());
                    if hit {
                        matched += 1;
                        assert!(
                            t.index.candidate(&present, idx, &e.prefilter, line),
                            "{}: {:?} matches {:?} but was skipped",
                            t.name,
                            e.pattern,
                            String::from_utf8_lossy(line)
                        );
                    }
                }
            }
            matched
        }
        let t = tables();
        let matched = check(&t.form, &lines)
            + check(&t.mod_name, &lines)
            + check(&t.mod_flag, &lines)
            + check(&t.pre_flag, &lines)
            + check(&t.mod_tag, &lines)
            + check(&t.special_mod, &lines)
            + check(&t.suffix, &lines)
            + check(&t.pen, &lines)
            + check(&t.cost, &lines)
            + check(&t.base_cost, &lines)
            + check(&t.flag_types, &lines)
            + check(&t.skill_name, &lines)
            + check(&t.pre_skill_name, &lines);
        assert!(matched > lines.len(), "the sample should exercise many matches: {matched}");
    }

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
        assert!(!p("[%d]+ to").may_match(b"anything"));
        assert!(p("[%d]+ to").may_match(b"5 to 6"));
        // The longest required literal anywhere, not just a prefix.
        assert_eq!(p("(%d+)%% increased (%a+) damage").literal(), b"% increased ");
        assert!(!p("(%d+)%% increased (%a+) damage").may_match(b"10% reduced fire damage"));
        // Optional items split runs and aren't required; `+` keeps one occurrence.
        assert_eq!(p("^attacks? deal").literal(), b"attack");
        assert_eq!(p("^cannot be stunned").literal(), b"cannot be stunned");
        assert!(p("^cannot be stunned").may_match(b"cannot be stunned"));
        assert!(!p("^cannot be stunned").may_match(b"you cannot be stunned"));
        assert_eq!(p("aa+b").literal(), b"aa");
        // Sets (with `]` and escapes inside) and classes break runs.
        assert_eq!(p("x[]%]]yyy").literal(), b"yyy");
        assert_eq!(p("ab%dcde").literal(), b"cde");
        assert_eq!(p("%bxy").literal(), b"");
    }
}
