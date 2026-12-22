//! Timeless jewel data: what each seed does to each passive.
//!
//! A timeless jewel "conquers" the passives in its radius. What a passive becomes depends on
//! the jewel's type and seed. The game's random numbers aren't reproduced; Path of Building
//! (PoB) ships tables with the result for every seed, and so do we:
//! - [`TimelessData`] (`timeless.json`): the passives and extra stats a table entry can name,
//!   where each passive sits in the tables, and the tables' file names, sizes and hashes.
//! - [`TimelessTables`]: the tables themselves, unpacked when first needed. The five small ones
//!   are in the data folder. The big ones (Glorious Vanity and the abyss jewels) are read from
//!   any folder given to [`TimelessTables::add_dir`], or handed over with
//!   [`TimelessTables::insert`] after a download.
//!
//! This is a port of PoB's `DataLegionLookUpTableHelper.lua`,
//! `DataAbyssJewelLookUpTableHelper.lua` and `DataJewelFileLoader.lua`. The rules that use the
//! entries are in `pob-tree`'s `timeless` module.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::DataError;

/// Glorious Vanity's jewel type number. Types 2 to 6 are Lethal Pride, Brutal Restraint,
/// Militant Faith, Elegant Hubris and Heroic Tragedy; 7 to 11 are the abyss jewels.
pub const GLORIOUS_VANITY: u8 = 1;
/// Elegant Hubris: its seeds go up in steps of 20.
pub const ELEGANT_HUBRIS: u8 = 5;
/// The first abyss jewel type (Tecrod).
pub const ABYSS_FIRST: u8 = 7;
/// Zorath's jewel, which conquers the path to the class start instead of an area.
pub const ZORATH: u8 = 11;

/// `timeless.json`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TimelessData {
    /// Stats a jewel can add to a passive (PoB's `legion.additions`), by global id.
    pub additions: Vec<LegionPassive>,
    /// Passives a jewel can put in place of one (PoB's `legion.nodes`). Their global ids follow
    /// the additions'.
    pub nodes: Vec<LegionPassive>,
    /// `(passive id, place in the tables, size of its Glorious Vanity block)`, by place.
    /// Notables come first.
    pub node_index: Vec<(u32, u32, u32)>,
    /// How many of them are notables; the small tables only cover those.
    pub size_notable: u32,
    /// Jewel type → `(local id, global id)`: the tables number entries per jewel type.
    pub local_to_global: BTreeMap<u8, Vec<(u32, u32)>>,
    /// Jewel type → the lowest and highest seed.
    pub seeds: BTreeMap<u8, (u32, u32)>,
    /// Jewel type → its table's name, e.g. `GloriousVanity`.
    pub names: BTreeMap<u8, String>,
    /// Jewel type → the table's files, to join in order.
    pub files: BTreeMap<u8, Vec<TableFile>>,
}

/// One file of a table, as PoB's repository has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableFile {
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
}

/// A passive or an extra stat from `LegionPassives.lua`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LegionPassive {
    pub id: String,
    /// The passive's name, or the extra stat's.
    #[serde(default)]
    pub name: Option<String>,
    /// `Normal`, `Notable`, `Keystone` or `Mastery`; extra stats have none.
    #[serde(default)]
    pub kind: Option<String>,
    /// The passive's picture; extra stats have none.
    #[serde(default)]
    pub icon: Option<String>,
    /// Its stat lines, with ranges like `(7-12)` where the seed rolls a value.
    pub sd: Vec<String>,
    /// The stats' keys in the game's order.
    pub sorted_stats: Vec<String>,
    /// With several stats: a line for each on its own, with a roll of 100. The timeless jewel
    /// search weighs the stats with them.
    #[serde(default)]
    pub stat_lines: Vec<String>,
    pub stats: BTreeMap<String, LegionStat>,
}

/// One rolled stat of a [`LegionPassive`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegionStat {
    /// `d` for a whole number, `g` for one with decimals.
    #[serde(default)]
    pub fmt: Option<String>,
    /// Which roll it takes, from 1.
    pub index: usize,
    pub min: f64,
    pub max: f64,
}

