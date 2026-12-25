# MarathonManager

Native Rust desktop race desk for ice speed skating, with Postgres for one event and a nationwide archive.

This is a desktop window (`eframe` / `egui`). It is not a browser app.

Version 0.4 covers the first operator loop: create or load an event, manage riders, start a race, count laps from passings, finish, and store the result. An event runs against a local database and can sync riders and results to the central archive later. There is no live multi-rink view.

The desk follows the RMI 1.99.7 race flow where the screenshots show it: riders keyed by relation number and bib, Kop and Peloton, laps, and a live stand. Dutch labels are used on the desk. Lap, gap, and auto-finish rules are the simple rules in [docs/race-rules.md](docs/race-rules.md). They are not official uitslag rules.

Timing hardware is not required. The desk accepts simulated passings and a recorded JSON logfile. **Verbinden** on Instellingen checks whether `localhost:5403` accepts TCP, then still refuses the decoder: MYLAPS publishes the P3 protocol only through its licensed SDK. The hook is in `src/timing.rs` (`DecoderSource`).

The **Live** tab shows this desk’s own stand, clock, and latest passings. It does not connect to schaatsen.nl/livemarathon.

## Requirements

- Rust 1.100 or newer (`rust-toolchain.toml` pins 1.100.1)
- PostgreSQL 16 (or another current Postgres)
- A desktop session. On Linux the build needs the usual window libraries, for example `libxkbcommon-dev`, `libxcb-render0-dev`, and `libgtk-3-dev`.

## Postgres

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

Default login: user `marathon`, password `marathon`, host `127.0.0.1`, port `5432`.

Override with `LOCAL_DATABASE_URL` and `CENTRAL_DATABASE_URL`. See `.env.example`.

## Run the race desk

```bash
./scripts/run.sh
```

A MarathonManager window opens. The app applies `migrations/local.sql` and `migrations/central.sql` on startup.

## Operator path

1. **Deelnemers**: create an event, then add riders with Relnr., beennummer, naam, and transponder. **Inlezen** loads the selected event.
2. **IJsbaan**: set planned laps and **Start bij finish**, then **Opslaan**.
3. Press **Actief**, then **Verwerken** or **Wedstrijd** → **Begin**, then **Start**.
4. Count laps with **Simuleer ronde**, a single transponder **Doorkomst** on Instellingen, or **Logfile inlezen**. Passings are ignored until the desk is **Actief**.
5. Open **Live** to follow the stand, clock, and latest passings of the loaded race.
6. **Finish**, or let auto finish close the race. The uitslag is stored in `marathon_local`.
7. **Synchroniseer archief** copies riders and results to `marathon_central`.

Sample recorded passings: `samples/recorded-race.json`. Load the three demo riders with transponders `1001`, `1002`, and `1003`, set the race to 3 laps, press Begin and Start, then read the logfile. The chip `9999` is stored as an unknown transponder.

## Tests

```bash
cargo test
```

Engine tests cover start, lap counting, duplicate passings, Kop versus Peloton, auto finish, and manual finish. Deelnemers tests cover the not-ready list and unknown transponders. They do not need Postgres.

## What this version leaves out

Decoder and X2 ingest, scoreboard and lap-board serial output, TrackView rink drawing, the public Live Marathon site, sprint scoring, official uitslag layout, and a live view of several rinks.
