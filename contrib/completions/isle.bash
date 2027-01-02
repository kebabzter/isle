# Completion of isle for bash.

_isle() {
    local commands="apps pdfs projects clipboard panel music sound time system load
        inbox keys peek hold release combo vol light mute mic timer open dismiss
        clear dnd radius border look welcome quit restart setup update settings config lock
        render --version --help"
    local word=${COMP_WORDS[COMP_CWORD]} words='' file
    COMPREPLY=()
    if ((COMP_CWORD == 1)); then
        words=$commands
        # Your own tabs go by the name of their program, up to the first dot.
        for file in "${XDG_CONFIG_HOME:-$HOME/.config}"/isle/tabs/*; do
            file=${file##*/}
            [[ ${file%%.*} == *[![:alnum:]_-]* ]] || words+=" ${file%%.*}"
        done
    elif ((COMP_CWORD >= 2)); then
        case ${COMP_WORDS[1]} in
            setup) words='--yes --undo' ;;
            lock) words='--now' ;;
            border) words='frame edge hairline none' ;;
            look) words='terminal clean' ;;
            # Without a terminal, it prints the file with all of them.
            config) words="keys open commands colors $(isle config 2> /dev/null | sed -n 's/^#\([a-z_]*\) = .*/\1/p')" ;;
        esac
    fi
    mapfile -t COMPREPLY < <(compgen -W "$words" -- "$word")
}

complete -F _isle isle
