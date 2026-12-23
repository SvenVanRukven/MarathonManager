#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

export LOCAL_DATABASE_URL="${LOCAL_DATABASE_URL:-postgres://marathon:marathon@127.0.0.1:5432/marathon_local}"
export CENTRAL_DATABASE_URL="${CENTRAL_DATABASE_URL:-postgres://marathon:marathon@127.0.0.1:5432/marathon_central}"
export BIND_ADDR="${BIND_ADDR:-127.0.0.1:8080}"

exec cargo run --release
