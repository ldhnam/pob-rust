//! A loaded [`Build`] as JSON, using Path of Building's own field names.
//!
//! The shape matches what PoB holds after loading (and the `build_load` test fixture), so
//! tools can compare the two directly.

use serde_json::{Map, Value, json};

use crate::model::{Build, ConfigValue};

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

impl Build {
    /// The loaded build as JSON, with PoB's own field names (the shape of the `build_load`
    /// fixture). Unset values are `null`. `pob inspect --json` prints this.
    pub fn to_json(&self) -> Value {
        let b = self;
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
                                // The fixture keeps only the start of an "ambiguous" message
                                // (see docs/upstream-quirks.md, Q23).
                                "errMsg": opt(m.err_msg.as_ref().map(|e| {
                                    e.split(": matches ").next().unwrap_or_default().to_string()
                                })),
                                "color": m.color,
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
}
