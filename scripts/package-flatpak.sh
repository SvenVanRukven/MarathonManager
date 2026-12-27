#!/usr/bin/env bash
# Build the Linux Flatpak bundle that contains MarathonManager and PostgreSQL.
# Usage: scripts/package-flatpak.sh target/release/marathon-manager output.flatpak
set -euo pipefail
binary=$1
output=$2
root=$(cd -- "$(dirname -- "$0")/.." && pwd)
manifest_dir=$root/packaging/linux
stage=$(mktemp -d)
trap 'rm -rf "$stage" "$manifest_dir/marathon-manager"' EXIT

install -m 0755 "$binary" "$manifest_dir/marathon-manager"
flatpak-builder --user --force-clean --disable-rofiles-fuse \
    --repo "$stage/repo" "$stage/build" \
    "$manifest_dir/io.github.svenvanrukven.MarathonManager.yml"
flatpak build-bundle "$stage/repo" "$output" io.github.svenvanrukven.MarathonManager
echo "Wrote $output"
