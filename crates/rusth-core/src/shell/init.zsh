# Restore ZDOTDIR before the user's .zshenv, .zprofile, .zshrc and .zlogin.
if [[ $ZDOTDIR == /tmp/rusth.?????????? && ${(%):-%x} == "$ZDOTDIR/.zshenv" ]]; then
    command rm -f -- "$ZDOTDIR/.zshenv"
    command rmdir -- "$ZDOTDIR"
fi
if [[ -n $RUSTH_HAD_ZDOTDIR ]]; then
    export ZDOTDIR=$RUSTH_ZDOTDIR
else
    unset ZDOTDIR
fi
unset RUSTH_ZDOTDIR RUSTH_HAD_ZDOTDIR
[[ ! -r ${ZDOTDIR-$HOME}/.zshenv ]] || source "${ZDOTDIR-$HOME}/.zshenv"

__rusth_preexec() {
    printf '\033]133;C\007'
}
__rusth_precmd() {
    local rc=$?
    if [[ $PS1 == *']133;'* || $PS1 == *']633;'* ]] && [[ -z ${__rusth_started-} ]]; then
        precmd_functions=(${precmd_functions:#__rusth_precmd})
        return "$rc"
    fi
    if [[ -n ${__rusth_started-} ]]; then
        printf '\033]133;D;%d\007' "$rc"
    else
        typeset -g __rusth_started=1
        preexec_functions+=(__rusth_preexec)
    fi
    if [[ $PS1 != *']133;'* && $PS1 != *']633;'* ]]; then
        PS1=$'%{\033]133;A\007%}'"$PS1"$'%{\033]133;B\007%}'
    fi
    return "$rc"
}
precmd_functions+=(__rusth_precmd)
