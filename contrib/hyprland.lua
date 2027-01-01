-- What Hyprland needs for isle: the start, the shortcuts, and a few settings.
--
-- Load it at the end of ~/.config/hypr/hyprland.lua:
--
--     dofile("/usr/share/isle/hyprland.lua")
--
-- It takes the keys below, also if you have bound them to something else. To
-- choose others, say so before that line. Everything here is optional:
--
--     isle = {
--         path = "/opt/isle/bin/isle",       -- if it is somewhere else
--         start = false,                     -- you start isle yourself
--         media = false,                     -- leave volume and brightness keys alone
--         keys = {
--             apps = "SUPER + SPACE",        -- another key
--             time = { "SUPER + T", "F9" },  -- several
--             load = false,                  -- none
--         },
--     }

local own = type(isle) == "table" and isle or {}
local chosen = own.keys or {}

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
    { "system", "SUPER + Y" },
    { "load", "SUPER + W" },
    { "peek", "SUPER + B" },
    { "timer", "SUPER + SHIFT + T" },
    { "open", "SUPER + O" },
    { "dismiss", "SUPER + X" },
    { "dnd", "SUPER + D" },
    { "keys", "SUPER + slash" },
    -- Also works on the lock screen, in case that it crashed.
    { "lock", "SUPER + SHIFT + L" },
    { "restart", "SUPER + SHIFT + W" },
}

local function bind(key, line, options)
    hl.unbind(key)
    hl.bind(key, hl.dsp.exec_cmd(line), options)
end

for _, default in ipairs(defaults) do
    local command = default[1]
    local keys = chosen[command]
    if keys == nil then
        keys = { table.unpack(default, 2) }
    elseif type(keys) == "string" then
        keys = { keys }
    end
    local line = path .. " " .. command
    if command == "restart" then
        line = "pkill -x isle; sleep 0.2; exec " .. path
    end
    for _, key in ipairs(keys or {}) do
        bind(key, line, { description = "isle " .. command, locked = command == "lock" })
    end
end

if own.media ~= false then
    local held = { locked = true, repeating = true }
    bind("XF86AudioRaiseVolume", path .. " vol +5", held)
    bind("XF86AudioLowerVolume", path .. " vol -5", held)
    bind("SHIFT + XF86AudioRaiseVolume", path .. " vol +1", held)
    bind("SHIFT + XF86AudioLowerVolume", path .. " vol -1", held)
    bind("XF86AudioMute", path .. " mute", { locked = true })
    bind("XF86AudioMicMute", path .. " mic", { locked = true })
    bind("XF86MonBrightnessUp", path .. " light +5", held)
    bind("XF86MonBrightnessDown", path .. " light -5", held)
    bind("SHIFT + XF86MonBrightnessUp", path .. " light +1", held)
    bind("SHIFT + XF86MonBrightnessDown", path .. " light -1", held)
end

-- The window that wants attention, or else the last one.
if chosen.urgent ~= false then
    local key = chosen.urgent or "SUPER + U"
    hl.unbind(key)
    hl.bind(key, hl.dsp.focus({ urgent_or_last = true }))
end

-- Holding SUPER shows the workspaces. With another key it is a shortcut
-- instead. isle hears that there was one, but not which.
if chosen.hold ~= false then
    local pass = { non_consuming = true, transparent = true }
    hl.bind("SUPER_L", hl.dsp.event("isle hold"), { non_consuming = true, description = "isle hold" })
    hl.bind("SUPER + SUPER_L", hl.dsp.event("isle release"),
        { release = true, non_consuming = true, transparent = true, ignore_mods = true })
    hl.bind("SUPER + mouse:272", hl.dsp.event("isle combo"), pass)
    hl.bind("SUPER + mouse:273", hl.dsp.event("isle combo"), pass)
    local down = false
    hl.on("input.keyboard.key", function(key, _, state)
        if key == 133 then -- SUPER_L
            down = state ~= 0
        elseif down and state == 1 then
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
