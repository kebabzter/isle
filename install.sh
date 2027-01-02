#!/bin/sh
# Install isle, or update it:
#
#     curl -fsSL https://raw.githubusercontent.com/kebabzter/isle/main/install.sh | sh
#
# On Arch Linux it is a package for pacman. Elsewhere it goes into ~/.local, or
# into $PREFIX. At the end, `isle setup` shows what it will change and asks.
set -eu

die() {
    printf 'isle: %s\n' "$1" >&2
    exit 1
}

# In a function, so that nothing runs if the download of this file breaks off.
main() {
    repo=https://github.com/kebabzter/isle
    from=${ISLE_FROM:-$repo/releases/latest/download}

    [ "$(uname -sm)" = "Linux x86_64" ] ||
        die "there is only a build for Linux on x86_64. For others, see $repo#from-source"

    # Who has it in ~/.local already gets the new one there.
    if [ -z "${PREFIX:-}" ] && [ ! -e "$HOME/.local/bin/isle" ] &&
        command -v pacman > /dev/null && command -v sudo > /dev/null; then
        kind=package file=isle-x86_64.pkg.tar.zst
    else
        kind=archive file=isle-x86_64-linux.tar.gz
    fi
    for tool in curl tar gzip sha256sum install ldd; do
        command -v "$tool" > /dev/null || die "this needs $tool"
    done

    dir=$(mktemp -d)
    trap 'rm -rf "$dir"' EXIT
    printf 'Downloading isle\n'
    for name in "$file" "$file.sha256"; do
        curl -fsSL -o "$dir/$name" "$from/$name" || die "cannot download $from/$name"
    done
    (cd "$dir" && sha256sum -c "$file.sha256" > /dev/null 2>&1) ||
        die "the download is damaged, as its checksum is wrong"

    if [ "$kind" = package ]; then
        # Its questions are for the terminal, as this script may be the input.
        sudo pacman -U "$dir/$file" < "$(answers)" || die "pacman did not install it"
        isle=/usr/bin/isle
    else
        from_archive
    fi

    printf '\n'
    "$isle" setup < "$(answers)" || printf '\nisle is installed. To connect it later: %s setup\n' "$isle"
}

# Where to read what the user types.
answers() {
    if (: < /dev/tty) 2> /dev/null; then echo /dev/tty; else echo /dev/null; fi
}

from_archive() {
    prefix=${PREFIX:-$HOME/.local}
    tar -xzf "$dir/$file" -C "$dir"
    missing=$(ldd "$dir/isle/isle" 2> /dev/null | sed -n 's/^[[:space:]]*\(.*\) => not found$/\1/p' | tr '\n' ' ')
    [ -z "$missing" ] ||
        die "install these libraries first: $missing(from libpulse, libxkbcommon and pam)"
    "$dir/isle/isle" --help > /dev/null ||
        die "the build does not run on this system. To make your own, see $repo#from-source"

    install -Dm755 "$dir/isle/isle" "$prefix/bin/isle"
    share hyprland.lua isle/hyprland.lua
    share config.toml isle/config.toml
    share isle.1 man/man1/isle.1
    share isle.5 man/man5/isle.5
    share completions/isle.bash bash-completion/completions/isle
    share completions/_isle zsh/site-functions/_isle
    share completions/isle.fish fish/vendor_completions.d/isle.fish
    for path in "$dir"/isle/tabs/* "$dir"/isle/colors/*; do
        name=${path#"$dir/isle/"}
        share "$name" "isle/$name"
    done
    isle=$prefix/bin/isle
    printf 'isle is in %s\n' "$isle"
}

# Put a file from the archive below `share`. Older releases do not have all.
share() {
    [ ! -f "$dir/isle/$1" ] || install -Dm644 "$dir/isle/$1" "$prefix/share/$2"
}

main "$@"
