//! Writes a loaded [`Build`] back to build XML the way Path of Building's savers do
//! (`buildMode:SaveDB` and each tab's `Save`).
//!
//! [`save_build`] builds the XML tree and [`to_pob_xml`] writes it with PoB's own layout
//! (sorted attributes, tabs; see [`xml::compose_pob`]), so a build we save looks like one PoB
//! saved.
//!
//! Not written like PoB yet:
//! - `<PlayerStat>`/`<MinionStat>`/`<FullDPSSkill>` under `<Build>`: they are calc results (M6).
//! - `<Calcs>`, `<Import>`, `<Party>`, `<TreeView>`: kept as they were in the file
//!   ([`Build::kept_sections`]).
//! - Config placeholders that PoB's option `apply` functions compute (boss presets) aren't
//!   computed yet.
//! - `<TradeSearchWeights>` is written empty (trade weights aren't loaded yet).

use pob_items::ParsedItem;
use pob_items::item::RollRange;
use pob_modparser::lua_rt::fmt_num;
use pob_tree::NodeKind;
use serde_json::Value;

use crate::model::{
    Build, ConfigSet, ConfigValue, Gem, Group, ItemSetData, LoadContext, Spec, item_slot_names,
};
use crate::xml::{self, Element, Node};

/// The tree link PoB saves in each spec's `<URL>`.
const TREE_URL: &str = "https://www.pathofexile.com/passive-skill-tree/";

/// An element with attributes; `None` values are left out (like a `nil` attribute in PoB).
fn el(name: &str, attrs: Vec<(&str, Option<String>)>) -> Element {
    let mut e = Element::new(name);
    for (k, v) in attrs {
        if let Some(v) = v {
            e.attrs.push((k.to_string(), v));
        }
    }
    e
}

fn push(parent: &mut Element, child: Element) {
    parent.children.push(Node::Element(child));
}

fn text(parent: &mut Element, t: &str) {
    parent.children.push(Node::Text(t.to_string()));
}

/// Lua's `tostring` on an optional number: `"nil"` when unset.
fn num_or_nil(n: Option<f64>) -> String {
    n.map_or_else(|| "nil".into(), fmt_num)
}

fn bool_str(b: bool) -> String {
    b.to_string()
}

/// Lua's `tostring` on an optional boolean: `"nil"` when unset.
fn opt_bool(b: Option<bool>) -> String {
    b.map_or_else(|| "nil".into(), bool_str)
}

/// The build as PoB's XML tree.
pub fn save_build(build: &Build, ctx: &LoadContext<'_>) -> Element {
    let mut root = Element::new("PathOfBuilding");
    push(&mut root, save_build_section(build, ctx));
    // PoB writes the other sections sorted by name.
    let mut sections: Vec<Element> = vec![
        save_config(build, ctx),
        save_items(build, ctx),
        save_notes(build),
        save_skills(build, ctx),
        save_tree(build, ctx),
    ];
    sections.extend(build.kept_sections.iter().cloned());
    sections.sort_by(|a, b| a.name.cmp(&b.name));
    for s in sections {
        push(&mut root, s);
    }
    root
}

/// The build as PoB-style XML text.
pub fn to_pob_xml(build: &Build, ctx: &LoadContext<'_>) -> String {
    xml::compose_pob(&save_build(build, ctx))
}

/// The active config set's value of a choice the `<Build>` element repeats (bandit, gods).
fn config_choice(build: &Build, name: &str) -> String {
    let set = build.config.sets.get(&build.config.active_config_set);
    match set.and_then(|s| s.input.get(name)) {
        Some(ConfigValue::String(s)) => s.clone(),
        Some(ConfigValue::Number(n)) => fmt_num(*n),
        Some(ConfigValue::Bool(b)) => b.to_string(),
        None => "None".into(),
    }
}

fn active_spec(build: &Build) -> Option<&Spec> {
    build.tree.specs.get(build.tree.active_spec.checked_sub(1)?)
}

