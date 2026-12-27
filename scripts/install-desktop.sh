#!/usr/bin/env bash
# Install a MarathonManager menu entry and desktop shortcut for this folder.
set -euo pipefail
root=$(cd -- "$(dirname -- "$0")/.." && pwd)

desktop_quote() {
    local value=$1
    value=${value//\\/\\\\}
    value=${value//\"/\\\"}
    value=${value//\$/\\\$}
    value=${value//\`/\\\`}
    printf '"%s"' "$value"
}

if [[ ! -f $root/scripts/run.sh ]]; then
    echo "Missing scripts/run.sh in $root" >&2
    exit 1
fi
if [[ ! -f $root/assets/marathon-manager-48.png || ! -f $root/assets/marathon-manager-128.png || ! -f $root/assets/marathon-manager.png ]]; then
    echo "Missing MarathonManager icon files in $root/assets" >&2
    exit 1
fi

data_home=${XDG_DATA_HOME:-$HOME/.local/share}
applications=$data_home/applications
icons=$data_home/icons/hicolor
mkdir -p "$applications" "$icons/48x48/apps" "$icons/128x128/apps" "$icons/256x256/apps"
install -m 0644 "$root/assets/marathon-manager-48.png" "$icons/48x48/apps/marathon-manager.png"
install -m 0644 "$root/assets/marathon-manager-128.png" "$icons/128x128/apps/marathon-manager.png"
install -m 0644 "$root/assets/marathon-manager.png" "$icons/256x256/apps/marathon-manager.png"

desktop_file=$applications/marathon-manager.desktop
{
    echo "[Desktop Entry]"
    echo "Version=1.0"
    echo "Type=Application"
    echo "Name=MarathonManager"
    echo "Comment=Wedstrijdbureau voor marathonschaatsen"
    echo "Exec=$(desktop_quote "$root/scripts/run.sh")"
    echo "Path=$(desktop_quote "$root")"
    echo "Icon=marathon-manager"
    echo "Terminal=false"
    echo "Categories=Office;"
    echo "StartupNotify=true"
    echo "StartupWMClass=MarathonManager"
} > "$desktop_file"
chmod 0755 "$desktop_file"

if command -v update-desktop-database >/dev/null; then
    update-desktop-database "$applications" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null; then
    gtk-update-icon-cache -f -t "$icons" >/dev/null 2>&1 || true
fi

desktop_dir=
if command -v xdg-user-dir >/dev/null; then
    desktop_dir=$(xdg-user-dir DESKTOP 2>/dev/null || true)
fi
if [[ -z ${desktop_dir} || $desktop_dir == "$HOME" ]]; then
    desktop_dir=$HOME/Desktop
fi
mkdir -p "$desktop_dir"
install -m 0755 "$desktop_file" "$desktop_dir/MarathonManager.desktop"

echo "Desktop shortcut: $desktop_dir/MarathonManager.desktop"
echo "Application menu: $desktop_file"
