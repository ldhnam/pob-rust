//! Tests for the ModParser helpers in `pob_modparser::helpers` and the mod DSL.
//!
//! For ModCache lines (Path of Building's cache of parsed mod text) whose Lua function entry is
//! just a helper call, our helper's result must equal the mods PoB recorded.

use pob_modparser::conformance::load_fixture;
use pob_modparser::dsl::{Arg, ModBuild, create_mod, flag, list_value, md};
use pob_modparser::helpers::{
    JewelNode, Level, SimpleConv, TriggerOptions, deal_no_non_damage_type, explode_func,
    extra_support, first_to_upper, granted_extra_skill, timeless_jewel, trigger_extra_skill,
};
use pob_modparser::{mods, tag};
use pob_mods::{Mod, ModList, ModValue};
use pob_types::{ModFlags, ModType};

/// The mods PoB recorded for `line` in the ModCache fixture.
fn upstream(line: &str) -> Vec<Mod> {
    let fixture = load_fixture();
    let e = &fixture[line];
    assert!(e.extra.is_none(), "{line}: fully parsed upstream");
    e.mods.clone().unwrap()
}

#[test]
fn granted_extra_skill_matches_upstream() {
    let got = granted_extra_skill("lightning warp skill", Level::Str("1"), false).unwrap();
    assert_eq!(got, upstream("Grants Level 1 Lightning Warp Skill"));
    assert!(granted_extra_skill("no such skill", Level::Str("1"), false).is_none());
}

#[test]
fn extra_support_matches_upstream() {
    let got = extra_support("arrow nova support", Level::Str("1"), None, false).unwrap();
    assert_eq!(got, upstream("Socketed Gems are Supported by Level 1 Arrow Nova Support"));
    let got = extra_support("added chaos damage", Level::Str("20"), Some("boots"), true).unwrap();
    assert_eq!(
        got,
        upstream("Skills Socketed in your Boots are Supported by level 20 Added Chaos Damage")
    );
    let got =
        extra_support("added cold damage", Level::Str("20"), Some("passive tree"), true).unwrap();
    assert_eq!(
        got,
        upstream("Skills granted by your Passive Tree are Supported by level 20 Added Cold Damage")
    );
}

#[test]
fn trigger_extra_skill_matches_upstream() {
    let got = trigger_extra_skill("fire burst", Level::Str("1"), TriggerOptions::default());
    assert_eq!(got, upstream("Trigger Level 1 Fire Burst on Kill"));
}

#[test]
fn timeless_jewel_matches_upstream() {
    let got = timeless_jewel(8000.0, "Doryani").unwrap();
    assert_eq!(got, upstream("Bathed in the blood of 8000 sacrificed in the name of Doryani"));
    assert!(timeless_jewel(1.0, "Nobody").is_none());
}

#[test]
fn deal_no_non_damage_type_matches_upstream() {
    let got = deal_no_non_damage_type("fire", false).unwrap();
    assert_eq!(got, upstream("Deal no Non-Fire Damage"));
    assert!(deal_no_non_damage_type("frost", false).is_none());
    // For minions, each flag is wrapped in a MinionModifier.
    let minion = deal_no_non_damage_type("cold", true).unwrap();
    assert!(minion.iter().all(|m| m.name == "MinionModifier"));
}

#[test]
fn explode_func_matches_upstream() {
    let bleeding = tag!({ "type": "ActorCondition", "actor": "enemy", "var": "Bleeding" });
    let got = explode_func(100.0, "20", "physical", vec![bleeding]).unwrap();
    assert_eq!(
        got,
        upstream(
            "Bleeding Enemies you Kill Explode, dealing 20% of their Maximum Life as Physical Damage"
        )
    );
    assert!(explode_func(10.0, "half", "fire", vec![]).is_none());
    let tenth = explode_func(10.0, "tenth", "fire", vec![]).unwrap();
    assert!(matches!(&tenth[0].value, ModValue::List(_)));
}

#[test]
fn create_mod_reads_varargs_by_position() {
    let lowlife = tag!({ "type": "Condition", "var": "LowLife" });
    // mod(name, type, value, source, flags, keywordFlags, tag)
    let m = create_mod(
        "Life",
        ModType::Base,
        ModValue::Number(5.0),
        &[Arg::Str("Tree:1".into()), Arg::Num(1), Arg::Num(2), Arg::Tag(lowlife.clone())],
    );
    assert_eq!(m.source.to_string(), "Tree:1");
    assert_eq!(m.flags, ModFlags::from_bits_retain(1));
    assert_eq!(m.tags.len(), 1);
    // mod(name, type, value, nil, tag): the nil leaves a hole, so ipairs never sees the tag
    // (see docs/upstream-quirks.md, Q10).
    let m = create_mod(
        "Life",
        ModType::Base,
        ModValue::Number(5.0),
        &[Arg::Nil, Arg::Tag(lowlife.clone())],
    );
    assert!(m.tags.is_empty());
    // mod(name, type, value, tag): tags right away.
    let m = create_mod("Life", ModType::Base, ModValue::Number(5.0), &[Arg::Tag(lowlife)]);
    assert_eq!(m.tags.len(), 1);
}

#[test]
fn dsl_builds_upstream_shapes() {
    let list = mods![
        md("Life", "INC", 10.0).flags(1).tag(tag!({ "type": "Condition", "var": "LowLife" })),
        flag("Onslaught")
    ];
    assert_eq!(list.len(), 2);
    assert_eq!(list[1].value, ModValue::Bool(true));
    let minion = md(
        "MinionModifier",
        "LIST",
        list_value(
            serde_json::json!({ "mod": { "name": "Damage", "type": "INC", "value": 5, "flags": 0, "keywordFlags": 0, "1": { "type": "Condition", "var": "X" } } }),
        ),
    );
    match &minion.value {
        ModValue::List(l) => match &**l {
            pob_mods::ListValue::Mod(p) => {
                assert_eq!(p.inner.tags.len(), 1, "positional tags in nested mods")
            }
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
    assert_eq!(first_to_upper("fire"), "Fire");
    assert_eq!(first_to_upper("Fire"), "Fire");
    assert_eq!(first_to_upper(""), "");
}

#[test]
fn simple_conv_converts_and_removes() {
    let node_mods = vec![
        md("Str", "BASE", 10.0).source("Tree:1"),
        md("Dex", "BASE", 7.0).source("Tree:1"),
        md("Str", "INC", 5.0).source("Tree:1"),
    ];
    let conv = SimpleConv {
        src_list: vec!["Str".into()],
        dst: "Int".into(),
        ty: ModType::Base,
        remove: true,
        factor: Some(1.5),
        src_type: None,
    };
    let mut out = ModList::new();
    conv.apply(Some(&JewelNode { mods: &node_mods, is_tattoo: false }), &mut out);
    let got: Vec<(String, f64)> =
        out.iter().map(|m| (m.name.to_string(), m.value.as_number().unwrap())).collect();
    assert_eq!(got, [("Str".to_string(), -10.0), ("Int".to_string(), 15.0)]);
    // Attributes from tattoos aren't converted.
    let mut out = ModList::new();
    conv.apply(Some(&JewelNode { mods: &node_mods, is_tattoo: true }), &mut out);
    assert!(out.is_empty());
    conv.apply(None, &mut out);
    assert!(out.is_empty());
}
