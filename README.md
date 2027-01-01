# isle

A small island at the top of the screen for Hyprland. It replaces a status bar, an app launcher, a notification daemon and a screen locker, and stays out of sight until you need it.

It looks like a terminal: one font, few colours, no gradients. One box grows and shrinks between views.

| View | Shows | Opens with |
|---|---|---|
| Bar | Playing track, timer, sound, unread notifications, DND, network, battery, layout, clock | Pointer at the top edge, or `isle peek` |
| Workspaces | The workspaces of that monitor and their apps, the time, a low battery. Filled is where you are, outlined is on screen without the keyboard | Holding `SUPER`, on every monitor. After going to another one, for a moment and only there |
| Line | The time, and a segment for each workspace of that monitor. The wide one is on screen, red ones want attention. It is quieter where the keyboard is not | Always, at the top edge, except over fullscreen windows |
| Flash | What just changed: volume, layout, track, charger, low battery, network, an app that wants attention | By itself, for a moment |
| Music | Track, progress, controls | `isle music` |
| Sound | Volume, output device, microphone | `isle sound` |
| Time | Clock, calendar with what is planned, timer with controls | `isle time` |
| System | Layout, DND, network, battery, Bluetooth devices | `isle system` |
| Load | How busy the CPU and the GPU are, and how warm | `isle load` |
| Notification | App, title and the first two lines. More of it, and what the app offers, below the pointer | By itself, until you read it |
| Inbox | Notifications you have not dealt with | `isle inbox` |
| Launcher | Apps, PDFs, projects and what you copied. Also finds windows and commands, and does sums | `isle apps`, `isle pdf`, `isle projects`, `isle clipboard` |
| Help | The keys that open and control all this | `isle keys` |
| Lock screen | The clock on the blurred wallpaper. The island comes once you type | `isle lock` |

![The launcher, and the slides for the time, music and sound](docs/isle.png)

Parts without a source are left out: no battery means no battery glyph.

## Install

