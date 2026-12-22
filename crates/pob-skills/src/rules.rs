//! Gem and skill rules: which supports can apply to which skills, and how a gem in a socket
//! group is matched to game data. Ports of Path of Building's support check
//! (`calcLib.canGrantedEffectSupportActiveSkill`), its gem attribute requirement formula and
//! `SkillsTab:ProcessSocketGroup`.
//!
//! - [`SkillData`] holds the gems and skills, plus the Vaal "Alt" gems PoB makes while loading.
//! - [`can_support`] says whether a support gem applies to an active skill.
//! - [`process_gem`] finds the gem a socket group entry means (by gem id, skill id or name),
//!   fixes its level and works out its requirements.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use pob_data::GameData;
use pob_data::raw::{RawGem, RawSkill};
use pob_items::sanitise_text;
use pob_lua_pattern::{Capture, Replacement};
use pob_types::{SkillType, SkillTypes};

use crate::GemInstance;

/// PoB's `data.gemForBaseName`: gem ids by lower-case base name. A support's base name ends in
/// " Support" (except Barrage's), and a gem is also listed under its base type name.
fn gem_for_base_name(
    gems: &BTreeMap<String, RawGem>,
    skills: &BTreeMap<String, RawSkill>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (id, gem) in gems {
        let support = skills.get(&gem.granted_effect_id).is_some_and(|s| s.support == Some(true));
        let mut base = gem.name.clone();
        if support && gem.granted_effect_id != "SupportBarrage" {
            base.push_str(" Support");
        }
        if let Some(bt) = gem.base_type_name.as_deref().filter(|bt| *bt != base) {
            out.insert(bt.to_lowercase(), id.clone());
        }
        out.insert(base.to_lowercase(), id.clone());
    }
    out
}

/// Gems (by gem id) and skills (granted effects, by skill id).
#[derive(Debug, Clone, Default)]
pub struct SkillData {
    pub gems: BTreeMap<String, RawGem>,
    pub skills: BTreeMap<String, RawSkill>,
    /// Built on first use, because every calculation needs it. (A `OnceLock` is set once and
    /// then only read.)
    names: OnceLock<GemNameIndex>,
}

/// Gem ids by name (see [`SkillData::name_index`]).
#[derive(Debug, Clone, Default)]
pub struct GemNameIndex {
    /// PoB's `data.gemForBaseName`.
    pub by_base_name: BTreeMap<String, String>,
    /// A Vaal gem's base gem (PoB's `data.gemVaalGemIdForBaseGemId`).
    pub vaal_base: BTreeMap<String, String>,
}

impl SkillData {
    /// The gems by name. It is made from `gems` and `skills` once, so don't change those later.
    pub fn name_index(&self) -> &GemNameIndex {
        self.names.get_or_init(|| {
            let mut vaal_base = BTreeMap::new();
            for (id, gem) in self.gems.iter().filter(|(_, g)| g.vaal_gem == Some(true)) {
                let Some(second) = &gem.secondary_granted_effect_id else { continue };
                if let Some((other, _)) =
                    self.gems.iter().find(|(_, o)| &o.granted_effect_id == second)
                {
                    vaal_base.insert(id.clone(), other.clone());
                }
            }
            GemNameIndex { by_base_name: gem_for_base_name(&self.gems, &self.skills), vaal_base }
        })
    }

    /// The game's gems and skills as PoB has them after loading (its `Data.lua`):
    /// - gem and skill names cleaned with `sanitiseText` ("Maelström" becomes "Maelstrom"),
    /// - plus the Vaal versions of transfigured skills (gem ids `<vaal gem id>AltX`/`AltY`).
    pub fn from_game_data(data: &GameData) -> SkillData {
        let mut gems = data.gems.clone();
        let mut skills = data.skills.clone();
        for gem in gems.values_mut() {
            gem.name = sanitise_text(&gem.name);
        }
        for skill in skills.values_mut() {
            skill.name = sanitise_text(&skill.name);
        }
        for (id, gem) in &data.gems {
            if gem.vaal_gem != Some(true) {
                continue;
            }
            // `let ... else` runs the `else` block (which must leave the loop body) when the
            // pattern doesn't match.
            let Some(second) = &gem.secondary_granted_effect_id else { continue };
            for alt in ["AltX", "AltY"] {
                let alt_skill_id = format!("{second}{alt}");
                let Some(alt_skill) = data.skills.get(&alt_skill_id) else { continue };
                let base_name = alt_skill.base_type_name.as_deref().unwrap_or_default();
                // PoB doesn't clean this name.
                let new_gem = RawGem {
                    name: format!("Vaal {base_name}"),
                    base_type_name: None,
                    variant_id: format!("{}{alt}", gem.variant_id),
                    secondary_granted_effect_id: Some(alt_skill_id),
                    secondary_effect_name: None,
                    ..gems[id].clone()
                };
                gems.insert(format!("{id}{alt}"), new_gem);
            }
        }
        SkillData { gems, skills, names: OnceLock::new() }
    }