/// `<Build>`: PoB's `buildMode:Save` (without the calc results).
fn save_build_section(build: &Build, ctx: &LoadContext<'_>) -> Element {
    let (class_name, ascend_name) = active_spec(build)
        .and_then(|s| {
            let tree = ctx.tree(&s.tree_version)?;
            let graph = &tree.graph;
            let class = s.spec.class_id as usize;
            let name = graph.class_names.get(class)?.clone();
            let ascend = (s.spec.ascend_id as usize)
                .checked_sub(1)
                .and_then(|a| graph.class_ascendancy_names.get(class)?.get(a).cloned())
                .unwrap_or_else(|| "None".into());
            Some((name, ascend))
        })
        .unwrap_or_else(|| ("Scion".into(), "None".into()));
    let mut b = el(
        "Build",
        vec![
            ("targetVersion", Some(build.target_version.clone())),
            ("viewMode", Some(build.view_mode.clone())),
            ("level", Some(build.level.to_string())),
            ("className", Some(class_name)),
            ("ascendClassName", Some(ascend_name)),
            ("bandit", Some(config_choice(build, "bandit"))),
            ("pantheonMajorGod", Some(config_choice(build, "pantheonMajorGod"))),
            ("pantheonMinorGod", Some(config_choice(build, "pantheonMinorGod"))),
            ("mainSocketGroup", Some(build.main_socket_group.to_string())),
            ("characterLevelAutoMode", Some(bool_str(build.level_auto_mode))),
        ],
    );
    for id in &build.spectres {
        push(&mut b, el("Spectre", vec![("id", Some(id.clone()))]));
    }
    push(&mut b, timeless_element(&build.timeless));
    b
}

/// `<Tree>`: PoB's `TreeTab:Save` and `PassiveSpec:Save`.
fn save_tree(build: &Build, ctx: &LoadContext<'_>) -> Element {
    let mut tree = el("Tree", vec![("activeSpec", Some(build.tree.active_spec.to_string()))]);
    for s in &build.tree.specs {
        let nodes: Vec<String> = s.spec.alloc.iter().map(u32::to_string).collect();
        let mastery: Vec<String> =
            s.spec.mastery_effects.iter().map(|(m, e)| format!("{{{m},{e}}}")).collect();
        let mut spec = el(
            "Spec",
            vec![
                ("title", s.title.clone()),
                ("treeVersion", Some(s.tree_version.clone())),
                ("clusterHashFormatVersion", Some(s.cluster_hash_format_version.to_string())),
                ("classId", Some(s.spec.class_id.to_string())),
                ("ascendClassId", Some(s.spec.ascend_id.to_string())),
                (
                    "secondaryAscendClassId",
                    Some(if s.secondary_ascend_unset {
                        "nil".into()
                    } else {
                        s.spec.secondary_ascend_id.to_string()
                    }),
                ),
                ("nodes", Some(nodes.join(","))),
                ("masteryEffects", Some(mastery.join(","))),
            ],
        );
        let mut url = Element::new("URL");
        if let Some(tree) = ctx.tree(&s.tree_version) {
            text(&mut url, &format!("{TREE_URL}{}", s.spec.encode_url(&tree.graph)));
        }
        push(&mut spec, url);
        let mut sockets = Element::new("Sockets");
        for (node, item) in s.jewels.iter().filter(|(_, i)| **i > 0) {
            push(
                &mut sockets,
                el(
                    "Socket",
                    vec![("nodeId", Some(node.to_string())), ("itemId", Some(item.to_string()))],
                ),
            );
        }
        push(&mut spec, sockets);
        let mut overrides = Element::new("Overrides");
        let tattoos = ctx.game.tables.get("tattoo_passives.json");
        for (node, dn) in &s.overrides {
            let t = tattoos.and_then(|t| t.get(dn));
            let field =
                |k: &str| t.and_then(|t| t.get(k)).and_then(Value::as_str).map(String::from);
            let mut o = el(
                "Override",
                vec![
                    ("nodeId", Some(node.to_string())),
                    ("icon", Some(field("icon").unwrap_or_else(|| "nil".into()))),
                    (
                        "activeEffectImage",
                        Some(field("activeEffectImage").unwrap_or_else(|| "nil".into())),
                    ),
                    ("dn", Some(dn.clone())),
                ],
            );
            for line in t.and_then(|t| t.get("sd")).and_then(Value::as_array).into_iter().flatten()
            {
                if let Some(l) = line.as_str() {
                    text(&mut o, l);
                }
            }
            push(&mut overrides, o);
        }
        push(&mut spec, overrides);
        push(&mut tree, spec);
    }
    tree
}

