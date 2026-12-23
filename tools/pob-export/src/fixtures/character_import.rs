//! Characters imported into a build by PoB (its `ImportTab`): what the build holds after each
//! import. The characters are made up, with one item or gem for each thing the import treats
//! differently, plus the sample character of PoB's own tests (without its name and ids).

use anyhow::{Context, Result};
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::BUILD_STATE_LUA;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let path = pob_upstream::require_checkout()?.join("spec/System/SampleCharacter.json");
    let sample =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    vm.lua().globals().set("SAMPLE_CHARACTER", sample)?;
    let lua = format!("{BUILD_STATE_LUA}{CHARACTER_IMPORT_LUA}");
    let raw: Table = vm.eval("character import fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  character import fixture: {} builds", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-build/tests/fixtures/character_import.json.gz".into(), v)])
}

const CHARACTER_IMPORT_LUA: &str = r##"
local dkjson = require "dkjson"

-- The sample character, with ids of our own and only what the import reads.
-- (The last arguments keep dkjson from marking its tables, which our export would leave out.)
local sample = dkjson.decode(SAMPLE_CHARACTER, 1, nil, nil, nil).character
do
    local count = 0
    local function clean(item)
        count = count + 1
        item.id = "sample-" .. count
        item.icon, item.verified, item.descrText, item.hash = nil, nil, nil, nil
        for _, socketed in ipairs(item.socketedItems or {}) do clean(socketed) end
    end
    for _, list in ipairs({ sample.equipment, sample.jewels }) do
        for _, item in ipairs(list) do clean(item) end
    end
    for _, override in pairs(sample.passives.skill_overrides or {}) do override.reminderText = nil end
    sample = { class = sample.class, league = sample.league, level = sample.level,
        equipment = sample.equipment, jewels = sample.jewels, passives = sample.passives }
end

-- Made-up items. `t` adds to or replaces the usual fields.
local lastId = 0
local function item(slot, frameType, name, typeLine, t)
    lastId = lastId + 1
    local out = { id = "made-up-" .. lastId, inventoryId = slot, frameType = frameType, name = name,
        typeLine = typeLine, ilvl = 80, x = 0, y = 0, properties = {} }
    for k, v in pairs(t or {}) do out[k] = v end
    return out
end
local function property(name, ...)
    local values = {}
    for i, v in ipairs({ ... }) do values[i] = { v, 1 } end
    return { name = name, values = values }
