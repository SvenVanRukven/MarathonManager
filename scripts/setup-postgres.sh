#!/usr/bin/env bash
# Create the local event database and the nationwide archive on a local Postgres.
set -euo pipefail

if ! command -v psql >/dev/null; then
  echo "psql is missing. On Ubuntu: sudo apt-get install postgresql postgresql-contrib" >&2
  exit 1
fi

if command -v pg_isready >/dev/null; then
  if ! pg_isready -q; then
    if command -v service >/dev/null; then
      sudo service postgresql start
    fi
  fi
fi

sudo -u postgres psql -v ON_ERROR_STOP=1 <<'SQL'
DO $$
BEGIN
  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'marathon') THEN
    CREATE ROLE marathon LOGIN PASSWORD 'marathon';
  END IF;
END
$$;
SQL

if ! sudo -u postgres psql -tc "SELECT 1 FROM pg_database WHERE datname = 'marathon_local'" | grep -q 1; then
  sudo -u postgres createdb -O marathon marathon_local
fi
if ! sudo -u postgres psql -tc "SELECT 1 FROM pg_database WHERE datname = 'marathon_central'" | grep -q 1; then
  sudo -u postgres createdb -O marathon marathon_central
fi

echo "Local event database:  postgres://marathon:marathon@127.0.0.1:5432/marathon_local"
echo "Nationwide archive:    postgres://marathon:marathon@127.0.0.1:5432/marathon_central"
