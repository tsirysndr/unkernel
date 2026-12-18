# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
# Run in the database sandbox. The reader only prepares the per-sandbox
# credential. Create the application database when a browser actually starts.
set -eu
engine=$1 source=$2 action=$3
case "$engine" in
    PostgreSQL) scheme=postgresql port=5432 ;;
    MariaDB|MySQL) scheme=mysql port=3306 ;;
    *) exit 2 ;;
esac
dir=/var/lib/unkernel-services/studio-logins
install -d -m 700 "$dir"
umask 077
exec 9>"$dir/$engine.lock"
flock 9
file="$dir/$engine"
if [[ ! -s $file ]]; then
    tmp=$(mktemp "$dir/.login.XXXXXX")
    openssl rand -hex 24 >"$tmp"
    mv "$tmp" "$file"
fi
pass=$(cat "$file")
[[ $pass =~ ^[a-f0-9]{48}$ ]]
login=studio_${pass:0:10}
if [[ $action == url ]]; then
    printf '%s://%s:%s@127.0.0.1:%s/sandbox\n' "$scheme" "$login" "$pass" "$port"
    exit
fi
[[ $action == prepare ]]
if [[ $source == package ]]; then
    pg=(runuser -u postgres -- psql)
    my=(mariadb --protocol=socket -u root)
else
    pg=(/usr/bin/docker exec -i "$source" psql -U postgres)
    client=mysql
    [[ $engine != MariaDB ]] || client=mariadb
    my=(/usr/bin/docker exec -i "$source" "$client" -u root)
fi
if [[ $engine == PostgreSQL ]]; then
    "${pg[@]}" -X -q -v ON_ERROR_STOP=1 -d postgres <<SQL
SELECT 'CREATE ROLE $login LOGIN PASSWORD ''$pass''' WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname='$login')\gexec
SELECT 'CREATE DATABASE sandbox OWNER $login' WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname='sandbox')\gexec
SQL
else
    "${my[@]}" <<SQL
CREATE DATABASE IF NOT EXISTS sandbox;
CREATE USER IF NOT EXISTS '$login'@'%' IDENTIFIED BY '$pass';
GRANT ALL PRIVILEGES ON sandbox.* TO '$login'@'%';
SQL
fi

# Use the database's own marker so a fresh database receives the fixtures and
# subsequent starts preserve row edits, deletions and even dropped demo tables.
if [[ $engine == PostgreSQL ]]; then
    query=("${pg[@]}" -d sandbox -X -Atq -v ON_ERROR_STOP=1)
    db_query() { { printf 'SET ROLE %s;\n' "$login"; cat; } | "${query[@]}"; }
else
    query=("${my[@]}" -N -B sandbox)
    db_query() { "${query[@]}"; }
fi
db_query <<< 'CREATE TABLE IF NOT EXISTS _unkernel_demo (version INTEGER PRIMARY KEY);'
seeded=$(db_query <<< 'SELECT count(*) FROM _unkernel_demo WHERE version = 1;')
if [[ $seeded == 0 ]]; then db_query; fi
