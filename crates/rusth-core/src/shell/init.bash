# --rcfile is interactive but non-login. Source the usual login profiles in order.
exec 3<&-
if [[ -r /etc/profile ]]; then . /etc/profile; fi
for __rusth_file in ~/.bash_profile ~/.bash_login ~/.profile; do
    if [[ -r $__rusth_file ]]; then . "$__rusth_file"; break; fi
done
unset __rusth_file
# Respect shells which already mark prompts. PS0 requires Bash 4.4.
if [[ $PS1 == *']133;'* || $PS1 == *']633;'* ]] ||
   (( BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] < 404 )); then
    return
fi
__rusth_before_prompt() {
    local rc=$?
    if [[ -n ${__rusth_started-} ]]; then printf '\033]133;D;%d\007' "$rc"; fi
    __rusth_started=1
    return "$rc"
}
__rusth_prompt() {
    local rc=$?
    if [[ $PS1 != *']133;'* && $PS1 != *']633;'* ]]; then
        PS1='\[\e]133;A\a\]'"$PS1"'\[\e]133;B\a\]'
    fi
    return "$rc"
}
# Keep each existing hook intact, including array elements on Bash 5.1+.
if (( BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 501 )); then
    PROMPT_COMMAND=(__rusth_before_prompt "${PROMPT_COMMAND[@]}" __rusth_prompt)
else
    PROMPT_COMMAND=$'__rusth_before_prompt\n'"${PROMPT_COMMAND-}"$'\n__rusth_prompt'
fi
PS0='\e]133;C\a'"${PS0-}"
