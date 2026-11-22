//! Measures parse speed over every ModCache line (PoB's cache of parsed mod text):
//! `cargo run --release -p pob-modparser --example throughput [-- <passes>] [--min <lines/s>]`.
//!
//! The first pass also pays for building the tables on first use, so it's reported separately
//! as "cold". With `--min`, the best warm pass must reach that many lines per second (the
//! performance gate), or the program exits with code 1.

use pob_modparser::{ParseStats, parse_line};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let min: Option<f64> = args
        .iter()
        .position(|a| a == "--min")
        .map(|i| args.get(i + 1).and_then(|v| v.parse().ok()).expect("--min <lines/s>"));
    let passes: usize = args.first().and_then(|a| a.parse().ok()).unwrap_or(3).max(2);
    let lines: Vec<String> = pob_modparser::conformance::load_fixture().into_keys().collect();
    let mut best = 0.0f64;
    for pass in 0..passes {
        let started = std::time::Instant::now();
        let mut stats = ParseStats::default();
        let mut parsed = 0usize;
        for line in &lines {
            if parse_line(line, &mut stats).is_ok() {
                parsed += 1;
            }
        }
        let secs = started.elapsed().as_secs_f64();
        let rate = lines.len() as f64 / secs;
        let label = if pass == 0 { "cold" } else { "warm" };
        println!(
            "pass {pass} ({label}): {parsed}/{} lines in {secs:.3} s ({rate:.0} lines/s)",
            lines.len()
        );
        if pass > 0 {
            best = best.max(rate);
        }
    }
    if let Some(min) = min {
        if best < min {
            eprintln!("too slow: {best:.0} lines/s, the gate is {min:.0}");
            std::process::exit(1);
        }
        println!("ok: {best:.0} lines/s (gate {min:.0})");
    }
}
