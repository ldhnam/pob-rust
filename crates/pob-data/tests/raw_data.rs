//! Loads the committed exports in `data/poe1` and spot-checks them.
//!
//! Each test loads one raw dataset and compares entry counts and a few known entries with
//! Path of Building v2.69.0, the release the data was exported from.

use std::path::PathBuf;

use pob_data::raw;

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1")
}

#[test]
fn gems() {
    let gems = raw::load_gems(&data_dir()).unwrap();
    // Count from PoB v2.69.0's gem table. `pob-export` also checks it against PoB's loaded
    // data at export time.
    assert_eq!(gems.len(), 836);
    let fireball = &gems["Metadata/Items/Gems/SkillGemFireball"];
    assert_eq!(fireball.name, "Fireball");
    assert_eq!(fireball.granted_effect_id, "Fireball");
    assert_eq!(fireball.req_int, 100);
    assert!(fireball.tags.contains_key("spell"));
    assert!(gems.values().all(|g| g.tags.values().all(|&v| v)), "tags are a set (all true)");
}

/// Two skills are defined in both `minion` and `spectre`; like PoB, the later file (`spectre`)
/// wins (see docs/upstream-quirks.md, Q40).
#[test]
fn skills_defined_twice_keep_the_later_file() {
    let merged = raw::load_skills(&data_dir()).unwrap();
    let read = |file: &str| {
        let text = std::fs::read_to_string(data_dir().join(format!("skills/{file}.json"))).unwrap();
        raw::parse_skills(file, &text).unwrap()
    };
    let (minion, spectre) = (read("minion"), read("spectre"));
    for id in ["MeleeAtAnimationSpeedUnique", "MeleePartialChaos"] {
        assert!(minion.contains_key(id) && spectre.contains_key(id), "{id} in both files");
        assert_eq!(merged[id], spectre[id], "{id} comes from spectre");
    }
}

#[test]
fn skills() {
    let skills = raw::load_skills(&data_dir()).unwrap();
    assert_eq!(skills.len(), 1679, "upstream v2.69.0 data.skills count");

    let arc = &skills["Arc"];
    assert_eq!(arc.name, "Arc");
    assert!(arc.skill_types.iter().any(|t| t == "Spell"));
    assert_eq!(arc.levels.len(), 40);
    assert_eq!(arc.levels[0].level, 1);
    assert_eq!(arc.levels[0].values.len(), arc.levels[0].stat_interpolation.len());
    assert_eq!(arc.levels[0].cost.get("Mana"), Some(&10.0));
    let chain_mod = &arc.stat_map["arc_damage_+%_final_for_each_remaining_chain"].mods[0];
    assert!(
        matches!(chain_mod, raw::RawModOrGroup::Mod(m) if m.name == "Damage" && m.tags.len() == 1)
    );

    // Every skill type name must be a real PoB `SkillType`.
    for (id, s) in &skills {
        for t in s
            .skill_types
            .iter()
            .chain(&s.minion_skill_types)
            .chain(&s.require_skill_types)
            .chain(&s.exclude_skill_types)
            .chain(&s.add_skill_types)
        {
            assert!(pob_types::SkillType::from_name(t).is_some(), "{id}: unknown skill type {t}");
        }
    }
    // Lua functions are exported as marker strings pointing at PoB's Lua source.
    let with_funcs = skills.values().filter(|s| s.pre_damage_func.is_some()).count();
    assert_eq!(with_funcs, 123);
    assert!(
        skills
            .values()
            .filter_map(|s| s.pre_damage_func.as_deref())
            .all(|f| f.starts_with("<function Data/Skills/"))
    );
}

#[test]
fn skill_stat_map() {
    let map = raw::load_skill_stat_map(&data_dir()).unwrap();
    assert_eq!(map.len(), 714, "upstream v2.69.0 data.skillStatMap count");
    assert!(!map["base_skill_effect_duration"].mods.is_empty());
}

/// Pins PoB quirks Q1 and Q2 (see docs/upstream-quirks.md, Q1 and Q2).
///
/// If PoB fixes them, this test fails. Then update the quirks log and the calculation code.
#[test]
fn upstream_quirks_q1_q2() {
    let skills = raw::load_skills(&data_dir()).unwrap();
    // Closure that collects every mod of one skill (stat map and base mods), with groups
    // flattened into their mods.
    let all_mods = |id: &str| -> Vec<raw::RawMod> {
        let s = &skills[id];
        s.stat_map
            .values()
            .flat_map(|e| e.mods.iter())
            .chain(s.base_mods.iter())
            .flat_map(|m| match m {
                raw::RawModOrGroup::Mod(m) => vec![m.clone()],
                raw::RawModOrGroup::Group(g) => g.mods.clone(),
            })
            .collect()
    };
    let misplaced_flags =
        all_mods("SupportBloodsoakedBanner").iter().filter(|m| m.flags.bits().is_none()).count();
    assert_eq!(misplaced_flags, 1, "Q1: tag table passed as flags");
    let untyped = all_mods("SupportCorruptingCry").iter().filter(|m| m.mod_type.is_none()).count();
    assert_eq!(untyped, 2, "Q2: mods with shifted arguments (no type)");

    let stat_map = raw::load_skill_stat_map(&data_dir()).unwrap();
    let leech = &stat_map["cannot_be_stunned_while_leeching"].mods[0];
    assert!(matches!(leech, raw::RawModOrGroup::Mod(m) if m.flags.bits().is_none()), "Q1");
}