/// One part of what an abyss jewel does to a passive.
#[derive(Debug, Clone, PartialEq)]
pub struct AbyssComponent {
    /// 1 replaces the passive, 2 adds stats to it.
    pub kind: u8,
    /// Global id.
    pub id: u32,
    pub rolls: Vec<f64>,
}

/// An abyss jewel's changes, by passive id.
pub type AbyssNodes = BTreeMap<u32, Vec<AbyssComponent>>;

impl TimelessData {
    /// The passive with a global id (which counts on from the additions).
    pub fn node(&self, global: u32) -> Option<&LegionPassive> {
        self.nodes.get((global as usize).checked_sub(self.additions.len())?)
    }

    /// A table's id for a jewel type, turned into the id all types share. An id without an
    /// entry stays as it is, as in PoB.
    fn global_id(&self, ty: u8, local: u32) -> u32 {
        self.local_to_global
            .get(&ty)
            .and_then(|map| map.binary_search_by_key(&local, |(l, _)| *l).ok().map(|i| map[i].1))
            .unwrap_or(local)
    }

    /// One record of Glorious Vanity's table: ids and then their rolls.
    fn vanity_record(&self, record: &[u8], out: &mut Vec<u32>) {
        // The ids: the first number, or the first half when it adds several stats.
        let ids = match record.len() {
            2 | 3 => 1,
            6 | 8 => record.len() / 2,
            _ => 0,
        };
        out.clear();
        out.extend(record.iter().enumerate().map(|(i, b)| {
            let b = u32::from(*b);
            if i < ids { self.global_id(GLORIOUS_VANITY, b) } else { b }
        }));
    }

    fn index_of(&self, node: u32) -> Option<usize> {
        self.node_index.iter().find(|(id, ..)| *id == node).map(|(_, i, _)| *i as usize)
    }

    /// Joins and unpacks a table's files (zlib, whatever their name says).
    fn unpack(&self, ty: u8, zip: &[u8]) -> Result<Table, DataError> {
        let name = self.names.get(&ty).map_or("?", String::as_str);
        let bad = |what: &str| DataError::Format(format!("timeless jewel table {name}: {what}"));
        let mut bytes = Vec::new();
        flate2::read::ZlibDecoder::new(zip)
            .read_to_end(&mut bytes)
            .map_err(|e| bad(&e.to_string()))?;
        if ty >= ABYSS_FIRST {
            return AbyssTable::parse(ty, bytes).map(Table::Abyss).ok_or_else(|| bad("bad layout"));
        }
        Ok(Table::Legion(bytes))
    }
}

/// An unpacked table.
#[derive(Debug)]
enum Table {
    /// Types 1 to 6: PoB's plain byte tables.
    Legion(Vec<u8>),
    Abyss(AbyssTable),
}

/// The timeless jewel tables, unpacked when first needed and then shared.
///
/// Cloning is cheap (`Arc`): the copies share the same tables. A calculation that needs a table
/// that isn't there goes on without it and leaves a note ([`TimelessTables::take_wanted`]), so
/// the app can download it and calculate again.
#[derive(Clone, Default)]
pub struct TimelessTables(Arc<Inner>);

#[derive(Default)]
struct Inner {
    /// Folders to look for the tables' files in.
    dirs: Mutex<Vec<std::path::PathBuf>>,
    tables: Mutex<HashMap<u8, Arc<Table>>>,
    wanted: Mutex<BTreeSet<u8>>,
}

// Two stores always count as equal: they are a cache, not data. (`GameData` compares its
// fields.)
impl PartialEq for TimelessTables {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for TimelessTables {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TimelessTables")
    }
}

