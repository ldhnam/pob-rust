//! Whole-build loading checked against Path of Building.
//!
//! The fixture `tests/fixtures/build_load.json.gz` holds PoB's state after loading each
//! committed build file (the hand corpus, PoB-saved files and `tests/fixtures/load/`), taken just
//! before its first calculation. Regenerate it with
//! `cargo run -p pob-export -- export --only build_load`.
//!
//! Two things are compared loosely until the config options are ported:
//! - Config inputs and placeholders: PoB's config tab adds every option's default, so only
//!   the values the file sets are compared.
//! - Placeholders of the active config set: PoB recomputes them.
//! - Jewel sockets: PoB marks every empty socket of the active spec with item 0; those are
//!   dropped before comparing.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{Build, ConfigValue, LoadContext, load_build};
use serde_json::{Map, Value, json};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn opt<T: Into<Value>>(v: Option<T>) -> Value {
    v.map_or(Value::Null, Into::into)
}

fn config_value(v: &ConfigValue) -> Value {
    match v {
        ConfigValue::Number(n) => json!(n),
        ConfigValue::String(s) => json!(s),
        ConfigValue::Bool(b) => json!(b),
    }
}

/// Our loaded build in the fixture's shape.
fn ours(b: &Build) -> Value {
    let t = &b.timeless;
    let build = json!({
        "level": b.level, "levelAutoMode": b.level_auto_mode, "targetVersion": b.target_version,
        "viewMode": b.view_mode, "bandit": b.bandit,
        "pantheonMajorGod": b.pantheon_major_god, "pantheonMinorGod": b.pantheon_minor_god,
        "mainSocketGroup": b.main_socket_group, "spectres": b.spectres,
        "timeless": {
            "jewelTypeId": opt(t.jewel_type_id), "conquerorTypeId": opt(t.conqueror_type_id),
            "devotionVariant1": t.devotion_variant1, "devotionVariant2": t.devotion_variant2,
            "jewelSocketId": opt(t.jewel_socket_id),
            "fallbackWeightModeIdx": opt(t.fallback_weight_mode_idx),
            "socketFilter": opt(t.socket_filter), "socketAllocate": opt(t.socket_allocate),
            "socketFilterDistance": opt(t.socket_filter_distance),
            "searchList": opt(t.search_list.clone()),
            "searchListFallback": opt(t.search_list_fallback.clone()),
        },
    });
    let specs: Vec<Value> = b
        .tree
        .specs
        .iter()
        .map(|s| {
            let map = |m: Vec<(String, Value)>| Value::Object(m.into_iter().collect());
            json!({
                "title": opt(s.title.clone()), "treeVersion": s.tree_version,
                "classId": s.spec.class_id, "ascendClassId": s.spec.ascend_id,
                "secondaryAscendClassId":
                    (!s.secondary_ascend_unset).then_some(s.spec.secondary_ascend_id),
                "clusterHashFormatVersion": s.cluster_hash_format_version,
                "nodes": s.spec.alloc.iter().collect::<Vec<_>>(),
                "masteryEffects": map(s.spec.mastery_effects.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()),
                "jewels": map(s.jewels.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()),
                "overrides": map(s.overrides.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()),
            })
        })
        .collect();
    let items: Vec<Value> = b
        .items
        .order
        .iter()
        .map(|id| {
            let it = &b.items.items[id];
            json!({
                "id": id, "variant": opt(it.variant), "variantAlt": opt(it.variant_alt),
                "variantAlt2": opt(it.variant_alt2), "variantAlt3": opt(it.variant_alt3),
                "variantAlt4": opt(it.variant_alt4), "variantAlt5": opt(it.variant_alt5),
                "raw": it.build_raw(),
            })
        })
        .collect();
    let sets: Vec<Value> = b
        .items
        .item_sets
        .iter()
        .map(|s| {
            let slots: Map<String, Value> = s
                .slots
                .iter()
                .filter(|(_, v)| v.item_id != 0 || v.active || !v.pb_url.is_empty())
                .map(|(k, v)| {
                    (
                        k.clone(),
                        json!({ "selItemId": v.item_id, "active": v.active.then_some(true),
                            "pbURL": (!v.pb_url.is_empty()).then(|| v.pb_url.clone()) }),
                    )
                })
                .collect();
            let urls: Map<String, Value> =
                s.socket_urls.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
            json!({ "id": s.id, "title": opt(s.title.clone()),
                "useSecondWeaponSet": s.use_second_weapon_set, "slots": slots, "socketURLs": urls })
        })
        .collect();
    let skill_sets: Vec<Value> = b
        .skills
        .sets
        .iter()
        .map(|s| {
            let groups: Vec<Value> = s
                .groups
                .iter()
                .map(|g| {
                    let gems: Vec<Value> = g
                        .gems
                        .iter()
                        .map(|m| {
                            json!({
                                "nameSpec": m.name_spec, "gemId": opt(m.gem_id.clone()),
                                "skillId": opt(m.skill_id.clone()), "level": m.level,
                                "quality": opt(m.quality), "enabled": m.enabled,
                                "enableGlobal1": m.enable_global1, "enableGlobal2": m.enable_global2,
                                "count": m.count, "skillPart": opt(m.skill_part),
                                "skillPartCalcs": opt(m.skill_part_calcs),
                                "skillStageCount": opt(m.skill_stage_count),
                                "skillStageCountCalcs": opt(m.skill_stage_count_calcs),
                                "skillMineCount": opt(m.skill_mine_count),
                                "skillMineCountCalcs": opt(m.skill_mine_count_calcs),
                                "skillMinion": opt(m.skill_minion.clone()),
                                "skillMinionCalcs": opt(m.skill_minion_calcs.clone()),
                                "skillMinionItemSet": opt(m.skill_minion_item_set),
                                "skillMinionItemSetCalcs": opt(m.skill_minion_item_set_calcs),
                                "skillMinionSkill": opt(m.skill_minion_skill),
                                "skillMinionSkillCalcs": opt(m.skill_minion_skill_calcs),
                                "errMsg": opt(m.err_msg.clone()), "color": m.color,
                                "reqLevel": opt(m.req_level), "reqStr": opt(m.req_str),
                                "reqDex": opt(m.req_dex), "reqInt": opt(m.req_int),
                            })
                        })
                        .collect();
                    json!({
                        "enabled": g.enabled, "includeInFullDPS": opt(g.include_in_full_dps),
                        "groupCount": opt(g.group_count), "label": opt(g.label.clone()),
                        "slot": opt(g.slot.clone()), "source": opt(g.source.clone()),
                        "mainActiveSkill": g.main_active_skill,
                        "mainActiveSkillCalcs": g.main_active_skill_calcs,
                        "imbuedSupport": opt(g.imbued_support.clone()), "gems": gems,
                    })
                })
                .collect();
            json!({ "id": s.id, "title": opt(s.title.clone()), "groups": groups })
        })
        .collect();
    let config_sets: Vec<Value> = b
        .config
        .sets
        .iter()
        .map(|(id, s)| {
            let vals = |m: &std::collections::BTreeMap<String, ConfigValue>| {
                Value::Object(m.iter().map(|(k, v)| (k.clone(), config_value(v))).collect())
            };
            let mods: Vec<Value> = s
                .custom_mods
                .iter()
                .map(|c| json!({ "title": c.title, "enabled": c.enabled, "text": c.text }))
                .collect();
            json!({ "id": id, "title": s.title, "input": vals(&s.input),
                "placeholder": vals(&s.placeholder), "customMods": mods })
        })
        .collect();
    let order: Map<String, Value> =
        b.config.order.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    json!({
        "build": build,
        "tree": { "activeSpec": b.tree.active_spec, "specs": specs },
        "items": { "items": items, "activeItemSet": b.items.active_item_set, "itemSets": sets,
            "showStatDifferences": b.items.show_stat_differences },
        "skills": { "activeSkillSet": b.skills.active_skill_set,
            "defaultGemLevel": b.skills.default_gem_level,
            "defaultGemQuality": b.skills.default_gem_quality,
            "sortGemsByDPS": b.skills.sort_gems_by_dps,
            "showSupportGemTypes": b.skills.show_support_gem_types,
            "sortGemsByDPSField": b.skills.sort_gems_by_dps_field,
            "showLegacyGems": b.skills.show_legacy_gems, "sets": skill_sets },
        "config": { "activeConfigSet": b.config.active_config_set, "order": order, "sets": config_sets },
        "notes": b.notes,
    })
}