    /// The first gem (by gem id) that grants `skill_id`, if any.
    pub fn gem_for_skill(&self, skill_id: &str) -> Option<(&String, &RawGem)> {
        self.gems.iter().find(|(_, g)| g.granted_effect_id == skill_id)
    }
}

/// PoB's `calcLib.doesTypeExpressionMatch`: evaluates a skill type expression written in
/// postfix order, where `AND`, `OR` and `NOT` act on the values before them. True if any
/// value left on the stack is true.
pub fn type_expression_matches(
    check: &[String],
    types: &SkillTypes,
    minion_types: Option<&SkillTypes>,
) -> bool {
    let has = |name: &str| {
        SkillType::from_name(name)
            .is_some_and(|t| types.contains(t) || minion_types.is_some_and(|m| m.contains(t)))
    };
    let mut stack: Vec<bool> = Vec::new();
    for t in check {
        match t.as_str() {
            "OR" | "AND" => {
                let other = stack.pop().unwrap_or(false);
                if let Some(top) = stack.last_mut() {
                    *top = if t == "OR" { *top || other } else { *top && other };
                }
            }
            "NOT" => {
                if let Some(top) = stack.last_mut() {
                    *top = !*top;
                }
            }
            _ => stack.push(has(t)),
        }
    }
    stack.into_iter().any(|v| v)
}

/// What [`can_support`] needs to know about an active skill (PoB's `activeSkill` table).
#[derive(Debug, Clone, Default)]
pub struct ActiveSkillView<'a> {
    /// The active skill's granted effect.
    pub effect: Option<&'a RawSkill>,
    /// The skill comes from a gem (PoB's `activeEffect.gemData`), not an item or the tree.
    pub has_gem: bool,
    /// The skill's current types (including types its supports add) and its minions' types.
    pub skill_types: SkillTypes,
    pub minion_types: Option<SkillTypes>,
    /// The gem instance behind the skill came from an item (PoB's `srcInstance.fromItem`).
    pub source_from_item: bool,
    /// The equipped weapons' types, for skills granted by supports.
    pub weapon_types: Vec<String>,
    /// An equipped weapon counts as every one-handed melee weapon type (Varunastra).
    pub all_one_hand: bool,
    /// The skill's actor isn't the player (e.g. a minion): trigger supports don't apply.
    pub actor_is_not_player: bool,
}

/// PoB's `canGrantedEffectSupportActiveSkill`: whether `support` can support the active skill.
///
/// `support_from_item` is set for a support an item adds (PoB tags a copy of the granted effect
/// with `fromItem`). `applies_to_granted_skills` marks the exceptions (e.g. Pearl of Tsoatha)
/// where such a support also applies to skills from items.
pub fn can_support(
    support: &RawSkill,
    support_from_item: bool,
    active: &ActiveSkillView<'_>,
    applies_to_granted_skills: bool,
) -> bool {
    let yes = |o: Option<bool>| o == Some(true);
    let effect = active.effect;
    if effect.is_some_and(|e| yes(e.cannot_be_supported)) {
        return false;
    }
    if yes(support.support_gems_only) && !active.has_gem {
        return false;
    }
    // Supports from items (Forbidden Shako, Hungry Loop) don't apply to skills from items.
    let active_from_item = effect.is_some_and(|e| yes(e.from_item)) || active.source_from_item;
    if !applies_to_granted_skills
        && (yes(support.from_item) || support_from_item)
        && yes(support.support)
        && active_from_item
    {
        return false;
    }
    let minion_types =
        if yes(support.ignore_minion_types) { None } else { active.minion_types.as_ref() };
    if !support.exclude_skill_types.is_empty()
        && type_expression_matches(&support.exclude_skill_types, &active.skill_types, None)
    {
        return false;
    }
    if yes(support.is_trigger) && active.actor_is_not_player {
        return false;
    }
    if !support.weapon_types.is_empty() {
        // The weapon types the active skill works with.
        let mut have: BTreeSet<&str> = BTreeSet::new();
        match effect.filter(|e| !e.weapon_types.is_empty()) {
            Some(e) => have.extend(e.weapon_types.keys().map(String::as_str)),
            // Skills granted by supports have no weapon types: use the equipped weapons'.
            None if active.skill_types.contains(SkillType::SkillGrantedBySupport) => {
                have.extend(active.weapon_types.iter().map(String::as_str));
            }
            None => {}
        }
        // A support that needs a weapon type doesn't apply to skills without one.
        if have.is_empty() {
            return false;
        }
        if active.all_one_hand {
            have.extend([
                "Claw",
                "Dagger",
                "One Handed Axe",
                "One Handed Mace",
                "One Handed Sword",
            ]);
        }
        if !support.weapon_types.keys().any(|t| have.contains(t.as_str())) {
            return false;
        }
    }
    support.require_skill_types.is_empty()
        || type_expression_matches(&support.require_skill_types, &active.skill_types, minion_types)
}

