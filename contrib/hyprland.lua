-- What Hyprland needs for isle: the start, the shortcuts, and a few settings.
--
-- Load it at the end of ~/.config/hypr/hyprland.lua, which `isle setup` does:
--
--     dofile("/usr/share/isle/hyprland.lua")
--
-- It takes the keys below, also if you have bound them to something else. To
-- choose others, see [keys] in ~/.config/isle/config.toml. What cannot be there
-- goes before that line. All of it is optional:
--
--     isle = {
--         path = "/opt/isle/bin/isle",  -- if it is somewhere else
--         start = false,                -- you start isle yourself
--     }

local own = type(isle) == "table" and isle or {}

-- Hyprland may not have ~/.local/bin in its PATH.
local path = os.getenv("HOME") .. "/.local/bin/isle"
local file = io.open(path)
if file then file:close() else path = "isle" end
path = own.path or path

-- The help of isle (SUPER + /) finds the keys by their description.
local defaults = {
    { "apps", "SUPER + SPACE", "SUPER + R" },
    { "pdf", "SUPER + SHIFT + P" },
    { "projects", "SUPER + G" },
    { "clipboard", "SUPER + SHIFT + V" },
    { "panel", "SUPER + I" },
    { "music", "SUPER + N" },
    { "sound", "SUPER + A" },
    { "time", "SUPER + T" },
    { "timer", "SUPER + SHIFT + T" },
    { "system", "SUPER + Y" },
    { "load", "SUPER + W" },
    { "inbox" },
    { "peek", "SUPER + B" },
    { "open", "SUPER + O" },
    { "dismiss", "SUPER + X" },
    { "clear" },
    { "dnd", "SUPER + D" },
    { "mute" },
    { "mic" },
    { "keys", "SUPER + slash" },
    -- Also works on the lock screen, in case that it crashed.
    { "lock", "SUPER + SHIFT + L" },
    { "restart", "SUPER + SHIFT + W" },
}

-- The keys from config.toml: a command on each line, then its keys after tab
-- stops. They may also be in the table above, as in the first version of this.
local chosen = {}
local answer = io.popen(path .. " bindings 2>/dev/null")
if answer then
    for line in answer:lines() do
        local command, rest = line:match("^([^\t]+)(.*)$")
        if command then
            local keys = {}
            for key in rest:gmatch("[^\t]+") do keys[#keys + 1] = key end
            chosen[command] = #keys > 0 and keys or false
        end
    end
    answer:close()
end
for command, keys in pairs(own.keys or {}) do
    chosen[command] = type(keys) == "string" and { keys } or keys
end
if own.media ~= nil then chosen.media = own.media end

-- All others are tabs of your own.
local known = { media = true, urgent = true, hold = true }
for _, default in ipairs(defaults) do known[default[1]] = true end
local tabs = {}
for command in pairs(chosen) do
    if not known[command] then tabs[#tabs + 1] = command end
end
table.sort(tabs)
for _, tab in ipairs(tabs) do defaults[#defaults + 1] = { tab } end

local function bind(key, action, options)
    hl.unbind(key)
    hl.bind(key, action, options)
end

for _, default in ipairs(defaults) do
    local command = default[1]
    local keys = chosen[command]
    if keys == nil or keys == true then keys = { table.unpack(default, 2) } end
    -- A tab may be called anything, and this is for the shell.
    local line = path .. " '" .. command:gsub("'", "'\\''") .. "'"
    for _, key in ipairs(keys or {}) do
        bind(key, hl.dsp.exec_cmd(line), { description = "isle " .. command, locked = command == "lock" })
    end
end

if chosen.media ~= false then
    local held = { locked = true, repeating = true }
    local function media(key, command, options)
        bind(key, hl.dsp.exec_cmd(path .. " " .. command), options)
    end
    media("XF86AudioRaiseVolume", "vol +5", held)
    media("XF86AudioLowerVolume", "vol -5", held)
    media("SHIFT + XF86AudioRaiseVolume", "vol +1", held)
    media("SHIFT + XF86AudioLowerVolume", "vol -1", held)
    media("XF86AudioMute", "mute", { locked = true })
    media("XF86AudioMicMute", "mic", { locked = true })
    media("XF86MonBrightnessUp", "light +5", held)
    media("XF86MonBrightnessDown", "light -5", held)
    media("SHIFT + XF86MonBrightnessUp", "light +1", held)
    media("SHIFT + XF86MonBrightnessDown", "light -1", held)
end

-- The window that wants attention, or else the last one.
if chosen.urgent ~= false then
    local keys = type(chosen.urgent) == "table" and chosen.urgent or { "SUPER + U" }
    for _, key in ipairs(keys) do
        bind(key, hl.dsp.focus({ urgent_or_last = true }))
    end
end

-- Holding SUPER shows the workspaces. With another key it is a shortcut
-- instead. isle hears that there was one, but not which.
if chosen.hold ~= false then
    -- What the key is called on both sides of the keyboard, and its codes there.
    local all = {
        SUPER = { "SUPER_L", "SUPER_R", 133, 134 },
        ALT = { "ALT_L", "ALT_R", 64, 108 },
        CTRL = { "CONTROL_L", "CONTROL_R", 37, 105 },
    }
    local mod = type(chosen.hold) == "table" and chosen.hold[1]:upper()
    if not all[mod] then mod = "SUPER" end
    local left, right, left_code, right_code = table.unpack(all[mod])
    for _, key in ipairs({ left, right }) do
        hl.bind(key, hl.dsp.event("isle hold"), { non_consuming = true, description = "isle hold" })
        hl.bind(mod .. " + " .. key, hl.dsp.event("isle release"),
            { release = true, non_consuming = true, transparent = true, ignore_mods = true })
    end
    local pass = { non_consuming = true, transparent = true }
    hl.bind(mod .. " + mouse:272", hl.dsp.event("isle combo"), pass)
    hl.bind(mod .. " + mouse:273", hl.dsp.event("isle combo"), pass)
    local down = {}
    hl.on("input.keyboard.key", function(key, _, state)
        if key == left_code or key == right_code then
            down[key] = state ~= 0 or nil
        elseif next(down) and state == 1 then
            hl.dispatch(hl.dsp.event("isle combo"))
        end
    end)
end

hl.config({
    misc = {
        -- A lock screen that crashed can be started again. Without this, only a
        -- text console helps.
        allow_session_lock_restore = true,
    },
})

-- isle animates itself.
hl.layer_rule({ name = "isle", match = { namespace = "^isle.*$" }, no_anim = true })

if own.start ~= false then
    hl.on("hyprland.start", function()
        hl.exec_cmd(path)
    end)
end
