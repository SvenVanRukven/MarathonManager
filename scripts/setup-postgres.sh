#!/usr/bin/env bash
# Set up the distro's local PostgreSQL service, not a remote/Supabase project.
set -euo pipefail

die() { echo "MarathonManager: $*" >&2; exit 1; }
has() { command -v "$1" >/dev/null 2>&1; }

has_file_chooser() {
    has zenity || grep -Fqs 'org.freedesktop.impl.portal.FileChooser' /usr/share/xdg-desktop-portal/portals/*.portal
}

family_for() {
    case " ${1,,} ${2,,} " in
        *" ubuntu "*|*" debian "*) echo apt ;;
        *" cachyos "*|*" arch "*|*" manjaro "*) echo pacman ;;
        *) die "No automatic installer for $1. Install dependencies manually and use ./scripts/run.sh." ;;
    esac
}

as_root() {
    if (( EUID == 0 )); then "$@"; else sudo -- "$@"; fi
}

# Run cluster administration as the OS postgres user, even when called as root.
as_postgres() (
    cd /
    if (( EUID == 0 )); then runuser -u postgres -- "$@"; else sudo -u postgres -- "$@"; fi
)

install_packages() {
    local family=$1 desktop=$2 database=$3 preview=$4 pkg
    local -a packages=() missing=()
    if [[ $database == yes ]]; then
        if [[ $family == apt ]]; then
            # A client alone is not a server. Respect versioned packages too.
            if ! has pg_lsclusters || ! compgen -G '/usr/lib/postgresql/*/bin/postgres' >/dev/null; then
                packages+=(postgresql)
            fi
            if ! has psql || ! has pg_isready; then packages+=(postgresql-client); fi
        else
            packages+=(postgresql)
        fi
    fi
    if [[ $desktop == yes ]]; then
        if [[ $family == apt ]]; then
            packages+=(libxkbcommon0 libxkbcommon-x11-0 libx11-6 libx11-xcb1 libxcb1
                       libxi6 libxcursor1 libxrandr2 libwayland-client0 libegl1 libgl1
                       libvulkan1 libfontconfig1 xdg-desktop-portal)
            if [[ -f Cargo.toml ]]; then
                packages+=(build-essential pkg-config cmake protobuf-compiler libprotobuf-dev libxkbcommon-dev
                           libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev)
                if ! has cargo && apt-cache show rustup >/dev/null 2>&1; then packages+=(rustup); fi
            fi
        else
            packages+=(libxkbcommon libxkbcommon-x11 libx11 libxcb libxi libxcursor
                       libxrandr wayland libglvnd vulkan-icd-loader fontconfig xdg-desktop-portal)
            if [[ -f Cargo.toml ]]; then
                packages+=(base-devel pkgconf cmake protobuf)
                if ! has cargo; then packages+=(rustup); fi
            fi
        fi
        # The portal service alone has no PDF save dialog. Reuse the desktop's
        # own chooser (e.g. KDE) or request the GTK implementation as a fallback.
        if ! has_file_chooser; then packages+=(xdg-desktop-portal-gtk); fi
    fi

    for pkg in "${packages[@]}"; do
        if [[ $family == apt ]]; then
            [[ $(dpkg-query -W -f='${db:Status-Status}' "$pkg" 2>/dev/null || :) == installed ]] && continue
        elif pacman -Q "$pkg" >/dev/null 2>&1; then
            continue
        fi
        missing+=("$pkg")
    done
    if (( ${#missing[@]} == 0 )); then
        echo "Required packages are installed."
    elif [[ $preview == yes ]]; then
        echo "Would install via $family: ${missing[*]}"
    elif [[ $family == apt ]]; then
        as_root apt-get update
        as_root apt-get install --no-remove --no-install-recommends "${missing[@]}"
    else
        # No forced system upgrade or standalone repository refresh on Arch.
        as_root pacman -S --needed "${missing[@]}"
    fi
}

ready() {
    pg_isready -q -t 1 -h 127.0.0.1 -p 5432 -U postgres -d postgres
}

start_service() {
    if [[ -d /run/systemd/system ]] && has systemctl; then
        if [[ $1 == new ]]; then
            as_root systemctl enable --now postgresql.service
        else
            as_root systemctl start postgresql.service
        fi
    elif has service; then
        as_root service postgresql start
    else
        die "No running systemd or service manager. Start your local PostgreSQL server and rerun setup."
    fi
}

start_arch() {
    local data=$1 existing version
    if as_postgres test -f "$data/PG_VERSION"; then
        existing=$(as_postgres cat "$data/PG_VERSION")
        version=$(postgres --version)
        if [[ ! $version =~ ([0-9]+)\. || $existing != "${BASH_REMATCH[1]}" ]]; then
            die "Existing PostgreSQL $existing cluster at $data needs a matching server or pg_upgrade. No data changed."
        fi
        start_service existing
        return
    fi
    if as_root test -d "$data"; then
        existing=$(as_root ls -A -- "$data")
        [[ -z $existing ]] || die "$data is not empty but lacks PG_VERSION. Refusing to initialize it."
    else
        as_root install -d -o postgres -g postgres -m 700 "$data"
    fi
    as_postgres initdb -D "$data" --locale=C.UTF-8 --encoding=UTF8 \
        --auth-local=peer --auth-host=scram-sha-256 ||
        die "PostgreSQL initialization failed. The service was not started."
    start_service new
}

start_debian() {
    local clusters version name port rest binary
    clusters=$(pg_lsclusters --no-header)
    if [[ -z $clusters ]]; then
        # Some minimal installs disable automatic creation of the main cluster.
        binary=$(compgen -G '/usr/lib/postgresql/*/bin/postgres' | sort -V | tail -n 1) ||
            die "No PostgreSQL server found."
        version=${binary#/usr/lib/postgresql/}
        version=${version%%/*}
        [[ $version =~ ^[0-9]+$ ]] || die "No PostgreSQL server found."
        if as_root test -d "/var/lib/postgresql/$version/main"; then
            die "An unregistered main data directory exists. Check pg_lsclusters before proceeding."
        fi
        as_root pg_createcluster --start -p 5432 "$version" main -- \
            --auth-local=peer --auth-host=scram-sha-256
        return
    fi
    while read -r version name port rest; do
        if [[ $port == 5432 ]]; then
            # pg_ctlcluster delegates to systemd when available and also
            # works on Debian/Ubuntu systems without systemd as PID 1.
            as_root pg_ctlcluster "$version" "$name" start
            return
        fi
    done <<< "$clusters"
    die "Existing clusters use another port. Check pg_lsclusters and set your database URLs manually."
}

admin() {
    as_postgres psql -X -w -qAt -p 5432 -U postgres -d postgres -v ON_ERROR_STOP=1 "$@"
}

provision() {
    local profile=$1 port=$2 role password='' database
    admin <<'SQL'
DO $$
BEGIN
  IF EXISTS (SELECT FROM pg_database WHERE datname IN ('marathon_local','marathon_central')
             AND pg_get_userbyid(datdba) <> 'marathon') THEN
    RAISE EXCEPTION 'Existing database has another owner; ownership was not changed';
  END IF;
END
$$;
SQL
    role=$(admin -c "SELECT CASE WHEN rolcanlogin AND NOT rolsuper THEN 'login' ELSE 'unsafe' END
                       FROM pg_roles WHERE rolname = 'marathon'")
    if [[ $role == unsafe ]]; then
        die "The existing marathon role is not a regular login. Ask your database administrator to check it."
    elif [[ -z $role ]]; then
        # Keep a fresh installation's password out of command arguments, logs,
        # the extracted ZIP directory and source control. Never replace a profile.
        if [[ -e $profile || -L $profile ]]; then
            die "Found $profile but no matching login. Check the cluster; existing settings were not changed."
        fi
        umask 077
        mkdir -p -- "$(dirname -- "$profile")"
        password=$(od -An -N24 -tx1 /dev/urandom | tr -d '[:space:]')
        [[ $password =~ ^[0-9a-f]{48}$ ]] || die "Cannot generate database credentials."
        (
            set -C
            {
                printf 'LOCAL_DATABASE_URL=postgres://marathon:%s@127.0.0.1:%s/marathon_local\n' "$password" "$port"
                printf 'CENTRAL_DATABASE_URL=postgres://marathon:%s@127.0.0.1:%s/marathon_central\n' "$password" "$port"
            } > "$profile"
        )
        printf "SET password_encryption = 'scram-sha-256';\nCREATE ROLE marathon LOGIN PASSWORD '%s';\n" "$password" | admin
        echo "New local connection settings saved to $profile (private)."
    else
        echo "Keeping the existing marathon login and its password."
    fi

    admin <<'SQL'
SELECT format('CREATE DATABASE %I OWNER marathon', db)
FROM (VALUES ('marathon_local'), ('marathon_central')) AS wanted(db)
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = db)
\gexec
SQL
    if [[ -n $password ]]; then
        for database in marathon_local marathon_central; do
            PGPASSWORD=$password psql -XwqAt -h 127.0.0.1 -p "$port" -U marathon \
                -d "$database" -c 'SELECT 1' >/dev/null ||
                die "The new login cannot reach $database. Check local TCP access in pg_hba.conf."
        done
    fi
    echo "Local PostgreSQL is ready: marathon_local and marathon_central (127.0.0.1:$port)."
}

main() {
    local desktop=no database=yes preview=no family arg
    for arg in "$@"; do
        case $arg in
            --desktop) desktop=yes ;;
            --dry-run) preview=yes ;;
            -h|--help)
                echo "Usage: ./scripts/setup-postgres.sh [--dry-run] [--desktop]"
                echo "Prepare local PostgreSQL on Ubuntu/Debian or CachyOS/Arch. --desktop also installs desk dependencies."
                return ;;
            *) die "Unknown setup option: $arg" ;;
        esac
    done
    cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
    # Only use distro-supplied OS metadata. Never execute a user's .env as shell.
    local ID='' ID_LIKE=''
    if [[ -r /etc/os-release ]]; then
        # shellcheck source=/dev/null
        . /etc/os-release
    elif [[ -r /usr/lib/os-release ]]; then
        # shellcheck source=/dev/null
        . /usr/lib/os-release
    fi
    family=$(family_for "$ID" "$ID_LIKE")
    echo "Detected $ID ($family)."
    if [[ $desktop == yes ]] && { [[ -n ${LOCAL_DATABASE_URL:-} ]] ||
        { [[ -f .env ]] && grep -Eq '^[[:space:]]*(export[[:space:]]+)?LOCAL_DATABASE_URL[[:space:]]*=' .env; }; }; then
        database=no
        echo "LOCAL_DATABASE_URL is configured; skipping local database setup."
    fi
    if [[ $preview == no ]]; then
        if (( EUID != 0 )); then
            has sudo || die "Setup requires sudo for package and service administration."
        elif [[ -n ${SUDO_USER:-} && $SUDO_USER != root ]]; then
            die "Run this script as your desktop user, without sudo. It requests privileges when required."
        fi
    fi
    install_packages "$family" "$desktop" "$database" "$preview"
    [[ $database == yes ]] || return 0
    if [[ $preview == yes ]]; then
        echo "Would prepare the local PostgreSQL cluster on port 5432 and create missing marathon databases."
        return
    fi
    if ! has pg_isready || ! has psql; then die "The PostgreSQL client tools are missing."; fi
    # Never let libpq connection overrides redirect administrative SQL.
    unset PGHOST PGHOSTADDR PGPORT PGDATABASE PGUSER PGSERVICE PGSERVICEFILE PGPASSWORD PGOPTIONS PGCLUSTER
    if ! ready; then
        case $family in
            apt) start_debian ;;
            pacman) start_arch /var/lib/postgres/data ;;
        esac
        for _ in {1..20}; do
            if ready; then break; fi
            sleep 1
        done
        ready || die "PostgreSQL did not become ready at 127.0.0.1:5432. Check the service logs."
    fi
    provision "${XDG_CONFIG_HOME:-$HOME/.config}/marathon-manager/postgres.env" 5432
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then main "$@"; fi