/// Locks a mutex. A panic elsewhere while it was held doesn't matter for a cache.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl TimelessTables {
    /// Adds a folder to look in. A relative path is taken from the current folder now: the
    /// tables are read later, when the program may have moved elsewhere.
    pub fn add_dir(&self, dir: impl Into<std::path::PathBuf>) {
        let dir = dir.into();
        lock(&self.0.dirs).push(std::path::absolute(&dir).unwrap_or(dir));
    }

    /// Adds the folders a data directory (`data/poe1`) comes with: its own small tables, and
    /// next to the repo's data, PoB's checkout with all of them (used in development).
    pub fn add_data_dir(&self, data_dir: &std::path::Path) {
        self.add_dir(data_dir.join("timeless"));
        self.add_dir(data_dir.join("../../upstream/PathOfBuilding/src/Data/TimelessJewelData"));
    }

    /// Unpacks a table from its joined files and keeps it.
    pub fn insert(&self, data: &TimelessData, ty: u8, zip: &[u8]) -> Result<(), DataError> {
        let table = Arc::new(data.unpack(ty, zip)?);
        lock(&self.0.tables).insert(ty, table);
        lock(&self.0.wanted).remove(&ty);
        Ok(())
    }

    /// The jewel types whose tables were needed but not found since the last call.
    pub fn take_wanted(&self) -> Vec<u8> {
        std::mem::take(&mut *lock(&self.0.wanted)).into_iter().collect()
    }

    /// Whether a type's table is here or can be read from a folder.
    pub fn has(&self, data: &TimelessData, ty: u8) -> bool {
        self.table(data, ty).is_some()
    }

    fn table(&self, data: &TimelessData, ty: u8) -> Option<Arc<Table>> {
        // Held while reading, so threads that need the same table wait for it.
        let mut tables = lock(&self.0.tables);
        if let Some(t) = tables.get(&ty) {
            return Some(Arc::clone(t));
        }
        let dirs = lock(&self.0.dirs).clone();
        let found = data.files.get(&ty).and_then(|files| {
            dirs.iter().find_map(|dir| {
                let zip = read_files(dir, files)?;
                data.unpack(ty, &zip).ok()
            })
        });
        let Some(table) = found.map(Arc::new) else {
            lock(&self.0.wanted).insert(ty);
            return None;
        };
        tables.insert(ty, Arc::clone(&table));
        Some(table)
    }

    /// PoB's `readLUT`: what a jewel of type 1 to 6 does to a passive, as numbers. For types 2
    /// to 6 that is one global id; for Glorious Vanity the ids and then their rolls. Empty when
    /// the tables don't list the passive.
    pub fn read(&self, data: &TimelessData, ty: u8, seed: f64, node: u32) -> Vec<u32> {
        let Some(&(min, max)) = data.seeds.get(&ty) else { return Vec::new() };
        let Some(index) = data.index_of(node) else { return Vec::new() };
        let Some(table) = self.table(data, ty) else { return Vec::new() };
        let Table::Legion(bytes) = &*table else { return Vec::new() };
        let seed = if ty == ELEGANT_HUBRIS { seed / 20.0 } else { seed };
        let seed_size = (max - min + 1) as usize;
        // Lua's `string.byte` drops the fraction of a seed that isn't a multiple of 20.
        let seed_offset = seed - f64::from(min);
        if seed_offset < 0.0 {
            return Vec::new();
        }
        let seed_offset = seed_offset as usize;
        if ty != GLORIOUS_VANITY {
            if index > data.size_notable as usize {
                return Vec::new();
            }
            let local = bytes.get(index * seed_size + seed_offset);
            return local.map(|b| data.global_id(ty, u32::from(*b))).into_iter().collect();
        }
        // Glorious Vanity: first the size of every record (by passive, then seed), then the
        // records in the same order.
        let sizes = |node: usize| &bytes[node * seed_size..(node + 1) * seed_size];
        if bytes.len() < data.node_index.len() * seed_size {
            return Vec::new();
        }
        let blocks: usize = data.node_index[..index].iter().map(|(.., size)| *size as usize).sum();
        let before: usize = sizes(index)[..seed_offset].iter().map(|b| usize::from(*b)).sum();
        let start = data.node_index.len() * seed_size + blocks + before;
        let len = usize::from(sizes(index)[seed_offset]);
        let Some(record) = bytes.get(start..start + len) else { return Vec::new() };
        let mut out = Vec::new();
        data.vanity_record(record, &mut out);
        out
    }

    /// [`TimelessTables::read`] for every seed of the jewel type, lowest first: calls `each` with
    /// the seed and the numbers. Reading them one by one would find each seed from the start.
    pub fn read_all(
        &self,
        data: &TimelessData,
        ty: u8,
        node: u32,
        mut each: impl FnMut(u32, &[u32]),
    ) {
        let Some(&(min, max)) = data.seeds.get(&ty) else { return };
        let Some(index) = data.index_of(node) else { return };
        let Some(table) = self.table(data, ty) else { return };
        let Table::Legion(bytes) = &*table else { return };
        let step = if ty == ELEGANT_HUBRIS { 20 } else { 1 };
        let seed_size = (max - min + 1) as usize;
        let seeds = (min..=max).map(|s| s * step);
        if ty != GLORIOUS_VANITY {
            if index > data.size_notable as usize {
                return;
            }
            let row = bytes.get(index * seed_size..).unwrap_or_default();
            for (seed, b) in seeds.zip(row) {
                each(seed, &[data.global_id(ty, u32::from(*b))]);
            }
            return;
        }
        let Some(sizes) = bytes.get(index * seed_size..(index + 1) * seed_size) else { return };
        let blocks: usize = data.node_index[..index].iter().map(|(.., size)| *size as usize).sum();
        let mut at = data.node_index.len() * seed_size + blocks;
        let mut out = Vec::new();
        for (seed, len) in seeds.zip(sizes) {
            let Some(record) = bytes.get(at..at + usize::from(*len)) else { return };
            at += record.len();
            data.vanity_record(record, &mut out);
            each(seed, &out);
        }
    }

    /// [`TimelessTables::read_abyss`] for every seed of the jewel type, lowest first. Zorath's
    /// jewel needs the path to the class start and the ascendancy, as it conquers passives in
    /// there too.
    pub fn read_abyss_all(
        &self,
        data: &TimelessData,
        ty: u8,
        socket: u32,
        zorath: Option<(&BTreeSet<u32>, &str)>,
        mut each: impl FnMut(u32, &AbyssNodes),
    ) {
        let Some(table) = self.table(data, ty) else { return };
        let Table::Abyss(t) = &*table else { return };
        let seeds = (t.seed_min..=t.seed_max).step_by(t.seed_step as usize);
        if ty != ZORATH {
            let Some(&block) = t.blocks.get(&socket) else { return };
            let mut r = Reader { bytes: &t.bytes, at: block };
            for seed in seeds {
                let Some(nodes) = r.socket(data, ty) else { return };
                each(seed, &nodes);
            }
            return;
        }
        let Some((path, ascendancy)) = zorath else { return };
        // Where each seed's record starts, for a passive's block.
        let starts = |node: u32| -> Vec<usize> {
            let Some(&block) = t.blocks.get(&node) else { return Vec::new() };
            let mut r = Reader { bytes: &t.bytes, at: block };
            let mut next = || {
                let at = r.at;
                r.skip_modification().map(|()| at)
            };
            seeds.clone().map_while(|_| next()).collect()
        };
        let mut blocks: BTreeMap<u32, Vec<usize>> = path.iter().map(|n| (*n, starts(*n))).collect();
        let at = |starts: &[usize], i: usize| {
            let mut r = Reader { bytes: &t.bytes, at: *starts.get(i)? };
            r.modification(data, ty)
        };
        let picks = t.ascendancies.iter().find(|(name, _)| name == ascendancy);
        let mut picks = picks.map(|(_, at)| Reader { bytes: &t.bytes, at: *at });
        for (i, seed) in seeds.clone().enumerate() {
            let mut nodes = AbyssNodes::new();
            for node in path {
                if let Some(m) = at(&blocks[node], i).filter(|m| !m.is_empty()) {
                    nodes.insert(*node, m);
                }
            }
            for node in picks.as_mut().and_then(Reader::ascendancy).into_iter().flatten() {
                let starts = blocks.entry(node).or_insert_with(|| starts(node));
                nodes.insert(node, at(starts, i).unwrap_or_default());
            }
            each(seed, &nodes);
        }
    }

    /// PoB's `readAbyssJewelLUT`: the passives an abyss jewel (types 7 to 11) in a socket
    /// changes. Zorath's needs the path from the socket to the class start; the others ignore
    /// it.
    pub fn read_abyss(
        &self,
        data: &TimelessData,
        ty: u8,
        seed: f64,
        socket: u32,
        path: Option<&BTreeSet<u32>>,
    ) -> AbyssNodes {
        let mut out = AbyssNodes::new();
        if ty == ZORATH && path.is_none() {
            return out;
        }
        let Some(table) = self.table(data, ty) else { return out };
        let Table::Abyss(t) = &*table else { return out };
        let Some(seed) = t.seed_index(seed) else { return out };
        let modification = |r: &mut Reader<'_>| r.modification(data, ty);
        match path {
            Some(path) if ty == ZORATH => {
                let at = |node: u32| -> Option<Vec<AbyssComponent>> {
                    let block = *t.blocks.get(&node)?;
                    let mut r = t.record(block, seed, |r| r.skip_modification())?;
                    modification(&mut r)
                };
                for &node in path {
                    if let Some(m) = at(node).filter(|m| !m.is_empty()) {
                        out.insert(node, m);
                    }
                }
                // The seed also picks passives in every ascendancy, reached or not.
                for &(_, block) in &t.ascendancies {
                    let record = t.record(block, seed, |r| r.skip_ascendancy());
                    let nodes = record.and_then(|mut r| r.ascendancy());
                    for node in nodes.into_iter().flatten() {
                        out.insert(node, at(node).unwrap_or_default());
                    }
                }
            }
            _ => {
                let record = t
                    .blocks
                    .get(&socket)
                    .and_then(|block| t.record(*block, seed, |r| r.skip_socket()));
                if let Some(nodes) = record.and_then(|mut r| r.socket(data, ty)) {
                    out = nodes;
                }
            }
        }
        out
    }
}

