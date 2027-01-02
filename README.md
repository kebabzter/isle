# isle

A dynamic island for Hyprland. It replaces your bar, launcher, notifications and lock screen, and stays out of the way until you need it.

> [!NOTE]
> This is a personal project that I made for myself. Maintaining it is not a priority for me, so answers and fixes may take a few minutes, a while or never come. Really depends on how much free time I have. It is also vibecoded as shit, so things may or may not break, idk. So far they have worked nicely lol

![A tour: the launcher, workspaces, music, sound, the calendar, brightness, a timer, a notification, and the themes](docs/isle.gif)

## Install

Needs Hyprland with a Lua config (`hyprland.lua`, tested with 0.57) on x86_64.

```sh
curl -fsSL https://raw.githubusercontent.com/kebabzter/isle/main/install.sh | sh
```

On Arch Linux this installs a package with pacman, elsewhere it goes into `~/.local`. Then `isle setup` connects it with Hyprland: the keys, your old bar and notification daemon, and the lock screen. It shows what it will do and asks once.

- **Update:** isle tells you when there is a new version. `isle update` installs it, or the same command again.
- **Something missing?** Run `isle setup` again.
- **Remove:** `isle setup --undo` puts your configs back and says how to delete the program.

## Keys

`SUPER + /` shows all of them. These are enough to start:

| Key | |
|---|---|
| `SUPER + SPACE` | Launcher: apps, windows, commands, sums |
| hold `SUPER` | Workspaces |
| `SUPER + I` | Panel: music, sound, time, timer, system, load, inbox |
| `SUPER + SHIFT + L` | Lock screen |

Move with the arrows or `h` `j` `k` `l`, switch tabs with `Tab`, and close with `Esc`. Inside, each key stands in front of what it does.

The mouse works too: point at the top edge, click, drag and scroll.

## Settings

Run `isle settings`, or type "settings" in the launcher. It applies as soon as you save, and isle tells you if a line is wrong.

To see what there is, `isle config` lists every setting with what you have now, and `isle config theme` explains one. `man 5 isle` has all of it. `isle look` switches between the look of a terminal and a clean one, which you can also put on a key.

```toml
look = "clean"       # the font and shapes of other apps, or terminal
theme = "grandpa"    # or basement, dark, light, gruvbox, nord...
style = "notch"      # attached to the top edge, instead of floating
line = false         # nothing on screen until you need it
lock_clock = "clean" # or dots, font, blocks
font = "Inter"       # any font

[keys]
apps = "SUPER + D"   # another key
dnd = false          # no key
```

**pywal or matugen?** Use the template in [contrib/colors](contrib/colors). The first lines say how.

## Your own tabs

A tab can be any program that prints text, such as the weather:

![A weather and a crypto tab](docs/tabs.png)

[How to make one](docs/tabs.md) takes a minute.

## Questions

**How do I add my Google calendar?** isle shows the events of GNOME Calendar. Add your account with `XDG_CURRENT_DESKTOP=GNOME gnome-control-center online-accounts`.

**When does it lock?** When you are away, and before sleep. The times are in `~/.config/hypr/hypridle.conf`.

**The lock screen is stuck?** Press `SUPER + SHIFT + L` again. If that does not help, press `Ctrl + Alt + F3`, log in, and run `pkill -USR1 isle-lock`.

**Can I unlock with a finger?** Enroll it with `fprintd-enroll`, and set `fingerprint = true`.

## From source

Needs Rust, `libpulse`, `libxkbcommon` and PAM.

```sh
git clone https://github.com/kebabzter/isle && cd isle
cargo build --release
install -Dm755 target/release/isle ~/.local/bin/isle
install -Dm644 -t ~/.local/share/man/man1 contrib/isle.1
install -Dm644 -t ~/.local/share/man/man5 contrib/isle.5
~/.local/bin/isle setup
```

## Contributing

Pull requests are welcome, and so are forks if I am too slow. [CONTRIBUTING.md](CONTRIBUTING.md) has the few things to know.

## License

MIT. Icons by [Phosphor](https://phosphoricons.com), and the digits of the clean clock by [Inter](https://rsms.me/inter).