/// A skill's own types as a set.
pub fn skill_types(skill: &RawSkill) -> SkillTypes {
    SkillTypes::from_names(&skill.skill_types)
}

/// A skill's minion types, if it has any (PoB leaves `minionSkillTypes` out otherwise).
pub fn minion_types(skill: &RawSkill) -> Option<SkillTypes> {
    let types = &skill.minion_skill_types;
    (!types.is_empty()).then(|| SkillTypes::from_names(types))
}

/// PoB's `calcLib.getGemStatRequirement`: the attribute a gem needs, from its level
/// requirement and its share (`multi`, in percent) of that attribute.
pub fn gem_stat_requirement(level: u32, is_support: bool, multi: u32) -> u32 {
    if multi == 0 {
        return 0;
    }
    let stat_type = if is_support { 0.5 } else { 0.7 };
    let raw =
        (20.0 + (f64::from(level) - 3.0) * 3.0) * (f64::from(multi) / 100.0).powf(0.9) * stat_type;
    // PoB's `round` is `floor(x + 0.5)`.
    let req = (raw + 0.5).floor();
    if req < 14.0 { 0 } else { req as u32 }
}

/// A gem after PoB's socket group processing.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProcessedGem {
    pub name_spec: String,
    pub gem_id: Option<String>,
    pub skill_id: Option<String>,
    pub level: u32,
    /// Set when the level was reset to the gem's natural maximum (see [`process_gem`]).
    pub natural_max_level: Option<u32>,
    pub req_level: Option<u32>,
    pub req_str: Option<u32>,
    pub req_dex: Option<u32>,
    pub req_int: Option<u32>,
    /// Why the gem couldn't be found (unknown or ambiguous name).
    pub err_msg: Option<String>,
    /// PoB's colour code for the gem's name: `^xE05030` for strength gems, and so on.
    pub color: String,
    /// Found as a gem (PoB's `gemData`), or only as a skill (`grantedEffect`; skills from
    /// items).
    pub has_gem: bool,
    pub has_effect: bool,
}

const COLOR_STR: &str = "^xE05030";
const COLOR_DEX: &str = "^x70FF70";
const COLOR_INT: &str = "^x7070FF";
const COLOR_NORMAL: &str = "^xC8C8C8";
const COLOR_UNKNOWN: &str = "^8";