/// A table's files from one folder, joined, if they are all there with the right sizes.
fn read_files(dir: &std::path::Path, files: &[TableFile]) -> Option<Vec<u8>> {
    let mut zip = Vec::new();
    for f in files {
        let before = zip.len();
        std::fs::File::open(dir.join(&f.file)).ok()?.read_to_end(&mut zip).ok()?;
        if (zip.len() - before) as u64 != f.bytes {
            return None;
        }
    }
    (!zip.is_empty()).then_some(zip)
}

/// Reads numbers from a byte table; every method returns `None` past the end.
#[derive(Clone)]
struct Reader<'b> {
    bytes: &'b [u8],
    at: usize,
}

impl Reader<'_> {
    fn u8(&mut self) -> Option<u8> {
        let b = *self.bytes.get(self.at)?;
        self.at += 1;
        Some(b)
    }

    /// Two bytes, the low one first.
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from(self.u8()?) | u16::from(self.u8()?) << 8)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        self.at += n;
        (self.at <= self.bytes.len()).then_some(())
    }

    /// Skips what a jewel does to one passive: a list of parts with two-byte rolls.
    fn skip_modification(&mut self) -> Option<()> {
        for _ in 0..self.u8()? {
            self.skip(2)?;
            let rolls = self.u8()?;
            self.skip(usize::from(rolls) * 2)?;
        }
        Some(())
    }

    fn skip_socket(&mut self) -> Option<()> {
        for _ in 0..self.u8()? {
            self.skip(2)?;
            self.skip_modification()?;
        }
        Some(())
    }

    /// What a jewel does to one passive.
    fn modification(&mut self, data: &TimelessData, ty: u8) -> Option<Vec<AbyssComponent>> {
        let count = self.u8()?;
        (0..count)
            .map(|_| {
                let (kind, local, stats) = (self.u8()?, self.u8()?, self.u8()?);
                let rolls: Option<Vec<f64>> =
                    (0..stats).map(|_| self.u16().map(|v| f64::from(v as i16))).collect();
                let id = data.global_id(ty, u32::from(local));
                Some(AbyssComponent { kind, id, rolls: rolls? })
            })
            .collect()
    }

    /// What a jewel in one socket does.
    fn socket(&mut self, data: &TimelessData, ty: u8) -> Option<AbyssNodes> {
        let count = self.u8()?;
        (0..count).map(|_| Some((u32::from(self.u16()?), self.modification(data, ty)?))).collect()
    }

    /// The passives picked in one ascendancy.
    fn ascendancy(&mut self) -> Option<Vec<u32>> {
        let count = self.u8()?;
        (0..count).map(|_| self.u16().map(u32::from)).collect()
    }

    fn skip_ascendancy(&mut self) -> Option<()> {
        let count = self.u8()?;
        self.skip(usize::from(count) * 2)
    }
}

