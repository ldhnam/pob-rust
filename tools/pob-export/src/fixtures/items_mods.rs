//! `Item:BuildModList` results (with `ParseRaw` as PoB runs it) for every unique, rare template
//! and spec item text: the base mod list, each slot's mod list, weapon/armour/flask/tincture/
//! jewel data, buff mods, requirements, granted skills and socket changes. Written gzipped.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::{ITEM_DUMP_LUA, SPEC_ITEMS_LUA};

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{ITEM_DUMP_LUA}{SPEC_ITEMS_LUA}{ITEMS_MODS_LUA}");
    let raw: Table = vm.eval("item mods fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  item mods fixture: {} items", v["items"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/items_mods.json.gz".into(), v)])
}

const ITEMS_MODS_LUA: &str = r##"
local inputs = recordSpecItems()
for _, list in pairs(data.uniques) do
    for _, raw in ipairs(list) do inputs[#inputs + 1] = { raw = raw, rarity = "UNIQUE", highQuality = true } end
end
for _, raw in ipairs(data.rares) do inputs[#inputs + 1] = { raw = raw, rarity = "RARE", highQuality = true } end
local seenInput, unique = {}, {}
for _, r in ipairs(inputs) do
    local key = r.raw .. "\0" .. tostring(r.rarity) .. "\0" .. tostring(r.highQuality)
    if not seenInput[key] then seenInput[key] = true; unique[#unique + 1] = r end
end
table.sort(unique, function(a, b)
    if a.raw ~= b.raw then return a.raw < b.raw end
    return tostring(a.rarity) .. tostring(a.highQuality) < tostring(b.rarity) .. tostring(b.highQuality)
end)
local function modsOf(list)
    local out = {}
    for i, m in ipairs(list or {}) do out[i] = m end
    return out
end
local function scalars(t)
    if not t then return nil end
    local out = {}
    for k, v in pairs(t) do
        if type(v) ~= "table" and type(v) ~= "function" then out[k] = v end
    end
    return out
end
local items = {}
pairs = sortedPairs
for _, r in ipairs(unique) do
    local ok, item = pcall(function() return new("Item"):Item(r.raw, r.rarity, r.highQuality) end)
    if ok and item.base then
        local o = { raw = r.raw, rarityArg = r.rarity, highQuality = r.highQuality }
        o.baseModList = modsOf(item.baseModList)
        if item.slotModList then
            o.slotModList = {}
            for i, l in ipairs(item.slotModList) do o.slotModList[i] = modsOf(l) end
        else
            o.modList = modsOf(item.modList)
        end
        if item.weaponData then
            o.weaponData = {}
            for i = 1, 2 do o.weaponData[i] = scalars(item.weaponData[i]) or {} end
        end
        o.armourData = scalars(item.armourData)
        o.flaskData = scalars(item.flaskData)
        o.tinctureData = scalars(item.tinctureData)
        if item.jewelData then
            local jd = scalars(item.jewelData)
            jd.funcCount = item.jewelData.funcList and #item.jewelData.funcList or 0
            jd.clusterJewelNotables = item.jewelData.clusterJewelNotables
            jd.clusterJewelAddedMods = item.jewelData.clusterJewelAddedMods
            jd.impossibleEscapeKeystones = item.jewelData.impossibleEscapeKeystones
            jd.blightcoreNotables = item.jewelData.blightcoreNotables
            jd.conqueredBy = item.jewelData.conqueredBy
            o.jewelData = jd
        end
        o.buffModList = modsOf(item.buffModList)
        o.requirements = scalars(item.requirements)
        o.grantedSkills = item.grantedSkills
        local sockets = {}
        for i, sk in ipairs(item.sockets or {}) do sockets[i] = { color = sk.color, group = sk.group } end
        o.sockets = sockets
        o.socketsAlwaysMatch = item.sockets and item.sockets.colourAlwaysMatches or false
        for _, k in ipairs({ "abyssalSocketCount", "selectableSocketCount", "socketedJewelEffectModifier",
            "quality", "craftedQuality", "classRestriction", "jewelRadiusIndex", "clusterJewelSkill",
            "clusterJewelNodeCount", "corruptImplicitCount", "hasModTags", "name" }) do
            o[k] = item[k]
        end
        items[#items + 1] = o
    end
end
pairs = realPairs
return { items = items }
"##;
