# isle

A dynamic island for Hyprland. It replaces your bar, launcher, notifications and lock screen, and stays out of the way until you need it.

> [!NOTE]
> This is a personal project that I made for myself. Maintaining it is not a priority for me, so answers and fixes may take a few minutes, a while or never come. Really depends on how much free time I have. It is also vibecoded as shit, so things may or may not break, idk. So far they have worked nicely lol

![The launcher, and the slides for the time, music and sound](docs/isle.png)

## Install

Arch Linux:

```sh
git clone https://github.com/kebabzter/isle && cd isle/packaging && makepkg -si
```

Other distributions (x86_64). Run it again to update:

```sh
curl -fsSL https://raw.githubusercontent.com/kebabzter/isle/main/install.sh | sh
```

### From source

Needs Rust, `libpulse`, `libxkbcommon` and PAM.

```sh
git clone https://github.com/kebabzter/isle && cd isle
cargo build --release
install -Dm755 target/release/isle ~/.local/bin/isle
install -Dm644 -t ~/.local/share/isle contrib/hyprland.lua
```

## Set up Hyprland

Needs a Lua config (tested with Hyprland 0.57).

1. Add this to the end of `~/.config/hypr/hyprland.lua`:

   ```lua
   dofile("/usr/share/isle/hyprland.lua")                          -- Arch package
   dofile(os.getenv("HOME") .. "/.local/share/isle/hyprland.lua")  -- curl or source
   ```

2. Remove your old bar and notification daemon from the autostart (waybar, swaync, mako, dunst).
3. Log in again.

## Keys

`SUPER + /` shows all of them. The main ones:

| Key | Opens |
|---|---|
| `SUPER + SPACE` | Launcher: apps, windows, commands, sums |
| hold `SUPER` | Workspaces |
| `SUPER + I` | Panel: music, sound, time, system, load, inbox |
| `SUPER + G` | Projects, in tmux |
| `SUPER + SHIFT + V` | Clipboard |
| `SUPER + SHIFT + P` | PDFs |
| `SUPER + D` | Do Not Disturb |
| `SUPER + SHIFT + L` | Lock screen |
| `SUPER + SHIFT + W` | Restart isle |

Move with the arrows or `h` `j` `k` `l`, and close with `Esc`. The mouse works too: point at the top edge, scroll for volume.

To change keys, put this **before** the `dofile` line. isle takes its keys even if you already use them.

```lua
isle = {
    keys = {
        apps = "SUPER + R",  -- another key
        load = false,        -- no key
    },
    media = false,           -- keep your own volume and brightness keys
}
```

## Settings

Font, colours, size, folders, programs and more. Everything is explained in the file:

```sh
mkdir -p ~/.config/isle
isle config > ~/.config/isle/config.toml
```

Restart isle to apply.

## Lock screen

To lock by itself, put this in `~/.config/hypr/hypridle.conf` and restart hypridle. With curl or source, write `~/.local/bin/isle`.

```ini
general {
  lock_cmd = isle lock
  before_sleep_cmd = isle lock --now
  inhibit_sleep = 3
}

listener {
  timeout = 300
  on-timeout = loginctl lock-session
}
```

**Stuck?** Press `SUPER + SHIFT + L` again. If that does not help, press `Ctrl + Alt + F3`, log in, and run `pkill -USR1 isle-lock`.

## Calendar

Events come from GNOME Calendar. To add a Google account:

```sh
XDG_CURRENT_DESKTOP=GNOME gnome-control-center online-accounts
```

## Remove

Delete the `dofile` line, then run `sudo pacman -R isle`, or `rm -r ~/.local/bin/isle ~/.local/share/isle`.

## Contributing

Pull requests are welcome, and so are forks if I am too slow.

- **Bug:** open an issue with your Hyprland version, what you did, and what `isle` prints when you start it in a terminal.
- **Small fix:** open a pull request.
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
