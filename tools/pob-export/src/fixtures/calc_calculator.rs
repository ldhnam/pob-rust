//! PoB's misc calculator (`calcs.getMiscCalculator`, which node power and item comparisons
//! use) on some calc test builds: the player's outputs with no override, a condition, a node
//! added, a node removed and an amulet swapped in.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files_from;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("calc calculator fixture", CALC_CALCULATOR_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  calc calculator fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/calc_calculator.json.gz".into(), v)])
}

const CALC_CALCULATOR_LUA: &str = r##"
local wanted = { ["06-passives-witch.xml"] = true, ["07-passives-duelist.xml"] = true,
    ["10-jewels-witch.xml"] = true, ["12-granted-witch.xml"] = true, ["31-zombies-flasks-witch.xml"] = true,
    ["44-cast-on-crit-duelist.xml"] = true, ["49-kitavas-thirst-witch.xml"] = true,
    ["58-saviour-duelist.xml"] = true, ["66-full-dps-witch.xml"] = true,
    ["63-block-suppress-duelist.xml"] = true, ["89-avenging-flame-marauder.xml"] = true }
local bow = "Rarity: RARE\nTest Bow\nImperial Bow\nImplicits: 1\n+30% to Global Critical Strike Multiplier\n"
    .. "Adds 20 to 60 Physical Damage"
local amulet = "Rarity: RARE\nTest Charm\nLapis Amulet\nImplicits: 0\n+30 to Intelligence\n+50 to maximum Life\n"
    .. "20% increased Spell Damage\n+20% to Fire Resistance"
local function plain(t)
    local out = {}
    for k, v in pairs(t or {}) do
        if type(v) ~= "table" and type(v) ~= "function" then out[k] = v end
    end
    return out
end
local cases = {}
for _, file in ipairs(BUILD_FILES) do
    local short = file.name:match("([^/]+)$")
    if wanted[short] then
        __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
        runCallback("OnFrame")
        local calcFunc = build.calcsTab:GetMiscCalculator()
        local spec = build.spec
        -- A node to add: the lowest id next to an allocated node that is a normal or notable
        -- passive outside the ascendancies; a node to remove: the highest allocated such one.
        local addId, removeId
        local ids = {}
        for id in pairs(spec.allocNodes) do ids[#ids + 1] = id end
        table.sort(ids)
        local function plainNode(node)
            return node and (node.type == "Normal" or node.type == "Notable") and not node.ascendancyName
        end
        for _, id in ipairs(ids) do
            local node = spec.nodes[id]
            if plainNode(node) then removeId = id end
            for _, other in ipairs(node.linked or {}) do
                if plainNode(other) and not spec.allocNodes[other.id] and (not addId or other.id < addId) then
                    addId = other.id
                end
            end
        end
        local item = new("Item"):Item(amulet)
        item:NormaliseQuality()
        local list = {
            { name = "none", override = {} },
            { name = "conditions", override = { conditions = { "Onslaught" } }, conditions = { "Onslaught" } },
            { name = "amulet", override = { repSlotName = "Amulet", repItem = item }, item = amulet },
        }
        if addId then
            list[#list + 1] = { name = "addNode", override = { addNodes = { [spec.nodes[addId]] = true } }, addNode = addId }
        end
        if removeId then
            list[#list + 1] = { name = "removeNode", override = { removeNodes = { [spec.nodes[removeId]] = true } }, removeNode = removeId }
        end
        -- A passive an item grants, removed: PoB checks granted passives by node id against a
        -- table keyed by node, so it stays.
        local granted = spec.tree.notableMap["whispers of doom"]
        if short == "12-granted-witch.xml" and granted then
            list[#list + 1] = { name = "removeGranted", override = { removeNodes = { [granted] = true } }, removeNode = granted.id }
        end
        -- A bow in the main hand next to a shield: PoB's two-handed check for bows reads a
        -- variable that is still nil, so the shield stays.
        if short == "63-block-suppress-duelist.xml" then
            local b = new("Item"):Item(bow)
            b:NormaliseQuality()
            list[#list + 1] = { name = "bow", override = { repSlotName = "Weapon 1", repItem = b }, item = bow, slot = "Weapon 1" }
        end
        for _, c in ipairs(list) do
            local output = calcFunc(c.override)
            cases[#cases + 1] = { file = file.name, case = c.name, conditions = c.conditions, item = c.item,
                slot = c.item and (c.slot or "Amulet"), addNode = c.addNode, removeNode = c.removeNode,
                player = plain(output) }
        end
    end
end
return { cases = cases }
"##;
