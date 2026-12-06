# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
# Run inside a new Linux guest shell owned by the authenticated workspace.
set -eu
umask 077
bb=/run/kw-lower/bin/busybox
config=${HERDER_CONFIG:-${XDG_CONFIG_HOME:-"$HOME/.config"}/herder/daemon.toml}
data=${XDG_DATA_HOME:-"$HOME/.local/share"}/herder
fail() {
    # Messages below are fixed strings, never daemon output or credentials.
    printf '\036HERDER_RESULT {"error":"%s"}\n' "$1"
    exit 1
}
mkdir -p "$(dirname "$config")" "$data"
exec 9>"$data/workspace-setup.lock"
"$bb" flock -n 9 || fail 'Setup is already running. Try again shortly.'
if [ ! -e "$config" ]; then
    (set -C; printf 'listen = "127.0.0.1:7447"\n' >"$config")
fi
if grep -Eq '^[[:space:]]*data_dir[[:space:]]*=' "$config"; then
    # Use ordinary absolute TOML path strings. Never evaluate user configuration as shell.
    custom=$(sed -n 's/^[[:space:]]*data_dir[[:space:]]*=[[:space:]]*"\(\/[^"\\]*\)"[[:space:]]*\(#.*\)\{0,1\}$/\1/p' "$config")
    [ -d "$custom" ] || fail 'Open the guest terminal to set up Herder with its custom data directory.'
    data=$custom
fi
socket=$data/control.sock
control() {
    # Each profile includes either Perl's core socket module or Bun.
    if [ -x /usr/bin/perl ]; then
        /usr/bin/perl -MIO::Socket::UNIX -e '
            alarm 10;
            my $s = IO::Socket::UNIX->new(Type => SOCK_STREAM, Peer => $ARGV[0]) or exit 1;
            print $s qq({"type":"$ARGV[1]"}\n);
            my $reply = <$s>; defined $reply or exit 1; print $reply;
        ' "$socket" "$1"
    else
        /usr/local/bin/bun -e '
            const [path, type] = process.argv.slice(-2);
            const s = require("node:net").connect(path, () => s.write(JSON.stringify({type}) + "\n"));
            let reply = "";
            s.setTimeout(10000, () => s.destroy(new Error("timeout")));
            s.on("error", () => process.exit(1)).on("data", d => {
                reply += d;
                if (reply.includes("\n")) { console.log(reply.split("\n")[0]); s.destroy(); }
            });
        ' "$socket" "$1"
    fi
}
if [ ! -S "$socket" ] || ! address=$(control address 2>/dev/null); then
    # Ubuntu Base has the verified CA bundle in the console tools prefix.
    if [ -z "${SSL_CERT_FILE:-}" ] && [ ! -e /etc/ssl/certs/ca-certificates.crt ] &&
        [ ! -e /etc/ssl/cert.pem ] && [ -s /opt/kwtools/etc/ssl/certs/ca-certificates.crt ]; then
        export SSL_CERT_FILE=/opt/kwtools/etc/ssl/certs/ca-certificates.crt
    fi
    # A listening daemon can be busy. Starting another against its data would be unsafe.
    if [ -S "$socket" ] && awk -v path="$socket" '$8 == path { found=1 } END { exit !found }' /proc/net/unix; then
        fail 'Herder is busy. Try again shortly.'
    fi
    "$bb" setsid /usr/local/bin/herder daemon --config "$config" </dev/null >/dev/null 2>&1 9>&- &
    pid=$!
    n=0
    until [ -S "$socket" ] && address=$(control address 2>/dev/null); do
        kill -0 "$pid" 2>/dev/null && [ "$n" -lt 90 ] || fail 'Herder could not start. Run herder doctor in the guest terminal.'
        n=$((n + 1))
        sleep 1
    done
fi
enrollment=$(control own) || fail 'Herder could not open enrollment.'
printf '\036HERDER_RESULT {"address":%s,"enrollment":%s}\n' "$address" "$enrollment"