/// Lua's `s:gsub(pat, f)` where `f` gets the whole match.
fn gsub_fn(s: &str, pat: &str, mut f: impl FnMut(&str) -> String) -> String {
    let mut repl = |c: &[Capture<'_>]| Some(f(&c[0].to_str()).into_bytes());
    match pob_lua_pattern::gsub(s.as_bytes(), pat.as_bytes(), Replacement::Fn(&mut repl), None) {
        Ok((out, _)) => String::from_utf8_lossy(&out).into_owned(),
        Err(_) => s.to_string(),
    }
}

/// Lua's `s:gsub(pat, repl)` with a replacement string (`%0` is the whole match).
fn gsub_str(s: &str, pat: &str, repl: &str) -> String {
    let r = Replacement::Str(repl.as_bytes());
    match pob_lua_pattern::gsub(s.as_bytes(), pat.as_bytes(), r, None) {
        Ok((out, _)) => String::from_utf8_lossy(&out).into_owned(),
        Err(_) => s.to_string(),
    }
}

/// Step budget for matching one gem name in [`find_skill_gem`]. Real names and abbreviations
/// need a few hundred steps; a crafted name full of letters turns the "letters in order"
/// patterns into heavy backtracking, which this cuts short (that gem then counts as no match).
const NAME_SEARCH_LIMITS: pob_lua_pattern::MatchLimits =
    pob_lua_pattern::MatchLimits { max_steps: 20_000 };

/// PoB's `SkillsTab:FindSkillGem`: finds a gem by name, trying looser and looser patterns
/// (exact ignoring case, then abbreviations such as "CtF" for "Cold to Fire"). Fails on an
/// unknown name, or when a pattern matches two gems.
///
/// Like PoB, the name goes into Lua patterns as is, so pattern characters in it count as
/// pattern syntax; a pattern that doesn't compile matches nothing. Each match has a step
/// budget (see `NAME_SEARCH_LIMITS`), so untrusted names can't hang the search.
pub fn find_skill_gem<'d>(
    name: &str,
    data: &'d SkillData,
) -> Result<(&'d String, &'d RawGem), String> {
    let any_case = |a: &str| format!("[{}{}]", a.to_uppercase(), a.to_lowercase());
    let no_spaces = name.replace(' ', "");
    let patterns = [
        // Exact match, ignoring case.
        format!("^ {}$", gsub_fn(name, "%a", any_case)),
        // Initials: "CtF" -> "Cold to Fire".
        format!("^{}$", gsub_str(name, "%a", " %0%%l+")),
        // Shortened words: "CldFr" -> "Cold to Fire".
        format!("^ {}%l+$", gsub_str(&no_spaces, "%l", "%%l*%0")),
        // Letters in order: "CtoF" -> "Cold to Fire".
        format!("^{}", gsub_str(&no_spaces, "%a", ".*%0")),
        // Letters in order, ignoring case.
        format!("^{}", gsub_fn(&no_spaces, "%a", |a| format!(".*{}", any_case(a)))),
    ];
    for pattern in &patterns {
        let mut found: Option<(&String, &RawGem)> = None;
        for (id, gem) in &data.gems {
            let subject = format!(" {}", gem.name);
            let hit = pob_lua_pattern::find_with(
                subject.as_bytes(),
                pattern.as_bytes(),
                1,
                false,
                NAME_SEARCH_LIMITS,
            );
            if matches!(hit, Ok(Some(_))) {
                if let Some((_, first)) = found {
                    return Err(format!(
                        "Ambiguous gem name '{name}': matches '{}', '{}'",
                        first.name, gem.name
                    ));
                }
                found = Some((id, gem));
            }
        }
        if let Some(f) = found {
            return Ok(f);
        }
    }
    Err(format!("Unrecognised gem name '{name}'"))
}

/// Lua's length operator `#levels` on a skill's level table. PoB writes the levels with
/// explicit keys (`[1] = ...`), so the table is a hash table and LuaJIT finds a "border" by
/// doubling then bisecting. With gaps the answer isn't simply the count: levels `{1, 2, 4}`
/// give 4, levels `{20}` give 0.
fn lua_len(skill: &RawSkill) -> u32 {
    let has = |l: u32| skill.levels.iter().any(|x| x.level == l);
    let (mut i, mut j) = (0u32, 1u32);
    while has(j) {
        i = j;
        j = j.saturating_mul(2);
    }
    while j - i > 1 {
        let m = i + (j - i) / 2;
        if has(m) { i = m } else { j = m }
    }
    i
}

