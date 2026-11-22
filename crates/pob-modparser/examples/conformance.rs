//! Prints the ModCache conformance report:
//! `cargo run --release -p pob-modparser --example conformance [-- --all-mismatches]`.

fn main() {
    let fixture = pob_modparser::conformance::load_fixture();
    let started = std::time::Instant::now();
    let report = pob_modparser::conformance::run(&fixture, 1);
    let secs = started.elapsed().as_secs_f64();
    print!("{report}");
    println!(
        "Parsed {} lines in {secs:.2} s ({:.0} lines/s)",
        report.total,
        report.total as f64 / secs
    );
    if std::env::args().any(|a| a == "--all-mismatches") {
        for (line, ours, theirs) in &report.mismatch_examples {
            println!("{line:?}\n  ours     {ours}\n  upstream {theirs}");
        }
    }
}
