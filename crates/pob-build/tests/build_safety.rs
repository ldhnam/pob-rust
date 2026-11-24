//! Untrusted build files must never crash or hang the loader. A stable companion to the
//! `build_xml` fuzz target: committed builds are mutated in fixed, repeatable ways (cut short,
//! bytes changed, sections repeated, numbers made huge), then loaded and saved again. The
//! limits in `pob_build::model::limits` are checked too.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use pob_build::BuildError;
use pob_build::model::{LoadContext, limits, load_build};
use pob_build::save::to_pob_xml;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A small xorshift generator, so the mutations are the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn builds() -> Vec<String> {
    let mut out = Vec::new();
    for dir in ["tests/corpus/hand", "crates/pob-build/tests/fixtures/load"] {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(root().join(dir))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "xml"))
            .collect();
        paths.sort();
        out.extend(paths.iter().map(|p| std::fs::read_to_string(p).unwrap()));
    }
    out
}

/// One mutation of `text`.
fn mutate(text: &str, rng: &mut Rng) -> String {
    let mut s = text.to_string();
    match rng.below(6) {
        0 => {
            // Cut at a random character boundary.
            let mut at = rng.below(s.len());
            while !s.is_char_boundary(at) {
                at -= 1;
            }
            s.truncate(at);
        }
        1 => {
            // Replace a few ASCII bytes with characters that matter to XML and Lua patterns.
            let mut bytes = s.into_bytes();
            for _ in 0..1 + rng.below(8) {
                let i = rng.below(bytes.len());
                if bytes[i].is_ascii() {
                    const CHARS: &[u8] = b"<>&\"'%.()[]*+-?^$0123456789 \n";
                    bytes[i] = CHARS[rng.below(CHARS.len())];
                }
            }
            s = String::from_utf8(bytes).unwrap_or_default();
        }
        2 => {
            // Repeat an element line many times.
            let lines: Vec<&str> = s.lines().collect();
            let pick = lines[rng.below(lines.len())];
            if pick.trim_start().starts_with('<') && pick.trim_end().ends_with("/>") {
                let i = s.find(pick).unwrap();
                s.insert_str(i, &format!("{pick}\n").repeat(1 + rng.below(300)));
            }
        }
        3 => {
            // Huge, negative or fractional numbers in attributes.
            let n =
                ["-1", "0", "99999999999", "1e308", "0x7fffffff", "2.5", "nil", ""][rng.below(8)];
            if let Some(i) = s.match_indices("=\"").map(|(i, _)| i).nth(rng.below(200)) {
                if let Some(end) = s[i + 2..].find('"') {
                    s.replace_range(i + 2..i + 2 + end, n);
                }
            }
        }
        4 => {
            // A gem name full of letters, the worst case for the name search patterns.
            let name: String =
                (0..limits::GEM_NAME).map(|i| (b'a' + (i % 26) as u8) as char).collect();
            s = s.replacen("nameSpec=\"", &format!("nameSpec=\"{name}"), 1);
        }
        _ => {
            // Duplicate a whole section.
            for section in ["Items", "Skills", "Tree", "Config"] {
                if let (Some(a), Some(b)) =
                    (s.find(&format!("<{section}")), s.find(&format!("</{section}>")))
                    && a < b
                {
                    let block = s[a..b + section.len() + 3].to_string();
                    s.insert_str(a, &block);
                    break;
                }
            }
        }
    }
    s
}

#[test]
fn mutated_builds_load_without_panics() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let originals = builds();
    let mut rng = Rng(0x5eed_1234_abcd_ef01);
    let started = Instant::now();
    // The inputs come from one random sequence, so they are made first (in order, so they stay
    // the same on every run) and then loaded on one thread per CPU.
    let inputs: Vec<String> = (0..400)
        .map(|i| {
            let mut text = originals[i % originals.len()].clone();
            for _ in 0..1 + rng.below(3) {
                text = mutate(&text, &mut rng);
            }
            text
        })
        .collect();
    let next = AtomicUsize::new(0);
    let loaded = AtomicUsize::new(0);
    // `thread::scope` lets the threads borrow the inputs and joins them all at the end; a panic
    // in any thread fails the test.
    std::thread::scope(|scope| {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(text) = inputs.get(i) else { break };
                    let t = Instant::now();
                    if let Ok(build) = load_build(text, &ctx) {
                        loaded.fetch_add(1, Ordering::Relaxed);
                        let saved = to_pob_xml(&build, &ctx);
                        load_build(&saved, &ctx).expect("a saved build loads again");
                    }
                    assert!(
                        t.elapsed() < Duration::from_secs(5),
                        "input {i} took {:?}",
                        t.elapsed()
                    );
                }
            });
        }
    });
    let loaded = loaded.into_inner();
    eprintln!("{loaded} of 400 mutated builds loaded in {:?}", started.elapsed());
    assert!(loaded > 50, "most mutations should still load ({loaded})");
}

#[test]
fn limits_are_enforced() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let wrap = |inner: &str| format!("<PathOfBuilding><Build/>{inner}</PathOfBuilding>");
    let items = format!(
        "<Items>{}</Items>",
        "<Item id=\"1\">Rarity: NORMAL\nRusted Sword</Item>".repeat(limits::ITEMS + 1)
    );
    assert!(matches!(load_build(&wrap(&items), &ctx), Err(BuildError::TooMany(_))));
    let gems = format!(
        "<Skills><Skill>{}</Skill></Skills>",
        "<Gem nameSpec=\"Cleave\" level=\"1\" quality=\"0\"/>".repeat(limits::GEMS + 1)
    );
    assert!(matches!(load_build(&wrap(&gems), &ctx), Err(BuildError::TooMany(_))));
    let name = "a".repeat(limits::GEM_NAME + 1);
    let long = format!(
        "<Skills><Skill><Gem nameSpec=\"{name}\" level=\"1\" quality=\"0\"/></Skill></Skills>"
    );
    assert!(matches!(load_build(&wrap(&long), &ctx), Err(BuildError::TooMany(_))));
    let specs =
        format!("<Tree>{}</Tree>", "<Spec treeVersion=\"3_30\"/>".repeat(limits::SPECS + 1));
    assert!(matches!(load_build(&wrap(&specs), &ctx), Err(BuildError::TooMany(_))));
    // Within the limits, a minimal file loads.
    assert!(load_build(&wrap(""), &ctx).is_ok());
}
