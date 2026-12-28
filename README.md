# MarathonManager

Native Rust race desk for marathon speed skating on Windows and Linux. The operator works in Dutch in a desktop window (`eframe` / `egui`). Local PostgreSQL is the source of truth. The national archive and public results service are separate, optional connections.

**Building the spectator site in Bolt.new?** Start with [the Supabase setup and API contract](docs/live-timing.md). The website only needs the [TypeScript reader](bolt/liveTiming.ts) and a publishable key. [Copy this prompt into Bolt](bolt/BOLT-PROMPT.md). No website or browser server is needed for the desktop.

**Publishing Live Marathon?** Load an event, then turn on the **Live** switch in the top bar next to Startklaar and Actief. The desk uses the built-in project and the baan of the loaded event, and it publishes rider names with the standings. The desk does not ask for a project URL, key, email address or password. For the private web event manager, use the [separate Bolt prompt](bolt/BOLT-OPERATORS-PROMPT.md) and [operator API](bolt/liveOperators.ts). If Bolt already has a `live_boards` table, follow the [upgrade path](docs/live-timing.md#installing-on-another-project), never the fresh-install migration.

**Trying it without hardware?** Open **Overzicht → Oefenwedstrijd → Oefenwedstrijd aanmaken**, then **Wedstrijd → Start** and **Tijdwaarneming → Start simulator**. Choose **1×**, **5×** or **10×** before the start, and switch speed while the race is running. Watch five fictional riders on **Wedstrijd** or **Live Marathon**. This creates a new local event, not an online broadcast.

**Printing or connecting equipment?** Choose **Uitvoer · PDF** on **Deelnemers** or the finished **Uitslag**. For AMB/ProChip via AMM Converter, RACE RESULT Ubidium, the optional X2 SDK reader, **Wedstrijd → Baanbeeld**, and the two serial outputs in **Borden**, see the [Dutch equipment guide](docs/apparatuur.md).

## Requirements

- A graphical desktop session (X11 or Wayland on Linux) and PostgreSQL. Keep timing, the optional archive, and Supabase in separate databases.
- The Linux x86-64 download targets glibc 2.31 or newer. No Rust, Cargo or Node installation is needed for the download.
- Source builds require Rust via rustup (`rust-toolchain.toml` pins 1.100.1), CMake, a C/C++ compiler and `protoc` with the Google protobuf include files for `ubidium-rs`. `./scripts/run.sh --setup` installs these packages on supported Linux distributions. On Windows use Visual Studio Build Tools with Desktop development with C++, NASM and a [Protocol Buffers compiler installation](https://protobuf.dev/installation/) on `PATH`. Prebuilt downloads do not need `protoc`.

## Easy install

The GitHub release includes two installers. Each one installs MarathonManager and a private PostgreSQL, then creates the local databases.

- **Windows:** run `marathon-manager-<version>-windows-x64.msi`. It installs into `%LOCALAPPDATA%\MarathonManager` and places a desktop shortcut. The first start prepares PostgreSQL on `127.0.0.1:55432`. Administrator rights are not required.
- **Linux:** install Flatpak, then run `flatpak install --user ./marathon-manager-<version>-linux-x64.flatpak`. Open **MarathonManager** from the application menu. The first start prepares PostgreSQL on `127.0.0.1:55432` inside the Flatpak. A later Flatpak can be installed from the desk with **Bijwerken en herstarten**. A user install does not need a password. A system-wide install asks for the administrator password. The ZIP packages below remain available when you want the folder install.

## Linux · Ubuntu, Debian, CachyOS and Arch

Extract the entire ZIP and open a terminal **inside `marathon-manager`**, next to `README.md`. For a source checkout, use the repository root. Run as your normal desktop user, not with `sudo`; setup requests elevated privileges only where needed.

```bash
./scripts/run.sh --setup    # first use: dependencies, local PostgreSQL, then the app
./scripts/run.sh            # subsequent launches: no package changes or sudo
./scripts/install-desktop.sh  # menu entry and desktop shortcut for this folder
# Starting the desk also registers marathon-manager.desktop, so Wayland can show the window and taskbar icon.
```

Use `./scripts/run.sh --setup --dry-run` to preview the package list without changing anything or launching. `./scripts/setup-postgres.sh` installs and prepares **only PostgreSQL**, without opening the desk. If extraction stripped permissions, run `chmod +x scripts/*.sh marathon-manager` in the download. Earlier ZIPs without a launcher can run `./marathon-manager` directly once PostgreSQL is configured.

- **Ubuntu / Debian and derivatives:** setup uses `apt-get` and the distro's `pg_ctlcluster` to start the cluster on port 5432. If none is registered it uses `pg_createcluster`. Inspect nonstandard setups with `pg_lsclusters`.
- **CachyOS / Arch and derivatives:** keep the system up to date through your normal system update process. Setup uses `pacman -S --needed`, initializes an empty `/var/lib/postgres/data` as `postgres` with local peer and TCP SCRAM authentication, and enables and starts `postgresql.service` for a new cluster. Setup never performs a full system upgrade, replaces existing data or upgrades a PostgreSQL major version. Resolve any version mismatch with the distro's PostgreSQL upgrade procedure before retrying.
- Source checkouts also request build dependencies. If your package repositories lack `rustup`, install it from [rustup.rs](https://rustup.rs/) and rerun the launcher. Other distributions can start the app with `./scripts/run.sh` after manual dependency and database setup.

### Local data and credentials

Back up existing databases before upgrading. Setup targets **local PostgreSQL on port 5432** and creates only missing databases:

| Database | Role |
| --- | --- |
| `marathon_local` | Event, riders, passings, laps, and results while the rink is running |
| `marathon_central` | Nationwide rider archive keyed by Relnr., plus synced results |

For a new `marathon` login the installer generates a random password and saves the two URLs privately in `${XDG_CONFIG_HOME:-$HOME/.config}/marathon-manager/postgres.env` (mode `0600`). The desk reads it automatically, including after extracting an update. Keep that file private. Existing logins and passwords are never reset. For an older installation using a custom password, retain its `.env` file. The old development fallback is not a production password.

For a managed or nonstandard database, configure `LOCAL_DATABASE_URL` before `./scripts/run.sh --setup`: the desktop setup skips local PostgreSQL if this variable is set in your environment or `.env`. The standalone `setup-postgres.sh` always targets the local server. Precedence: environment, then `.env` in the app folder, then the generated Linux profile, then legacy defaults. Never commit credential files.

## Windows

Install PostgreSQL and create the databases with pgAdmin, or run the following in PowerShell with PostgreSQL's `bin` folder on `PATH` (skip any objects already created):

```powershell
createuser -U postgres --pwprompt marathon
createdb -U postgres -O marathon marathon_local
createdb -U postgres -O marathon marathon_central
Copy-Item .env.example .env
```

Uncomment `LOCAL_DATABASE_URL` and `CENTRAL_DATABASE_URL` in `.env` and enter your chosen password. Percent-encode special characters in URL credentials. Run `marathon-manager.exe` from the extracted folder. The executable carries the MarathonManager icon. `powershell -File scripts\install-desktop.ps1` places a desktop shortcut that uses that icon.

## Updates

A packaged desk checks the latest GitHub release of `SvenVanRukven/MarathonManager` at startup. When a newer version exists, the sidebar offers **Update**. **Bijwerken en herstarten** downloads the package for this install, checks `SHA256SUMS`, and replaces the program. A ZIP install keeps `.env`. A Flatpak install asks the host Flatpak to install the new bundle, then starts the desk again. A user Flatpak updates without a password. A system-wide Flatpak asks for the administrator password through `pkexec`. The update waits until the race and the timing feed are stopped.

The releases are public, so the desk does not need a GitHub token. If a lookup is refused, sign in with the GitHub CLI (`gh auth login`), or save a token that can read repository contents in:

- Linux: `${XDG_CONFIG_HOME:-$HOME/.config}/marathon-manager/github.token`
- Windows: `%APPDATA%\marathon-manager\github.token`

`MARATHON_GITHUB_TOKEN` or `GITHUB_TOKEN` also works. The desk does not store a token in the download. A Flatpak from before this updater still has to be replaced once by installing the new Flatpak file. A source checkout reports the latest release and does not replace the working tree.

**Source checkout:** run `./scripts/run.sh` from the repository root on Linux, or use Cargo directly:

```bash
cargo run --locked --release --bin marathon-manager
```

The app applies `migrations/local.sql` on startup. It only contacts and migrates the central database on explicit archive operations. A missing internet connection or unavailable archive does not prevent local timing.

## Operator path

1. **Overzicht → Nieuw evenement** creates the event and first race. **Inlezen** reopens local records. The second menu selects the race within an event.
2. **IJsbaan** sets the race distance, lap length, start line, duplicate window and finish rules. **Nieuwe wedstrijd** starts a separate race with the event's roster without erasing earlier results.
3. **Deelnemers**: add, edit or remove entries before **Begin**. Use unique relation numbers and transponders. The same bib may be reused in another category, for example Dames and Heren. Separate spare chips with commas. Select **Uit archief** to pull an existing rider, or **Uit Vantage** to sign in to Vantage Manager and load the confirmed start list. The relation number is the Vantage license key, and both personal transponders are kept. Already-raced riders are protected. **Onthoud mijn gegevens** saves the Vantage email and password in the private user config folder (`vantage.json`, mode `0600` on Linux) so the next import only needs a new password after Vantage changes it. Uncheck the box to forget the saved login. Optional `VANTAGE_USERNAME` and `VANTAGE_PASSWORD` still prefill empty fields.
4. **Wedstrijd**: switch on **Actief**, then **Begin · Verwerken → Start**. Connect the finish feed between Begin and Start. Use **Stil leggen** and **Hervatten** to pause and resume. **Gemist +1** adds a manual crossing. While paused, click a counted crossing under **Doorkomsten** to exclude or restore it. **Baanbeeld** estimates positions for up to one measured lap, without changing the standings.
5. **Tijdwaarneming**: connect a supported feed, simulate laps or replay a file. **Alle passings ophalen** works for the simulator, P3, Ubidium and X2. AMM Converter and the JSONL bridge cannot be asked for earlier passings. **Premie**, **Premiebel** and **Premie vastleggen** on **Wedstrijd** record the announced count, the bell and the actual ordered riders. **Finish ronde** finishes riders who have reached the entered lap. See [race rules](docs/race-rules.md) for scoring boundaries.
6. **Live Marathon** shows local results even without Supabase. The **Live** switch in the top bar publishes the loaded event, including rider names, to the matching baan. The independent service never uses a legacy third-party publisher.
7. **Finish**, **Finish ronde** or auto finish stores the results locally. **Uitslag** and **Klassement** export the finish table and the desk classification, and **Uitslag** can synchronize the completed event to **Archief**. After finish, **Opnieuw starten** opens a new race in the same event, and **Nieuw evenement** creates a separate event.

## Local exports

**Uitvoer · PDF** saves an A4 landscape document with event, race, venue, date (if set), lap distance and numbered pages. It works offline using the bundled Inter font. Both lists cover the whole loaded race, not just filtered rows. Uncheck **Namen** before exporting to omit names and clubs. No transponder or relation numbers are printed. **TSV** keeps the original tab-separated spreadsheet files for Excel or LibreOffice Calc, including private names even with **Namen** off. Neither button publishes anything.

## Timing inputs

- **AMB · P3**: reads a MYLAPS/AMB P3 decoder directly on TCP port `5403`, or the same protocol over a serial port. No AMM Converter or MYLAPS SDK is required. Prefer the decoder UTC time when present; otherwise treat RTC as UTC or Amsterdam local time. **Alle passings ophalen** asks the decoder to resend stored passings. See [equipment notes](docs/apparatuur.md).
- **AMB · AMMC**: reads AMM Converter's documented JSON WebSocket output, for example `127.0.0.1:9000`. Configure the exact finish loop when the exporter supplies `loop_id`.
- **Ubidium**: uses [ubidium-rs](https://crates.io/crates/ubidium-rs) to subscribe to new RACE RESULT detections over gRPC/TLS. Enter the host, port (default `443`), device ID for certificate verification and finish input or active loop ID. Markers never count.
- **X2 SDK**: reads new finish-loop passings through a separately built, trusted reader using your authorized MYLAPS SDK installation. [Build and connection instructions](docs/apparatuur.md#mylaps-x2-server-via-de-eigen-sdk-installatie). No vendor binaries or credentials are bundled.
- **Simulator**: the supplied UTF-8 line protocol, not MYLAPS P3. Run `cargo run --locked --example decoder_sim -- 5601 0` for preloaded history or replace `0` with a playback speed. In a started race select **Simulator**, `127.0.0.1:5601` and **Verbinden**. The desk waits for `HELLO`, handles `PING`/`PONG`, requests `GETALL` on connect/reconnect and deduplicates `(race, source, decoder, id)` across restarts. `PASSING;id;chip;time_ms;hits;strength;decoder` uses milliseconds from race start. **Alle passings ophalen** requests history again. **Start simulator** uses the first transponder of each signed-on rider on the loaded start list, including Vantage labels such as `AB-12345` and `AB-123456`. The desk simulator can run at **1×**, **5×** or **10×**, and the speed can change while the race is running. The built-in practice event still uses `T001`–`T005`.
- **JSONL-bridge**: connect to a trusted local TCP bridge (default `127.0.0.1:5600`). Each newline-terminated UTF-8 object must include `transponder` and RFC 3339 `time` with timezone. Optional: `hits`, `strength`, `decoder`. See [sample](samples/decoder.jsonl). No offset, no raw vendor packets. The bridge must supply actual timestamps and run on a trusted network. **Test poort** tests reachability only. Do not point the JSONL bridge at P3 port 5403; use **AMB · P3** for that decoder.
- **Logfile inlezen**: [sample](samples/recorded-race.json) contains a separate 3-lap scenario using `1001`, `1002`, `1003`, and unknown `9999`. Start a matching new race first. Each JSON passing has exactly one of `time` or `offset_ms`. Records are processed chronologically.

## Verification

```bash
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
shellcheck -x scripts/*.sh tests/postgres/*.sh
python3 tests/test_linux_setup.py
python3 tests/test_linux_package.py
pg_virtualenv -t bash tests/postgres/linux_setup.sh
pg_virtualenv -t cargo test --locked --test local_desk -- --ignored
bash tests/postgres/live_contracts.sh
cd bolt && npm ci && npm test
```

The database tests require Debian/Ubuntu `postgresql-common` with PostgreSQL installed. They run in **throwaway clusters only**. Both the fresh installation and Bolt upgrade are tested. The SQL fixture substitutes Auth identities and records broadcast arguments; never install the stubs on Supabase. The spectator and operator API tests use Node 22.18+ and do not need project keys. On Linux, the desktop tests use pseudo-terminals and a test-only C++17 callback fixture (`g++` or `CXX`); these do not certify a physical display or a particular MYLAPS SDK.