/// LuaJIT's number hash (`hashnum`, from `lj_tab.c`): the main node of a number key in a
/// hash part of `size` nodes. LuaJIT uses one mixing routine on x86 and another elsewhere, so
/// PoB's table order differs by machine; this follows the machine we're built for, like PoB.
fn luajit_num_slot(key: f64, size: usize) -> usize {
    let bits = key.to_bits();
    let (mut lo, mut hi) = (bits as u32, ((bits >> 32) as u32) << 1);
    const ROT1: u32 = 14;
    const ROT2: u32 = 5;
    const ROT3: u32 = 13;
    if cfg!(any(target_arch = "x86", target_arch = "x86_64")) {
        lo ^= hi;
        hi = hi.rotate_left(ROT1);
        lo = lo.wrapping_sub(hi);
        hi = hi.rotate_left(ROT2);
        hi ^= lo;
        hi = hi.wrapping_sub(lo.rotate_left(ROT3));
    } else {
        lo ^= hi;
        lo = lo.wrapping_sub(hi.rotate_left(ROT1));
        hi = lo ^ hi.rotate_left(ROT1 + ROT2);
        hi = hi.wrapping_sub(lo.rotate_left(ROT3));
    }
    hi as usize & (size - 1)
}

/// The first key Lua's `next` returns for a table built by a constructor like
/// `{ [18] = ..., [20] = ... }`: every key goes into the hash part (sized to hold them), in the
/// order written, using LuaJIT's collision handling (`lj_tab_newkey`); `next` then walks the
/// nodes in order.
pub fn lua_next_key(keys: &[u32]) -> Option<u32> {
    if keys.is_empty() {
        return None;
    }
    // LuaJIT's `hsize2hbits`: enough nodes for the keys, as a power of two (at least 2).
    let n = keys.len() as u32;
    let bits = if n == 1 { 1 } else { 1 + (31 - (n - 1).leading_zeros()) };
    let size = 1usize << bits;
    // Each node: its key and the index of the next node in its collision chain.
    let mut nodes: Vec<Option<(u32, Option<usize>)>> = vec![None; size];
    let mut free_top = size;
    let slot = |k: u32| luajit_num_slot(f64::from(k), size);
    for &k in keys {
        let main = slot(k);
        if nodes[main].is_none() {
            nodes[main] = Some((k, None));
            continue;
        }
        // The next free node, searching down from the top.
        let mut free = free_top;
        loop {
            free = free.checked_sub(1)?;
            if nodes[free].is_none() {
                break;
            }
        }
        free_top = free;
        let (other_key, other_next) = nodes[main].expect("occupied");
        let other_main = slot(other_key);
        if other_main != main {
            // The node there isn't in its own main position: move it to the free node (fixing
            // the chain that leads to it) and take its place.
            let mut prev = other_main;
            while nodes[prev].and_then(|(_, next)| next) != Some(main) {
                prev = nodes[prev]?.1?;
            }
            if let Some((pk, _)) = nodes[prev] {
                nodes[prev] = Some((pk, Some(free)));
            }
            nodes[free] = Some((other_key, other_next));
            nodes[main] = Some((k, None));
        } else {
            // Chain the new key from the main node.
            nodes[free] = Some((k, other_next));
            nodes[main] = Some((other_key, Some(free)));
        }
    }
    nodes.iter().flatten().map(|(k, _)| *k).next()
}

/// PoB's `calcLib.validateGemLevel`: moves `level` to one the skill has data for.
pub fn validate_level(level: u32, skill: &RawSkill, natural_max: Option<u32>) -> u32 {
    let has = |l: u32| skill.levels.iter().any(|x| x.level == l);
    let mut level = level;
    if !has(level) {
        // Try the skill's level range.
        level = level.max(1);
        let len = lua_len(skill);
        if len > 0 {
            level = level.min(len);
        }
    }
    if !has(level)
        && let Some(n) = natural_max
    {
        level = n;
    }
    if !has(level) {
        // Any level will do: PoB takes `next(levels)`, the first key in LuaJIT's table layout
        // (see docs/upstream-quirks.md, Q29).
        let keys: Vec<u32> = skill.levels.iter().map(|l| l.level).collect();
        level = lua_next_key(&keys).unwrap_or(level);
    }
    level
}

