# isle

A small island at the top of the screen for Hyprland. It replaces a status bar and an app launcher, and stays out of sight until you need it.

It looks like a terminal: one font, few colours, no gradients. One box grows and shrinks between views.

| View | Shows | Opens with |
|---|---|---|
| Bar | Playing track, timer, sound, DND, network, battery, layout, clock | Pointer at the top edge, or `isle peek` |
| Workspaces | Each workspace and its apps | Holding `SUPER` |
| Flash | What just changed: volume, layout, track, charger, low battery, network | By itself, for a moment |
| Music | Track, progress, controls | `isle music` |
| Sound | Volume, output device, microphone | `isle sound` |
| Time | Clock, timer, calendar | `isle time` |
| System | Layout, DND, network, battery | `isle system` |
| Launcher | Apps and PDFs | `isle apps`, `isle pdf` |

Parts without a source are left out: no battery means no battery glyph.

## Install

You need Rust, `libpulse`, `libxkbcommon` and a Nerd Font (CaskaydiaCove by default).

```sh
cargo build --release
install -Dm755 target/release/isle ~/.local/bin/isle
```

Try it next to your current bar with `~/.local/bin/isle`, and stop it with `~/.local/bin/isle quit`.

## Switch over

`contrib/dotfiles.patch` changes `.config/hypr/hyprland.lua` only. It starts isle instead of waybar, points the launcher and volume keys at isle, and adds the shortcuts below.

```sh
cd ~/dotfiles
git apply ~/dev/temporary-name/contrib/dotfiles.patch
pkill -x waybar
hyprctl reload
setsid -f ~/.local/bin/isle
```

To go back:

```sh
cd ~/dotfiles
git apply -R ~/dev/temporary-name/contrib/dotfiles.patch
~/.local/bin/isle quit
hyprctl reload
setsid -f waybar
```

Waybar and wofi stay installed.

## Keys

Anywhere, after the switch-over:

| Key | Does |
|---|---|
| hold `SUPER` | Workspaces |
| `SUPER+SPACE`, `SUPER+R` | Apps |
| `SUPER+SHIFT+P` | PDFs |
| `SUPER+I` | Panel, at the slide you used last |
| `SUPER+N` / `A` / `T` / `Y` | Music (now playing) / sound (audio) / time / system |
| `SUPER+B` | Bar for three seconds |
| volume keys | 5%, with `Shift` 1% |
| `SUPER+SHIFT+W` | Restart isle |

The same shortcut closes what it opened. Letters below work in any keyboard layout.

In the panel:

| Key | Does |
|---|---|
| `Tab`, `Shift+Tab` | Next, previous slide |
| `1` `2` `3` `4` | Music, sound, time, system |
| `h` `j` `k` `l`, arrows | Move between items |
| `h` `l` on a slider | Volume by 5%, song by 5 s. With `Shift`: 1% or 1 s |
| `h` `l` on the calendar | Previous, next month. `Space` goes back to today |
| `Space`, `Enter` | Toggle or switch the item: play, mute, output, DND, layout |
| `n` `p` | Next, previous track |
| `-` `=` | Volume down, up |
| `m` `i` `o` `d` | Mute, mute microphone, next output, Do Not Disturb |
| `q`, `Esc` | Close |

The last four rows work on every slide. What changed shows up in the corner if the slide does not show it.

In the launcher:

| Key | Does |
|---|---|
| `Tab` | Switch between apps and PDFs |
| `Down` `Up`, `Ctrl+N` `Ctrl+P`, `Ctrl+J` `Ctrl+K` | Move |
| `Enter` | Open |
| `Ctrl+D` `Ctrl+B` | Move by a page |
| `Ctrl+U`, `Ctrl+W` | Clear, delete a word |
| `Esc`, `Ctrl+C` | Close |

Text typed in the Bulgarian layout also matches by its US keys. What you open often moves up.

## Pointer

| On | Do | Does |
|---|---|---|
| Bar | Scroll anywhere | Volume, 2% for each notch |
| Bar | Middle-click | Mute |
| Bar | Click a glyph | Open its slide |
| Volume, song position | Drag | Set it. With `Shift` it moves five times slower |
| Volume on the sound slide | Scroll | Volume, with `Shift` 1% for each notch |
| Panel | Scroll elsewhere, swipe sideways, click a dot | Change slide |
| Anywhere | Right-click, click outside | Close |

A scroll keeps acting on what it started on, even if the box changes below the pointer. `Shift` has no effect on the bar, because Hyprland tells only the window with the keyboard about it, and the bar never takes the keyboard. Notices let clicks through to the window below.

## Settings

`~/.config/isle/config.toml` is optional. These are the defaults:

```toml
font = "CaskaydiaCove Nerd Font Mono"
icon_font = "CaskaydiaCove Nerd Font"
font_size = 15.0
radius = 14.0          # 0 is square
# border = "hairline"  # or edge, frame, none. By default hairline if round, frame if square
motion = true          # false switches views at once
edge_width = 480       # width of the strip that reveals the bar, in pixels
top = 4                # gap above the island, in pixels
players = ["spotify"]  # MPRIS names
terminal = "kitty"     # for terminal apps
pdf_viewer = "zathura"
pdf_dirs = ["~/Documents", "~/books"]

[colors]
base = "#181712"
bright = "#E8DDB5"
# also: text, dim, faint, green, aqua, blue, yellow, plum, clay, red
```

`isle radius 0` and `isle border edge` try another look until the next start. The corners are superellipses, so the curvature is continuous (G2).

## Limits

- swaync still shows notifications. isle only toggles its DND.
- A mistake in `config.toml` is shown on the island, which then runs with the defaults.
- There is no Wi-Fi picker, Bluetooth, tray or album art.
- On a monitor with a scale above 1, isle is drawn at scale 1 and enlarged.
- Over a fullscreen window, hovering does nothing. What you call by key still appears, and so do its effects and warnings.
- The brightness flash follows the backlight. The brightness keys need `brightnessctl`.

## Development

```sh
cargo test
cargo clippy -- -D warnings
isle render all --out /tmp/isle   # every view with sample data, as PNG
```

Sources in `src/sources` send events to the model in `src/state.rs`. Views in `src/views` are pure functions from the model to a list of drawing operations, so they can be rendered without Wayland. `src/shell.rs` owns the surfaces, input and animation.
