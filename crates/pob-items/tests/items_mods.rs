//! An item's mod lists and stats checked against Path of Building's `Item:BuildModList`.
//!
//! The fixture `tests/fixtures/items_mods.json.gz` holds every unique, rare template and spec
//! item text after PoB's `ParseRaw` and `BuildModList`: the base mod list, each slot's mod list,
//! weapon/armour/flask/tincture/jewel data, buff mods, requirements, granted skills and socket
//! changes. Regenerate it with `cargo run -p pob-export -- export --only items_mods`.

use std::io::Read;
use std::path::PathBuf;

use pob_items::modlist::DataMap;
use pob_items::{ItemData, ParsedItem, parse_item};
use pob_modparser::conformance::same_mods;
use pob_modparser::mods_from_json;
use pob_mods::Mod;
use serde_json::Value;

mod common;
use common::par_filter_map;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture() -> Value {
    let file = std::fs::File::open(root().join("tests/fixtures/items_mods.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Numbers at 14 significant digits; an empty Lua table equals an empty list or map.
fn norm(v: &Value) -> Value {
    match v {
        Value::Number(n) => Value::String(pob_modparser::lua_rt::fmt_num(n.as_f64().unwrap())),
        Value::Array(a) if a.is_empty() => Value::Array(Vec::new()),
        Value::Object(o) if o.is_empty() => Value::Array(Vec::new()),
        Value::Array(a) => Value::Array(a.iter().map(norm).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), norm(v))).collect()),
        other => other.clone(),
    }
}

/// Compares a mod list with PoB's. Mods holding a Lua function (radius jewel functions) don't
/// round-trip through JSON, so such lists are compared by name, type and source.
fn mods_diff(what: &str, ours: &[Mod], pob: &Value) -> Option<String> {
    match mods_from_json(pob.clone()) {
        Ok(theirs) => (!same_mods(&Some(ours.to_vec()), &Some(theirs.clone())))
            .then(|| format!("{what}: ours {ours:?}\n      pob  {theirs:?}")),
        Err(_) => {
            let sig = |name: &str, ty: &Value, src: &Value| format!("{name}/{ty}/{src}");
            let theirs: Vec<String> = pob
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| sig(m["name"].as_str().unwrap_or(""), &m["type"], &m["source"]))
                .collect();
            let mine: Vec<String> = ours
                .iter()
                .map(|m| {
                    let j = serde_json::to_value(m).unwrap();
                    sig(m.name.as_str(), &j["type"], &j["source"])
                })
                .collect();
            (mine != theirs).then(|| format!("{what}: ours {mine:?}\n      pob  {theirs:?}"))
        }
    }
}

