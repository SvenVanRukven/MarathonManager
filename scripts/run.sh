#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

# Rustup may have been installed since this terminal was opened.
if [[ -f Cargo.toml && -x ${HOME:-}/.cargo/bin/cargo ]] && ! command -v cargo >/dev/null; then
    export PATH="$HOME/.cargo/bin:$PATH"
fi

case "${1:-}" in
    -h|--help)
        echo "Usage: ./scripts/run.sh [--setup [--dry-run]] [--] [application arguments]"
        echo "  --setup    Install missing Linux dependencies and prepare local PostgreSQL, then launch."
        echo "  --dry-run  Preview the setup without installing, changing databases or launching."
        exit 0
        ;;
    --dry-run)
        exec bash ./scripts/setup-postgres.sh --desktop --dry-run
        ;;
    --setup)
        shift
        if [[ ${1:-} == --dry-run ]]; then
            exec bash ./scripts/setup-postgres.sh --desktop --dry-run
        fi
        bash ./scripts/setup-postgres.sh --desktop
        ;;
esac
if [[ ${1:-} == -- ]]; then shift; fi

if [[ -f Cargo.toml ]]; then
    if ! command -v cargo >/dev/null; then
        echo "Cargo is missing. Run ./scripts/run.sh --setup or install Rust via https://rustup.rs." >&2
        exit 1
    fi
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