#[test]
fn bases() {
    let bases = raw::load_bases(&data_dir()).unwrap();
    assert_eq!(bases.len(), 1271, "upstream v2.69.0 data.itemBases count");
    let sword = &bases["Rusted Sword"];
    assert_eq!(sword.item_type, "One Handed Sword");
    let w = sword.weapon.as_ref().unwrap();
    assert_eq!((w.physical_min, w.physical_max), (Some(4.0), Some(9.0)));
    assert_eq!(sword.req.str, Some(8));
    assert!(bases["Plate Vest"].armour.as_ref().unwrap().armour_base_min.is_some());
    assert!(bases["Golden Bracers"].armour.is_some(), "an empty armour table is still present");
    assert!(bases["Gold Ring"].armour.is_none());
}

#[test]
fn uniques() {
    let uniques = raw::load_uniques(&data_dir()).unwrap();
    let total: usize = uniques.values().map(Vec::len).sum();
    assert_eq!(total, 1344, "upstream v2.69.0 data.uniques item count");
    assert!(uniques["generated"].iter().any(|u| u.contains("Forbidden Shako")));
    assert!(uniques["sword"].iter().any(|u| u.contains("Ahn's Might")));
}

#[test]
fn affixes() {
    let tables = raw::load_affixes(&data_dir()).unwrap();
    let counts: Vec<(&str, usize)> = tables.iter().map(|(k, v)| (k.as_str(), v.len())).collect();
    // Counts from PoB v2.69.0 (`pob-export` checks them against PoB's loaded tables).
    let expected = [
        ("beastcraft", 12),
        ("corrupted", 372),
        ("delve", 275),
        ("eldritch", 4086),
        ("explicit", 4222),
        ("flask", 246),
        ("foulborn", 365),
        ("graft", 485),
        ("item_exclusive", 9076),
        ("jewel", 425),
        ("jewel_abyss", 721),
        ("jewel_charm", 242),
        ("jewel_cluster", 557),
        ("mercenary", 28),
        ("necropolis", 51),
        ("scourge", 1251),
        ("synthesis", 1344),
        ("tincture", 66),
        ("veiled", 311),
        ("watchers_eye", 145),
    ];
    assert_eq!(counts, expected);
    let strength = &tables["explicit"]["Strength1"];
    assert_eq!(strength.lines, ["+(8-12) to Strength"]);
    assert_eq!(strength.affix_type.as_deref(), Some("Suffix"));
    assert_eq!(strength.weight_key.len(), strength.weight_val.len());
    assert_eq!(raw::load_master_mods(&data_dir()).unwrap().len(), 748);
}

#[test]
fn json_tables() {
    for file in raw::JSON_TABLES {
        let v = raw::load_table(&data_dir(), file).unwrap();
        assert!(v.is_object() || v.is_array(), "{file}");
    }
    let rares = raw::load_table(&data_dir(), "rares.json").unwrap();
    assert_eq!(rares.as_array().unwrap().len(), 205);
}

#[test]
fn monsters() {
    let (minions, spectres) = raw::load_monsters(&data_dir()).unwrap();
    assert_eq!(minions.len() + spectres.len(), 1907, "upstream v2.69.0 data.minions count");
    let zombie = &minions["RaisedZombie"];
    assert_eq!(zombie.name, "Raised Zombie");
    assert_eq!(zombie.limit.as_deref(), Some("ActiveZombieLimit"));
    assert!(zombie.skill_list.iter().any(|s| s == "ZombieSlam"));
}

#[test]
fn stat_descriptions() {
    let scopes = raw::load_stat_descriptions(&data_dir()).unwrap();
    assert_eq!(scopes.len(), 22);
    let total: usize = scopes.values().map(|s| s.descriptions.len()).sum();
    assert_eq!(total, 14860);
    let skill = &scopes["skill_stat_descriptions"];
    assert!(skill.parent.is_some());
    // Index entries are 1-based pointers into `descriptions` (incl. the stat literally named "0").
    for (stat, &i) in &skill.index {
        assert!(skill.descriptions[i - 1].stats.contains(stat), "{stat} -> {i}");
    }
    assert!(skill.index.contains_key("0"));
    // Every parent scope exists.
    for (name, s) in &scopes {
        if let Some(p) = &s.parent {
            assert!(scopes.contains_key(p), "{name}: missing parent {p}");
        }
    }
}

#[test]
fn trees() {
    // (version, nodes in file, nodes after PoB's load filters, groups after filters).
    // Counts from PoB v2.69.0; `pob-export` checks them against PoB's loaded tree.
    for (ver, file_nodes, nodes, groups) in
        [("3_28", 3345, 3300, 777), ("3_29", 3397, 3352, 798), ("3_30", 3469, 3424, 870)]
    {
        let tree = raw::load_tree(&data_dir(), ver).unwrap();
        assert_eq!(tree.nodes.len(), file_nodes, "{ver}");
        // The same filters PoB applies when it loads a tree (documented on `RawTree`).
        let legacy = ["Warden", "Warlock", "Primalist"];
        let removed: Vec<&raw::RawTreeNode> = tree
            .nodes
            .values()
            .filter(|n| n.ascendancy_name.as_deref().is_some_and(|a| legacy.contains(&a)))
            .collect();
        let removed_groups: std::collections::BTreeSet<u32> =
            removed.iter().filter_map(|n| n.group).collect();
        let kept = tree.nodes.len() - removed.len() - usize::from(tree.nodes.contains_key("root"));
        assert_eq!(kept, nodes, "{ver} nodes after filters");
        let kept_groups =
            tree.groups.keys().filter(|g| !removed_groups.contains(&g.parse().unwrap())).count();
        assert_eq!(kept_groups, groups, "{ver} groups after filters");
        assert_eq!(tree.classes.len(), 7);
        raw::load_tree_sprites(&data_dir(), ver).unwrap();
    }
}