/// `<Items>`: PoB's `ItemsTab:Save`.
fn save_items(build: &Build, ctx: &LoadContext<'_>) -> Element {
    let items = &build.items;
    let active = items.item_sets.iter().find(|s| s.id == items.active_item_set);
    let mut out = el(
        "Items",
        vec![
            ("activeItemSet", Some(items.active_item_set.to_string())),
            ("useSecondWeaponSet", Some(opt_bool(active.and_then(|s| s.use_second_weapon_set)))),
            ("showStatDifferences", Some(bool_str(items.show_stat_differences))),
        ],
    );
    for id in &items.order {
        let Some(item) = items.items.get(id) else { continue };
        push(&mut out, save_item(*id, item, ctx));
    }
    // Jewel sockets of the base tree allocated in the active spec, in id order.
    let allocated_sockets: Vec<u32> = active_spec(build)
        .and_then(|s| {
            let tree = ctx.tree(&ctx.latest_tree)?;
            let graph = &tree.graph;
            Some(
                graph
                    .nodes
                    .iter()
                    .filter(|(id, n)| n.kind == NodeKind::JewelSocket && s.spec.alloc.contains(id))
                    .map(|(id, _)| *id)
                    .collect(),
            )
        })
        .unwrap_or_default();
    for set in &items.item_sets {
        push(&mut out, save_item_set(set, &allocated_sockets));
    }
    if items.trade_search_weights.is_some() {
        push(&mut out, Element::new("TradeSearchWeights"));
    }
    out
}

/// One `<Item>`. PoB rebuilds the text first (`BuildAndParseRaw`) and saves each mod line's
/// roll as a `<ModRange>`, numbered across the buff, enchant, scourge, implicit, explicit and
/// crucible lines.
fn save_item(id: u32, item: &ParsedItem, ctx: &LoadContext<'_>) -> Element {
    let raw = item.build_raw();
    let reparsed = pob_items::parse_item_onto(item.clone(), &raw, None, false, &ctx.items);
    let mut e = el(
        "Item",
        vec![
            ("id", Some(id.to_string())),
            ("variant", item.variant.map(fmt_num)),
            ("variantAlt", item.variant_alt.map(fmt_num)),
            ("variantAlt2", item.variant_alt2.map(fmt_num)),
            ("variantAlt3", item.variant_alt3.map(fmt_num)),
            ("variantAlt4", item.variant_alt4.map(fmt_num)),
            ("variantAlt5", item.variant_alt5.map(fmt_num)),
        ],
    );
    text(&mut e, &raw);
    let mut n = reparsed.buff_mod_lines.len() + 1;
    for list in [
        &reparsed.enchant_mod_lines,
        &reparsed.scourge_mod_lines,
        &reparsed.implicit_mod_lines,
        &reparsed.explicit_mod_lines,
        &reparsed.crucible_mod_lines,
    ] {
        for line in list {
            if let Some(RollRange::One(r)) = &line.range {
                push(
                    &mut e,
                    el("ModRange", vec![("id", Some(n.to_string())), ("range", Some(fmt_num(*r)))]),
                );
            }
            n += 1;
        }
    }
    e
}

/// One `<ItemSet>`: every item slot, then the allocated jewel sockets' trade links.
fn save_item_set(set: &ItemSetData, allocated_sockets: &[u32]) -> Element {
    let mut e = el(
        "ItemSet",
        vec![
            ("id", Some(set.id.to_string())),
            ("title", set.title.clone()),
            ("useSecondWeaponSet", Some(opt_bool(set.use_second_weapon_set))),
        ],
    );
    for name in item_slot_names() {
        let slot = set.slots.get(&name).cloned().unwrap_or_default();
        push(
            &mut e,
            el(
                "Slot",
                vec![
                    ("name", Some(name)),
                    ("itemId", Some(slot.item_id.to_string())),
                    ("itemPbURL", Some(slot.pb_url)),
                    ("active", slot.active.then(|| "true".into())),
                ],
            ),
        );
    }
    for id in allocated_sockets {
        let url = set.socket_urls.get(id).cloned().unwrap_or_default();
        push(
            &mut e,
            el(
                "SocketIdURL",
                vec![
                    ("name", Some(format!("Jewel {id}"))),
                    ("nodeId", Some(id.to_string())),
                    ("itemPbURL", Some(url)),
                ],
            ),
        );
    }
    e
}

