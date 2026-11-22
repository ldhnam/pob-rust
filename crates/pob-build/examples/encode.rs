//! Prints the share code for a build XML file.
//!
//! Run it with `cargo run -p pob-build --example encode -- <file>`.
fn main() {
    let path = std::env::args().nth(1).expect("usage: encode <build.xml>");
    let xml = std::fs::read_to_string(path).expect("reading build");
    println!("{}", pob_build::code::encode(&xml));
}