isle is for [Hyprland](https://hypr.land) with its settings in Lua, and tested with version 0.57.

### Arch Linux

```sh
yay -S isle
```

### Other distributions

```sh
curl -fsSL https://raw.githubusercontent.com/kebabzter/isle/main/install.sh | sh
```

This puts a ready-made build for x86_64 into `~/.local`, after checking its checksum. It needs `libpulse`, `libxkbcommon` and PAM, which most systems have. The same line updates it. `PREFIX=/usr/local` in front of `sh` chooses another place.

### From source

You need Rust, and the development files of `libpulse`, `libxkbcommon` and PAM.

```sh
git clone https://github.com/kebabzter/isle
cd isle
cargo build --release
install -Dm755 target/release/isle ~/.local/bin/isle
install -Dm644 -t ~/.local/share/isle contrib/hyprland.lua contrib/config.toml
```

## Set up Hyprland

1. Put this at the end of `~/.config/hypr/hyprland.lua`. It starts isle and adds the shortcuts below.

   ```lua
   dofile("/usr/share/isle/hyprland.lua")
   -- or, if it did not come from a package:
   dofile(os.getenv("HOME") .. "/.local/share/isle/hyprland.lua")
   ```

2. Take out what starts your bar and your notification daemon, such as waybar, swaync, mako or dunst. Only one program can show notifications.
3. Log in again.

To see it before you change anything, run `isle` in a terminal. `isle quit` stops it.

The file takes its keys even if you use them for something else. To choose others, say so **before** the `dofile` line:

```lua
isle = {
    keys = {
        apps = "SUPER + SPACE",        -- another key
        time = { "SUPER + T", "F9" },  -- several
        load = false,                  -- none
    },
    media = false,                     -- leave the volume and brightness keys alone
    start = false,                     -- you start isle yourself
}
```

The names are the commands of `isle --help`. There is also `urgent` for `SUPER+U`, and `hold = false` if holding `SUPER` should do nothing.

To lock the screen when nobody is there and before the computer sleeps, use this in `~/.config/hypr/hypridle.conf`, and start hypridle again:

```ini
general {
  lock_cmd = isle lock
  before_sleep_cmd = isle lock --now
  inhibit_sleep = 3   # do not sleep before the screen is locked
}

listener {
  timeout = 300
  on-timeout = loginctl lock-session
}
```

With `isle` in `~/.local/bin`, write `~/.local/bin/isle`. Try `isle lock` once while you sit there, and read [what to do if it gets stuck](#lock-screen).

To remove isle, take out the line with `dofile`, and run `yay -R isle`, or delete `~/.local/bin/isle` and `~/.local/share/isle`.

## Keys

Anywhere, if you have not chosen others:

| Key | Does |
|---|---|
| `SUPER+/` | These keys, on screen |
| hold `SUPER` | Workspaces |
| `SUPER+SPACE`, `SUPER+R` | Apps |
| `SUPER+SHIFT+P` | PDFs |
| `SUPER+G` | Projects |
| `SUPER+SHIFT+V` | What you copied |
| `SUPER+I` | Panel, at the slide you used last |
| `SUPER+N` / `A` / `T` / `Y` / `W` | Music (now playing) / sound (audio) / time / system / load (workload) |
| `SUPER+B` | Bar for three seconds |
| `SUPER+O` | Open the notification on screen, or else the inbox |
| `SUPER+X` | Dismiss the notification on screen |
| `SUPER+D` | Do Not Disturb |
| `SUPER+SHIFT+T` | Start, pause or resume the timer |
| `SUPER+U` | Go to the window that wants attention, or else to the last one |
| volume keys, brightness keys | 5%, with `Shift` 1%. For more than 100%, see below |
| `SUPER+SHIFT+W` | Restart isle |

The volume stops at 100%, as louder sound distorts. Three more presses there, one by one, break through, and then it goes up to 153%, the most that PulseAudio allows. Holding the key down never does. Once the volume is below 100%, it stops there again.

The same shortcut closes what it opened. Letters below work in any keyboard layout.

The keys on screen have a page for each of these tables. `Tab`, `h` `l` and `1` to `3` turn the page, `q` and `Esc` close it. Over the panel or the launcher it begins with the keys for that, and `SUPER+/` goes back there. The page for anywhere shows what Hyprland has: a key counts if its `description` is `isle` and a command, such as `isle apps`. So another key for it shows up there after a reload of Hyprland.

In the panel:

| Key | Does |
|---|---|
| `Tab`, `Shift+Tab` | Next, previous slide |
| `1` to `6` | Music, sound, time, system, load, inbox |
| `h` `j` `k` `l`, arrows | Move between items |
| `h` `l` on a slider | Volume by 5%, song by 5 s. With `Shift`: 1% or 1 s |
| `h` `l` on the timer | Shorter, longer by 5 minutes. With `Shift`: 1 minute |
| `h` `l` on the calendar | Previous, next month. `Space` goes back to today |
| `h` `l` on what is planned | Previous, next day |
| `Space`, `Enter` on what is planned | Open the full calendar |
| `Space`, `Enter` | Toggle or switch the item: play, mute, output, timer, DND, layout, Bluetooth device |
| `x` on the time slide | Stop the timer |
| `j` `k` in the inbox | Next, previous notification |
| `h` `l` in the inbox | Choose among what the app offers, such as a reply |
| `Enter` in the inbox | Open the notification, or do what you chose |
| `x` in the inbox | Dismiss it. With `Shift`: all of them |
| `e` | Open the full tool: the player, pavucontrol, the calendar, nmtui or htop, unless the settings name others |
| `n` `p` | Next, previous track |
| `-` `=` | Volume down, up by 5%, with `Shift` 1% |
| `m` `i` `o` `d` `t` | Mute, mute microphone, next output, Do Not Disturb, timer |
| `q`, `Esc` | Close |

The last five rows work on every slide. What changed shows up in the corner if the slide does not show it.

### Calendars

The time slide lists what is planned today, or else on the next day that has something. Days with a mark have something too. The one with the focus shows its whole title, its end and its place.

This comes from Evolution Data Server, which GNOME Calendar uses as well, so the calendars of an online account are there. isle only reads them. To add a Google account outside of GNOME:

```sh
XDG_CURRENT_DESKTOP=GNOME gnome-control-center online-accounts
```

Google leaves out calendars that were added by a link, until they are ticked at <https://calendar.google.com/calendar/syncselect>. A calendar that is switched off in GNOME Calendar does not show up here either. Without any of this, the slide has only the calendar.

In the launcher:

| Key | Does |
|---|---|
| `Tab`, `Shift+Tab` | Next, previous list |
| `Down` `Up`, `Ctrl+N` `Ctrl+P`, `Ctrl+J` `Ctrl+K` | Move |
| `Enter` | Open, or copy |
| `Shift+Enter` | Open another window of an app that is open already |
| `Ctrl+X`, `Delete` | Take a text out of the clipboard list |
| `Page Down` `Page Up`, `Ctrl+D` `Ctrl+B` | Move by a page |
| `Ctrl+U`, `Ctrl+W` | Clear, delete a word |
| `Esc`, `Ctrl+C` | Close |

Text typed in the Bulgarian layout also matches by its US keys. What you open often moves up. Before you type, PDFs and projects are listed by when they were added, changed or opened last.

A project opens in its tmux session, which gets the name that `tmux-sessionizer` would give it. If a terminal with tmux is open, it switches to the session. If not, a new one opens. A dot marks projects that have a session.

The first list has more than apps, but only shows the rest once you type:

- **Windows.** A dot marks apps that are open. `Enter` goes to their window instead of starting them again. Every window can also be found by its title.
- **Sums.** `1200*0.2`, `80*15%`, `sqrt(2)`, `2^10`. `Enter` copies the result.
- **Commands.** `lock`, `sleep`, `restart`, `shut down`, `log out`. The last three ask for a second `Enter`. Sleep locks first.
- **Monitor modes.** `165` or `1080` finds the modes of your monitors. A mode lasts until Hyprland reads its settings again.

The clipboard list holds up to 100 texts, 4 MB together and none longer than 1 MB, in memory only. After a restart it begins again with what is on the clipboard at that moment. It leaves out what a password manager marks as secret. Browser extensions cannot mark anything. If one empties the clipboard a little later, the password leaves the list as well, unless you copied something else in the meantime. `Ctrl+X` takes it out by hand.

## Pointer

| On | Do | Does |
|---|---|---|
| Bar | Scroll anywhere | Volume, 2% for each notch |
| Bar | Middle-click | Mute |
| Bar | Click a glyph | Open its slide |
| Workspaces | Click one | Go there |
| Volume, song position | Drag | Set it. With `Shift` it moves five times slower |
| Volume on the sound slide | Scroll, middle-click | Volume, with `Shift` 1% for each notch. Mute |
| Timer | Scroll, click the words below it | A minute for each notch. Start, pause, resume, stop |
| Calendar | Click a day | Show what is planned on it, or go to its month |
| What is planned | Click it, click it again | Show all of it, open the full calendar |
| Notification | Rest on it | It stays, and shows up to ten lines and what the app offers |
| Notification | Click, right-click | Open, dismiss |
| Inbox | Click one, click it again | Show what it says, open it |
| Panel | Click the name of the slide | Open the full tool |
| Panel | Scroll elsewhere, swipe sideways, click a dot | Change slide |
| Launcher | Click a name at the top | Change the list |
| Panel, launcher | Click outside | Close |
| Anywhere else | Right-click | Close |

A scroll keeps acting on what it started on, even if the box changes below the pointer. `Shift` has no effect on the bar, because Hyprland tells only the window with the keyboard about it, and the bar never takes the keyboard. Notices let clicks through to the window below, but notifications do not.

## Timer

The timer is a process of its own, so it survives a restart of isle. Its state is one line in `$XDG_RUNTIME_DIR/timer-state`: `<pid> running <end>`, `<pid> paused <seconds left>` or `<pid> done <anything>`, where the end is a Unix time. Scripts can read it, and change it by renaming a new file into its place. Without the file, the timer stops.

With `timer` in the settings, isle starts your own script instead, as `<script> --background <end>`. It has to write that line with its own process id, and to follow what others write there.

## Attention

When a window asks for the focus on a workspace or scratchpad you cannot see, a notice names it, and the workspaces show it in red until you go there. Examples are a link that opens in a browser elsewhere, or a terminal bell. With Do Not Disturb there is only the colour, except for browsers: whoever opens a link wants to know where it went.

## Lock screen

`isle lock` locks the screen and returns once nothing can be seen any more. The clock moves from the line to the middle, and the screen fades into the blurred wallpaper. `isle lock --now` does the same without moving, for right before the computer sleeps.

Type the password and press `Enter`. `Esc` or `Ctrl+U` clears it, and so do 30 seconds without a key. The island shows the keyboard layout if there are several, and `caps` if caps lock is on. A wrong password shows at once, but the next one is only checked after the usual pause.

Passwords are checked by PAM with the rules in `/etc/pam.d/isle`, or those of `login` if that file is not there.

The lock screen is a process of its own, `isle-lock`, so restarting or updating the island does not touch it. The compositor keeps the screen locked until it hears that the password was right. If the lock screen crashes, it starts again by itself. If even that fails, its shortcut works on the locked screen as well. This needs `allow_session_lock_restore` in Hyprland, which the file from above sets. To open the screen by hand, log in on a text console (`Ctrl+Alt+F3`) and run `pkill -USR1 isle-lock`. If no lock screen runs any more, run `hyprctl --instance 0 eval 'hl.clear_crashed_lockscreen()'` instead.

Scripts can tell that the screen is locked by `pgrep -x isle-lock`.

## Notifications

isle is a notification daemon (`org.freedesktop.Notifications`). Only one program can be that. While another one runs, such as swaync, isle waits and only toggles its Do Not Disturb. As soon as that one quits, isle takes over.

A notification stays for 4 to 10 seconds, depending on its length, or for as long as the app asks. A critical one stays until you act. If you do not act on the others, they wait in the inbox, and the bar shows a bell with their number. The inbox holds 50 and is empty after a restart.

Opening one tells the app, and goes to the window it came from. For `notify-send` in a terminal, that is the terminal, and in tmux the pane. Replying does the same, as there is no field for typing here. For anything else, isle tells the app, and goes to its window only if the app asks for that.

With Do Not Disturb, notifications go to the inbox without appearing, apart from critical ones. isle remembers the setting. It leaves out what it shows itself: the end of the timer, and new tracks of the players it follows.

`swaync-client` goes on working for Do Not Disturb (`-d`, `-D`, `-dn`, `-df`), the count (`-c`), clearing (`-C`) and opening the inbox (`-t`), so scripts need no change. If a notification arrives while isle is not running, D-Bus starts swaync, which then keeps the job. `pkill -x swaync` hands it back.

## Settings

`~/.config/isle/config.toml` is optional, and so is every line in it. This writes one with all settings, their defaults and what they do ([the same file here](contrib/config.toml)):

```sh
mkdir -p ~/.config/isle
isle config > ~/.config/isle/config.toml
```

Restart isle to apply a change, with `SUPER+SHIFT+W`. For example:

```toml
font = "JetBrainsMono Nerd Font Mono"
idle = 0                       # never close by itself
players = ["spotify"]          # leave out browsers and others
project_dirs = ["~/work"]

[open]
load = "terminal btop"         # what `e` starts on the load slide

[commands]
backup = "~/.local/bin/backup" # one more for the launcher

[colors]
base = "#1E1E2E"
```

`isle radius 0` and `isle border edge` try another look until the next start. The corners are superellipses, so the curvature is continuous (G2). Without an outline, a soft shadow sets the island apart from what is below.

## Limits

- Notifications show no pictures. Very long ones end in `…`.
- A mistake in `config.toml` is shown on the island, which then runs with the defaults.
- Bluetooth is for devices that are paired already, four at most. New ones need a tool such as blueman.
- What you copy from isle is on the clipboard for as long as isle runs.
- isle reads every copy at once, so `wl-copy --paste-once` is used up before you paste. `wl-copy --sensitive` is left alone.
- The load is read once a second, and only while its slide is open. Of GPUs, isle can only read the first one from NVIDIA, through `nvidia-smi`. It does not wake one that sleeps.
- There is no Wi-Fi picker, tray or album art.
- On a monitor with a scale above 1, isle is drawn at scale 1 and enlarged.
- Over a fullscreen window, hovering does nothing. What you call by key still appears, and so do its effects and warnings.
- Brightness is that of the laptop screen. It is shown as the eye sees it, so 50% is far less than half the light.

## Development

```sh
cargo test
cargo clippy -- -D warnings
isle render all --out /tmp/isle   # every view with sample data, as PNG
```

Sources in `src/sources` send events to the model in `src/state.rs`. Views in `src/views` are pure functions from the model to a list of drawing operations, so they can be rendered without Wayland. `src/shell.rs` owns the surfaces, input and animation. The lock screen in `src/lock` has its own.

The icons are the bold ones of [Phosphor](https://phosphoricons.com) (MIT, `assets/LICENSE-phosphor`). To add one, put its name into `assets/icons.py`, run that, and add it to `src/render/icons.rs` in the same place.
