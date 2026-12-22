//! PoB's state after loading each committed build file: build attributes, tree specs, items
//! and item sets, skill sets (after gem processing), config sets and notes.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files(vm)?;
    let raw: Table = vm.eval("build load fixture", BUILD_LOAD_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  build load fixture: {} builds", v["builds"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-build/tests/fixtures/build_load.json.gz".into(), v)])
}

const BUILD_LOAD_LUA: &str = r##"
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
local builds = {}
-- Calc setup changes the loaded state (it syncs socket groups for item-granted skills), so the
-- state is captured at the first calc pass, right after the loaders and their post-load steps.
local CalcsTab = common.classes.CalcsTab
local buildOutput = CalcsTab.BuildOutput
local dump
CalcsTab.BuildOutput = function(self, ...)
    if dump then dump(); dump = nil end
    return buildOutput(self, ...)
end
for _, file in ipairs(BUILD_FILES) do
    local r = { file = file.name }
    dump = function()
    local b = build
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
    -- Old (2.6) builds ask whether to convert them; accept, like the Rust loader does.
    __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
    runCallback("OnFrame")
    if dump then error("no calc pass while loading " .. file.name) end
    builds[#builds + 1] = r
end
CalcsTab.BuildOutput = buildOutput
return { builds = builds }
"##;
