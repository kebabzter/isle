# isle

A dynamic island for Hyprland. It replaces your bar, launcher, notifications and lock screen, and stays out of the way until you need it.

> [!NOTE]
> This is a personal project that I made for myself. Maintaining it is not a priority for me, so answers and fixes may take a few minutes, a while or never come. Really depends on how much free time I have. It is also vibecoded as shit, so things may or may not break, idk. So far they have worked nicely lol

![A tour: the launcher, workspaces, music, sound, the calendar, a timer and a notification](docs/isle.gif)

## Install

Needs Hyprland with a Lua config (`hyprland.lua`, tested with 0.57) on x86_64.

```sh
curl -fsSL https://raw.githubusercontent.com/kebabzter/isle/main/install.sh | sh
```

On Arch Linux this installs a package with pacman, elsewhere it goes into `~/.local`. Then `isle setup` connects it with Hyprland: the keys, your old bar and notification daemon, and the lock screen. It asks before each change.

- **Update:** the same command.
- **Something missing?** Run `isle setup` again.
- **Remove:** `isle setup --undo` puts your configs back and says how to delete the program.

## Keys

`SUPER + /` shows all of them. The main ones:

| Key | Opens |
|---|---|
| `SUPER + SPACE` | Launcher: apps, windows, commands, sums |
| hold `SUPER` | Workspaces |
| `SUPER + I` | Panel: music, sound, time, timer, system, load, inbox |
| `SUPER + SHIFT + T` | Timer |
| `SUPER + G` | Projects, in tmux |
| `SUPER + SHIFT + V` | Clipboard |
| `SUPER + SHIFT + P` | PDFs |
| `SUPER + D` | Do Not Disturb |
| `SUPER + SHIFT + L` | Lock screen |
| `SUPER + SHIFT + W` | Restart isle |

Move with the arrows or `h` `j` `k` `l`, and close with `Esc`. The mouse works too: point at the top edge, scroll for volume.

## Settings

`isle settings` opens `~/.config/isle/config.toml` with everything in it, explained. Or type "settings" in the launcher. It applies as soon as you save, and the island tells you if a line is wrong.

```toml
theme = "gruvbox"    # or isle, catppuccin, nord, tokyo-night
style = "notch"      # attached to the top edge, instead of floating

[keys]
apps = "SUPER + D"   # another key
dnd = false          # no key
```

## Tabs

Pick the tabs of the panel and their order in the settings:

```toml
tabs = ["time", "music", "weather"]
```

`weather` is not built in. It is a program in `~/.config/isle/tabs`, in any language, and isle shows what it prints:

```sh
#!/bin/sh
printf 'disk\t%s\n' "$(df --output=pcent / | tail -1)"
printf 'updates\t\033[33m%s\033[0m\n' "$(checkupdates | wc -l)"
```

- **Layout:** up to 12 lines of 34 characters. What comes after a tab stop (`\t`) goes to the right edge.
- **Colours:** those of a terminal, which isle takes from your theme.
- **When it runs:** each time you open the tab. Put a time in the name to change that: `weather.10m.sh` runs at most every 10 minutes, and `cpu.2s.sh` every 2 seconds while you look.
- **Not showing up?** It needs `chmod +x`. If it fails, the tab says why.

A tab can do anything that you can do, so read those of others before you use them.

![A weather and a crypto tab](docs/tabs.png)

Both are examples in Rust, one file each: [weather](contrib/tabs/weather.rs) and [crypto](contrib/tabs/crypto.rs).

## Timer

Press `SUPER + SHIFT + T`, type the minutes and press `Enter`. `1:30` is an hour and a half. While it runs, `Space` pauses it and `R` resets it.

## Lock screen

`isle setup` connects it with hypridle, which locks when you are away and before sleep. The times are in `~/.config/hypr/hypridle.conf`.

**Stuck?** Press `SUPER + SHIFT + L` again. If that does not help, press `Ctrl + Alt + F3`, log in, and run `pkill -USR1 isle-lock`.

## Calendar

Events come from GNOME Calendar. To add a Google account:

```sh
XDG_CURRENT_DESKTOP=GNOME gnome-control-center online-accounts
```

## From source

Needs Rust, `libpulse`, `libxkbcommon` and PAM.

```sh
git clone https://github.com/kebabzter/isle && cd isle
cargo build --release
install -Dm755 target/release/isle ~/.local/bin/isle
~/.local/bin/isle setup
```

## Contributing

Pull requests are welcome, and so are forks if I am too slow.

- **Bug:** open an issue with what `isle --version` and `hyprctl version` say, what you did, and what `isle` prints when you start it in a terminal. If it crashed, add `~/.local/state/isle/crashes`, which only says when and where.
- **Small fix:** open a pull request.
- **Tab:** add yours to `contrib/tabs`.
- **New feature:** open an issue first. isle should stay minimal, so I may say no.

Before a pull request:

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -- render all --out /tmp/isle   # draws every view to a PNG
```

`src/sources` collects what happens, `src/state.rs` holds it, `src/views` draws it, `src/shell.rs` handles windows and input, and `src/lock` is the lock screen.

## License

MIT. Icons by [Phosphor](https://phosphoricons.com).