/// Matches one gem to game data like PoB's `ProcessSocketGroup`.
///
/// The gem is found by gem id (gems from the skills tab), by skill id (skills granted by
/// items), or by name (builds saved before PoB 1.4.20). For skill ids PoB looks for a gem that
/// grants the skill, but its lookup is keyed by skill table, not id, so it never finds one: the
/// gem gets the bare skill (see docs/upstream-quirks.md, Q22).
///
/// `prev_default_level` is the natural maximum level of the gem this entry held before (or 20
/// for a gem just added). When the found gem's natural maximum differs, the level is reset to
/// it, like PoB does when you pick another gem.
pub fn process_gem(
    gem: &GemInstance,
    prev_default_level: Option<u32>,
    data: &SkillData,
) -> ProcessedGem {
    let mut out = ProcessedGem {
        name_spec: gem.name_spec.clone(),
        level: gem.level,
        color: COLOR_UNKNOWN.into(),
        ..ProcessedGem::default()
    };
    let non_empty = |s: &str| (!s.is_empty()).then(|| s.to_string());
    let mut gem_data: Option<&RawGem> = None;
    let mut effect: Option<&RawSkill> = None;
    if !gem.gem_id.is_empty() {
        out.gem_id = Some(gem.gem_id.clone());
        out.skill_id = non_empty(&gem.skill_id);
        gem_data = data.gems.get(&gem.gem_id);
        if let Some(g) = gem_data {
            out.name_spec = g.name.clone();
            out.skill_id = Some(g.granted_effect_id.clone());
        }
    } else if !gem.skill_id.is_empty() {
        out.skill_id = Some(gem.skill_id.clone());
        effect = data.skills.get(&gem.skill_id);
    } else if gem.name_spec.bytes().any(|b| !is_lua_space(b)) {
        match find_skill_gem(&gem.name_spec, data) {
            Ok((id, g)) => {
                gem_data = Some(g);
                out.gem_id = Some(id.clone());
                out.skill_id = Some(g.granted_effect_id.clone());
                out.name_spec = g.name.clone();
            }
            Err(e) => out.err_msg = Some(e),
        }
    }
    out.has_gem = gem_data.is_some();
    out.has_effect = effect.is_some();
    let skill = effect.or_else(|| gem_data.and_then(|g| data.skills.get(&g.granted_effect_id)));
    let Some(skill) = skill else { return out };
    out.color = match skill.color {
        Some(1) => COLOR_STR,
        Some(2) => COLOR_DEX,
        Some(3) => COLOR_INT,
        _ => COLOR_NORMAL,
    }
    .to_string();
    if let (Some(prev), Some(g)) = (prev_default_level, gem_data)
        && g.natural_max_level != prev
    {
        out.level = g.natural_max_level;
        out.natural_max_level = Some(out.level);
    }
    out.level = validate_level(out.level, skill, gem_data.map(|g| g.natural_max_level));
    if let Some(g) = gem_data {
        let level = skill.levels.iter().find(|l| l.level == out.level);
        let req = level.and_then(|l| l.level_requirement).unwrap_or(0);
        let is_support = skill.support == Some(true);
        out.req_level = Some(req);
        out.req_str = Some(gem_stat_requirement(req, is_support, g.req_str));
        out.req_dex = Some(gem_stat_requirement(req, is_support, g.req_dex));
        out.req_int = Some(gem_stat_requirement(req, is_support, g.req_int));
    }
    out
}

/// Lua's `%s`: the C locale's white space.
fn is_lua_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Results PoB gave on an ARM Mac (LuaJIT's non-x86 hash).
    #[test]
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    fn lua_next_key_follows_luajit() {
        assert_eq!(lua_next_key(&[18, 20]), Some(20));
        assert_eq!(lua_next_key(&[20, 30, 35]), Some(35));
        assert_eq!(lua_next_key(&[16, 20]), Some(20));
        assert_eq!(lua_next_key(&[]), None);
    }

    #[test]
    fn stat_requirement() {
        // A level 20 skill gem (requirement 70) that is all strength.
        assert_eq!(gem_stat_requirement(70, false, 100), 155);
        assert_eq!(gem_stat_requirement(70, true, 100), 111);
        assert_eq!(gem_stat_requirement(1, false, 100), 0);
        assert_eq!(gem_stat_requirement(70, false, 0), 0);
    }

    #[test]
    fn type_expressions() {
        let expr = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let types = SkillTypes::from_iter([SkillType::Spell, SkillType::Projectile]);
        assert!(type_expression_matches(&expr(&["Spell"]), &types, None));
        assert!(!type_expression_matches(&expr(&["Spell", "Attack", "AND"]), &types, None));
        assert!(type_expression_matches(&expr(&["Attack", "Spell", "OR"]), &types, None));
        assert!(!type_expression_matches(&expr(&["Spell", "NOT"]), &types, None));
        let minion = SkillTypes::from_iter([SkillType::Attack]);
        assert!(type_expression_matches(&expr(&["Attack"]), &types, Some(&minion)));
    }
}
