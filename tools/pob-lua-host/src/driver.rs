//! Lua snippets that boot Path of Building (PoB) headless, run in order by `UpstreamVm::boot`.
//!
//! These replace PoB's own `HeadlessWrapper.lua`, so we can install real host functions (see
//! `host.rs`) between loading the SimpleGraphic stubs and loading `Launch.lua`. Keep them in sync
//! with PoB's `src/HeadlessWrapper.lua` when the pin moves. The `r##"..."##` raw strings hold Lua
//! code verbatim, so quotes and backslashes need no escaping.

/// Stage 1: module path, sandboxing, SimpleGraphic stubs and callback plumbing.
///
/// Mirrors the first part of `HeadlessWrapper.lua`.
pub const STAGE1_STUBS: &str = r##"
package.path = "../runtime/lua/?.lua;../runtime/lua/?/init.lua;" .. package.path

-- Hardening (docs/10-security.md): upstream never spawns processes or loads native modules in
-- headless mode, so remove those capabilities before any build data is processed.
os.execute = nil
io.popen = nil
package.loadlib = nil
package.cpath = ""

-- Standalone `luajit` defines `arg` (script args); upstream Main.lua reads arg[1] as an import link.
arg = { [0] = "HeadlessWrapper.lua" }

-- Standalone `luajit` skips a leading `#` line (Launch.lua starts with "#@ SimpleGraphic"), but
-- loadfile/dofile in an embedded VM do not. Comment it out instead of removing it, so line numbers
-- in error messages still match the file.
do
    local function readChunk(path)
        local f, err = io.open(path, "rb")
        if not f then return nil, err end
        local text = f:read("*a")
        f:close()
        if text:sub(1, 1) == "#" then
            text = "--" .. text
        end
        return text
    end
    function loadfile(path)
        local text, err = readChunk(path)
        if not text then return nil, "cannot open " .. tostring(path) .. ": " .. tostring(err) end
        return loadstring(text, "@" .. path)
    end
    function dofile(path)
        local func, err = loadfile(path)
        if not func then error(err, 2) end
        return func()
    end
end

-- On Windows, `require("Modules.Calcs")` loads the file as `.\Modules\Calcs.lua`. The exporter finds
-- functions by the name of their file, so load it as `./Modules/Calcs.lua`, as on other systems.
if package.config:sub(1, 1) == "\\" then
    package.path = package.path:gsub("\\", "/")
    -- The second loader is the one for Lua files.
    package.loaders[2] = function(name)
        local tried = ""
        for template in package.path:gmatch("[^;]+") do
            local path = template:gsub("%?", (name:gsub("%.", "/")))
            local file = io.open(path, "rb")
            if file then
                file:close()
                return assert(loadfile(path))
            end
            tried = tried .. "\n\tno file '" .. path .. "'"
        end
        return tried
    end
end

dofile("_SimpleGraphic.def.lua")

function GetVirtualScreenSize()
    return 1920, 1080
end

__callbackTable__ = { }

function runCallback(name, ...)
    if __callbackTable__[name] then
        return __callbackTable__[name](...)
    elseif __mainObject__ and __mainObject__[name] then
        return __mainObject__[name](__mainObject__, ...)
    end
end

local l_require = require
function require(name)
    -- Same hack as upstream HeadlessWrapper: no network library in headless mode.
    if name == "lcurl.safe" then
        return
    end
    return l_require(name)
end
"##;

/// Stage 2, run after the Rust host functions are installed: Lua shims that wrap Rust helpers.
///
/// Adds `PCall` with tracebacks, `NewFileSearch` and a minimal `lua-utf8` module.
pub const STAGE2_SHIMS: &str = r##"
-- PCall with a traceback (upstream's stub drops it), same return convention.
function PCall(func, ...)
    local ret = { xpcall(func, debug.traceback, ...) }
    if ret[1] then
        table.remove(ret, 1)
        return nil, unpack(ret)
    else
        return ret[2]
    end
end

-- SimpleGraphic file search handle over the Rust directory lister.
function NewFileSearch(spec, findDirectories)
    local list = __pob_list_files(spec, findDirectories and true or false)
    if #list == 0 then
        return nil
    end
    local handle = { index = 1, list = list }
    function handle:NextFile()
        self.index = self.index + 1
        return self.list[self.index] ~= nil
    end
    function handle:GetFileName() return self.list[self.index].name end
    function handle:GetFileSize() return self.list[self.index].size end
    function handle:GetFileModifiedTime() return self.list[self.index].mtime end
    return handle
end

-- Minimal `lua-utf8` module. Upstream uses it only for thousands separators in number display
-- (Common.lua formatNumSep) and in the text edit control, neither of which affects calc output.
-- `reverse` is UTF-8 aware; the pattern functions fall back to byte-based string.* versions.
package.preload["lua-utf8"] = function()
    local utf8 = { }
    local charPattern = "[%z\1-\127\194-\244][\128-\191]*"
    function utf8.reverse(s)
        local chars = { }
        for ch in s:gmatch(charPattern) do
            table.insert(chars, 1, ch)
        end
        return table.concat(chars)
    end
    function utf8.next(s, i)
        i = i or 0
        local start = i + 1
        if start > #s then return nil end
        local _, finish = s:find(charPattern, start)
        return finish + 1, s:sub(start, finish)
    end
    utf8.find = string.find
    utf8.gsub = string.gsub
    utf8.match = string.match
    utf8.sub = string.sub
    utf8.len = function(s) local n = 0 for _ in s:gmatch(charPattern) do n = n + 1 end return n end
    utf8.charpattern = charPattern
    return utf8
end
"##;

/// Stage 3: launch the app and define the `newBuild` and `loadBuildFromXML` helpers.
///
/// Mirrors the rest of `HeadlessWrapper.lua`.
pub const STAGE3_LAUNCH: &str = r##"
dofile("Launch.lua")

-- Unlike upstream CI, keep ModCache enabled so parsing matches what users get.
__mainObject__.continuousIntegrationMode = nil

runCallback("OnInit")
runCallback("OnFrame")

if __mainObject__.promptMsg then
    error("upstream failed to start: " .. tostring(__mainObject__.promptMsg))
end

build = __mainObject__.main.modes["BUILD"]

function newBuild()
    __mainObject__.main:SetMode("BUILD", false, "Help, I'm stuck in Path of Building!")
    runCallback("OnFrame")
end

function loadBuildFromXML(xmlText, name)
    __mainObject__.main:SetMode("BUILD", false, name or "", xmlText)
    runCallback("OnFrame")
end
"##;
