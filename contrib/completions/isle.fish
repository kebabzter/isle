# Completion of isle for fish.

complete -c isle -f

# Your own tabs go by the name of their program, up to the first dot.
function __isle_tabs
    set -l config $XDG_CONFIG_HOME
    test -n "$config"; or set config ~/.config
    for file in $config/isle/tabs/*
        string replace -r '\..*' '' (path basename $file)
    end
end

complete -c isle -n __fish_is_first_arg -a '(__isle_tabs)' -d 'your own tab'
complete -c isle -n __fish_is_first_arg -a apps -d 'launcher for apps, windows, commands and sums'
complete -c isle -n __fish_is_first_arg -a pdfs -d 'launcher for PDFs'
complete -c isle -n __fish_is_first_arg -a projects -d 'projects, which open in tmux'
complete -c isle -n __fish_is_first_arg -a clipboard -d 'what was copied lately'
complete -c isle -n __fish_is_first_arg -a panel -d 'panel where it was last'
complete -c isle -n __fish_is_first_arg -a music -d 'the player'
complete -c isle -n __fish_is_first_arg -a sound -d 'volume and outputs'
complete -c isle -n __fish_is_first_arg -a time -d 'calendar'
complete -c isle -n __fish_is_first_arg -a timer -d 'timer, or start one of some minutes'
complete -c isle -n __fish_is_first_arg -a system -d 'network, battery and devices'
complete -c isle -n __fish_is_first_arg -a load -d 'how busy the computer is'
complete -c isle -n __fish_is_first_arg -a inbox -d 'notifications'
complete -c isle -n __fish_is_first_arg -a keys -d 'the keys of isle'
complete -c isle -n __fish_is_first_arg -a peek -d 'the bar for a moment'
complete -c isle -n __fish_is_first_arg -a hold -d 'workspaces, if no release follows'
complete -c isle -n __fish_is_first_arg -a release -d 'hide the workspaces again'
complete -c isle -n __fish_is_first_arg -a combo -d 'the main key is part of a shortcut'
complete -c isle -n __fish_is_first_arg -a vol -d 'set the volume, or change it by a step'
complete -c isle -n __fish_is_first_arg -a light -d 'set how bright the screen is, or change it'
complete -c isle -n __fish_is_first_arg -a mute -d 'mute or unmute the sound'
complete -c isle -n __fish_is_first_arg -a mic -d 'mute or unmute the microphone'
complete -c isle -n __fish_is_first_arg -a open -d 'open the notification on screen'
complete -c isle -n __fish_is_first_arg -a dismiss -d 'put away the notification on screen'
complete -c isle -n __fish_is_first_arg -a clear -d 'put away all notifications'
complete -c isle -n __fish_is_first_arg -a dnd -d 'Do Not Disturb on or off'
complete -c isle -n __fish_is_first_arg -a radius -d 'try another corner radius'
complete -c isle -n __fish_is_first_arg -a border -d 'try another outline'
complete -c isle -n __fish_is_first_arg -a look -d 'switch between terminal and clean'
complete -c isle -n __fish_is_first_arg -a welcome -d 'the first keys to know'
complete -c isle -n __fish_is_first_arg -a quit -d 'stop the island'
complete -c isle -n __fish_is_first_arg -a restart -d 'stop the island and start it again'
complete -c isle -n __fish_is_first_arg -a update -d 'install the newest version'
complete -c isle -n __fish_is_first_arg -a setup -d 'connect isle with Hyprland'
complete -c isle -n __fish_is_first_arg -a settings -d 'open the settings in your editor'
complete -c isle -n __fish_is_first_arg -a config -d 'list all settings, or explain one'
complete -c isle -n __fish_is_first_arg -a lock -d 'lock the screen'
complete -c isle -n __fish_is_first_arg -a render -d 'draw a view to a PNG file'
complete -c isle -n __fish_is_first_arg -l version -d 'print the version'
complete -c isle -n __fish_is_first_arg -l help -d 'print the help'

complete -c isle -n '__fish_seen_subcommand_from setup' -l yes -d 'do not ask'
complete -c isle -n '__fish_seen_subcommand_from setup' -l undo -d 'take it all back'
complete -c isle -n '__fish_seen_subcommand_from lock' -l now -d 'without moving'
complete -c isle -n '__fish_seen_subcommand_from border' -a 'frame edge hairline none'
complete -c isle -n '__fish_seen_subcommand_from look' -a 'terminal clean'
# Without a terminal, it prints the file with all of them.
complete -c isle -n '__fish_seen_subcommand_from config' -a "keys open commands colors (isle config 2> /dev/null | string replace -rf '^#([a-z_]+) = .*' '\$1')"
