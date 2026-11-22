//! Toolkit-independent parts of the GUI toolkit trial.
//!
//! Holds data loading ([`load`] into [`TrialData`]), Path of Building (PoB) colour codes
//! ([`parse_color_codes`]), node tooltip text, node styling and frame timing ([`FrameStats`]).
//! During the trial every toolkit prototype used this same code, so only the toolkit differed.
//! egui won the trial; `egui-trial` is the prototype that remains.

use std::path::PathBuf;
use std::time::Instant;

use pob_tree::{NodeKind, TreeLayout, TreeNode};

/// Tree version the trial draws.
pub const TREE_VERSION: &str = "3_30";

/// Everything the trial shows.
pub struct TrialData {
    pub layout: TreeLayout,
    pub gems: Vec<GemRow>,
    /// Time taken to load the data, in milliseconds.
    pub load_ms: f64,
}

/// One row of the gem table.
#[derive(Debug, Clone)]
pub struct GemRow {
    pub name: String,
    /// Gem colour: `R`, `G`, `B` or `W`.
    pub color: char,
    pub support: bool,
    pub tags: String,
    pub req_str: u32,
    pub req_dex: u32,
    pub req_int: u32,
}

/// Columns of the gem table, in display order.
pub const GEM_COLUMNS: &[&str] = &["Name", "Colour", "Type", "Str", "Dex", "Int", "Tags"];

impl GemRow {
    /// Cell text for a column of [`GEM_COLUMNS`].
    pub fn cell(&self, col: usize) -> String {
        match col {
            0 => self.name.clone(),
            1 => self.color.to_string(),
            2 => if self.support { "Support" } else { "Active" }.to_string(),
            3 => self.req_str.to_string(),
            4 => self.req_dex.to_string(),
            5 => self.req_int.to_string(),
            _ => self.tags.clone(),
        }
    }

    /// Sorts rows by a column (numeric columns numerically).
    pub fn sort(rows: &mut [GemRow], col: usize, ascending: bool) {
        // Ties are broken by name, so the order is stable whatever the column.
        rows.sort_by(|a, b| {
            let ord = match col {
                3 => a.req_str.cmp(&b.req_str),
                4 => a.req_dex.cmp(&b.req_dex),
                5 => a.req_int.cmp(&b.req_int),
                _ => a.cell(col).cmp(&b.cell(col)),
            }
            .then_with(|| a.name.cmp(&b.name));
            if ascending { ord } else { ord.reverse() }
        });
    }

    /// Case-insensitive match on name and tags.
    pub fn matches(&self, filter: &str) -> bool {
        let f = filter.to_lowercase();
        f.is_empty()
            || self.name.to_lowercase().contains(&f)
            || self.tags.to_lowercase().contains(&f)
    }
}

/// Loads the tree layout and gem rows from `data/poe1`.
pub fn load() -> TrialData {
    let start = Instant::now();
    // `env!("CARGO_MANIFEST_DIR")` is this crate's directory, filled in at compile time.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");
    let tree = pob_data::raw::load_tree(&dir, TREE_VERSION).expect("loading tree");
    let layout = TreeLayout::from_raw(&tree);
    let skills = pob_data::raw::load_skills(&dir).expect("loading skills");
    let gems = pob_data::raw::load_gems(&dir).expect("loading gems");
    let mut rows: Vec<GemRow> = gems
        .values()
        .map(|g| {
            let skill = skills.get(&g.granted_effect_id);
            GemRow {
                name: g.name.clone(),
                color: match skill.and_then(|s| s.color) {
                    Some(1) => 'R',
                    Some(2) => 'G',
                    Some(3) => 'B',
                    _ => 'W',
                },
                support: skill.and_then(|s| s.support).unwrap_or(false),
                tags: g.tag_string.clone(),
                req_str: g.req_str,
                req_dex: g.req_dex,
                req_int: g.req_int,
            }
        })
        .collect();
    GemRow::sort(&mut rows, 0, true);
    TrialData { layout, gems: rows, load_ms: start.elapsed().as_secs_f64() * 1000.0 }
}

/// An RGB colour.
pub type Rgb = [u8; 3];

/// PoB's default text colour (`^7`).
pub const DEFAULT_TEXT: Rgb = [0xff, 0xff, 0xff];

/// Splits text with PoB colour escapes (`^0`-`^9`, `^xRRGGBB`) into coloured runs.
///
/// Each run is `(colour, text)`. Text before the first escape uses [`DEFAULT_TEXT`].
pub fn parse_color_codes(text: &str) -> Vec<(Rgb, String)> {
    const DIGITS: [Rgb; 10] = [
        [0x00, 0x00, 0x00], // ^0 black
        [0xff, 0x00, 0x00], // ^1 red
        [0x00, 0xff, 0x00], // ^2 green
        [0x00, 0x00, 0xff], // ^3 blue
        [0xff, 0xff, 0x00], // ^4 yellow
        [0xff, 0x00, 0xff], // ^5 purple
        [0x00, 0xff, 0xff], // ^6 aqua
        [0xff, 0xff, 0xff], // ^7 white
        [0xb3, 0xb3, 0xb3], // ^8 gray
        [0x66, 0x66, 0x66], // ^9 dark gray
    ];
    let mut runs = Vec::new();
    let mut color = DEFAULT_TEXT;
    let mut current = String::new();
    // Scan bytes to find `^` quickly, but copy whole `char`s so multi-byte UTF-8 text survives.
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'^' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            // `Some((colour, escape length))` if this `^` starts a valid escape.
            let new_color = if next.is_ascii_digit() {
                Some((DIGITS[(next - b'0') as usize], 2))
            } else if next == b'x' && i + 8 <= bytes.len() {
                let hex = &text[i + 2..i + 8];
                u32::from_str_radix(hex, 16)
                    .ok()
                    .map(|v| ([(v >> 16) as u8, (v >> 8) as u8, v as u8], 8))
            } else {
                None
            };
            if let Some((c, len)) = new_color {
                if !current.is_empty() {
                    runs.push((color, std::mem::take(&mut current)));
                }
                color = c;
                i += len;
                continue;
            }
        }
        let ch = text[i..].chars().next().expect("in bounds");
        current.push(ch);
        i += ch.len_utf8();
    }
    if !current.is_empty() {
        runs.push((color, current));
    }
    runs
}