end
local function sockets(text)
    -- "R-G B": letters are sockets, a dash links, a space starts a new group.
    local out, group = {}, 0
    for c in text:gmatch(".") do
        if c == " " then group = group + 1
        elseif c ~= "-" then out[#out + 1] = { group = group, sColour = c } end
    end
    return out
end
local function gem(socket, typeLine, level, quality, t)
    local out = { socket = socket, typeLine = typeLine, support = false, frameType = 4,
        properties = { { name = "Attack, Projectile", values = {} }, property("Level", level) } }
    if quality then out.properties[3] = property("Quality", quality) end
    for k, v in pairs(t or {}) do out[k] = v end
    return out
end

local bowman = { level = 73, class = "Deadeye", league = "Standard", equipment = {
    item("Weapon", 2, "Doom Thirst", "Synthesised Short Bow", { synthesised = true,
        properties = { { name = "Bow", values = {} }, property("Quality", "+20%") },
        sockets = sockets("G-G-R B"), requirements = { property("Level", "5") },
        implicitMods = { "Bow Attacks fire an additional Arrow" },
        explicitMods = { "Adds 10 to 20 Physical Damage", "+30% to Global Critical Strike Multiplier\n+20 to Dexterity" },
        craftedMods = { "10% increased Attack Speed" }, fracturedMods = { "+40 to Dexterity" }, fractured = true,
        crucibleMods = { "Adds 1 to 2 Fire Damage" },
        socketedItems = {
            -- Out of order, in two groups, one gem nobody knows.
            gem(3, "Grace", "20 (Max)", "+20%"),
            gem(1, "Greater Multiple Projectiles Support", "18"),
            gem(0, "Ice Shot of Penetration", "1", nil, { hybrid = { baseTypeName = "Ice Shot of Penetration", isVaalGem = false } }),
            gem(2, "Vaal Ice Shot", "20", "+5%", { hybrid = { baseTypeName = "Ice Shot", isVaalGem = true } }),
            gem(2, "Gem From Tomorrow", "20"),
        } }),
    item("Offhand", 1, "", "Sharp Penetrating Arrow Quiver of Skill", { duplicated = true,
        implicitMods = { "Arrows Pierce an additional Target" }, explicitMods = { "7% increased Attack Speed" } }),
    item("Weapon2", 0, "", "Driftwood Wand", { sockets = sockets("B B B"),
        -- The same gem alone in two groups: the second updates the first.
        socketedItems = { gem(0, "Fireball", "3"), gem(1, "Fireball", "7", "+3%"),
            gem(2, "Fireball", "20", nil, { hybrid = { baseTypeName = "Vaal Arctic Armour", isVaalGem = true } }) } }),
    item("Offhand2", 2, "Kraken Ward", "Goathide Buckler", { split = true, corrupted = true,
        properties = { property("Chance to Block", "26%"), property("Evasion Rating", "150") },
        explicitMods = { "+20 to maximum Life" } }),
    item("Helm", 2, "Rage Crown", "Vestigial Iron Hat", { vestigial = true,
        properties = { property("Armour", "100", "20") }, influences = { shaper = true, warlord = true },
        implicitMods = { { description = "+20 to maximum Life", flags = { vestigial = true } } },
        explicitMods = {
            { description = "+10 to maximum Life", flags = { crafted = true } },
            { description = "+11 to maximum Mana", flags = { fractured = true } },
            { description = "+12 to Strength", flags = { mutated = true } },
            { description = "+13 to Dexterity", flags = { vestigial = true, crafted = false } } },
        enchantMods = { "10% increased Ice Shot Damage" }, sockets = sockets("R-R-R"),
        socketedItems = { gem(0, "Herald of Ice", "20", "+20%", { builtInSupport = "Supported by Level 1 [SupportVolatility|Volatility]" }),
            gem(1, "Herald of Ash", "1"), gem(2, "Vitality", "21 (Max)") } }),
    item("BodyArmour", 3, "Kaom's Heart", "Glorious Plate", { properties = { property("Armour", "553") },
        requirements = { property("Level", "68"), property("Str", "191"), property("Class:", "Duelist") },
        explicitMods = { "Has no Sockets", "+500 to maximum Life" }, foilVariation = 3, frameType = 10 }),
    item("Gloves", 2, "Foe Grip", "Rawhide Gloves", { searing = true, tangled = true,
        scourgeMods = { "+20 to maximum Life" }, sockets = sockets("A R"),
        socketedItems = { item("AbyssJewel", 2, "Dread Eye", "Searching Eye Jewel", { abyssJewel = true, socket = 0,
            explicitMods = { "+30 to maximum Life" } }), gem(1, "Frostbite", "5", nil, { builtInSupport = "Supported by Level 1 Nothing Known" }) } }),
    item("Boots", 2, "Storm Road", "Two-Toned Boots", {
        properties = { property("Evasion Rating", "120"), property("Energy Shield", "30") },
        implicitMods = { "+8% to Fire and Cold Resistances" }, explicitMods = { "25% increased Movement Speed" } }),
    item("Amulet", 2, "Pain Charm", "Coral Amulet", { properties = { property("Quality (Life and Mana Modifiers)", "+20%") },
        implicitMods = { "Regenerate 3 Life per second" }, enchantMods = { "Allocates Constitution" },
        explicitMods = { "+50 to maximum Life" } }),
    item("Ring", 3, "The Taming", "Prismatic Ring", { implicitMods = { "+10% to all Elemental Resistances" },
        explicitMods = { "+20% to all Elemental Resistances" }, isRelic = true, frameType = 9 }),
    item("Ring2", 2, "Behemoth Loop", "Iron Ring", { properties = { property("Quality (Unheard-of Modifiers)", "+7%"), property("Memory Strands", "42") },
        flavourText = { "<default>{This item can be anointed by Cassia}", "Words\nand more words" } }),
    item("Ring3", 1, "", "Iron Ring of the Fox", { explicitMods = { "+15 to Dexterity" } }),
    item("Belt", 2, "Wrath Cord", "Stygian Vise", { implicitMods = { "Has 1 Abyssal Socket" }, sockets = sockets("A"),
        socketedItems = { item("AbyssJewel", 1, "", "Creeping Ghastly Eye Jewel", { abyssJewel = true, socket = 0,
            explicitMods = { "Minions have 5% increased Attack Speed" } }) } }),
    item("Flask", 1, "", "Seething Divine Life Flask of Staunching", { x = 0, properties = { property("Quality", "+10%") },
        explicitMods = { "66% reduced Amount Recovered", "Instant Recovery" } }),
    item("Flask", 1, "", "Granite Flask", { x = 4 }),
    item("MainInventory", 2, "Not Worn", "Iron Ring"),
    item("Trinket", 2, "No Slot", "Thief's Trinket"),
    item("Belt", 2, "Odd Belt", "Belt From Tomorrow"),
    item("Belt", 7, "", "Leather Belt"),
}, guardian = {
    item("Helm", 2, "Ghost Helm", "Iron Hat", { explicitMods = { "+20 to maximum Life" } }),
    item("Weapon", 3, "Kingmaker", "Despot Axe", { explicitMods = { "Nearby Allies have Culling Strike" },
        sockets = sockets("R"), socketedItems = { gem(0, "Animate Guardian", "20") } }),
}, wickerman = {
    item("VisceraHead", 15, "", "Greater Sirus' Head", { implicitMods = { { description = "+10 to Strength" } } }),
    item("VisceraBody", 15, "", "Lesser Blackened Lungs", { implicitMods = { { description = "12% increased Warcry Speed" } } }),
} }

local swordsman = { level = 31, class = "Duelist", league = "Standard", equipment = {
    -- An Energy Blade: its mods are PoB's, whatever the game says.
    item("Weapon", 0, "", "Superior Energy Blade", { properties = { { name = "One Handed Sword", values = {} } },
        implicitMods = { "+40% to Global Critical Strike Multiplier" }, explicitMods = { "Adds 1 to 100 Lightning Damage" },
        sockets = sockets("A A"), socketedItems = {
            item("AbyssJewel", 2, "First Eye", "Murderous Eye Jewel", { abyssJewel = true, socket = 0, explicitMods = { "+10 to maximum Life" } }),
            item("AbyssJewel", 2, "Second Eye", "Murderous Eye Jewel", { abyssJewel = true, socket = 1, explicitMods = { "+12 to maximum Life" } }) } }),
    item("Offhand", 0, "", "Superior Energy Blade", { properties = { { name = "Two Handed Sword", values = {} } } }),
    item("Boots", 1, "", "Heavy Two-Toned Boots of the Fox", { properties = { property("Evasion Rating", "60") } }),
    item("BodyArmour", 2, "Vengeance Shell", "Plate Vest", { sockets = sockets("R-R-R-R R-R"), socketedItems = {
        gem(4, "Blood Rage", "2"), gem(5, "Added Fire Damage Support", "4"),
        gem(0, "Cleave", "9", "+1%", { builtInSupport = "Supported by Level 1 Added Fire Damage Support" }),
        gem(1, "Added Fire Damage Support", "12"), gem(2, "Barrage Support", "1"), gem(3, "Melee Physical Damage Support", "999") } }),
    item("BrequelGrafts", 2, "Odd Graft", "Tul's Embrace of Frost"),
} }

-- The sample character after it gave some passives back (two of them in cluster jewels).
local respecced = copyTable(sample)
do
    local p = respecced.passives
    local kept = {}
    for _, id in ipairs(p.hashes_ex) do if id ~= 27 and id ~= 206 then kept[#kept + 1] = id end end
    p.hashes_ex = kept
    p.mastery_effects["55230"] = nil
    p.skill_overrides["35556"] = nil
    p.bandit_choice, p.pantheon_major, p.pantheon_minor, p.alternate_ascendancy = "Alira", nil, "Nobody", 5
end
-- The sample character with a keystone in the small cluster jewel.
local keystone = copyTable(sample)
for _, jewel in ipairs(keystone.jewels) do
    if jewel.x == 25 then
        jewel.id, jewel.frameType, jewel.name, jewel.typeLine = "made-up-keystone", 3, "One With Nothing", "Small Cluster Jewel"
        jewel.enchantMods, jewel.implicitMods, jewel.fracturedMods, jewel.craftedMods = nil, nil, nil, nil
        jewel.explicitMods = { "Adds Hollow Palm Technique" }
        local graph = keystone.passives.jewel_data["25"].subgraph
        local group = next(graph.groups)
        graph.groups[group].nodes = { "27" }
        graph.nodes = { ["27"] = { name = "Hollow Palm Technique", isKeystone = true, group = group, orbit = 0, orbitIndex = 0 } }
    end
end

-- Characters with the first `count` passives around their start.
local function walker(class, count, t)
    local tree = main:LoadTree(latestTreeVersion)
    local queue, seen, hashes = { tree.classes[tree.classNameMap[class]].startNodeId }, {}, {}
    seen[queue[1]] = true
    local at = 1
    while #hashes < count do
        local linked = {}
        for _, id in ipairs(tree.nodes[queue[at]].linkedId) do linked[#linked + 1] = id end
        table.sort(linked)
        for _, id in ipairs(linked) do
            local node = tree.nodes[id]
            if not seen[id] and #hashes < count and not node.ascendancyName and (node.type == "Normal" or node.type == "Notable") then
                seen[id] = true
                queue[#queue + 1] = id
                hashes[#hashes + 1] = id
            end
        end
        at = at + 1
    end
    local out = { class = class, league = "Standard", level = 20, passives = { hashes = hashes, hashes_ex = {} } }
    for k, v in pairs(t or {}) do
        if k == "passives" then for name, value in pairs(v) do out.passives[name] = value end else out[k] = v end
    end
    return out
end
local function jewel(x, name, typeLine, mods)
    return item("PassiveJewels", 2, name, typeLine, { x = x, explicitMods = mods })
end
local act1 = walker("Witch", 3, { passives = { bandit_choice = "Kraityn", pantheon_major = "Lunaris", pantheon_minor = "Garukhan" } })
local act4 = walker("Ranger", 44, { passives = { alternate_ascendancy = "Nobody" }, jewels = {
    jewel(0, "Calm Eye", "Cobalt Jewel", { "+20 to maximum Mana" }),
    -- Too large for this socket, and for another place.
    jewel(11, "Large Eye", "Large Cluster Jewel", {}),
    item("MainInventory", 2, "Not Socketed", "Cobalt Jewel"),
} })
local act5 = walker("Marauder", 48)
act5.level = nil
local act7 = walker("Templar", 60, { level = 55 })
local endgame = walker("Scion", 95, { level = 92 })
local ruthless = walker("Shadow", 70, { league = "Ruthless Standard", level = 60, passives = { alternate_ascendancy = 1 } })

-- A build with some of the swordsman's gems already, and choices made for them.
local PREPARED = [[<PathOfBuilding>
<Build level="12" targetVersion="3_0" bandit="Oak" pantheonMajorGod="Solaris" pantheonMinorGod="None" className="Duelist" mainSocketGroup="2" viewMode="SKILLS"/>
<Items activeItemSet="1">
<Item id="4">Rarity: RARE
Old Hat
Iron Hat
Item Level: 10
LevelReq: 0
Implicits: 0
+5 to maximum Life</Item>
<Item id="7">Rarity: RARE
Old Band
Iron Ring
Implicits: 0
+6 to maximum Life</Item>
<ItemSet id="1" title="Worn"><Slot name="Helmet" itemId="4"/><Slot name="Ring 1" itemId="7"/></ItemSet>
<ItemSet id="3" title="Spare"><Slot name="Ring 2" itemId="7"/></ItemSet>
</Items>
<Skills activeSkillSet="1"><SkillSet id="1">
<Skill enabled="true" label="kept" slot="Helmet" mainActiveSkill="1" mainActiveSkillCalcs="1"><Gem nameSpec="Vitality" gemId="Metadata/Items/Gems/SkillGemVitality" variantId="Vitality" level="3" quality="0" enabled="true"/></Skill>
<Skill enabled="false" includeInFullDPS="true" groupCount="3" label="main" slot="Body Armour" mainActiveSkill="1" mainActiveSkillCalcs="1">
<Gem nameSpec="Cleave" gemId="Metadata/Items/Gems/SkillGemCleave" variantId="Cleave" level="1" quality="0" enabled="true" enableGlobal1="true" enableGlobal2="true" count="2" skillPart="2" skillPartCalcs="1"/>
<Gem nameSpec="Added Fire Damage" gemId="Metadata/Items/Gems/SkillGemSupportAddedFireDamage" variantId="SupportAddedFireDamage" level="1" quality="0" enabled="false"/>
<Gem nameSpec="Barrage" gemId="Metadata/Items/Gems/SkillGemSupportBarrage" variantId="SupportBarrage" level="1" quality="0" enabled="true"/>
<Gem nameSpec="Melee Physical Damage" gemId="Metadata/Items/Gems/SkillGemSupportMeleePhysicalDamage" variantId="SupportMeleePhysicalDamage" level="1" quality="0" enabled="true"/></Skill>
<Skill enabled="true" label="anywhere"><Gem nameSpec="Blood Rage" gemId="Metadata/Items/Gems/SkillGemBloodRage" variantId="BloodRage" level="1" quality="0" enabled="true"/>
<Gem nameSpec="Added Fire Damage" gemId="Metadata/Items/Gems/SkillGemSupportAddedFireDamage" variantId="SupportAddedFireDamage" level="1" quality="0" enabled="true"/></Skill>
</SkillSet></Skills>
</PathOfBuilding>]]
local EMPTY = [[<PathOfBuilding><Build level="1" targetVersion="3_0" bandit="None" pantheonMajorGod="None" pantheonMinorGod="None" className="Scion" mainSocketGroup="1" viewMode="IMPORT"/></PathOfBuilding>]]

-- Two trees, the second in use: an older version with jewels in it, one also in the first tree.
local OLD_TREE = [[<PathOfBuilding>
<Build level="12" targetVersion="3_0" bandit="Oak" pantheonMajorGod="Solaris" pantheonMinorGod="None" className="Duelist" mainSocketGroup="1" viewMode="TREE" characterLevelAutoMode="true"/>
<Items activeItemSet="1">
<Item id="3">Rarity: RARE
Old Eye
Cobalt Jewel
Implicits: 0
+5 to maximum Life</Item>
<Item id="5">Rarity: RARE
Kept Eye
Crimson Jewel
Implicits: 0
+6 to maximum Life</Item>
</Items>
<Tree activeSpec="2">
<Spec title="First" treeVersion="3_30" classId="4" ascendClassId="0" nodes="" clusterHashFormatVersion="2"><Sockets><Socket nodeId="26725" itemId="5"/></Sockets></Spec>
<Spec title="Second" treeVersion="3_29" classId="4" ascendClassId="1" nodes="" clusterHashFormatVersion="2"><Sockets><Socket nodeId="26725" itemId="3"/><Socket nodeId="36634" itemId="5"/></Sockets></Spec>
</Tree>
<Config activeConfigSet="1"><ConfigSet id="1"><Input name="bandit" string="Oak"/><Input name="pantheonMajorGod" string="Solaris"/></ConfigSet></Config>
</PathOfBuilding>]]

local characters = { bowman = bowman, swordsman = swordsman, sample = sample, respecced = respecced, keystone = keystone,
    act1 = act1, act4 = act4, act5 = act5, act7 = act7, endgame = endgame, ruthless = ruthless }
local all = { clearItems = true, clearSkills = true }
local tree, newTree = { tree = true }, { tree = true, deleteJewels = true }
local cases = {
    { "new build, bowman", EMPTY, { { "bowman", all }, { "bowman", all }, { "bowman", {} }, { "swordsman", all } } },
    { "new build, sample", EMPTY, { { "sample", all }, { "sample", {} } } },
    { "prepared build, added to", PREPARED, { { "swordsman", {} }, { "bowman", { ignoreWeaponSwap = true } } } },
    { "prepared build, skills replaced", PREPARED, { { "swordsman", { clearSkills = true } }, { "swordsman", all } } },
    { "prepared build, all replaced", PREPARED, { { "swordsman", all } } },
    { "new build, trees", EMPTY, { { "sample", newTree }, { "sample", newTree }, { "sample", tree }, { "sample", all } } },
    { "new build, respecced", EMPTY, { { "sample", newTree }, { "respecced", tree }, { "respecced", newTree } } },
    { "new build, keystone", EMPTY, { { "keystone", newTree }, { "sample", tree }, { "act1", newTree }, { "sample", newTree } } },
    { "new build, acts", EMPTY, { { "act1", tree }, { "act4", tree }, { "act5", tree }, { "act7", tree }, { "endgame", tree } } },
    { "old tree, jewels kept", OLD_TREE, { { "sample", tree }, { "ruthless", tree }, { "act4", newTree } } },
    { "old tree, jewels deleted", OLD_TREE, { { "ruthless", newTree }, { "respecced", newTree } } },
    { "prepared build, tree", PREPARED, { { "act7", newTree } } },
}

-- The imports run at the first calculation after loading, before it: calculating changes the gems'
-- choices and adds the skills that items grant.
local CalcsTab = common.classes.CalcsTab
local buildOutput = CalcsTab.BuildOutput
local import
CalcsTab.BuildOutput = function(self, ...)
    local run = import
    import = nil
    if run then run() end
    return buildOutput(self, ...)
end

local out = {}
for i, case in ipairs(cases) do
    local name, xml, steps = unpack(case)
    local results = {}
    import = function()
    for j, step in ipairs(steps) do
        local who, options = unpack(step)
        if options.clearItems then
            -- All equipped items, whatever the order of `pairs` (Q93).
            local equipped = {}
            for _, slot in pairs(build.itemsTab.slots) do
                if slot.selItemId ~= 0 and not slot.nodeId then equipped[slot.selItemId] = true end
            end
            for id in pairs(equipped) do build.itemsTab:DeleteItem(build.itemsTab.items[id]) end
        end
        if options.tree then
            build.importTab:ImportPassiveTreeAndJewels(characters[who], options.deleteJewels or false)
        else
            build.importTab:ImportItemsAndSkills(characters[who], options.clearItems, options.clearSkills, options.ignoreWeaponSwap)
        end
        -- What PoB fills in later or leaves unset where the default is meant.
        for _, group in ipairs(build.skillsTab.socketGroupList) do
            build.skillsTab:ProcessSocketGroup(group)
            group.mainActiveSkill, group.mainActiveSkillCalcs = group.mainActiveSkill or 1, group.mainActiveSkillCalcs or 1
            for _, gem in ipairs(group.gemList) do
                gem.count, gem.enableGlobal2 = gem.count or 1, gem.enableGlobal2 or false
            end
        end
        -- A new Animated Guardian set is listed twice (Q95).
        local seen, order, repeated = {}, {}, 0
        for _, id in ipairs(build.itemsTab.itemSetOrderList) do
            if seen[id] then repeated = repeated + 1 else order[#order + 1] = id end
            seen[id] = true
        end
        wipeTable(build.itemsTab.itemSetOrderList)
        for k, id in ipairs(order) do build.itemsTab.itemSetOrderList[k] = id end
        local state = {}
        buildState(build, state)
        results[j] = { character = who, clearItems = options.clearItems or false, clearSkills = options.clearSkills or false,
            tree = options.tree or false, deleteJewels = options.deleteJewels or false,
            ignoreWeaponSwap = options.ignoreWeaponSwap or false, setsListedTwice = repeated, state = state }
    end
    end
    __mainObject__.main:SetMode("BUILD", false, name, xml)
    runCallback("OnFrame")
    if import then error("no calc pass while loading " .. name) end
    out[i] = { name = name, xml = xml, steps = results }
end
CalcsTab.BuildOutput = buildOutput
return { characters = characters, cases = out }
"##;
