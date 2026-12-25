#!/usr/bin/env bash
# Run only with: pg_virtualenv -t bash tests/postgres/linux_setup.sh
set -euo pipefail
[[ ${PG_CLUSTER_CONF_ROOT:-} == */pg_virtualenv.*/postgresql &&
   -f $PG_CLUSTER_CONF_ROOT/$PGVERSION/regress/.by_pg_virtualenv ]] ||
    { echo "Use pg_virtualenv -t for this test." >&2; exit 1; }
cd -- "$(dirname -- "$0")/../.."
# shellcheck source=scripts/setup-postgres.sh
source scripts/setup-postgres.sh

# Route only the administrator connection to this disposable cluster.
admin() { psql -X -qAtw -d postgres -v ON_ERROR_STOP=1 "$@"; }
profile="$PG_CLUSTER_CONF_ROOT/desk/postgres.env"
provision "$profile" "$PGPORT"
[[ $(stat -c '%a' "$profile") == 600 ]]
IFS= read -r first < "$profile"
[[ $first =~ ^LOCAL_DATABASE_URL=postgres://marathon:([a-f0-9]{48})@127\.0\.0\.1:$PGPORT/marathon_local$ ]]
password=${BASH_REMATCH[1]}
desk() { PGPASSWORD="$password" psql -X -qAtw -h 127.0.0.1 -U marathon -v ON_ERROR_STOP=1 "$@"; }
desk -d marathon_local -c 'CREATE TABLE race_marker (id integer); INSERT INTO race_marker VALUES (42)'
desk -d marathon_central -c 'CREATE TABLE archive_marker (id integer)'
provision "$profile" "$PGPORT"
[[ $(desk -d marathon_local -c 'SELECT id FROM race_marker') == 42 ]]
[[ $(desk -d marathon_central -c "SELECT to_regclass('archive_marker')") == archive_marker ]]
[[ $(admin -c "SELECT count(*) FROM pg_database WHERE datname IN ('marathon_local','marathon_central')
    AND pg_get_userbyid(datdba) = 'marathon'") == 2 ]]
[[ $(admin -c "SELECT rolcanlogin AND NOT rolsuper AND NOT rolcreatedb AND NOT rolcreaterole
    FROM pg_roles WHERE rolname='marathon'") == t ]]
echo "Fresh login, ownership, permissions and idempotent setup verified."