/// Drops nulls, turns numbers into one form and treats an empty list like an empty map (Lua
/// has one empty table).
fn norm(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().unwrap()),
        Value::Array(a) if a.is_empty() => json!({}),
        Value::Array(a) => Value::Array(a.iter().map(norm).collect()),
        Value::Object(o) => Value::Object(
            o.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), norm(v))).collect(),
        ),
        other => other.clone(),
    }
}

/// Lists the differences between two JSON values.
fn diff(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                let n = Value::Null;
                diff(&format!("{path}.{k}"), x.get(k).unwrap_or(&n), y.get(k).unwrap_or(&n), out);
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                diff(&format!("{path}[{i}]"), p, q, out);
            }
        }
        _ if a != b => out.push(format!("{path}: ours {a}, pob {b}")),
        _ => {}
    }
}

/// Applies the loose comparisons described at the top of the file to PoB's state.
fn loosen(pob: &mut Value, ours: &Value) {
    for spec in pob["tree"]["specs"].as_array_mut().unwrap() {
        if let Some(j) = spec["jewels"].as_object_mut() {
            j.retain(|_, v| v.as_f64() != Some(0.0));
        }
    }
    // A slot's `active` false and empty `pbURL` mean the same as unset ones.
    for set in pob["items"]["itemSets"].as_array_mut().unwrap() {
        for slot in set["slots"].as_object_mut().into_iter().flat_map(|o| o.values_mut()) {
            if let Some(o) = slot.as_object_mut() {
                o.retain(|k, v| {
                    !(k == "active" && v == &json!(false)) && !(k == "pbURL" && v == &json!(""))
                });
            }
        }
    }
    let our_sets = ours["config"]["sets"].as_array().unwrap();
    for set in pob["config"]["sets"].as_array_mut().unwrap() {
        let mine = our_sets.iter().find(|s| s["id"] == set["id"]);
        for key in ["input", "placeholder"] {
            let keep: Vec<String> = mine
                .and_then(|m| m[key].as_object())
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default();
            if let Some(o) = set[key].as_object_mut() {
                o.retain(|k, _| keep.contains(k));
            }
        }
    }
}

#[test]
fn builds_load_like_pob() {
    let file =
        std::fs::File::open(root().join("crates/pob-build/tests/fixtures/build_load.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let mut failures = Vec::new();
    let builds = fixture["builds"].as_array().unwrap();
    for pob in builds {
        let name = pob["file"].as_str().unwrap();
        let xml = std::fs::read_to_string(root().join(name)).unwrap();
        let build = match load_build(&xml, &ctx) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{name}: {e}"));
                continue;
            }
        };
        let mut mine = norm(&ours(&build));
        let mut theirs = norm(pob);
        // PoB recomputes the active config set's placeholders (config options task).
        for v in [&mut mine, &mut theirs] {
            let active = v["config"]["activeConfigSet"].clone();
            for set in v["config"]["sets"].as_array_mut().unwrap() {
                if set["id"] == active {
                    set["placeholder"] = json!({});
                }
            }
        }
        loosen(&mut theirs, &mine);
        theirs.as_object_mut().unwrap().remove("file");
        let mut d = Vec::new();
        diff("", &mine, &theirs, &mut d);
        if !d.is_empty() {
            failures.push(format!("{name}:\n    {}", d.join("\n    ")));
        }
    }
    for f in &failures {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {} builds differ", failures.len(), builds.len());
}
