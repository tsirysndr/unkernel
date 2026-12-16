#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
umask 077
for tool in tailscaled tailscale; do
    command -v "$tool" >/dev/null || {
        echo "Install the standalone Tailscale CLI and daemon (macOS: brew install tailscale)." >&2
        exit 1
    }
done
IFS= read -r controller <&3
IFS= read -r key <&3
exec 3<&-
dir=$(mktemp -d /tmp/unkernel-net.XXXXXXXX)
pid=
cleanup() {
    if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
    rm -rf "$dir"
}
trap cleanup EXIT
trap 'exit 0' HUP INT TERM
printf '%s' "$key" > "$dir/key"
unset key
# The daemon selects a free TCP port and reports it on stderr.
tailscaled --tun=userspace-networking --state=mem: --statedir="$dir" --socket="$dir/socket" \
    --port=0 --socks5-server=127.0.0.1:0 >"$dir/log" 2>&1 &
pid=$!
count=0
while [ ! -S "$dir/socket" ]; do
    if ! kill -0 "$pid" 2>/dev/null || [ "$count" -ge 100 ]; then
        echo "Sandbox network daemon did not start." >&2
        tail -5 "$dir/log" >&2
        exit 1
    fi
    count=$((count + 1))
    sleep .1
done
tailscale --socket="$dir/socket" up --login-server="$controller" --auth-key="file:$dir/key" \
    --hostname="sandbox-client-$(basename "$dir" | cut -d. -f2 | tr '[:upper:]' '[:lower:]')" \
    --accept-dns=false --accept-routes=false --shields-up --timeout=45s
rm -f "$dir/key"
proxy=$(sed -n 's/.*SOCKS5[^0-9]*\(127\.0\.0\.1:[0-9][0-9]*\).*/\1/p' "$dir/log" | head -1)
if [ -t 1 ] && ( : </dev/tty ) 2>/dev/null; then
    mkdir "$dir/bin"
    cat > "$dir/bin/ping" <<'PING'
#!/bin/sh
limit=0
OPTIND=1
while getopts 'c:' flag; do
    case "$flag" in
        c) limit=$OPTARG ;;
        *) echo "Usage: ping [-c COUNT] HOST" >&2; exit 2 ;;
    esac
done
shift "$((OPTIND - 1))"
case "$limit" in ''|*[!0-9]*) echo "Expected a numeric ping count" >&2; exit 2 ;; esac
if [ "$#" -ne 1 ]; then echo "Usage: ping [-c COUNT] HOST" >&2; exit 2; fi
trap 'exit 130' INT
sent=0
result=1
while :; do
    tailscale --socket="$UNKERNEL_NETWORK_SOCKET" ping --icmp --until-direct=false -c 1 "$1"
    case $? in 0) result=0 ;; 130) exit 130 ;; esac
    sent=$((sent + 1))
    if [ "$limit" -gt 0 ] && [ "$sent" -ge "$limit" ]; then exit "$result"; fi
    sleep 1 || exit 130
done
PING
    chmod 700 "$dir/bin/ping"
    cat > "$dir/shellrc" <<'SHELLRC'
