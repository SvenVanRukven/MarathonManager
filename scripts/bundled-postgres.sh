#!/usr/bin/env bash
# Start the private PostgreSQL cluster that ships with the Flatpak, then the desk.
set -euo pipefail

die() { echo "MarathonManager: $*" >&2; exit 1; }

port=${MARATHON_PGPORT:-55432}
data_home=${XDG_DATA_HOME:-$HOME/.local/share}
config_home=${XDG_CONFIG_HOME:-$HOME/.config}
cluster=$data_home/marathon-manager/pgdata
profile=$config_home/marathon-manager/postgres.env
log=$data_home/marathon-manager/postgres.log
pg_bin=${MARATHON_PG_BIN:-}

if [[ -z $pg_bin ]]; then
    if [[ -x /app/bin/pg_ctl ]]; then
        pg_bin=/app/bin
    elif command -v pg_ctl >/dev/null; then
        pg_bin=$(dirname -- "$(command -v pg_ctl)")
    else
        die "PostgreSQL is missing from this installation."
    fi
fi

mkdir -p -- "$data_home/marathon-manager" "$config_home/marathon-manager"
chmod 0700 "$data_home/marathon-manager" "$config_home/marathon-manager"

if [[ ! -f $cluster/PG_VERSION ]]; then
    if [[ -e $cluster ]]; then
        die "Found $cluster but it is not a PostgreSQL cluster. Existing files were not changed."
    fi
    umask 077
    "$pg_bin/initdb" -D "$cluster" -U postgres --auth=trust --encoding=UTF8 >/dev/null
fi

if ! "$pg_bin/pg_isready" -h 127.0.0.1 -p "$port" >/dev/null 2>&1; then
    "$pg_bin/pg_ctl" -D "$cluster" -l "$log" -o "-p $port -c listen_addresses=127.0.0.1 -c unix_socket_directories=$data_home/marathon-manager" -w start >/dev/null
fi
"$pg_bin/pg_isready" -h 127.0.0.1 -p "$port" >/dev/null || die "PostgreSQL did not start on 127.0.0.1:$port. See $log."

admin() {
    "$pg_bin/psql" -XwqAt -h 127.0.0.1 -p "$port" -U postgres -d postgres "$@"
}

role=$(admin -c "SELECT CASE WHEN rolcanlogin AND NOT rolsuper THEN 'login' ELSE 'unsafe' END FROM pg_roles WHERE rolname = 'marathon'")
if [[ $role == unsafe ]]; then
    die "The existing marathon role is not a regular login."
elif [[ -z $role ]]; then
    if [[ -e $profile || -L $profile ]]; then
        die "Found $profile but no matching login. Existing settings were not changed."
    fi
    umask 077
    password=$(od -An -N24 -tx1 /dev/urandom | tr -d '[:space:]')
    [[ $password =~ ^[0-9a-f]{48}$ ]] || die "Cannot generate database credentials."
    (
        set -C
        {
            printf 'LOCAL_DATABASE_URL=postgres://marathon:%s@127.0.0.1:%s/marathon_local\n' "$password" "$port"
            printf 'CENTRAL_DATABASE_URL=postgres://marathon:%s@127.0.0.1:%s/marathon_central\n' "$password" "$port"
        } > "$profile"
    )
    printf "SET password_encryption = 'scram-sha-256';\nCREATE ROLE marathon LOGIN PASSWORD '%s';\n" "$password" | admin >/dev/null
elif [[ ! -f $profile ]]; then
    die "The marathon login exists, but $profile is missing. Existing databases were not changed."
fi

admin <<'SQL' >/dev/null
SELECT format('CREATE DATABASE %I OWNER marathon', db)
FROM (VALUES ('marathon_local'), ('marathon_central')) AS wanted(db)
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = db)
\gexec
SQL

if [[ ${1:-} == --setup-only ]]; then
    echo "Local PostgreSQL is ready on 127.0.0.1:$port."
    exit 0
fi

set -a
# The generated profile is KEY=value only.
# shellcheck disable=SC1090
source "$profile"
set +a

desk=${MARATHON_DESK:-}
if [[ -z $desk ]]; then
    if [[ -x /app/bin/marathon-manager ]]; then
        desk=/app/bin/marathon-manager
    else
        desk=$(dirname -- "$0")/marathon-manager
    fi
fi
exec "$desk" "$@"
