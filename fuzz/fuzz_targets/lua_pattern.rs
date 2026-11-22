//! Fuzz target for `pob-lua-pattern`: Lua patterns on arbitrary input must never panic or hang.
//!
//! libFuzzer feeds random bytes, which are split into a pattern, a subject and a replacement.
//! Every call must return `Ok` or `Err` within the step budget.
// `no_main`: libFuzzer supplies `main`; `fuzz_target!` defines the function it calls.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pob_lua_pattern::{MatchLimits, Replacement, find_with, gmatch, gsub_with, match_};

fuzz_target!(|data: &[u8]| {
    // Input layout: pattern, 0xff, subject, 0xff, replacement.
    let mut parts = data.splitn(3, |&b| b == 0xff);
    let pat = parts.next().unwrap_or_default();
    let subject = parts.next().unwrap_or_default();
    let repl = parts.next().unwrap_or_default();
    let limits = MatchLimits { max_steps: 200_000 };
    let _ = find_with(subject, pat, 1, false, limits);
    let _ = find_with(subject, pat, -3, true, limits);
    let _ = match_(subject, pat, 2);
    for m in gmatch(subject, pat).take(64) {
        if m.is_err() {
            break;
        }
    }
    let _ = gsub_with(subject, pat, Replacement::Str(repl), Some(64), limits);
});