fn map_value(m: &DataMap) -> Value {
    Value::Object(m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

fn field(out: &mut Vec<String>, what: &str, ours: Value, pob: &Value) {
    if norm(&ours) != norm(pob) {
        out.push(format!("{what}: ours {ours}, pob {pob}"));
    }
}

fn diff(item: &ParsedItem, pob: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mods = item.mods.as_ref().expect("built");
    if let Some(d) = mods_diff("baseModList", &mods.base_mods, &pob["baseModList"]) {
        out.push(d);
    }
    match (&pob["slotModList"], mods.per_slot) {
        (Value::Array(slots), true) => {
            if slots.len() != mods.slot_mods.len() {
                out.push(format!("slot count {} vs {}", mods.slot_mods.len(), slots.len()));
            }
            for (i, (ours, theirs)) in mods.slot_mods.iter().zip(slots).enumerate() {
                if let Some(d) = mods_diff(&format!("slotModList[{i}]"), ours, theirs) {
                    out.push(d);
                }
            }
        }
        (_, false) => {
            if let Some(d) = mods_diff("modList", &mods.slot_mods[0], &pob["modList"]) {
                out.push(d);
            }
        }
        _ => out.push("per-slot lists differ".into()),
    }
    if let Value::Array(w) = &pob["weaponData"] {
        let ours: Vec<Value> = mods.weapon_data.iter().map(map_value).collect();
        field(&mut out, "weaponData", Value::Array(ours), &Value::Array(w.clone()));
    }
    let opt = |m: &Option<DataMap>| m.as_ref().map_or(Value::Null, map_value);
    field(&mut out, "armourData", opt(&mods.armour_data), &pob["armourData"]);
    field(&mut out, "flaskData", opt(&mods.flask_data), &pob["flaskData"]);
    field(&mut out, "tinctureData", opt(&mods.tincture_data), &pob["tinctureData"]);
    if let Some(jd) = &mods.jewel_data {
        let mut v = map_value(&jd.values);
        let o = v.as_object_mut().unwrap();
        o.insert("funcCount".into(), Value::from(jd.funcs.len()));
        let strings = |l: &Option<Vec<String>>| {
            l.as_ref().map_or(Value::Null, |l| serde_json::to_value(l).unwrap())
        };
        o.insert("clusterJewelNotables".into(), strings(&jd.cluster_jewel_notables));
        o.insert("clusterJewelAddedMods".into(), strings(&jd.cluster_jewel_added_mods));
        o.insert(
            "impossibleEscapeKeystones".into(),
            Value::Object(
                jd.impossible_escape_keystones
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            ),
        );
        o.insert(
            "blightcoreNotables".into(),
            jd.blightcore_notables
                .as_ref()
                .map_or(Value::Null, |l| serde_json::to_value(l).unwrap()),
        );
        o.retain(|_, v| !v.is_null());
        field(&mut out, "jewelData", v, &pob["jewelData"]);
    } else if !pob["jewelData"].is_null() {
        out.push(format!("jewelData: ours none, pob {}", pob["jewelData"]));
    }
    if let Some(d) = mods_diff("buffModList", &mods.buff_mods, &pob["buffModList"]) {
        out.push(d);
    }
    let mut req = serde_json::json!({
        "str": item.requirements.str, "dex": item.requirements.dex, "int": item.requirements.int,
        "strMod": mods.str_mod, "dexMod": mods.dex_mod, "intMod": mods.int_mod,
    });
    if let Some(l) = item.requirements.level {
        req["level"] = Value::from(l);
    }
    field(&mut out, "requirements", req, &pob["requirements"]);
    let skills: Vec<Value> = mods
        .granted_skills
        .iter()
        .map(|s| {
            let mut o = serde_json::json!({ "source": s.source });
            if let Some(id) = &s.skill_id {
                o["skillId"] = id.clone().into();
            }
            if let Some(l) = s.level {
                o["level"] = l.into();
            }
            if s.no_supports {
                o["noSupports"] = true.into();
            }
            if s.triggered {
                o["triggered"] = true.into();
            }
            if let Some(c) = s.trigger_chance {
                o["triggerChance"] = c.into();
            }
            if let Some(r) = &s.item_requirement {
                o["itemRequirement"] = serde_json::to_value(r).unwrap();
            }
            o
        })
        .collect();
    field(&mut out, "grantedSkills", Value::Array(skills), &pob["grantedSkills"]);
    field(&mut out, "sockets", serde_json::to_value(&item.sockets).unwrap(), &pob["sockets"]);
    field(
        &mut out,
        "socketsAlwaysMatch",
        mods.sockets_always_match.into(),
        &pob["socketsAlwaysMatch"],
    );
    field(
        &mut out,
        "abyssalSocketCount",
        item.abyssal_socket_count.into(),
        &pob["abyssalSocketCount"],
    );
    field(
        &mut out,
        "selectableSocketCount",
        mods.selectable_socket_count.into(),
        &pob["selectableSocketCount"],
    );
    field(
        &mut out,
        "socketedJewelEffectModifier",
        mods.socketed_jewel_effect_modifier.into(),
        &pob["socketedJewelEffectModifier"],
    );
    let opt_num = |v: Option<f64>| v.map_or(Value::Null, Value::from);
    let opt_str = |v: &Option<String>| v.as_ref().map_or(Value::Null, |s| Value::from(s.clone()));
    field(&mut out, "quality", opt_num(item.quality), &pob["quality"]);
    field(&mut out, "craftedQuality", opt_num(mods.crafted_quality), &pob["craftedQuality"]);
    field(&mut out, "classRestriction", opt_str(&item.class_restriction), &pob["classRestriction"]);
    field(
        &mut out,
        "jewelRadiusIndex",
        opt_num(item.jewel_radius_index.map(|r| r as f64)),
        &pob["jewelRadiusIndex"],
    );
    field(
        &mut out,
        "clusterJewelSkill",
        opt_str(&item.cluster_jewel_skill),
        &pob["clusterJewelSkill"],
    );
    field(
        &mut out,
        "clusterJewelNodeCount",
        opt_num(item.cluster_jewel_node_count),
        &pob["clusterJewelNodeCount"],
    );
    field(
        &mut out,
        "corruptImplicitCount",
        opt_num(mods.corrupt_implicit_count),
        &pob["corruptImplicitCount"],
    );
    let has_tags = if mods.has_mod_tags { Value::Bool(true) } else { Value::Null };
    field(&mut out, "hasModTags", has_tags, &pob["hasModTags"]);
    out
}

#[test]
fn item_mod_lists_match_pob() {
    let fixture = fixture();
    let data = ItemData::from_game_data(
        &pob_data::GameData::load(&root().join("../../data/poe1")).unwrap(),
    );
    let items = fixture["items"].as_array().unwrap();
    let failures = par_filter_map(items, |pob| {
        let raw = pob["raw"].as_str().unwrap();
        let mut item = parse_item(
            raw,
            pob["rarityArg"].as_str(),
            pob["highQuality"].as_bool().unwrap_or(true),
            &data,
        );
        item.build_mod_list(&data);
        let d = diff(&item, pob);
        (!d.is_empty()).then(|| format!("{}:\n    {}", pob["name"], d.join("\n    ")))
    });
    for f in failures.iter().take(40) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {} items differ", failures.len(), items.len());
}
