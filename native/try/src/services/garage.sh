# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
# Invoked under manage.sh's per-container lock. Keep all generated secrets
# off the terminal and out of command arguments.
configure_garage() {
    local dir=$1 credentials=$2 group=$3 envfile
    install -d -m 700 "$dir"
    envfile="$dir/container.env"
    if [[ ! -s $envfile ]]; then
        (umask 077
         printf 'GARAGE_DEFAULT_ACCESS_KEY=GK%s\nGARAGE_DEFAULT_SECRET_KEY=%s\nGARAGE_DEFAULT_BUCKET=sandbox\n' \
             "$(openssl rand -hex 16)" "$(openssl rand -hex 32)" >"$envfile.tmp")
        mv "$envfile.tmp" "$envfile"
    fi
    if [[ ! -s $dir/garage.toml ]]; then
        (umask 077
         cat >"$dir/garage.toml.tmp" <<TOML
metadata_dir = "/var/lib/garage/meta"
data_dir = "/var/lib/garage/data"
db_engine = "sqlite"
replication_factor = 1
rpc_bind_addr = "127.0.0.1:3901"
rpc_public_addr = "127.0.0.1:3901"
rpc_secret = "$(openssl rand -hex 32)"
[s3_api]
s3_region = "garage"
api_bind_addr = "0.0.0.0:3900"
TOML
        )
        mv "$dir/garage.toml.tmp" "$dir/garage.toml"
    fi
    # The credentials directory is root-owned. The login user's group can
    # read only its sandbox's S3 client profile.
    (umask 077
     sed -e 's/^GARAGE_DEFAULT_ACCESS_KEY=/export AWS_ACCESS_KEY_ID=/' \
         -e 's/^GARAGE_DEFAULT_SECRET_KEY=/export AWS_SECRET_ACCESS_KEY=/' \
         -e '/^GARAGE_DEFAULT_BUCKET=/d' "$envfile" >"$credentials.tmp"
     printf 'export AWS_DEFAULT_REGION=garage\nexport AWS_ENDPOINT_URL=http://127.0.0.1:3900\n' >>"$credentials.tmp")
    chgrp "$group" "$credentials.tmp"
    chmod 640 "$credentials.tmp"
    mv "$credentials.tmp" "$credentials"
}
