#!/usr/bin/env bash
# Build the Linux Flatpak bundle that contains MarathonManager and PostgreSQL.
# Usage: scripts/package-flatpak.sh target/release/marathon-manager output.flatpak
set -euo pipefail
binary=$1
output=$2
root=$(cd -- "$(dirname -- "$0")/.." && pwd)
manifest_dir=$root/packaging/linux
stage=$(mktemp -d)
metainfo=$manifest_dir/io.github.svenvanrukven.MarathonManager.metainfo.xml
restore_metainfo() {
    if [[ -f "$stage/metainfo.xml" ]]; then
        cp "$stage/metainfo.xml" "$metainfo"
    fi
    rm -rf "$stage" "$manifest_dir/marathon-manager"
}
trap restore_metainfo EXIT

install -m 0755 "$binary" "$manifest_dir/marathon-manager"
version=$(python3 -c 'import tomllib, pathlib, sys; print(tomllib.loads(pathlib.Path(sys.argv[1]).read_text())["package"]["version"])' "$root/Cargo.toml")
date=$(date -u +%F)
cp "$metainfo" "$stage/metainfo.xml"
sed -i "s/@VERSION@/$version/; s/@DATE@/$date/" "$metainfo"
flatpak-builder --user --force-clean --disable-rofiles-fuse \
    --repo "$stage/repo" "$stage/build" \
    "$manifest_dir/io.github.svenvanrukven.MarathonManager.yml"
flatpak build-bundle "$stage/repo" "$output" io.github.svenvanrukven.MarathonManager
echo "Wrote $output"
