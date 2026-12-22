//! Jewels in the tree's sockets as PoB shows them: which jewel fits which socket, the tooltip of
//! each socket, the picture of a socketed jewel, and the rings drawn around it.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files_from;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("tree sockets fixture", TREE_SOCKETS_LUA)?;
    let v = json::table_to_json(&raw)?;
    let count = |key: &str| v[key].as_array().map_or(0, Vec::len);
    eprintln!("  tree sockets fixture: {} fits, {} sockets", count("fits"), count("sockets"));
    Ok(vec![("crates/pob-calc/tests/fixtures/tree_sockets.json.gz".into(), v)])
}

const TREE_SOCKETS_LUA: &str = r##"
local wanted = { ["06"] = true, ["10"] = true, ["71"] = true, ["76"] = true, ["77"] = true,
    ["78"] = true, ["79"] = true, ["80"] = true, ["81"] = true, ["85"] = true }
local function load(file)
    __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
    runCallback("OnFrame")
    while main.popups[1] do main:ClosePopup() end
end
local function socketIds()
    local ids = {}
    for id, node in pairs(build.spec.nodes) do
        if node.type == "Socket" then ids[#ids + 1] = id end
    end
    table.sort(ids)
    return ids
end

local sockets, fits, treeVersion, socketCount = {}, {}, nil, 0
for _, file in ipairs(BUILD_FILES) do
    if wanted[file.name:match("([^/]+)$"):sub(1, 2)] then
        load(file)
        local view = build.treeTab.viewer
        -- The pictures drawn: PoB's names for the handles, and the sizes in tree units.
        local names = { [view.ring] = "ring" }
        for field, value in pairs(view) do
            if type(value) == "table" and value ~= view.ring then names[value] = names[value] or field end
        end
        local port = { x = 0, y = 0, width = 1000, height = 1000 }
        view.zoom, view.zoomX, view.zoomY = 1, 0, 0
        local scale = 1000 / build.spec.tree.size
        local drawn, hovered, colour = {}, {}, nil
        view.DrawImageRotated = function(_, handle, x, y, width)
            drawn[#drawn + 1] = { art = names[handle], x = x, y = y, radius = width / 2 / scale }
        end
        local drawImage, setColour, cursor = DrawImage, SetDrawColor, GetCursorPos
        for _, id in ipairs(socketIds()) do
            local node = build.spec.nodes[id]
            local slot, jewel = build.itemsTab:GetSocketAndJewelForNodeID(id)
            local case = { file = file.name, id = id, alloc = node.alloc and true or false,
                jewel = node.alloc and jewel and jewel.id or nil, distance = node.distanceToClassStart or 0 }
            local tooltip = new("Tooltip"):Tooltip()
            view:AddNodeName(tooltip, node, build)
            case.lines = {}
            for _, line in ipairs(tooltip.lines) do
                if line.text and line.text:match("Can support") then case.lines[#case.lines + 1] = line.text end
            end
            if node.alloc and jewel then
                local alt = node.expansionJewel and jewel.base.subType ~= "Blightcore"
                case.art = view:GetJewelSocketOverlay(jewel, alt)
            end
            -- The tree drawn with the pointer on this socket.
            wipeTable(drawn)
            hovered = {}
            local sx, sy = node.x * scale + 500, node.y * scale + 500
            GetCursorPos = function() return sx, sy end
            SetDrawColor = function(c, g, b) colour = c end
            DrawImage = function(handle, x, y, width)
                if handle == view.ring then hovered[#hovered + 1] = { colour = colour, radius = width / 2 / scale } end
            end
            view:Draw(build, port, {})
            GetCursorPos, SetDrawColor, DrawImage = cursor, setColour, drawImage
            case.hover = hovered
            -- The jewel's own ring: around the socket, or a keystone (Impossible Escape).
            case.rings = {}
            for _, d in ipairs(drawn) do
                local own = math.abs(d.x - sx) < 1e-6 and math.abs(d.y - sy) < 1e-6
                if own then case.rings[#case.rings + 1] = { art = d.art, radius = d.radius } end
            end
            sockets[#sockets + 1] = case
        end
        -- Every jewel base in every socket of the latest tree.
        if file.name:match("/06") then
            local bases = {}
            for name, base in pairs(data.itemBases) do
                if base.type == "Jewel" then bases[#bases + 1] = name end
            end
            table.sort(bases)
            local ids = {}
            for id in pairs(build.itemsTab.sockets) do ids[#ids + 1] = id end
            table.sort(ids)
            for _, name in ipairs(bases) do
                local item = new("Item"):Item("Rarity: NORMAL\n" .. name)
                local fit = { base = name, sockets = {} }
                for _, id in ipairs(ids) do
                    if build.itemsTab:IsItemValidForSlot(item, "Jewel " .. id) then
                        fit.sockets[#fit.sockets + 1] = id
                    end
                end
                fits[#fits + 1] = fit
                treeVersion, socketCount = build.spec.treeVersion, #ids
            end
        end
    end
end
return { sockets = sockets, fits = fits, treeVersion = treeVersion, socketCount = socketCount }
"##;
