--!nonstrict
-- VIbeStation5: emulators on the living-room console, full screen.
--
-- Pick an emulator's tile on the console, or press Delete for the menu. Pick an emulator, then one of your games:
-- the plugin (plugins/vibestation5.asi) runs it full screen with your
-- controller. L3+R3 (or Escape) opens the emulator menu, to leave it.
--
-- Your games go in VIbeStation5\roms\<system>\, BIOS files in
-- VIbeStation5\system\, the cores in VIbeStation5\cores\ (next to VISE's
-- plugins folder). VIbeStation5 ships no games and no BIOS.
--
-- Needs `enable_overlay = true` in vise.ini.

local CMD = "vibestation5:cmd"
local MENU_KEY = "DELETE" -- not F9: the stat counter has it
-- Development: F5 starts a clean VISE native trace, F6 saves it to
-- VIbeStation5\traces\ and stops it (vise.ini needs a [tracer] section;
-- with `enabled = false` the game runs at full speed until F5).
local TRACE_START_KEY = "F5"
local TRACE_SAVE_KEY = "F6"
local FONT = "vibestation5/Inter.ttf"

local function log(text: string)
    vise.log("VIbeStation5: " .. text)
end

local catalog = nil -- { root, emulators = { { emulator, core_present, missing_bios, game_count, roms_folder } } }
local games_by_id: { [string]: { string } } = {} -- on-demand title lists per emulator id
local about_by_id: { [string]: { string } } = {} -- what the player wrote about each game
local menu_open = false
local menu_from_console = false
local playing_on_tv = false
local display_mode = "tv_crisp" -- "tv_crisp" | "tv_world" | "fullscreen"
local fill_screen = false
local TV_ROM_ROWS = 6
local console_open = false
local tv_emu_idx: number? = nil -- 1..#emulators when browsing emulators on the TV screen
local play_opt_handle = 0
local console_group_handle = 0
local play_opt_halted = false
local group_halted = false
local game_audio_muted = false
local emu_pause_open = false
local emu_pause_sel = 1 -- 1 = Resume, 2 = Save State, 3 = Load State, 4 = Display, 5 = Exit
local emu_pause_slot = 1 -- 1..5 savestate slot
local emu_state_slots = { false, false, false, false, false }
local emu_pause_status: { ok: boolean, text: string }? = nil
local controls_open = false
local controls_listening = false
local CONSOLE_LABEL_HASH = 0x38B6AFDA
local console_label_overridden = false
local level = "emulators" -- or "games"
local sel_emu = 1
local sel_game = 1
local scroll = 0
local playing = nil -- the state the plugin last sent: { state, id, title, message, ... }
local notice = nil -- { text, until }
local clock = 0.0

local function send(cmd)
    vise.events.emit(CMD, cmd)
end

local function say(text: string, seconds: number?)
    notice = { text = text, ["until"] = clock + (seconds or 6.0) }
end

local function set_play_interaction_halted(halted: boolean)
    if not vise.native.available() or play_opt_handle == 0 then
        return
    end
    if halted and not play_opt_halted then
        pcall(vise.native.call, "PLAYER::_HALT_INTERACTION", "u32->", play_opt_handle)
        play_opt_halted = true
    elseif not halted and play_opt_halted then
        pcall(vise.native.call, "PLAYER::_GRANT_INTERACTION", "u32->", play_opt_handle)
        play_opt_halted = false
    end
end

local function set_group_halted(halted: boolean)
    if not vise.native.available() or console_group_handle == 0 then
        return
    end
    if halted and not group_halted then
        pcall(vise.native.call, "PLAYER::_HALT_INTERACTION_GROUP", "u32->", console_group_handle)
        group_halted = true
    elseif not halted and group_halted then
        pcall(vise.native.call, "PLAYER::_GRANT_INTERACTION_GROUP", "u32->", console_group_handle)
        group_halted = false
    end
end

local function set_game_audio_muted(muted: boolean)
    if not vise.native.available() then
        return
    end
    if muted and not game_audio_muted then
        pcall(vise.native.call, "GRAPHICS::SET_BINK_MOVIE_VOLUME", "i32,f32->", 0, 0.0)
        game_audio_muted = true
    elseif not muted and game_audio_muted then
        game_audio_muted = false
    end
end

