#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

if [[ -f Cargo.toml ]]; then
    exec cargo run --locked --release --bin marathon-manager -- "$@"
fi

# The Linux download contains the compiled application, not a Rust checkout.
if [[ ! -f ./marathon-manager ]]; then
    echo "Missing marathon-manager. Extract the entire Linux ZIP before launching." >&2
    exit 1
fi
if [[ ! -x ./marathon-manager ]]; then
    echo "Run chmod +x ./marathon-manager in the extracted folder, then try again." >&2
    exit 1
fi
exec ./marathon-manager "$@"
