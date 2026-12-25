#!/usr/bin/env bash
# Each install path gets a separate disposable cluster, never the user's project.
set -euo pipefail
cd -- "$(dirname -- "$0")/../.."

check_install() {
    local base=$1
    shift
    pg_virtualenv -t psql -X -q -v ON_ERROR_STOP=1 \
        -f tests/postgres/supabase_stubs.sql -f "$base" \
        -f supabase/migrations/20261225180049_live_operator_management.sql \
        -f supabase/migrations/20261225180053_bolt_live_boards.sql \
        -f supabase/migrations/20261225221000_live_publishable_key.sql \
        "$@" -f tests/postgres/operators.sql -f supabase/check-live-timing.sql
}

check_install supabase/migrations/20261225151204_live_marathon.sql -f tests/postgres/live_timing.sql
check_install tests/postgres/bolt_schema.sql