/// An abyss jewel's table: a block per socket (or per passive, for Zorath) with one record per
/// seed. Records differ in size, so finding one means skipping those before it.
#[derive(Debug)]
struct AbyssTable {
    bytes: Vec<u8>,
    seed_min: u32,
    seed_max: u32,
    seed_step: u32,
    /// Where each socket's or passive's block starts.
    blocks: HashMap<u32, usize>,
    /// Each ascendancy's name and where its block starts (Zorath only).
    ascendancies: Vec<(String, usize)>,
}

impl AbyssTable {
    fn parse(ty: u8, bytes: Vec<u8>) -> Option<AbyssTable> {
        let mut r = Reader { bytes: &bytes, at: 4 };
        let by_socket = match bytes.get(..4)? {
            b"ABYS" => true,
            b"ABYN" => false,
            _ => return None,
        };
        let (version, stored) = (r.u8()?, r.u8()?);
        let (seed_min, seed_max, seed_step) = (r.u16()?, r.u16()?, r.u16()?);
        if version != 1 || stored != ty || seed_step == 0 || seed_max < seed_min {
            return None;
        }
        let seeds = (seed_max - seed_min) / seed_step + 1;
        let count = if by_socket {
            let sockets = r.u8()?;
            r.skip(1)?;
            u16::from(sockets)
        } else {
            r.u16()?
        };
        let ids: Option<Vec<u16>> = (0..count).map(|_| r.u16()).collect();
        let mut blocks = HashMap::new();
        for id in ids? {
            blocks.insert(u32::from(id), r.at);
            for _ in 0..seeds {
                if by_socket { r.skip_socket()? } else { r.skip_modification()? }
            }
        }
        let mut ascendancies = Vec::new();
        if !by_socket {
            if bytes.get(r.at..r.at + 4)? != b"ASCS" {
                return None;
            }
            r.skip(4)?;
            for _ in 0..r.u16()? {
                let len = usize::from(r.u8()?);
                let name = String::from_utf8_lossy(bytes.get(r.at..r.at + len)?).into_owned();
                r.skip(len)?;
                ascendancies.push((name, r.at));
                for _ in 0..seeds {
                    r.skip_ascendancy()?;
                }
            }
        }
        Some(AbyssTable {
            seed_min: seed_min.into(),
            seed_max: seed_max.into(),
            seed_step: seed_step.into(),
            blocks,
            ascendancies,
            bytes,
        })
    }

    /// Which record a seed has, from 0; `None` for a seed the table doesn't have.
    fn seed_index(&self, seed: f64) -> Option<usize> {
        let offset = seed - f64::from(self.seed_min);
        let step = f64::from(self.seed_step);
        (offset >= 0.0 && seed <= f64::from(self.seed_max) && offset % step == 0.0)
            .then_some((offset / step) as usize)
    }

    /// A reader at a seed's record in a block.
    fn record(
        &self,
        block: usize,
        seed: usize,
        skip: fn(&mut Reader<'_>) -> Option<()>,
    ) -> Option<Reader<'_>> {
        let mut r = Reader { bytes: &self.bytes, at: block };
        for _ in 0..seed {
            skip(&mut r)?;
        }
        Some(r)
    }
}
