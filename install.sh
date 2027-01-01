#!/bin/sh
# Install isle, or update it:
#
#     curl -fsSL https://raw.githubusercontent.com/kebabzter/isle/main/install.sh | sh
#
# It goes into ~/.local, or into $PREFIX. Your settings and those of Hyprland
# stay as they are.
set -eu

die() {
    printf 'isle: %s\n' "$1" >&2
    exit 1
}

# In a function, so that nothing runs if the download of this file breaks off.
main() {
    repo=https://github.com/kebabzter/isle
    from=${ISLE_FROM:-$repo/releases/latest/download}
    prefix=${PREFIX:-$HOME/.local}
    archive=isle-x86_64-linux.tar.gz

    [ "$(uname -sm)" = "Linux x86_64" ] ||
        die "there is only a build for Linux on x86_64. For others, see $repo#from-source"
    for tool in curl tar gzip sha256sum install ldd; do
        command -v "$tool" > /dev/null || die "this needs $tool"
    done

    dir=$(mktemp -d)
    trap 'rm -rf "$dir"' EXIT
    for file in "$archive" "$archive.sha256"; do
        curl -fsSL -o "$dir/$file" "$from/$file" || die "cannot download $from/$file"
    done
    (cd "$dir" && sha256sum -c "$archive.sha256" > /dev/null 2>&1) ||
        die "the download is damaged, as its checksum is wrong"
    tar -xzf "$dir/$archive" -C "$dir"

    missing=$(ldd "$dir/isle/isle" 2> /dev/null | sed -n 's/^[[:space:]]*\(.*\) => not found$/\1/p' | tr '\n' ' ')
    [ -z "$missing" ] ||
        die "install these libraries first: $missing(from libpulse, libxkbcommon and pam)"
    "$dir/isle/isle" --help > /dev/null ||
        die "the build does not run on this system. To make your own, see $repo#from-source"

    install -Dm755 "$dir/isle/isle" "$prefix/bin/isle"
    install -Dm644 "$dir/isle/hyprland.lua" "$prefix/share/isle/hyprland.lua"
    install -Dm644 "$dir/isle/config.toml" "$prefix/share/isle/config.toml"

    printf 'isle is in %s\n\n' "$prefix/bin/isle"
    printf 'Put this at the end of ~/.config/hypr/hyprland.lua, and log in again:\n\n'
    printf '    dofile("%s")\n\n' "$prefix/share/isle/hyprland.lua"
    printf 'If you have just updated it, SUPER + SHIFT + W restarts it.\n'
    printf 'More about it: %s#set-up-hyprland\n' "$repo"
}

main "$@"
