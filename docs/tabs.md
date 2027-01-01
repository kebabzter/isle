# Your own tabs

1. Put a program into `~/.config/isle/tabs`, in any language. This one is `disk.sh`:

   ```sh
   #!/bin/sh
   printf 'disk\t%s\n' "$(df --output=pcent / | tail -1)"
   printf 'kernel\t\033[33m%s\033[0m\n' "$(uname -r)"
   ```

2. Make it executable: `chmod +x ~/.config/isle/tabs/disk.sh`
3. Add its name in `isle settings`, and a key if you like:

   ```toml
   tabs = ["time", "music", "disk"]

   [keys]
   disk = "SUPER + E"
   ```

If something is wrong with it, the tab says what.

## What to print

- Up to 12 lines of 34 characters.
- What comes after a tab stop (`\t`) goes to the right edge.
- Colours are those of a terminal. isle takes them from your theme.

## When it runs

Each time you open the tab. A time in the name changes that:

- `weather.10m.sh` runs at most every 10 minutes.
- `cpu.2s.sh` runs every 2 seconds while you look.

## Examples

[Weather](../contrib/tabs/weather.rs) and [crypto](../contrib/tabs/crypto.rs) are one Rust file each. The first lines say how to build them.

A tab can do anything that you can do, so read those of others before you use them.
