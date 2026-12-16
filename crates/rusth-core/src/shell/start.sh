# Executed by sh only for connections that opted into startup integration.
# Keep the SSH login shell and its profiles. No changes to user's dotfiles.
shell=${SHELL:-/bin/sh}
case "${shell##*/}" in
    bash)
        [ -d /dev/fd ] || exec "$shell" -l
        exec "$shell" --rcfile /dev/fd/3 -i 3<<'RUSTH_BASH'
@BASH@
RUSTH_BASH
        ;;
    zsh)
        dir=$(mktemp -d /tmp/rusth.XXXXXXXXXX) || exec "$shell" -l
        if ! cat > "$dir/.zshenv" <<'RUSTH_ZSH'
@ZSH@
RUSTH_ZSH
        then
            rm -f "$dir/.zshenv"
            rmdir "$dir"
            exec "$shell" -l
        fi
        RUSTH_ZDOTDIR=${ZDOTDIR-} RUSTH_HAD_ZDOTDIR=${ZDOTDIR+x} ZDOTDIR=$dir exec "$shell" -il
        ;;
    *) exec "$shell" -l ;;
esac