/// `<Skills>`: PoB's `SkillsTab:Save`.
fn save_skills(build: &Build, ctx: &LoadContext<'_>) -> Element {
    let s = &build.skills;
    let mut out = el(
        "Skills",
        vec![
            ("activeSkillSet", Some(s.active_skill_set.to_string())),
            ("defaultGemLevel", Some(s.default_gem_level.clone())),
            (
                "defaultGemQuality",
                Some(s.default_gem_quality.map_or_else(|| "nil".into(), |q| q.to_string())),
            ),
            ("sortGemsByDPS", Some(bool_str(s.sort_gems_by_dps))),
            ("showSupportGemTypes", Some(s.show_support_gem_types.clone())),
            ("sortGemsByDPSField", Some(s.sort_gems_by_dps_field.clone())),
            ("showLegacyGems", Some(bool_str(s.show_legacy_gems))),
        ],
    );
    for set in &s.sets {
        let mut e =
            el("SkillSet", vec![("id", Some(set.id.to_string())), ("title", set.title.clone())]);
        for g in &set.groups {
            push(&mut e, save_group(g, ctx));
        }
        push(&mut out, e);
    }
    out
}

fn save_group(g: &Group, ctx: &LoadContext<'_>) -> Element {
    let mut e = el(
        "Skill",
        vec![
            ("enabled", Some(bool_str(g.enabled))),
            (
                "includeInFullDPS",
                Some(g.include_in_full_dps.map_or_else(|| "nil".into(), bool_str)),
            ),
            ("groupCount", g.group_count.map(fmt_num)),
            ("label", g.label.clone()),
            ("slot", g.slot.clone()),
            ("source", g.source.clone()),
            ("mainActiveSkill", Some(g.main_active_skill.to_string())),
            ("mainActiveSkillCalcs", Some(g.main_active_skill_calcs.to_string())),
            ("imbuedSupport", g.imbued_support.clone()),
        ],
    );
    for gem in &g.gems {
        push(&mut e, save_gem(gem, ctx));
    }
    e
}

fn save_gem(m: &Gem, ctx: &LoadContext<'_>) -> Element {
    let data = m.gem_id.as_ref().and_then(|id| ctx.skills.gems.get(id));
    el(
        "Gem",
        vec![
            ("nameSpec", Some(m.name_spec.clone())),
            ("skillId", m.skill_id.clone()),
            ("gemId", data.map(|d| d.game_id.clone())),
            ("variantId", data.map(|d| d.variant_id.clone())),
            ("level", Some(m.level.to_string())),
            ("quality", Some(num_or_nil(m.quality))),
            ("enabled", Some(bool_str(m.enabled))),
            ("enableGlobal1", Some(bool_str(m.enable_global1))),
            ("enableGlobal2", Some(bool_str(m.enable_global2))),
            ("count", Some(fmt_num(m.count))),
            ("skillPart", m.skill_part.map(fmt_num)),
            ("skillPartCalcs", m.skill_part_calcs.map(fmt_num)),
            ("skillStageCount", m.skill_stage_count.map(fmt_num)),
            ("skillStageCountCalcs", m.skill_stage_count_calcs.map(fmt_num)),
            ("skillMineCount", m.skill_mine_count.map(fmt_num)),
            ("skillMineCountCalcs", m.skill_mine_count_calcs.map(fmt_num)),
            ("skillMinion", m.skill_minion.clone()),
            ("skillMinionCalcs", m.skill_minion_calcs.clone()),
            ("skillMinionItemSet", m.skill_minion_item_set.map(fmt_num)),
            ("skillMinionItemSetCalcs", m.skill_minion_item_set_calcs.map(fmt_num)),
            ("skillMinionSkill", m.skill_minion_skill.map(fmt_num)),
            ("skillMinionSkillCalcs", m.skill_minion_skill_calcs.map(fmt_num)),
        ],
    )
}

