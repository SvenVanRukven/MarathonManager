# MarathonManager

Native Rust race desk for marathon speed skating on Windows and Linux. The operator works in Dutch in a desktop window (`eframe` / `egui`). Local PostgreSQL is the source of truth. The national archive and public results service are separate, optional connections.

**Building the spectator site in Bolt.new?** Start with [the Supabase setup and API contract](docs/live-timing.md). The website only needs the [TypeScript reader](bolt/liveTiming.ts) and a publishable key. [Copy this prompt into Bolt](bolt/BOLT-PROMPT.md). No website or browser server is needed for the desktop.

**Trying it without hardware?** Open **Overzicht → Oefenwedstrijd → Oefenwedstrijd aanmaken**, then **Wedstrijd → Start** and **Tijdwaarneming → Start oefensimulator · 10×**. Watch five fictional riders on **Wedstrijd** or **Live Marathon**. This creates a new local event, not an online broadcast.

## Requirements

- PostgreSQL 16 and a desktop session. Use distinct databases for timing, the archive, and Supabase.
- For source builds: Rust via rustup (`rust-toolchain.toml` pins 1.100.1), CMake, and a C/C++ compiler. On Windows use Visual Studio Build Tools with Desktop development with C++ and NASM. On Linux install the usual build and window libraries (e.g. `build-essential pkg-config cmake libxkbcommon-dev libxcb-render0-dev libgtk-3-dev`).

## Start the desk

For local development on Ubuntu:

```bash
sudo apt-get install postgresql postgresql-contrib
sudo service postgresql start
./scripts/setup-postgres.sh
```

The setup script creates:

| Database | Role |
| --- | --- |
| `marathon_local` | Event, riders, passings, laps, and results while the rink is running |
| `marathon_central` | Nationwide rider archive keyed by Relnr., plus synced results |

The script's defaults (`marathon`/`marathon` on `127.0.0.1:5432`) are **for local development only**. On Windows install PostgreSQL 16 and create the databases with pgAdmin, or run the following in PowerShell with the PostgreSQL `bin` folder on `PATH` (skip any objects already created):

```powershell
createuser -U postgres --pwprompt marathon
createdb -U postgres -O marathon marathon_local
createdb -U postgres -O marathon marathon_central
Copy-Item .env.example .env
```

Use strong passwords. Set `LOCAL_DATABASE_URL` and `CENTRAL_DATABASE_URL` in `.env` in the working directory to match your installation. Percent-encode special characters in URL credentials. Existing environment variables take precedence. Never commit `.env`.

**Linux download:** extract the full ZIP, then open a terminal in the `marathon-manager` folder containing `README.md` and the executable. No Rust or Cargo installation is required.

```bash
./scripts/run.sh
```

If you have the earlier ZIP without the launcher, run `./marathon-manager` directly. If extraction removed executable permissions, use `chmod +x ./marathon-manager` first.

**Windows download:** run `marathon-manager.exe` from the extracted folder.

**Source checkout:** run `./scripts/run.sh` from the repository root on Linux, or use Cargo directly:

```bash
cargo run --locked --release --bin marathon-manager
```

The app applies `migrations/local.sql` on startup, adding the new fields and chip index to existing desk records. Back up event databases before upgrading. The central database is only contacted and migrated on an explicit archive operation. A missing internet connection or unavailable archive does not prevent local timing.

## Operator path

1. **Overzicht → Nieuw evenement** creates the event and first race. **Inlezen** reopens local records. The second menu selects the race within an event.
2. **IJsbaan** sets the race distance, lap length, start line, duplicate window and finish rules. **Nieuwe wedstrijd** starts a separate race with the event's roster without erasing earlier results.
3. **Deelnemers**: add, edit or remove entries before **Begin**. Use unique relation numbers, bibs and transponders; separate spare chips with commas. Select **Uit archief** to pull an existing rider. Already-raced riders are protected.
4. **Wedstrijd**: switch on **Actief**, then **Begin · Verwerken → Start**. Use **Stil leggen** and **Hervatten** to pause and resume. **Gemist +1** adds a manual crossing. While paused, click a counted crossing under **Doorkomsten** to exclude or restore it.
5. **Tijdwaarneming**: connect a supported feed, simulate laps or replay a file. **Premiebel** and **Premie vastleggen** on **Wedstrijd** record the announcement and the actual ordered bibs. See [race rules](docs/race-rules.md) for scoring boundaries.
6. **Live Marathon** shows local results even without Supabase. Publishing is off until a signed-in operator explicitly confirms a baan. The independent service never uses a legacy third-party publisher.
7. **Finish** or auto finish stores the results locally. **Uitslag** exports the finish table and can synchronize the completed event to **Archief**.

## Timing inputs

- **Simulator**: the supplied UTF-8 line protocol, not MYLAPS P3. Run `cargo run --locked --example decoder_sim -- 5601 0` for preloaded history or replace `0` with a playback speed. In a started race select **Simulator**, `127.0.0.1:5601` and **Verbinden**. The desk waits for `HELLO`, handles `PING`/`PONG`, requests `GETALL` on connect/reconnect and deduplicates `(race, source, decoder, id)` across restarts. `PASSING;id;chip;time_ms;hits;strength;decoder` uses milliseconds from race start. **Alle passings ophalen** requests history again. Only use the simulator with matching test riders (`T001`–`T005` for the built-in scenario).
- **JSONL-bridge**: connect to a trusted local TCP bridge (default `127.0.0.1:5600`). Each newline-terminated UTF-8 object must include `transponder` and RFC 3339 `time` with timezone. Optional: `hits`, `strength`, `decoder`. See [sample](samples/decoder.jsonl). No offset, no raw vendor packets. The bridge must supply actual timestamps and run on a trusted network. **Test poort** tests reachability only. Port 5403 is reserved for probing; direct P3/X2 decoding is not included.
- **Logfile inlezen**: [sample](samples/recorded-race.json) contains a separate 3-lap scenario using `1001`, `1002`, `1003`, and unknown `9999`. Start a matching new race first. Each JSON passing has exactly one of `time` or `offset_ms`. Records are processed chronologically.

## Verification

```bash
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
pg_virtualenv -t cargo test --locked --test local_desk -- --ignored
pg_virtualenv -t psql -X -v ON_ERROR_STOP=1 -f tests/postgres/supabase_stubs.sql \
  -f supabase/migrations/20261225151204_live_marathon.sql -f tests/postgres/live_timing.sql
cd bolt && npm ci && npm test
```

The database tests require Debian/Ubuntu `postgresql-common` with PostgreSQL installed. They run in **throwaway clusters only**. The SQL fixture substitutes Auth identities and records broadcast arguments; never install the stubs on Supabase. The reader tests use Node 22.18+ and do not need project keys.