local function set_console_label(text: string?)
    if not vise.native.available() then
        return
    end
    if text ~= nil and #text > 0 then
        local buf = buffer.create(#text + 1)
        buffer.writestring(buf, 0, text)
        buffer.writeu8(buf, #text, 0)
        pcall(vise.native.call, "VISE::_SET_TEXT_LABEL", "u32,buf->b", CONSOLE_LABEL_HASH, buf)
        console_label_overridden = true
    elseif console_label_overridden then
        pcall(vise.native.call, "VISE::_CLEAR_TEXT_LABEL", "u32->b", CONSOLE_LABEL_HASH)
        console_label_overridden = false
    end
end

local function sync_console_label()
    if console_open and tv_emu_idx ~= nil then
        local list = if catalog ~= nil and catalog.emulators ~= nil then catalog.emulators else {}
        local e = list[tv_emu_idx :: number]
        if e ~= nil then
            set_console_label("CONSOLE (" .. string.upper(e.emulator.title) .. ")")
            return
        end
    end
    set_console_label(nil)
end

vise.events.on("vibestation5:catalog", function(c)
    catalog = c
    if catalog ~= nil and catalog.emulators ~= nil then
        sel_emu = math.clamp(sel_emu, 1, math.max(#catalog.emulators, 1))
    end
    sync_console_label()
end)

vise.events.on("vibestation5:games", function(data)
    if data ~= nil and data.id ~= nil and data.titles ~= nil then
        games_by_id[tostring(data.id)] = data.titles
        about_by_id[tostring(data.id)] = data.about or {}
    end
end)

vise.events.on("vibestation5:notice", function(n)
    log(tostring(n.text))
    say(tostring(n.text), 8.0)
end)

vise.events.on("vibestation5:console", function(c)
    local was_open = console_open
    console_open = c.open == true
    local h_play = tonumber(c.play_option_handle) or 0
    local h_grp = tonumber(c.group_handle) or 0
    if h_play ~= 0 then
        play_opt_handle = h_play
    end
    if h_grp ~= 0 then
        console_group_handle = h_grp
    end
    if console_open and c.active_emu_index ~= nil then
        tv_emu_idx = (tonumber(c.active_emu_index) or 0) + 1
        sel_emu = tv_emu_idx :: number
        set_play_interaction_halted(true)
    else
        tv_emu_idx = nil
        if console_open then
            set_play_interaction_halted(false)
        end
    end
    sync_console_label()
    if console_open and not was_open then
        log("living-room console active")
        send({ op = "catalog" })
    elseif not console_open and was_open then
        log("living-room console closed")
        play_opt_handle = 0
        console_group_handle = 0
        play_opt_halted = false
        group_halted = false
        if menu_from_console and (playing == nil or playing.state == "stopped") then
            menu_open = false
            menu_from_console = false
        end
    end
end)

vise.events.on("vibestation5:emu_menu", function(m)
    emu_pause_open = m.open == true
    if emu_pause_open then
        emu_pause_sel = 1
        emu_pause_status = nil
        if m.slots ~= nil then
            emu_state_slots = m.slots
        end
    end
end)

vise.events.on("vibestation5:state_slots", function(m)
    if m.slots ~= nil then
        emu_state_slots = m.slots
    end
    if m.message ~= nil then
        emu_pause_status = { ok = m.ok == true, text = tostring(m.message) }
    end
end)

vise.events.on("vibestation5:controls", function(m)
    local was_open = controls_open
    controls_open = m.open == true
    controls_listening = m.listening == true
    if was_open and not controls_open then
        if m.saved == true then
            say("Control profile saved", 3.0)
        end
        if menu_open and menu_from_console and level == "games" then
            send({ op = "tv_menu", emu_index = sel_emu - 1, selected = sel_game - 1, scroll = scroll })
        end
    end
end)

vise.events.on("vibestation5:state", function(s)
    playing = s
    if s.state == "failed" then
        say(tostring(s.message or "the game could not start"), 8.0)
        playing = nil
        playing_on_tv = false
        emu_pause_open = false
        set_game_audio_muted(false)
        set_group_halted(false)
        menu_open = true
        if menu_from_console and console_open then
            set_group_halted(true)
            send({ op = "tv_menu", emu_index = sel_emu - 1, selected = sel_game - 1, scroll = scroll })
        end
    elseif s.state == "stopped" then
        playing = nil
        playing_on_tv = false
        emu_pause_open = false
        set_game_audio_muted(false)
        set_group_halted(false)
        if console_open and tv_emu_idx ~= nil then
            set_play_interaction_halted(true)
        end
        menu_open = false
        menu_from_console = false
    elseif s.state == "running" then
        menu_open = false
        emu_pause_open = false
        set_game_audio_muted(true)
        set_group_halted(true)
        say(if s.id == "pc" then "L3+R3: Emulator Menu" else "L3+R3 / Esc: Emulator Menu", 4.0)
        log("playing " .. tostring(s.title) .. " on " .. tostring(s.core))
    end
end)

-- Complete set of gameplay + UI/frontend controls, blocked on both pad 0 and
-- pad 2 with disable_related = true so zero input leaks into the title while the
-- library menu or an emulated game is running.
local BLOCK: { number } = {
    0x4CF871D0, 0x0F39B3D4, 0x972F8D1E, 0xE8342FF2, 0x580C4473, 0xF1301666, 0xAC4BD4F1,
    0xD9D0E1C0, 0x8FFC75D6, 0xCEFD9220, 0x07CE1E61, 0xF84FA74F, 0xB2F377E8, 0xE30CD707,
    0xDE794E3E, 0xDB096B85, 0x06052D11, 0x7DCA9C75, 0xB73BCA77, 0xF19BE385, 0x9469BE68,
    0xCEE12B50, 0xD0842EDF, 0xF78D7337, 0x7F8D09B8, 0x9959A6F0, 0xF8982F00,
    0xF63A17F9, 0x26A18F47, 0x09A92B8B, 0xF6BB7378, 0x424BD2D2, 0xFEFAB9B4, 0x63A0D258,
    0x65D24C98, 0x22E0F7E7, 0x9785CE13, 0x889A626F, 0x4D8FB4C1, 0xFDA83190,
    -- Frontend / UI / Console nav & accept/back/pause hashes (ui_kit_game.luau):
    0x911CB09E, 0x0DC15ADD, 0x6319DB71, -- up
    0x4403F97F, 0xB1DA5574, 0x05CA7C52, -- down
    0xAD7FCC5B, 0x1AF81D9E, 0xA65EBAB4, -- left
    0x65F9EC5B, 0x82A9B758, 0xDEB34313, -- right
    0x43DBF61F, 0x37933367, 0xC7B5340A, -- accept
    0x308588E6, 0x22A3B800, 0x156F7119, -- back / pause
    0xFBD7B3E6, 0xA4DB0458, 0x6DB8C62F, -- alt
    0xD596CFB0, 0x771D6E13, 0x7C0162C0, -- extra
    0xCBD5B26E, 0xE624C062, 0xE885EF16, -- tab_left
    0x110AD1D2, 0x91E9231C, 0x17BEC168, -- tab_right
    -- Start / Select / Pause / Map / Social Club (joaat32, keeps the title menus closed):
    0xD82E0BD2, -- INPUT_FRONTEND_PAUSE (Start)
    0x4A903C11, -- INPUT_FRONTEND_PAUSE_ALTERNATE (Esc / P)
    0x171910DC, -- INPUT_FRONTEND_SELECT (Select / Back)
    0xBB4664E4, -- INPUT_FRONTEND_MAP
    0xE31C6A41, -- INPUT_MAP
    0xAFCDA688, -- INPUT_OPEN_MAP
    0x8E9CB888, -- INPUT_PAUSE_MENU
    0xCB7EB585, -- INPUT_GAME_MENU_PAUSE
    0x064D1698, -- INPUT_FRONTEND_SOCIAL_CLUB
    0xBDB8D6F3, -- INPUT_FRONTEND_SOCIAL_CLUB_SECONDARY
    0x620A6C5E, -- INPUT_CINEMATIC_CAM
}
local function block_controls()
    if not vise.native.available() then
        return
    end
    for _, h in ipairs(BLOCK) do
        pcall(vise.native.call, "PAD::DISABLE_CONTROL_ACTION", "i32,u32,b->", 0, h, true)
        pcall(vise.native.call, "PAD::DISABLE_CONTROL_ACTION", "i32,u32,b->", 2, h, true)
    end
end

-- Only the PLAY / Accept / Sprint / Context / Interact actions (verified from
-- VISE's ui_kit_game.luau), blocked while an emulator tile is focused on the TV
-- so the stock console never launches a default title, while GAMES (Q/E, D-Pad)
-- and BACK (R, B) continue working natively.
local BLOCK_PLAY: { number } = {
    0x43DBF61F, 0x37933367, 0xC7B5340A, -- accept (A / PLAY)
    0x8FFC75D6,                         -- sprint (Shift / A)
    0xB73BCA77, 0xF19BE385,             -- context / context secondary
    0xF6BB7378, 0x424BD2D2,             -- interact
}
local function block_play_controls()
    if not vise.native.available() then
        return
    end
    for _, h in ipairs(BLOCK_PLAY) do
        pcall(vise.native.call, "PAD::DISABLE_CONTROL_ACTION", "i32,u32,b->", 0, h, true)
        pcall(vise.native.call, "PAD::DISABLE_CONTROL_ACTION", "i32,u32,b->", 2, h, true)
    end
end

local function play_just_pressed(): boolean
    return vise.input.just_pressed("RETURN")
        or vise.input.just_pressed("LSHIFT")
        or vise.input.just_pressed("RSHIFT")
        or vise.input.just_pressed("SPACE")
        or vise.input.pad_just_pressed("A")
end

local function pressed(key: string, pad: string): boolean
    return vise.input.just_pressed(key) or vise.input.pad_just_pressed(pad)
end

local function emulators()
    return if catalog ~= nil and catalog.emulators ~= nil then catalog.emulators else {}
end

local function current()
    return emulators()[sel_emu]
end

local function sync_tv_rom_list()
    if sel_game - scroll > TV_ROM_ROWS then
        scroll = sel_game - TV_ROM_ROWS
    elseif sel_game <= scroll then
        scroll = sel_game - 1
    end
    send({ op = "tv_menu", emu_index = sel_emu - 1, selected = sel_game - 1, scroll = scroll })
end

local function game_count_of(e): number
    if e == nil then
        return 0
    end
    if e.game_count ~= nil then
        return e.game_count
    end
    if e.games ~= nil then
        return #e.games
    end
    return 0
end

local function game_titles_of(e): { string }
    if e == nil or e.emulator == nil then
        return {}
    end
    local t = games_by_id[tostring(e.emulator.id)]
    if t ~= nil then
        return t
    end
    return {}
end

local function open_emulator_games(e)
    if e == nil then
        return
    elseif not e.core_present then
        say(e.emulator.emulator .. " is not installed: put " .. e.emulator.core .. " in VIbeStation5\\cores")
    elseif #e.missing_bios > 0 then
        say(e.emulator.emulator .. " needs " .. table.concat(e.missing_bios, ", ") .. " in VIbeStation5\\system")
    elseif game_count_of(e) == 0 then
        say("No games yet: put yours in " .. tostring(e.roms_folder))
    else
        menu_open = true
        menu_from_console = console_open
        level = "games"
        sel_game = 1
        scroll = 0
        send({ op = "games", id = e.emulator.id })
        if menu_from_console then
            set_group_halted(true)
            sync_tv_rom_list()
        end
    end
end

local function open_menu(from_console: boolean?)
    menu_open = true
    menu_from_console = from_console == true
    level = "emulators"
    send({ op = "catalog" })
end

vise.on_tick(function(dt: number)
    clock += dt
    local in_game = playing ~= nil and (playing.state == "running" or playing.state == "loading")
    if in_game then
        block_controls()
        if emu_pause_open then
            local PAUSE_OPTS = 6
            if pressed("UP", "DPAD_UP") then
                emu_pause_sel = if emu_pause_sel <= 1 then PAUSE_OPTS else emu_pause_sel - 1
                if playing_on_tv then
                    send({ op = "tv_pause_sel", selected = emu_pause_sel - 1, slot = emu_pause_slot })
                end
            elseif pressed("DOWN", "DPAD_DOWN") then
                emu_pause_sel = if emu_pause_sel >= PAUSE_OPTS then 1 else emu_pause_sel + 1
                if playing_on_tv then
                    send({ op = "tv_pause_sel", selected = emu_pause_sel - 1, slot = emu_pause_slot })
                end
            elseif pressed("LEFT", "DPAD_LEFT") then
                if emu_pause_sel == 2 or emu_pause_sel == 3 then
                    emu_pause_slot = if emu_pause_slot <= 1 then 5 else emu_pause_slot - 1
                    if playing_on_tv then
                        send({ op = "tv_pause_sel", selected = emu_pause_sel - 1, slot = emu_pause_slot })
                    end
                elseif emu_pause_sel == 4 and console_open then
                    if display_mode == "tv_crisp" then
                        display_mode = "fullscreen"
                    elseif display_mode == "tv_world" then
                        display_mode = "tv_crisp"
                    else
                        display_mode = "tv_world"
                    end
                    playing_on_tv = (display_mode ~= "fullscreen")
                    send({ op = "set_display_mode", tv_mode = playing_on_tv, mode = display_mode })
                elseif emu_pause_sel == 5 then
                    fill_screen = not fill_screen
                    send({ op = "set_aspect", fill_screen = fill_screen })
                end
            elseif pressed("RIGHT", "DPAD_RIGHT") then
                if emu_pause_sel == 2 or emu_pause_sel == 3 then
                    emu_pause_slot = if emu_pause_slot >= 5 then 1 else emu_pause_slot + 1
                    if playing_on_tv then
                        send({ op = "tv_pause_sel", selected = emu_pause_sel - 1, slot = emu_pause_slot })
                    end
                elseif emu_pause_sel == 4 and console_open then
                    if display_mode == "tv_crisp" then
                        display_mode = "tv_world"
                    elseif display_mode == "tv_world" then
                        display_mode = "fullscreen"
                    else
                        display_mode = "tv_crisp"
                    end
                    playing_on_tv = (display_mode ~= "fullscreen")
                    send({ op = "set_display_mode", tv_mode = playing_on_tv, mode = display_mode })
                elseif emu_pause_sel == 5 then
                    fill_screen = not fill_screen
                    send({ op = "set_aspect", fill_screen = fill_screen })
                end
            elseif pressed("RETURN", "A") or vise.input.just_pressed("SPACE") then
                if emu_pause_sel == 1 then
                    emu_pause_open = false
                    send({ op = "set_paused", paused = false })
                elseif emu_pause_sel == 2 then
                    send({ op = "save_state", slot = emu_pause_slot })
                elseif emu_pause_sel == 3 then
                    send({ op = "load_state", slot = emu_pause_slot })
                elseif emu_pause_sel == 4 then
                    if console_open then
                        if display_mode == "tv_crisp" then
                            display_mode = "tv_world"
                        elseif display_mode == "tv_world" then
                            display_mode = "fullscreen"
                        else
                            display_mode = "tv_crisp"
                        end
                        playing_on_tv = (display_mode ~= "fullscreen")
                        send({ op = "set_display_mode", tv_mode = playing_on_tv, mode = display_mode })
                    else
                        emu_pause_status = { ok = false, text = "TV Screen requires console" }
                    end
                elseif emu_pause_sel == 5 then
                    fill_screen = not fill_screen
                    send({ op = "set_aspect", fill_screen = fill_screen })
                else
                    emu_pause_open = false
                    send({ op = "stop" })
                end
            elseif pressed("BACKSPACE", "B") then
                emu_pause_open = false
                send({ op = "set_paused", paused = false })
            end
        end
        return
    end
    if vise.input.just_pressed(TRACE_START_KEY) then
        send({ op = "trace_start" })
    elseif vise.input.just_pressed(TRACE_SAVE_KEY) then
        send({ op = "trace_save" })
    end
    if vise.input.just_pressed(MENU_KEY) then
        if menu_open then
            menu_open = false
            menu_from_console = false
        else
            open_menu(false)
        end
    end

    -- Living-room TV console PLAY hook:
    -- `console_hook.rs` handles GAMES (Q/E & D-Pad Left/Right) natively inside
    -- `NOTIFY_FIELD_CHANGED`. While an emulator card is focused on the TV, we
    -- only block the stock PLAY action and launch the emulator's ROM picker.
    if console_open and not menu_open and tv_emu_idx ~= nil then
        block_play_controls()
        if play_just_pressed() then
            local list = emulators()
            local idx = tv_emu_idx :: number
            sel_emu = idx
            open_emulator_games(list[idx])
        end
        return
    end
    if not menu_open then
        return
    end
    block_controls()
    local list = emulators()
    if level == "emulators" then
        if pressed("LEFT", "DPAD_LEFT") then
            sel_emu = if sel_emu <= 1 then #list else sel_emu - 1
        elseif pressed("RIGHT", "DPAD_RIGHT") then
            sel_emu = if sel_emu >= #list then 1 else sel_emu + 1
        elseif pressed("RETURN", "A") then
            open_emulator_games(current())
        elseif pressed("ESCAPE", "B") or pressed("BACKSPACE", "BACK") then
            menu_open = false
            menu_from_console = false
        end
    else
        local e = current()
        if controls_open then
            if controls_listening then
                return
            end
            if pressed("UP", "DPAD_UP") then
                send({ op = "controls_nav", delta = -1 })
            elseif pressed("DOWN", "DPAD_DOWN") then
                send({ op = "controls_nav", delta = 1 })
            elseif pressed("LEFT", "DPAD_LEFT") then
                send({ op = "controls_adjust", delta = -1 })
            elseif pressed("RIGHT", "DPAD_RIGHT") then
                send({ op = "controls_adjust", delta = 1 })
            elseif pressed("RETURN", "A") then
                send({ op = "controls_select" })
            elseif pressed("ESCAPE", "B") or pressed("BACKSPACE", "BACK") then
                send({ op = "controls_cancel" })
            end
            return
        end
        local total = game_count_of(e)
        local titles = game_titles_of(e)
        if pressed("UP", "DPAD_UP") then
            if total > 0 then
                sel_game = if sel_game <= 1 then total else sel_game - 1
                if menu_from_console then
                    sync_tv_rom_list()
                end
            end
        elseif pressed("DOWN", "DPAD_DOWN") then
            if total > 0 then
                sel_game = if sel_game >= total then 1 else sel_game + 1
                if menu_from_console then
                    sync_tv_rom_list()
                end
            end
        elseif pressed("TAB", "Y") and menu_from_console then
            send({ op = "controls_open", emu_index = sel_emu - 1 })
        elseif pressed("RETURN", "A") then
            if e ~= nil and total > 0 and sel_game >= 1 and sel_game <= total then
                local g_title = titles[sel_game] or ("Game " .. tostring(sel_game))
                playing_on_tv = menu_from_console
                display_mode = if menu_from_console then "tv_crisp" else "fullscreen"
                playing = { state = "loading", id = e.emulator.id, title = g_title }
                send({ op = "launch_index", id = e.emulator.id, index = sel_game - 1, tv_mode = playing_on_tv })
            end
        elseif pressed("ESCAPE", "B") or pressed("BACKSPACE", "BACK") then
            if menu_from_console then
                menu_open = false
                menu_from_console = false
                set_group_halted(false)
                set_play_interaction_halted(true)
                send({ op = "console_show", emu_index = sel_emu - 1 })
            elseif tv_emu_idx ~= nil then
                menu_open = false
                menu_from_console = false
            else
                level = "emulators"
            end
        end
    end
end)

-- Drawing --------------------------------------------------------------------

local fonts = {}
local function font(size: number)
    local s = math.clamp(math.floor(size + 0.5), 6, 128)
    if fonts[s] == nil then
        fonts[s] = vise.ui.load_font(FONT, s)
    end
    return fonts[s]
end

local function rect(x, y, w, h, c, a, round)
    vise.ui.draw_rect(x, y, w, h, c[1] / 255, c[2] / 255, c[3] / 255, a or 1.0, round or 0)
end

local function text(x, y, t: string, size: number, c, a)
    vise.ui.draw_text(x, y, t, c[1] / 255, c[2] / 255, c[3] / 255, a or 1.0, font(size))
end

local function width(t: string, size: number): number
    local w = vise.ui.measure_text(t, font(size))
    return w or (#t * size * 0.5)
end

local function fit(t: string, size: number, max_w: number): string
    if width(t, size) <= max_w then
        return t
    end
    local s = t
    while #s > 1 and width(s .. "...", size) > max_w do
        s = string.sub(s, 1, #s - 1)
    end
    return s .. "..."
end

local BG = { 0x09, 0x0C, 0x13 }
local PANEL = { 0x11, 0x15, 0x20 }
local SURFACE = { 0x18, 0x1E, 0x2C }
local SURFACE_HI = { 0x21, 0x2B, 0x3F }
local BORDER = { 0xFF, 0xFF, 0xFF }
local CARD = { 0x1A, 0x20, 0x2E }
local CARD_SEL = { 0x2B, 0x5C, 0xD6 }
local WHITE = { 0xF5, 0xF7, 0xFB }
local SOFT = { 0xC6, 0xCF, 0xDF }
local DIM = { 0x8A, 0x95, 0xAB }
local WARN = { 0xF5, 0xB0, 0x41 }

local ACCENTS: { [string]: { number } } = {
    nes = { 236, 68, 76 },
    snes = { 164, 126, 252 },
    n64 = { 62, 212, 128 },
    gb = { 158, 214, 86 },
    gba = { 112, 144, 255 },
    sega = { 68, 156, 255 },
    psx = { 70, 204, 224 },
    pce = { 248, 150, 62 },
    a2600 = { 246, 166, 68 },
    arcade = { 250, 86, 156 },
    nds = { 94, 206, 252 },
    saturn = { 76, 152, 255 },
    s32x = { 242, 76, 76 },
    a7800 = { 224, 186, 112 },
    lynx = { 252, 148, 52 },
    jaguar = { 238, 62, 76 },
    c64 = { 216, 174, 106 },
    gc = { 128, 106, 255 },
    wii = { 92, 224, 255 },
    ps2 = { 56, 134, 255 },
}

local TAGS: { [string]: string } = {
    nes = "NES",
    snes = "SNES",
    n64 = "N64",
    gb = "GB / GBC",
    gba = "GBA",
    sega = "SEGA",
    psx = "PS1",
    pce = "PCE / TG16",
    a2600 = "ATARI 2600",
    arcade = "ARCADE",
    nds = "NINTENDO DS",
    saturn = "SATURN",
    s32x = "SEGA 32X",
    a7800 = "ATARI 7800",
    lynx = "ATARI LYNX",
    jaguar = "JAGUAR",
    c64 = "C64",
    gc = "GAMECUBE",
    wii = "WII",
    ps2 = "PS2",
}

local function accent_for(id: string?): { number }
    if id ~= nil and ACCENTS[id] ~= nil then
        return ACCENTS[id]
    end
    return { 92, 184, 255 }
end

local function draw_hint(x: number, y: number, key_txt: string, desc_txt: string, s: number): number
    local kw = width(key_txt, 14 * s) + 18 * s
    rect(x, y, kw, 26 * s, SURFACE_HI, 0.95, 6 * s)
    text(x + 9 * s, y + 5 * s, key_txt, 14 * s, WHITE)
    text(x + kw + 8 * s, y + 5 * s, desc_txt, 15 * s, DIM)
    return x + kw + 8 * s + width(desc_txt, 15 * s) + 26 * s
end

local function draw_emulators(vw, vh, s)
    local list = emulators()
    local cw, ch, gap = 300 * s, 360 * s, 24 * s
    local y = vh * 0.5 - ch * 0.5
    -- The selected card stays in view: the row scrolls under it.
    local first = math.max(1, math.min(sel_emu - 2, #list - 4))
    local x = 64 * s
    for i = first, math.min(#list, first + 5) do
        local e = list[i]
        local em = e.emulator
        local sel = i == sel_emu
        local acc = accent_for(em.id)
        if sel then
            rect(x - 2 * s, y - 2 * s, cw + 4 * s, ch + 4 * s, acc, 0.9, 16 * s)
        end
        rect(x, y, cw, ch, if sel then SURFACE_HI else CARD, 0.98, 14 * s)
        rect(x, y, cw, 5 * s, acc, if sel then 1.0 else 0.45, 2 * s)
        text(x + 20 * s, y + 24 * s, fit(em.title, 32 * s, cw - 40 * s), 32 * s, WHITE)
        text(x + 20 * s, y + 68 * s, fit(em.plays, 16 * s, cw - 40 * s), 16 * s, if sel then SOFT else DIM)
        local status, color = (tostring(game_count_of(e)) .. " games"), WHITE
        if not e.core_present then
            status, color = "Core not installed", WARN
        elseif #e.missing_bios > 0 then
            status, color = "BIOS needed", WARN
        end
        text(x + 20 * s, y + ch - 92 * s, status, 18 * s, color)
        text(x + 20 * s, y + ch - 60 * s, fit("by " .. em.authors, 13 * s, cw - 40 * s), 13 * s, DIM)
        text(x + 20 * s, y + ch - 38 * s, em.license, 13 * s, DIM)
        x += cw + gap
    end
    local e = current()
    if e ~= nil then
        text(64 * s, y + ch + 36 * s, fit(e.emulator.description, 20 * s, vw - 128 * s), 20 * s, WHITE)
        text(64 * s, y + ch + 68 * s, e.emulator.emulator .. "  ·  " .. e.emulator.homepage, 15 * s, DIM)
    end
end

local function draw_games(vw, vh, s)
    local e = current()
    if e == nil then
        return
    end
    local em = e.emulator
    local acc = accent_for(em.id)
    local tag = TAGS[em.id] or string.upper(tostring(em.id))

    -- Centered modern glassmorphic library panel
    local pw = math.min(vw - 120 * s, 1180 * s)
    local ph = math.min(vh - 120 * s, 820 * s)
    local px = (vw - pw) * 0.5
    local py = (vh - ph) * 0.5

    -- Subtle outer glow border + dark glass panel + top signature accent bar
    rect(px - 1 * s, py - 1 * s, pw + 2 * s, ph + 2 * s, BORDER, 0.14, 18 * s)
    rect(px, py, pw, ph, PANEL, 0.96, 17 * s)
    rect(px + 20 * s, py, pw - 40 * s, 3 * s, acc, 0.95, 2 * s)

    -- Header: system pill, emulator title, platform subtitle, developer credit
    local hx = px + 36 * s
    local hy = py + 28 * s
    local tag_w = width(tag, 13 * s) + 20 * s
    rect(hx, hy, tag_w, 24 * s, acc, 0.22, 6 * s)
    rect(hx, hy, 4 * s, 24 * s, acc, 1.0, 2 * s)
    text(hx + 11 * s, hy + 4 * s, tag, 13 * s, WHITE)

    text(hx, hy + 32 * s, fit(em.title, 34 * s, pw - 280 * s), 34 * s, WHITE)
    -- What the player wrote about the selected game, or else the system's own line
    local about = (about_by_id[tostring(em.id)] or {})[sel_game]
    local subtitle = if about ~= nil and about ~= "" then (string.gsub(about, "%s+", " ")) else (em.plays .. "  ·  Developer: " .. em.authors)
    text(hx, hy + 74 * s, fit(subtitle, 16 * s, pw - 260 * s), 16 * s, DIM)

    -- Right-aligned count badge
    local titles = game_titles_of(e)
    local total = math.max(game_count_of(e), #titles)
    local count_txt = if total == 1 then "1 Game" else (tostring(total) .. " Games")
    local pos_txt = tostring(sel_game) .. " / " .. tostring(total)
    local cw_pill = math.max(width(count_txt, 15 * s), width(pos_txt, 14 * s)) + 34 * s
    local cx_pill = px + pw - 36 * s - cw_pill
    rect(cx_pill, hy + 20 * s, cw_pill, 54 * s, SURFACE, 0.95, 10 * s)
    text(cx_pill + (cw_pill - width(count_txt, 15 * s)) * 0.5, hy + 28 * s, count_txt, 15 * s, WHITE)
    text(cx_pill + (cw_pill - width(pos_txt, 14 * s)) * 0.5, hy + 50 * s, pos_txt, 14 * s, acc)

    -- Header divider
    local list_top = py + 144 * s
    rect(px + 32 * s, list_top - 12 * s, pw - 64 * s, 1 * s, BORDER, 0.10)

    -- Game list viewport
    local footer_h = 64 * s
    local list_h = ph - (list_top - py) - footer_h - 12 * s
    local row_h = 56 * s
    local rows = math.max(1, math.floor(list_h / row_h))
    if sel_game - scroll > rows then
        scroll = sel_game - rows
    elseif sel_game <= scroll then
        scroll = sel_game - 1
    end

    local has_scroll = total > rows
    local row_w = pw - 72 * s - (if has_scroll then 18 * s else 0)
    local y = list_top
    for i = scroll + 1, math.min(total, scroll + rows) do
        local sel = i == sel_game
        local rx = px + 36 * s
        local rh = row_h - 6 * s
        if sel then
            rect(rx - 1 * s, y - 1 * s, row_w + 2 * s, rh + 2 * s, acc, 0.55, 11 * s)
            rect(rx, y, row_w, rh, SURFACE_HI, 0.98, 10 * s)
            rect(rx, y + 6 * s, 4 * s, rh - 12 * s, acc, 1.0, 2 * s)
        elseif (i % 2) == 0 then
            rect(rx, y, row_w, rh, SURFACE, 0.42, 8 * s)
        end

        -- Subtle index number
        local num_txt = string.format("%02d", i)
        text(rx + 18 * s, y + 16 * s, num_txt, 15 * s, if sel then acc else DIM, if sel then 1.0 else 0.65)

        -- Game title
        local title_max = row_w - (if sel then 160 * s else 80 * s)
        local row_title = titles[i] or "Loading..."
        text(rx + 56 * s, y + 13 * s, fit(row_title, 21 * s, title_max), 21 * s, if sel then WHITE else SOFT)

        -- Crisp PLAY pill on selected row
        if sel then
            local play_txt = "PLAY"
            local bw = width(play_txt, 13 * s) + 24 * s
            local bx = rx + row_w - bw - 14 * s
            rect(bx, y + 12 * s, bw, 26 * s, acc, 0.95, 7 * s)
            text(bx + 12 * s, y + 17 * s, play_txt, 13 * s, BG)
        end
        y += row_h
    end

    -- Slim modern scrollbar when list exceeds visible rows
    if has_scroll then
        local tx = px + pw - 26 * s
        local track_h = rows * row_h - 6 * s
        rect(tx, list_top, 5 * s, track_h, BORDER, 0.10, 3 * s)
        local thumb_h = math.max(36 * s, track_h * (rows / total))
        local max_scroll = math.max(1, total - rows)
        local thumb_y = list_top + (track_h - thumb_h) * (scroll / max_scroll)
        rect(tx, thumb_y, 5 * s, thumb_h, acc, 0.85, 3 * s)
    end

    -- Footer bar with crisp control pills
    local fy = py + ph - footer_h
    rect(px + 32 * s, fy, pw - 64 * s, 1 * s, BORDER, 0.10)
    local fx = px + 36 * s
    local hy_f = fy + 19 * s
    fx = draw_hint(fx, hy_f, "Up / Down", "Choose", s)
    fx = draw_hint(fx, hy_f, "A / Enter", "Launch Game", s)
    fx = draw_hint(fx, hy_f, "B / Esc", "Back to Console", s)
    draw_hint(fx, hy_f, "L3+R3 / Esc", "In-Game Menu", s)
end

vise.ui.on_hud(function()
    if emu_pause_open and playing ~= nil and (playing.state == "running" or playing.state == "loading") then
        -- In TV mode, the pause menu is composited directly inside the TV screen.
        if playing_on_tv then
            return
        end
        local vw, vh = vise.ui.viewport_size()
        local s = vw / 1920
        local mw, mh = 620 * s, 560 * s
        local mx, my = (vw - mw) * 0.5, (vh - mh) * 0.5
        local acc = accent_for(playing.id)
        rect(0, 0, vw, vh, BG, 0.68)
        rect(mx - 1 * s, my - 1 * s, mw + 2 * s, mh + 2 * s, BORDER, 0.16, 18 * s)
        rect(mx, my, mw, mh, PANEL, 0.97, 17 * s)
        rect(mx + 24 * s, my, mw - 48 * s, 3 * s, acc, 0.95, 2 * s)
        text(mx + 34 * s, my + 24 * s, "VIbeStation5", 28 * s, WHITE)
        text(mx + 34 * s, my + 60 * s, fit(tostring(playing.title or "Emulating"), 17 * s, mw - 230 * s), 17 * s, DIM)
        if emu_pause_status ~= nil then
            local st_col = if emu_pause_status.ok then { 62, 212, 128 } else WARN
            local st_txt = fit(emu_pause_status.text, 14 * s, 190 * s)
            local sw = width(st_txt, 14 * s) + 22 * s
            rect(mx + mw - 30 * s - sw, my + 28 * s, sw, 28 * s, SURFACE, 0.95, 8 * s)
            text(mx + mw - 30 * s - sw + 11 * s, my + 34 * s, st_txt, 14 * s, st_col)
        end
        rect(mx + 30 * s, my + 92 * s, mw - 60 * s, 1 * s, BORDER, 0.10)

        local has_save = emu_state_slots[emu_pause_slot] == true
        local slot_badge = "< Slot " .. tostring(emu_pause_slot) .. " >"
        local slot_tag = if has_save then "Saved" else "Empty"
        local display_badge = if display_mode == "tv_crisp" then "TV (Crisp)" elseif display_mode == "tv_world" then "TV (In-World)" else "Fullscreen"
        local aspect_badge = if fill_screen then "Fill (No Bars)" else "Original"
        local opts = {
            { label = "Resume Game", badge = nil, tag = nil },
            { label = "Save State", badge = slot_badge, tag = slot_tag },
            { label = "Load State", badge = slot_badge, tag = slot_tag },
            { label = "Display", badge = display_badge, tag = nil },
            { label = "Aspect Ratio", badge = aspect_badge, tag = nil },
            { label = "Exit to Console", badge = nil, tag = nil },
        }
        for i, item in ipairs(opts) do
            local ry = my + 106 * s + (i - 1) * 62 * s
            local sel = i == emu_pause_sel
            if sel then
                rect(mx + 29 * s, ry - 1 * s, mw - 58 * s, 54 * s, acc, 0.6, 11 * s)
            end
            rect(mx + 30 * s, ry, mw - 60 * s, 52 * s, if sel then SURFACE_HI else SURFACE, 0.95, 10 * s)
            if sel then
                rect(mx + 30 * s, ry + 8 * s, 4 * s, 36 * s, acc, 1.0, 2 * s)
            end
            text(mx + 50 * s, ry + 14 * s, item.label, 21 * s, if sel then WHITE else SOFT)
            if item.badge ~= nil then
                local right_x = mx + mw - 44 * s
                if item.tag ~= nil then
                    local tw = width(item.tag, 13 * s) + 18 * s
                    right_x -= tw
                    rect(right_x, ry + 13 * s, tw, 26 * s, BG, 0.85, 7 * s)
                    text(right_x + 9 * s, ry + 19 * s, item.tag, 13 * s, if has_save then { 96, 232, 158 } else DIM)
                    right_x -= 10 * s
                end
                local bw = width(item.badge, 15 * s) + 22 * s
                right_x -= bw
                rect(right_x, ry + 12 * s, bw, 28 * s, if sel then acc else BG, if sel then 0.25 else 0.75, 7 * s)
                text(right_x + 11 * s, ry + 18 * s, item.badge, 15 * s, if sel then WHITE else SOFT)
            end
        end
        rect(mx + 30 * s, my + mh - 52 * s, mw - 60 * s, 1 * s, BORDER, 0.10)
        text(mx + 34 * s, my + mh - 36 * s, "Up/Down: Select   ·   Left/Right: Slot / Mode   ·   A: Confirm   ·   B: Resume", 14 * s, DIM)
        return
    end
    -- When browsing the ROM list or loading a game from the living-room TV,
    -- everything renders natively inside the TV screen instead of a fullscreen overlay.
    local on_tv_ui = (menu_open and menu_from_console and level == "games")
        or (playing_on_tv and playing ~= nil and playing.state == "loading")
    if on_tv_ui or (not menu_open and not (playing ~= nil and playing.state == "loading")) then
        if notice ~= nil and clock < notice["until"] then
            local vw, _ = vise.ui.viewport_size()
            local s = vw / 1920
            local nw = math.min(vw - 80 * s, width(notice.text, 19 * s) + 56 * s)
            local nx = (vw - nw) * 0.5
            rect(nx - 1 * s, 35 * s, nw + 2 * s, 54 * s, BORDER, 0.16, 13 * s)
            rect(nx, 36 * s, nw, 52 * s, PANEL, 0.94, 12 * s)
            text(nx + 28 * s, 51 * s, notice.text, 19 * s, WHITE)
        end
        return
    end
    local vw, vh = vise.ui.viewport_size()
    local s = vw / 1920
    if playing ~= nil and playing.state == "loading" then
        rect(0, 0, vw, vh, BG, 0.88)
        local msg = "Starting " .. tostring(playing.title) .. "..."
        text((vw - width(msg, 28 * s)) * 0.5, vh * 0.5 - 14 * s, msg, 28 * s, WHITE)
        return
    end
    if catalog == nil then
        rect(0, 0, vw, vh, BG, 0.85)
        local msg = "Looking for the VIbeStation5 plugin..."
        text((vw - width(msg, 24 * s)) * 0.5, vh * 0.5 - 12 * s, msg, 24 * s, DIM)
        return
    end
    if level == "emulators" then
        rect(0, 0, vw, vh, BG, 0.94)
        text(64 * s, 40 * s, "VIbeStation5", 42 * s, WHITE)
        draw_emulators(vw, vh, s)
        local fx = 64 * s
        fx = draw_hint(fx, vh - 64 * s, "Left / Right", "Choose", s)
        fx = draw_hint(fx, vh - 64 * s, "A / Enter", "Open", s)
        draw_hint(fx, vh - 64 * s, "B / Esc", "Close", s)
    else
        rect(0, 0, vw, vh, BG, 0.72)
        draw_games(vw, vh, s)
    end
    if notice ~= nil and clock < notice["until"] then
        local nw = math.min(vw - 80 * s, width(notice.text, 18 * s) + 56 * s)
        local nx = (vw - nw) * 0.5
        rect(nx, vh - 104 * s, nw, 48 * s, WARN, 0.95, 10 * s)
        text(nx + 28 * s, vh - 90 * s, notice.text, 18 * s, BG)
    end
end)

vise.on_unload(function()
    set_console_label(nil)
    set_game_audio_muted(false)
    set_play_interaction_halted(false)
    set_group_halted(false)
    send({ op = "stop" })
end)

log("ready: " .. MENU_KEY .. " opens the menu")
