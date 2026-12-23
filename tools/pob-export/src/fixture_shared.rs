//! What several fixtures in `fixtures/` use: Lua that sets up or records builds and items.
//!
//! A change here can affect all of them, so `cargo xtask check --changed` then compares them all.

use std::path::PathBuf;

use anyhow::{Context, Result};
use pob_lua_host::UpstreamVm;

/// Lua shared by the item fixtures: `dump(item, raw, rarity)` returns the fields `ParseRaw`
/// sets and every mod line.
pub const ITEM_DUMP_LUA: &str = r##"
-- Where PoB chooses between equal candidates by walking a table with `pairs` (affixes sharing
-- a name, base lines in BuildRaw, ...), the result changes from run to run. While the item
-- fixtures parse, `pairs` walks keys in sorted order instead: the same tie-breaking the Rust
-- port uses (see docs/upstream-quirks.md, Q20 and Q21).
local realPairs = pairs
local function sortedPairs(t)
    local keys = {}
    for k in realPairs(t) do keys[#keys + 1] = k end
    table.sort(keys, function(a, b)
        local ta, tb = type(a), type(b)
        if ta ~= tb then return ta < tb end
        if ta == "number" or ta == "string" then return a < b end
        return tostring(a) < tostring(b)
    end)
    local i = 0
    return function()
        i = i + 1
        local k = keys[i]
        if k ~= nil then return k, t[k] end
    end, t, nil
end
local SCALARS = {
    "name", "title", "baseName", "type", "rarity", "namePrefix", "nameSuffix", "quality", "itemLevel",
    "uniqueID", "league", "source", "note", "classRestriction", "corrupted", "mirrored", "split",
    "fractured", "synthesised", "veiled", "crafted", "scourge", "crucible", "implicit", "foilType",
    "jewelRadiusLabel", "limit", "variant", "hasAltVariant", "hasAltVariant2", "hasAltVariant3",
    "hasAltVariant4", "hasAltVariant5", "variantAlt", "variantAlt2", "variantAlt3", "variantAlt4",
    "variantAlt5", "selectedVersion", "usesVariantGroups", "allowDuplicateVariants", "talismanTier",
    "catalyst", "catalystQuality", "memoryStrands", "intangibility", "unreleased",
    "implicitsCannotBeChanged", "canBeAnointed", "canHaveTwoEnchants", "canHaveThreeEnchants",
    "canHaveFourEnchants", "HasElderShaperAndAllConquerorInfluences", "canHaveEldritchInfluence",
    "canHaveOnlySupportSkillsCrucibleTree", "canHaveShieldCrucibleTree",
    "canHaveTwoHandedSwordCrucibleTree", "restrictTag", "noCaster", "noAttack", "restrictDamageType",
    "onlyColdDamage", "onlyFireDamage", "onlyLightningDamage", "onlyChaosDamage",
    "onlyPhysicalDamage", "affixLimit", "clusterJewelSkill", "clusterJewelNodeCount", "hidden_specs",
    "foulborn", "vestigial", "advancedCopy", "isUnique", "corruptible", "canBeInfluenced",
    "defaultSocketColor", "abyssalSocketCount",
}
local LINE_FIELDS = {
    "line", "rangeFromValue", "valueScalar", "displayValueScalar", "modGroup", "corruptedRange",
    "extra", "order", "modId", "newModId", "addedFromBase", "crafted", "crucible", "custom",
    "disabled", "eater", "enchant", "exarch", "fractured", "implicit", "scourge", "synthesis",
    "mutated", "unscalable", "prefix", "suffix", "unveiled", "vestigial",
}
local function keys(t)
    local out = {}
    for k, v in pairs(t or {}) do if v then out[#out + 1] = k end end
    table.sort(out)
    return out
end
local function lines(list)
    local out = {}
    for i, ml in ipairs(list) do
        local o = {}
        for _, k in ipairs(LINE_FIELDS) do
            if ml[k] ~= nil then o[k] = ml[k] end
        end
        o.range = ml.range
        o.modTags = ml.modTags or {}
        if ml.variantList then o.variantList = keys(ml.variantList) end
        if ml.versionList then o.versionList = keys(ml.versionList) end
        if ml.variantGroupList then o.variantGroupList = keys(ml.variantGroupList) end
        local mods = {}
        for j, m in ipairs(ml.modList or {}) do mods[j] = m end
        o.modList = mods
        out[i] = o
    end
    return out
end
local function affixList(list)
    local out = { limit = list.limit, list = {} }
    for i, a in ipairs(list) do
        out.list[i] = { modId = a.modId, range = a.range, fractured = a.fractured or false }
    end
    return out
end
local function dump(item, raw, rarity)
    local o = { raw = raw, rarityArg = rarity }
    for _, k in ipairs(SCALARS) do
        if item[k] ~= nil then o[k] = item[k] end
    end
    -- A "Variable" radius is read from the jewel's mods in BuildModList (T4.6), not ParseRaw.
    if item.jewelRadiusLabel ~= "Variable" then o.jewelRadiusIndex = item.jewelRadiusIndex end
    local infl = {}
    for _, info in ipairs(itemLib.influenceInfo.all) do
        if item[info.key] then infl[#infl + 1] = info.key end
    end
    o.influences = infl
    o.variantList = item.variantList
    o.versionList = item.versionList
    local groups = {}
    for g, variants in pairs(item.variantGroups or {}) do
        local vs = {}
        for v, versions in pairs(variants) do vs[tostring(v)] = keys(versions) end
        groups[tostring(g)] = vs
    end
    o.variantGroups = groups
    local sel = {}
    for g, v in pairs(item.variantGroupSelections or {}) do sel[tostring(g)] = v end
    o.variantGroupSelections = sel
    o.requirements = { str = item.requirements.str, dex = item.requirements.dex,
        int = item.requirements.int, level = item.requirements.level }
    o.sockets = item.sockets
    o.upgradePaths = item.upgradePaths
    o.prefixes = affixList(item.prefixes)
    o.suffixes = affixList(item.suffixes)
    o.baseLines = keys(item.baseLines)
    o.modMagnitudeMods = item.modMagnitudeMods
    o.enchantModLines = lines(item.enchantModLines)
    o.scourgeModLines = lines(item.scourgeModLines)
    o.implicitModLines = lines(item.implicitModLines)
    o.explicitModLines = lines(item.explicitModLines)
    o.crucibleModLines = lines(item.crucibleModLines)
    o.classRequirementModLines = lines(item.classRequirementModLines)
    o.buffModLines = lines(item.buffModLines)
    if item.armourData then
        local ad = {}
        for k, v in pairs(item.armourData) do ad[k] = v end
        o.armourData = ad
    end
    local ok, built = pcall(function() return item:BuildRaw() end)
    o.buildRaw = ok and built or ("error: " .. tostring(built))
    return o
end

"##;

/// Lua shared by the game-text item fixtures: `recordSpecItems()` runs PoB's own item spec
/// files with stand-ins for the test framework and returns every `{ raw, rarity, highQuality }`
/// that `ParseRaw` saw, sorted.
pub const SPEC_ITEMS_LUA: &str = r##"
function recordSpecItems()
-- PoB loads its unique and rare lists in a coroutine that advances a bit each frame. Finish it
-- first, so the specs always see the full lists (and the recorded texts don't vary by timing).
while main.onFrameFuncs and main.onFrameFuncs["LoadItems"] do main.onFrameFuncs["LoadItems"]() end
new("Item")
local itemClass = common.classes.Item
local realParseRaw = itemClass.ParseRaw
local recorded, seen = {}, {}
itemClass.ParseRaw = function(self, raw, rarity, highQuality)
    local key = raw .. "\0" .. tostring(rarity) .. "\0" .. tostring(highQuality)
    if not seen[key] then
        seen[key] = true
        recorded[#recorded + 1] = { raw = raw, rarity = rarity, highQuality = highQuality or false }
    end
    return realParseRaw(self, raw, rarity, highQuality)
end

-- Stand-ins for the busted test framework: run every test, ignore every assertion.
local realAssert = assert
local function sink() return setmetatable({}, { __index = function() return sink() end,
    __call = function(_, v) return v end }) end
local tests, befores, afters = {}, {}, {}
local env = setmetatable({
    describe = function(_, fn) fn() end,
    it = function(_, fn) tests[#tests + 1] = { fn = fn, before = { unpack(befores) }, after = { unpack(afters) } } end,
    pending = function() end,
    before_each = function(fn) befores[#befores + 1] = fn end,
    after_each = function(fn) afters[#afters + 1] = fn end,
    setup = function(fn) pcall(fn) end, teardown = function() end,
    assert = sink(),
}, { __index = _G })
local specs = { "TestItemParse", "TestItemMods", "TestFoulborn", "TestCompareBuySimilar",
    "TestItemCorruption", "TestClusterJewelGraphs", "TestClusterJewelPreview",
    "TestRadiusJewelStatDiff", "TestItemTools", "TestFlasks" }
-- The specs run with sorted `pairs` too: some of them write an item back with BuildRaw and
-- parse it again, and that text holds PoB's (order-dependent) choices.
pairs = sortedPairs
for _, name in ipairs(specs) do
    tests, befores, afters = {}, {}, {}
    local chunk = realAssert(loadfile("../spec/System/" .. name .. "_spec.lua"))
    setfenv(chunk, env)
    pcall(chunk)
    for _, t in ipairs(tests) do
        for _, b in ipairs(t.before) do pcall(b) end
        pcall(t.fn)
        for _, a in ipairs(t.after) do pcall(a) end
    end
end
pairs = realPairs
itemClass.ParseRaw = realParseRaw
newBuild()
    table.sort(recorded, function(a, b)
        if a.raw ~= b.raw then return a.raw < b.raw end
        return tostring(a.rarity) .. tostring(a.highQuality) < tostring(b.rarity) .. tostring(b.highQuality)
    end)
    return recorded
end
"##;

pub const ITEM_CRAFT_SETUP_LUA: &str = r##"
newBuild()
local tab = build.itemsTab
-- Only the screen needs the tooltip, and making it is slow.
tab.UpdateDisplayItemTooltip = function() end
local out = { types = data.itemBaseTypeList, bases = {}, groups = {}, lists = {}, cases = {} }
for ty, list in pairs(data.itemBaseLists) do
    out.bases[ty] = {}
    for i, b in ipairs(list) do out.bases[ty][i] = b.name end
end
-- Most lists and rows come back many times, so each is written once and used by its place.
local places = { groups = {}, lists = {} }
local function place(kind, key, value)
    if not places[kind][key] then
        table.insert(out[kind], value)
        places[kind][key] = #out[kind]
    end
    return places[kind][key]
end
local function listsNow()
    local lists = {}
    for i = 1, tab.displayItem.affixLimit do
        local rows = {}
        for r, g in ipairs(tab.controls["displayItemAffix" .. i].list) do
            if g ~= "None" then
                local mods = table.concat(g.modList, ",")
                local key = g.label .. "|" .. mods .. "|" .. tostring(g.haveRange ~= nil)
                rows[r - 1] = place("groups", key, { label = g.label, mods = mods, range = g.haveRange ~= nil })
            end
        end
        lists[i] = place("lists", table.concat(rows, ","), rows)
    end
    return lists
end
local n = 0
-- Chooses an affix in each of the first `count` places and records the item. With `label`, only
-- the row with that text is chosen, with the slider at `at`.
local function craft(case, count, label, at)
    n = n + 1
    local item = tab.displayItem
    case.raw = item:BuildRaw()
    case.lists = listsNow()
    case.picks = {}
    for i = 1, math.min(count, item.affixLimit) do
        local drop = tab.controls["displayItemAffix" .. i]
        local rows = #drop.list - 1
        if rows > 0 then
            local row = (n * 7 + i * 13) % rows + 1
            local value = ((n + i * 3) % 11) / 10
            if label then
                row, value = nil, at
                for r = 2, #drop.list do
                    if drop.list[r].label == label then row = r - 1 end
                end
            end
            if row then
                drop.slider.val = value
                drop.selIndex = row + 1
                drop.selFunc(drop.selIndex, drop.list[drop.selIndex])
                local affix = item[drop.outputTable][drop.outputIndex]
                case.picks[#case.picks + 1] = { place = i, row = row, value = value,
                    id = affix.modId, range = affix.range, slider = drop.slider.val }
            end
        end
    end
    case.crafted = item:BuildRaw()
    case.after = listsNow()
    out.cases[#out.cases + 1] = case
end
-- "Craft item..." with the popup's own controls.
local function create(ty, index, rarity)
    tab:CraftItem()
    local c = main.popups[1].controls
    c.rarity.selIndex = rarity
    c.title.buf = ""
    c.type.selIndex = ty
    c.base.list = data.itemBaseLists[data.itemBaseTypeList[ty]]
    c.base.selIndex = index
    c.save.onClick()
    return c.base.list[index].name
end
"##;

/// `buildState(b, r)`: writes what a build holds into the table `r`, in the shape of the Rust side's
/// `Build::to_json` (`build_load` and `character_import`).
pub const BUILD_STATE_LUA: &str = r##"
local function keys(t)
    local out = {}
    for k in pairs(t or {}) do out[#out + 1] = k end
    table.sort(out, function(a, b)
        if type(a) == type(b) and type(a) ~= "table" then return a < b end
        return tostring(a) < tostring(b)
    end)
    return out
end
local function strMap(t, f)
    local out = {}
    for _, k in ipairs(keys(t)) do out[tostring(k)] = f(t[k], k) end
    return out
end
function buildState(b, r)
    local td = b.timelessData or {}
    r.build = {
        level = b.characterLevel, levelAutoMode = b.characterLevelAutoMode, targetVersion = b.targetVersion,
        viewMode = b.viewMode, bandit = b.bandit, pantheonMajorGod = b.pantheonMajorGod,
        pantheonMinorGod = b.pantheonMinorGod, mainSocketGroup = b.mainSocketGroup, spectres = b.spectreList,
        timeless = {
            jewelTypeId = td.jewelType and td.jewelType.id, conquerorTypeId = td.conquerorType and td.conquerorType.id,
            devotionVariant1 = td.devotionVariant1, devotionVariant2 = td.devotionVariant2,
            jewelSocketId = td.jewelSocket and td.jewelSocket.id,
            fallbackWeightModeIdx = td.fallbackWeightMode and td.fallbackWeightMode.idx,
            socketFilter = td.socketFilter, socketAllocate = td.socketAllocate,
            socketFilterDistance = td.socketFilterDistance, searchList = td.searchList,
            searchListFallback = td.searchListFallback,
        },
    }
    local specs = {}
    for i, spec in ipairs(b.treeTab.specList) do
        specs[i] = {
            title = spec.title, treeVersion = spec.treeVersion, classId = spec.curClassId,
            ascendClassId = spec.curAscendClassId, secondaryAscendClassId = spec.curSecondaryAscendClassId,
            clusterHashFormatVersion = spec.clusterHashFormatVersion,
            nodes = keys(spec.allocNodes),
            masteryEffects = strMap(spec.masterySelections, function(v) return v end),
            jewels = strMap(spec.jewels, function(v) return v end),
            overrides = strMap(spec.hashOverrides, function(v) return v.dn end),
        }
    end
    r.tree = { activeSpec = b.treeTab.activeSpec, specs = specs }
    local items = {}
    for _, id in ipairs(b.itemsTab.itemOrderList) do
        local item = b.itemsTab.items[id]
        items[#items + 1] = { id = id, variant = item.variant, variantAlt = item.variantAlt,
            variantAlt2 = item.variantAlt2, variantAlt3 = item.variantAlt3, variantAlt4 = item.variantAlt4,
            variantAlt5 = item.variantAlt5, raw = item:BuildRaw() }
    end
    local sets = {}
    for _, id in ipairs(b.itemsTab.itemSetOrderList) do
        local set = b.itemsTab.itemSets[id]
        local slots, socketURLs = {}, {}
        for _, k in ipairs(keys(set)) do
            local v = set[k]
            if type(k) == "string" and type(v) == "table" then
                if (v.selItemId or 0) ~= 0 or v.active or (v.pbURL or "") ~= "" then
                    slots[k] = { selItemId = v.selItemId, active = v.active, pbURL = v.pbURL }
                end
            elseif type(k) == "number" then
                socketURLs[tostring(k)] = v.pbURL
            end
        end
        sets[#sets + 1] = { id = set.id, title = set.title, useSecondWeaponSet = set.useSecondWeaponSet,
            slots = slots, socketURLs = socketURLs }
    end
    r.items = { items = items, activeItemSet = b.itemsTab.activeItemSetId, itemSets = sets,
        showStatDifferences = b.itemsTab.showStatDifferences }
    local skillSets = {}
    for _, id in ipairs(b.skillsTab.skillSetOrderList) do
        local set = b.skillsTab.skillSets[id]
        local groups = {}
        for gi, g in ipairs(set.socketGroupList) do
            local gems = {}
            for _, gem in ipairs(g.gemList) do
                gems[#gems + 1] = { nameSpec = gem.nameSpec, gemId = gem.gemId, skillId = gem.skillId,
                    level = gem.level, quality = gem.quality, enabled = gem.enabled,
                    enableGlobal1 = gem.enableGlobal1, enableGlobal2 = gem.enableGlobal2, count = gem.count,
                    skillPart = gem.skillPart, skillPartCalcs = gem.skillPartCalcs,
                    skillStageCount = gem.skillStageCount, skillStageCountCalcs = gem.skillStageCountCalcs,
                    skillMineCount = gem.skillMineCount, skillMineCountCalcs = gem.skillMineCountCalcs,
                    skillMinion = gem.skillMinion, skillMinionCalcs = gem.skillMinionCalcs,
                    skillMinionItemSet = gem.skillMinionItemSet, skillMinionItemSetCalcs = gem.skillMinionItemSetCalcs,
                    skillMinionSkill = gem.skillMinionSkill, skillMinionSkillCalcs = gem.skillMinionSkillCalcs,
                    -- Which gems an "ambiguous" message names depends on hash order (Q23).
                    errMsg = gem.errMsg and (gem.errMsg:gsub(": matches .*", "")), color = gem.color,
                    reqLevel = gem.reqLevel, reqStr = gem.reqStr,
                    reqDex = gem.reqDex, reqInt = gem.reqInt }
            end
            groups[gi] = { enabled = g.enabled, includeInFullDPS = g.includeInFullDPS, groupCount = g.groupCount,
                label = g.label, slot = g.slot, source = g.source, mainActiveSkill = g.mainActiveSkill,
                mainActiveSkillCalcs = g.mainActiveSkillCalcs, imbuedSupport = g.imbuedSupport, gems = gems }
        end
        skillSets[#skillSets + 1] = { id = set.id, title = set.title, groups = groups }
    end
    r.skills = { activeSkillSet = b.skillsTab.activeSkillSetId, defaultGemLevel = b.skillsTab.defaultGemLevel,
        defaultGemQuality = b.skillsTab.defaultGemQuality, sortGemsByDPS = b.skillsTab.sortGemsByDPS,
        showSupportGemTypes = b.skillsTab.showSupportGemTypes, sortGemsByDPSField = b.skillsTab.sortGemsByDPSField,
        showLegacyGems = b.skillsTab.showLegacyGems, sets = skillSets }
    local configSets = {}
    local order = strMap(b.configTab.configSetOrderList, function(v) return v end)
    for _, id in ipairs(keys(b.configTab.configSets)) do
        local set = b.configTab.configSets[id]
        configSets[#configSets + 1] = { id = id, title = set.title,
            input = strMap(set.input, function(v) return v end),
            placeholder = strMap(set.placeholder, function(v) return v end),
            customMods = set.customModsList }
    end
    r.config = { activeConfigSet = b.configTab.activeConfigSetId, order = order, sets = configSets }
    -- The active set's mods (ConfigTab:BuildModList), with boss extra stats sorted (Q26).
    local function modsOf(list)
        local out = {}
        for j, m in ipairs(list or {}) do out[j] = m end
        local slots, extra = {}, {}
        for j, m in ipairs(out) do
            if m.source == "BossSkillAdditionalData" then slots[#slots + 1] = j; extra[#extra + 1] = m end
        end
        table.sort(extra, function(x, y) return x.name < y.name end)
        for k, j in ipairs(slots) do out[j] = extra[k] end
        return out
    end
    r.configMods = { mods = modsOf(b.configTab.modList), enemyMods = modsOf(b.configTab.enemyModList),
        enemyLevel = b.configTab.enemyLevel }
    r.notes = b.notesTab.controls.edit.buf
end
"##;

/// Build files PoB loads for the `build_load` fixture: committed builds only (never local or
/// pasted ones), as paths relative to the workspace root.
pub const BUILD_LOAD_DIRS: &[&str] = &[
    "crates/pob-build/tests/fixtures/load",
    "crates/pob-build/tests/fixtures/upstream_saved",
    "tests/corpus/hand",
];

/// The committed build files as a Lua list of `{ name, xml }`, set as the global `BUILD_FILES`.
pub fn set_build_files(vm: &UpstreamVm) -> Result<()> {
    set_build_files_from(vm, BUILD_LOAD_DIRS)
}

/// Like [`set_build_files`], with the build files of the given folders (in order, each sorted).
pub fn set_build_files_from(vm: &UpstreamVm, dirs: &[&str]) -> Result<()> {
    let root = pob_upstream::workspace_root();
    let lua = vm.lua();
    let files = lua.create_table()?;
    for dir in dirs {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(root.join(dir))
            .with_context(|| format!("reading {dir}"))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "xml"))
            .collect();
        paths.sort();
        for path in paths {
            let rel = format!("{dir}/{}", path.file_name().unwrap().to_string_lossy());
            let entry = lua.create_table()?;
            entry.set("name", rel)?;
            entry.set("xml", std::fs::read_to_string(&path)?)?;
            files.push(entry)?;
        }
    }
    lua.globals().set("BUILD_FILES", files)?;
    Ok(())
}

/// What `offence_skills` and `offence_supports` share: the outputs to keep, the Lua skill
/// functions to note, gem lookups, and `calcMain` (calculate a skill as the main skill).
pub const OFFENCE_PRELUDE_LUA: &str = r##"
newBuild()
local calcs = build.calcsTab.calcs
-- The outputs of the offence code ported so far (CalcOffence.lua up to "Skill duration").
local KEYS = {
    "ActiveTrapLimit", "ActiveMineLimit", "Repeats", "RepeatCount", "WeaponRange", "WeaponRangeMetre",
    "StrikeTargets", "ChainMax", "Chain", "ChainRemaining", "ProjectileCount", "BounceCount",
    "SplitCount", "ForkCountMax", "ForkedCount", "ForkRemaining", "PierceCount", "PiercedCount",
    "ProjectileSpeedMod", "ActiveTotemLimit", "AreaOfEffectMod", "AreaOfEffectRadius",
    "AreaOfEffectRadiusMetres", "AreaOfEffectModSecondary", "AreaOfEffectRadiusSecondary",
    "AreaOfEffectRadiusSecondaryMetres", "AreaOfEffectModTertiary", "AreaOfEffectRadiusTertiary",
    "AreaOfEffectRadiusTertiaryMetres", "SpeedModTertiary", "AuraEffectMod", "LifeReservedMod",
    "ManaReservedMod", "CurseEffectMod", "WarcryEffectMod", "LinkEffectMod", "HeraldBuffEffectMod",
    "TrapThrowingSpeed", "TrapThrowCount", "TrapThrowingTime", "TrapCooldown", "TrapTriggerRadius",
    "TrapTriggerRadiusMetre", "Cooldown", "StoredUses", "MineLayingSpeed", "MineThrowCount",
    "MineLayingTime", "MineDetonationRadius", "MineDetonationRadiusMetre", "MineAuraRadius",
    "MineAuraRadiusMetre", "TotemPlacementSpeed", "TotemPlacementTime", "TotemsSummoned",
    "TotemLife", "TotemLifeMod", "TotemEnergyShield", "TotemBlockChance", "TotemArmour",
    "WarcryCastTime", "CorpseLevel", "BaseCorpseLife", "CorpseLifeInc", "CorpseLife",
    "SealCooldown", "SealMax", "TimeMaxSeals",
    -- From "Skill duration" to the hands merged after the hit rate.
    "DurationMod", "Duration", "DurationSecondary", "DurationTertiary", "AuraDuration",
    "ReserveDuration", "SoulGainPreventionDuration", "TotemDurationMod", "TotemDuration",
    "ImpaleDurationMod", "ImpaleDuration", "DurationUptime", "DurationSecondaryUptime",
    "DurationTertiaryUptime", "AuraDurationUptime", "ManaCostRaw",
    "Accuracy", "AccuracyHitChance", "enemyBlockChance", "HitChance", "Time", "Speed",
    "TriggerTime", "CastRate", "TotemActionSpeed", "HitTime", "HitSpeed", "BrandTicks",
    "SustainableTrauma", "enemyHasSpellBlock",
    -- The damage passes: warcries, exerts, Pacts, Ruthless, Fist of War, crits, hit damage,
    -- leech instances, gain on hit and DPS.
    "QuantityMultiplier", "OffensiveWarcryEffect", "MaxOffensiveWarcryEffect",
    "TheoreticalOffensiveWarcryEffect", "TheoreticalMaxOffensiveWarcryEffect", "RallyingHitEffect",
    "AilmentWarcryEffect", "GlobalWarcryUptimeRatio", "ExertedAttackUptimeRatio",
    "CreateWarcryOffensiveCalcSection", "IntimidatingAvgDmg", "IntimidatingHitEffect",
    "IntimidatingMaxHitEffect", "RallyingAvgDmg", "RallyingMaxHitEffect", "ExertedAttackAvgDmg",
    "ExertedAttackHitEffect", "ExertedAttackMaxHitEffect", "ExertedAttackUptimeRatioCalculated",
    "CreatePactOffensiveCalcSection", "BeidatAdditionalProjectiles", "BeidatAdditionalBeamChains",
    "ChainMaxString", "BeidatAdditionalCascades", "KtashSoulRefundChance",
    "RuthlessBlowHitEffect", "RuthlessBlowAilmentEffect", "FistOfWarDamageEffect",
    "RuthlessBlowMaxCount", "RuthlessBlowChance", "RuthlessBlowHitMultiplier",
    "RuthlessBlowAilmentMultiplier", "FistOfWarCooldown", "FistOfWarDamageMultiplier",
    "FistOfWarUptimeRatio", "AvgFistOfWarDamage", "AvgFistOfWarDamageEffect",
    "MaxFistOfWarDamageEffect", "PreEffectiveCritChance", "CritChance", "CritMultiplier",
    "BonusCritDotMultiplier", "CritEffect", "PreBifurcateCritChance", "CritBifurcates",
    "ScaledDamageEffect", "TripleDamageChanceOnCrit", "TripleDamageChance", "TripleDamageEffect",
    "DoubleDamageChanceOnCrit", "DoubleDamageChance", "DoubleDamageEffect", "CullPercent",
    "CullMultiplier", "ReservationDpsMultiplier", "allMult", "DamageRolls", "CritDamageRolls",
    "impaleStoredHitAvg", "TotalMin", "TotalMax", "AverageHit", "AverageHitToMonsterLifePercentage",
    "AverageDamage", "AverageBurstHits", "AverageBurstDamage", "ShowBurst", "TotalDPS",
    "PvpAverageHit", "PvpAverageDamage", "PvpTotalDPS", "EnemyLifeRegen", "EnemyManaRegen",
    "EnemyEnergyShieldRegen",
}
for _, cry in ipairs({ "AncestralCry", "InfernalCry", "IntimidatingCry", "RallyingCry", "SeismicCry", "BattleMageCry" }) do
    for _, suffix in ipairs({ "Duration", "Cooldown", "CastTime", "Calculated" }) do
        KEYS[#KEYS + 1] = cry .. suffix
    end
end
for _, cry in ipairs({ "Ancestral", "Infernal", "Intimidating", "Rallying", "Seismic", "Battlemage" }) do
    KEYS[#KEYS + 1] = cry .. "UpTimeRatio"
end
for _, cry in ipairs({ "Ancestral", "Infernal", "Intimidating", "Rallying", "Seismic", "BattleCry" }) do
    KEYS[#KEYS + 1] = cry .. "ExertsCount"
end
for _, pact in ipairs({ "Beidat", "Ghorr", "Ktash", "Lycia" }) do
    for _, k in ipairs({ "PactOf" .. pact .. "Cooldown", "PactOf" .. pact .. "CastTime",
        "PactOf" .. pact .. "Calculated", pact .. "EmpoweredCount", pact .. "UpTimeRatio" }) do
        KEYS[#KEYS + 1] = k
    end
end
for _, t in ipairs({ "Physical", "Lightning", "Cold", "Fire", "Chaos" }) do
    for _, suffix in ipairs({ "MinBase", "MaxBase", "CritAverage", "HitAverage" }) do
        KEYS[#KEYS + 1] = t .. suffix
    end
end
for _, resource in ipairs({ "Life", "EnergyShield", "Mana" }) do
    for _, suffix in ipairs({ "Leech", "LeechInstant", "LeechInstantProportion", "LeechDuration",
        "LeechInstances", "LeechInstantRate", "OnHit", "OnHitRate", "OnKill",
        "LeechInstanceRate", "LeechRate", "LeechPerHit", "LeechGainRate", "LeechGainPerHit" }) do
        KEYS[#KEYS + 1] = resource .. suffix
    end
end
-- Ailments, knockback, stun and impale. Caustic and burning ground are left out: the skill
-- damage over time code after the ailments also sets them.
for _, ailment in ipairs({ "Bleed", "Poison", "Ignite", "Chill", "Freeze", "Shock", "Scorch", "Brittle", "Sap" }) do
    for _, suffix in ipairs({ "ChanceOnHit", "ChanceOnCrit", "Chance", "Duration", "EffectMod" }) do
        KEYS[#KEYS + 1] = ailment .. suffix
    end
end
for _, t in ipairs({ "Physical", "Lightning", "Cold", "Fire", "Chaos" }) do
    for _, ailment in ipairs({ "Bleed", "Poison", "Ignite" }) do
        KEYS[#KEYS + 1] = ailment .. t .. "Min"
        KEYS[#KEYS + 1] = ailment .. t .. "Max"
    end
end
for _, k in ipairs({
    "ChaosPoisonChance", "KnockbackChanceOnHit", "KnockbackChanceOnCrit", "KnockbackChance",
    "KnockbackDistance", "ImpaleChance", "ImpaleChanceOnCrit", "BleedStacksMax",
    "BleedStackPotential", "BleedRollAverage", "CritBleedDotMulti", "BleedDotMulti",
    "BleedEffMult", "BaseBleedDPS", "BleedDPS", "BleedStacks", "BleedDamage", "CritPoisonDotMulti",
    "PoisonDotMulti", "PoisonEffMult", "PoisonStacks", "PoisonDPS", "PoisonDamage",
    "TotalPoisonAverageDamage", "TotalPoisonDPS",
    "IgniteChancePerHit", "IgniteStacksMax", "IgniteStackPotential", "IgniteRollAverage",
    "CritIgniteDotMulti", "IgniteDotMulti", "IgniteTotalMin", "IgniteTotalMax", "IgniteEffMult",
    "IgniteDPS", "IgniteDamage", "TotalIgniteDPS",
    "ChillDurationMod", "ChillSourceEffect", "FreezeDurationMod", "EnemyStunThresholdMod",
    "EnemyStunDuration", "ImpaleStacksMax", "ImpaleStacks", "ImpaleStoredDamage", "ImpaleModifier",
}) do
    KEYS[#KEYS + 1] = k
end
-- Costs, upfront and per second. `ManaCostPayablePool` is left out until skills reserve mana
-- (perform's reservation).
for _, resource in ipairs({ "Mana", "Life", "ES", "Soul", "Rage", "ManaPercent", "LifePercent" }) do
    KEYS[#KEYS + 1] = resource .. "Cost"
    KEYS[#KEYS + 1] = resource .. "HasCost"
    KEYS[#KEYS + 1] = resource .. "PerSecondCost"
    KEYS[#KEYS + 1] = resource .. "PerSecondHasCost"
end
for _, resource in ipairs({ "ESPercent" }) do
    KEYS[#KEYS + 1] = resource .. "PerSecondCost"
    KEYS[#KEYS + 1] = resource .. "PerSecondHasCost"
end
-- The end of offence: decay, skill damage over time, ground effects, self hits, combined DPS.
for _, t in ipairs({ "Physical", "Lightning", "Cold", "Fire", "Chaos" }) do
    KEYS[#KEYS + 1] = t .. "Dot"
    KEYS[#KEYS + 1] = t .. "DotEffMult"
end
for _, k in ipairs({
    "DecayDPS", "DecayEffMult", "DecayDuration", "TotalDotInstance", "TotalDot",
    "TotalDotCalcSection", "BurningGroundDPS", "BurningGroundFromIgnite", "CausticGroundDPS",
    "CausticGroundFromPoison", "CorruptingBloodDPS", "SelfHitDamage", "CombinedDPS", "CombinedAvg",
    "CombinedAvgToMonsterLife", "WithDotDPS", "WithPoisonDPS", "WithIgniteDPS", "WithBleedDPS",
    "WithImpaleDPS", "ImpaleDPS", "TotalDotDPS", "showTotalDotDPS", "CullingDPS", "ReservationDPS",
    -- Set by Forbidden Rite's Lua function; kept to pin that it never reaches SelfHitDamage.
    "FRDamageTaken",
    -- Set by other skills' Lua functions.
    "OverlapChance", "SmallExplosionsPerTrap", "AverageActiveTraps", "WavePulseRate",
    "PulsesPerTrap", "NormalHitsPerCast", "SkillDPSMultiplier", "KineticFusilladeAvgMoreMult",
    "KineticFusilladeMaxEffectiveAPS", "MaxExplosiveArrowFuseCalculated", "ExplodeChance",
}) do
    KEYS[#KEYS + 1] = k
end
-- The skill functions written in Lua that offence runs (the port has each by hand).
local FUNCS = { "initialFunc", "preSkillTypeFunc", "preDamageFunc", "postCritFunc", "preDotFunc", "explosiveArrowFunc" }
local gemFor = {}
for gemId, gem in pairs(data.gems) do
    if not gemFor[gem.grantedEffectId] or gemId < gemFor[gem.grantedEffectId] then gemFor[gem.grantedEffectId] = gemId end
end
-- A level 20 skill effect for a skill id, from its gem when it has one.
local function effectFor(id)
    local gemData = gemFor[id] and data.gems[gemFor[id]]
    local src = { level = 20, quality = 0, enabled = true }
    return { grantedEffect = data.skills[id], level = 20, quality = 0, srcInstance = src, gemData = gemData }
end
-- The Lua skill functions a skill has.
local function funcsOf(ge)
    local funcs = {}
    for _, f in ipairs(FUNCS) do if ge[f] then funcs[#funcs + 1] = f end end
    return funcs
end
-- The recorded outputs of an output table: the keys above, and each hand's.
local function keep(output)
    local out = {}
    for _, k in ipairs(KEYS) do
        local v = output[k]
        if type(v) == "number" or type(v) == "boolean" then out[k] = v end
        -- Attacks keep each hand's values too, as "MainHand.<key>" and "OffHand.<key>".
        for _, hand in ipairs({ "MainHand", "OffHand" }) do
            local t = output[hand]
            local hv = t and t[k]
            if type(hv) == "number" or type(hv) == "boolean" then out[hand .. "." .. k] = hv end
        end
    end
    return out
end
-- Makes `skill` the main and only skill of `env`, runs `perform`, and returns the recorded
-- outputs, whether `calcs.triggers` changed the skill's trigger data, and the recorded outputs
-- of the skill's minion (if it has one).
local function calcMain(env, skill)
    env.player.mainSkill = skill
    env.player.activeSkillList = { skill }
    -- What `calcs.triggers` (run inside `perform`, not ported yet) may change.
    local TRIGGER_DATA = { "triggered", "triggerRate", "triggerTime", "hitTimeOverride", "hitTimeMultiplier" }
    local before = {}
    for _, k in ipairs(TRIGGER_DATA) do before[k] = skill.skillData[k] end
    local triggers = false
    local function compare()
        for _, k in ipairs(TRIGGER_DATA) do
            if skill.skillData[k] ~= before[k] then triggers = true end
        end
    end
    -- Compared when offence starts on the skill, after `calcs.triggers`: the skill's own Lua
    -- functions inside offence also set `hitTimeOverride` and the like.
    local offence, compared = calcs.offence, false
    calcs.offence = function(e, actor, activeSkill)
        if activeSkill == skill and not compared then
            compared = true
            compare()
        end
        return offence(e, actor, activeSkill)
    end
    local ok, err = pcall(calcs.perform, env)
    calcs.offence = offence
    if not ok then error(err, 0) end
    if not compared then compare() end
    return keep(env.player.output), triggers, env.minion and keep(env.minion.output) or nil
end
"##;

/// Defines `sortPairsOf(f)`: from then on, `pairs` goes through string keys in order in PoB's
/// function `f` (and in its whole file, if that has a local `pairs`). LuaJIT's own order changes
/// from run to run, and so would the lists PoB makes with it.
pub const SORTED_PAIRS_LUA: &str = r##"
local function sortedPairs(t)
    local keys, plain = {}, true
    for k in pairs(t) do
        keys[#keys + 1] = k
        plain = plain and type(k) == "string"
    end
    if not plain then return pairs(t) end
    table.sort(keys)
    local i = 0
    return function()
        i = i + 1
        if keys[i] ~= nil then return keys[i], t[keys[i]] end
    end
end
local function sortPairsOf(f)
    for i = 1, 255 do
        local name = debug.getupvalue(f, i)
        -- No local one: the function gets globals of its own, with this `pairs`.
        if not name then
            return setfenv(f, setmetatable({ pairs = sortedPairs }, { __index = _G, __newindex = _G }))
        end
        if name == "pairs" then return debug.setupvalue(f, i, sortedPairs) end
    end
end
"##;