/// `<Config>`: PoB's `ConfigTab:Save`.
fn save_config(build: &Build, ctx: &LoadContext<'_>) -> Element {
    let c = &build.config;
    let mut out = el("Config", vec![("activeConfigSet", Some(c.active_config_set.to_string()))]);
    let active = c.sets.get(&c.active_config_set);
    // PoB walks the order list with `ipairs`, which stops at the first gap.
    for pos in 1.. {
        let Some(id) = c.order.get(&pos) else { break };
        let Some(set) = c.sets.get(id) else { break };
        push(&mut out, save_config_set(*id, set, active, ctx));
    }
    out
}

fn value_attr(v: &ConfigValue) -> (&'static str, String) {
    match v {
        ConfigValue::Number(n) => ("number", fmt_num(*n)),
        ConfigValue::Bool(b) => ("boolean", b.to_string()),
        ConfigValue::String(s) => ("string", s.clone()),
    }
}

fn save_config_set(
    id: u32,
    set: &ConfigSet,
    active: Option<&ConfigSet>,
    ctx: &LoadContext<'_>,
) -> Element {
    let mut e = el("ConfigSet", vec![("id", Some(id.to_string())), ("title", set.title.clone())]);
    for (k, v) in &set.input {
        // PoB's `GetDefaultState`: the active set's placeholder, else the option's default,
        // else the empty value of the value's type. Values equal to it aren't saved.
        let default = active
            .and_then(|a| a.placeholder.get(k).cloned())
            .or_else(|| ctx.config_default(k))
            .unwrap_or(match v {
                ConfigValue::Number(_) => ConfigValue::Number(0.0),
                ConfigValue::Bool(_) => ConfigValue::Bool(false),
                ConfigValue::String(_) => ConfigValue::String(String::new()),
            });
        if *v == default {
            continue;
        }
        let (kind, value) = value_attr(v);
        push(&mut e, el("Input", vec![("name", Some(k.clone())), (kind, Some(value))]));
    }
    for (k, v) in &set.placeholder {
        let (kind, value) = value_attr(v);
        let kind = if kind == "number" { kind } else { "string" };
        push(&mut e, el("Placeholder", vec![("name", Some(k.clone())), (kind, Some(value))]));
    }
    for block in &set.custom_mods {
        let mut b = el(
            "CustomModifierBlock",
            vec![("title", Some(block.title.clone())), ("enabled", Some(bool_str(block.enabled)))],
        );
        text(&mut b, &block.text);
        push(&mut e, b);
    }
    e
}

/// `<Notes>`: the text, even when empty.
fn save_notes(build: &Build) -> Element {
    let mut e = Element::new("Notes");
    text(&mut e, &build.notes);
    e
}

/// `<TimelessData>`: the timeless jewel search's settings.
pub(crate) fn timeless_element(t: &crate::model::TimelessData) -> Element {
    el(
        "TimelessData",
        vec![
            ("jewelTypeId", t.jewel_type_id.map(fmt_num)),
            ("conquerorTypeId", t.conqueror_type_id.map(fmt_num)),
            ("devotionVariant1", Some(fmt_num(t.devotion_variant1))),
            ("devotionVariant2", Some(fmt_num(t.devotion_variant2))),
            ("jewelSocketId", t.jewel_socket_id.map(fmt_num)),
            ("fallbackWeightModeIdx", t.fallback_weight_mode_idx.map(fmt_num)),
            ("socketFilter", (t.socket_filter == Some(true)).then(|| "true".into())),
            ("socketAllocate", (t.socket_allocate == Some(true)).then(|| "true".into())),
            ("socketFilterDistance", t.socket_filter_distance.map(fmt_num)),
            ("searchList", t.search_list.clone()),
            ("searchListFallback", t.search_list_fallback.clone()),
        ],
    )
}