/// Tooltip text for a node, with PoB colour codes (name, kind, stats, reminder text).
pub fn node_tooltip(node: &TreeNode) -> String {
    let kind = match node.kind {
        NodeKind::Normal => "Passive",
        NodeKind::Notable => "Notable",
        NodeKind::Keystone => "Keystone",
        NodeKind::Mastery => "Mastery",
        NodeKind::JewelSocket => "Jewel Socket",
        NodeKind::ClassStart => "Class Start",
        NodeKind::AscendancyStart => "Ascendancy Start",
    };
    let mut s = format!("^xFFD27F{}\n^8{kind}", node.name);
    if let Some(a) = &node.ascendancy {
        s.push_str(&format!(" ({a})"));
    }
    for stat in &node.stats {
        s.push_str(&format!("\n^x8888FF{stat}"));
    }
    for r in &node.reminder_text {
        s.push_str(&format!("\n^9{r}"));
    }
    s
}

/// Radius (tree units) and fill colour used to draw a node.
pub fn node_style(kind: NodeKind) -> (f32, Rgb) {
    match kind {
        NodeKind::Normal => (28.0, [0x9a, 0x8f, 0x7a]),
        NodeKind::Notable => (44.0, [0xd4, 0xb0, 0x5a]),
        NodeKind::Keystone => (62.0, [0xe8, 0x6a, 0x3a]),
        NodeKind::Mastery => (40.0, [0x5a, 0x8f, 0x6a]),
        NodeKind::JewelSocket => (40.0, [0x5a, 0x9f, 0xd8]),
        NodeKind::ClassStart => (90.0, [0x60, 0x60, 0x60]),
        NodeKind::AscendancyStart => (40.0, [0xb0, 0x7a, 0xd8]),
    }
}

/// `TRIAL_STRESS=N`: draw the tree N times per frame (benchmark only; default 1).
pub fn stress_factor() -> usize {
    std::env::var("TRIAL_STRESS").ok().and_then(|v| v.parse().ok()).unwrap_or(1).max(1)
}

/// Connection line colour.
pub const EDGE_COLOR: Rgb = [0x5a, 0x52, 0x46];

/// Index of the node under `(x, y)` (tree units), if any. Overlapping nodes: the closest wins.
pub fn node_at(layout: &TreeLayout, x: f64, y: f64) -> Option<usize> {
    layout
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| {
            let (r, _) = node_style(n.kind);
            (n.x - x).powi(2) + (n.y - y).powi(2) <= (r as f64).powi(2)
        })
        .min_by(|(_, a), (_, b)| {
            let da = (a.x - x).powi(2) + (a.y - y).powi(2);
            let db = (b.x - x).powi(2) + (b.y - y).powi(2);
            da.total_cmp(&db)
        })
        .map(|(i, _)| i)
}

/// Rolling frame-time average, shown by both prototypes.
#[derive(Default)]
pub struct FrameStats {
    samples: std::collections::VecDeque<f64>,
    last: Option<Instant>,
    first: Option<Instant>,
    frames: u64,
    worst: f64,
}

impl FrameStats {
    /// Records a frame; returns the average frames per second over the last 120 frames.
    pub fn tick(&mut self) -> f64 {
        let now = Instant::now();
        // `get_or_insert` sets `first` only on the first call.
        self.first.get_or_insert(now);
        self.frames += 1;
        // `replace` stores `now` and returns the previous value, if there was one.
        if let Some(last) = self.last.replace(now) {
            let dt = (now - last).as_secs_f64();
            self.worst = self.worst.max(dt);
            self.samples.push_back(dt);
            if self.samples.len() > 120 {
                self.samples.pop_front();
            }
        }
        let total: f64 = self.samples.iter().sum();
        if total > 0.0 { self.samples.len() as f64 / total } else { 0.0 }
    }

    /// Benchmark summary since the first frame: frames, average fps, slowest frame (ms).
    pub fn summary(&self) -> String {
        let elapsed = self.first.zip(self.last).map_or(0.0, |(a, b)| (b - a).as_secs_f64());
        let avg = if elapsed > 0.0 { (self.frames - 1) as f64 / elapsed } else { 0.0 };
        format!("{} frames, {avg:.1} fps average, slowest frame {:.1} ms", self.frames, self.worst * 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_codes() {
        let runs = parse_color_codes("^xFFD27FName\n^8Notable ^7end");
        assert_eq!(runs[0], ([0xff, 0xd2, 0x7f], "Name\n".to_string()));
        assert_eq!(runs[1], ([0xb3, 0xb3, 0xb3], "Notable ".to_string()));
        assert_eq!(runs[2], (DEFAULT_TEXT, "end".to_string()));
        assert_eq!(parse_color_codes("plain"), vec![(DEFAULT_TEXT, "plain".to_string())]);
    }
}