unalias tailscale ping 2>/dev/null || :
unset -f ping 2>/dev/null || :
export PATH="${UNKERNEL_NETWORK_SOCKET%/*}/bin:$PATH"
tailscale() { command tailscale --socket="$UNKERNEL_NETWORK_SOCKET" "$@"; }
_unkernel_prompt() {
    PS1='sandbox-net $ '
    if [ "${TERM:-dumb}" != dumb ] && [ -z "${NO_COLOR:-}" ]; then
        if [ -n "${ZSH_VERSION:-}" ]; then
            PS1=$'%{\e[38;2;123;110;248m%}sandbox-net%{\e[0m%} $ '
        elif [ -n "${BASH_VERSION:-}" ]; then
            PS1='\[\033[38;2;123;110;248m\]sandbox-net\[\033[0m\] $ '
        else
            PS1=$(printf '\033[38;2;123;110;248msandbox-net\033[0m $ ')
        fi
    fi
}
_unkernel_prompt
SHELLRC
    echo "Connected. Run tailscale status to list peers, then ping -c 3 SANDBOX_IP."
    if [ -n "$proxy" ]; then echo "For HTTP: curl --proxy socks5h://$proxy http://SANDBOX_IP:PORT"; fi
    echo "Type exit or press Ctrl-D to disconnect."
    # The join script is piped into sh. Read commands from the terminal instead.
    # Let Ctrl-C interrupt a command in the shell without tearing down the daemon.
    trap ':' INT
    (
        trap - INT
        export UNKERNEL_NETWORK_SOCKET="$dir/socket"
        user_shell=${SHELL:-/bin/sh}
        caller=${UNKERNEL_CALLER##*/}
        caller=${caller#-}
        case "$caller" in
            bash|zsh|fish)
                if [ "$caller" != "${user_shell##*/}" ]; then
                    user_shell=$(command -v "$caller" || printf %s "$user_shell")
                fi
                ;;
        esac
        unset UNKERNEL_CALLER
        case "${user_shell##*/}" in
            bash)
                cat > "$dir/bashrc" <<'BASHRC'
if [[ -r ~/.bashrc ]]; then source ~/.bashrc; fi
source "${UNKERNEL_NETWORK_SOCKET%/*}/shellrc"
if (( BASH_VERSINFO[0] > 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1) )); then
    PROMPT_COMMAND+=('_unkernel_prompt')
else
    PROMPT_COMMAND="${PROMPT_COMMAND:-}"$'\n''_unkernel_prompt'
fi
BASHRC
                exec "$user_shell" --rcfile "$dir/bashrc" -i
                ;;
            zsh)
                # Use the normal startup directory inside each user file. A user's
                # .zshenv can itself select a new ZDOTDIR for the rest of startup.
                export UNKERNEL_USER_ZDOTDIR="${ZDOTDIR-$HOME}"
                cat > "$dir/.zshenv" <<'ZSHENV'
ZDOTDIR=$UNKERNEL_USER_ZDOTDIR
if [[ -r $ZDOTDIR/.zshenv ]]; then source "$ZDOTDIR/.zshenv"; fi
UNKERNEL_USER_ZDOTDIR=${ZDOTDIR-$HOME}
ZDOTDIR=${UNKERNEL_NETWORK_SOCKET%/*}
ZSHENV
                cat > "$dir/.zshrc" <<'ZSHRC'
ZDOTDIR=$UNKERNEL_USER_ZDOTDIR
unset UNKERNEL_USER_ZDOTDIR
if [[ -r $ZDOTDIR/.zshrc ]]; then source "$ZDOTDIR/.zshrc"; fi
source "${UNKERNEL_NETWORK_SOCKET%/*}/shellrc"
autoload -Uz add-zsh-hook
add-zsh-hook precmd _unkernel_prompt
ZSHRC
                export ZDOTDIR="$dir"
                exec "$user_shell" -i
                ;;
            fish)
                # Fish runs --init-command after loading its normal interactive configuration.
                cat > "$dir/network.fish" <<'FISHRC'
function tailscale
    command tailscale --socket="$UNKERNEL_NETWORK_SOCKET" $argv
end
function ping
    set -l wrapper (dirname "$UNKERNEL_NETWORK_SOCKET")/bin/ping
    command "$wrapper" $argv
end
function fish_prompt
    if test "$TERM" != dumb; and test -z "$NO_COLOR"
        printf '\033[38;2;123;110;248msandbox-net\033[0m $ '
    else
        printf 'sandbox-net $ '
    end
end
FISHRC
                exec "$user_shell" -i -C 'source (dirname "$UNKERNEL_NETWORK_SOCKET")/network.fish'
                ;;
            *) ENV="$dir/shellrc" exec /bin/sh -i ;;
        esac
    ) </dev/tty
    exit
fi
echo "Connected. In another terminal:"
echo "  tailscale --socket='$dir/socket' status"
if [ -n "$proxy" ]; then echo "  curl --proxy socks5h://$proxy http://SANDBOX_IP:PORT"; fi
echo "Press Ctrl-C here to disconnect."
wait "$pid"
