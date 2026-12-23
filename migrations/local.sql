-- Event-level store. One rink runs against this database, including offline.

CREATE TABLE IF NOT EXISTS events (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL,
    venue TEXT NOT NULL DEFAULT '',
    event_date DATE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    synced_at TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS riders (
    id UUID PRIMARY KEY,
    event_id UUID NOT NULL REFERENCES events(id) ON DELETE CASCADE,
    relnr TEXT NOT NULL,
    bib TEXT NOT NULL,
    name TEXT NOT NULL,
    club TEXT NOT NULL DEFAULT '',
    transponder TEXT,
    signed_on BOOLEAN NOT NULL DEFAULT TRUE,
    competition BOOLEAN NOT NULL DEFAULT TRUE,
    UNIQUE (event_id, relnr),
    UNIQUE (event_id, bib)
);

CREATE UNIQUE INDEX IF NOT EXISTS riders_event_transponder
    ON riders (event_id, transponder)
    WHERE transponder IS NOT NULL AND transponder <> '';

CREATE TABLE IF NOT EXISTS races (
    id UUID PRIMARY KEY,
    event_id UUID NOT NULL REFERENCES events(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    planned_laps INTEGER NOT NULL,
    start_at_finish BOOLEAN NOT NULL DEFAULT TRUE,
    auto_finish BOOLEAN NOT NULL DEFAULT TRUE,
    auto_finish_laps_behind INTEGER NOT NULL DEFAULT 1,
    auto_finish_max_interval_secs INTEGER NOT NULL DEFAULT 10,
    duplicate_window_ms INTEGER NOT NULL DEFAULT 2000,
    phase TEXT NOT NULL DEFAULT 'idle',
    started_at TIMESTAMPTZ,
    finished_at TIMESTAMPTZ,
    next_finish_rank INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE IF NOT EXISTS race_riders (
    race_id UUID NOT NULL REFERENCES races(id) ON DELETE CASCADE,
    rider_id UUID NOT NULL REFERENCES riders(id) ON DELETE CASCADE,
    laps INTEGER NOT NULL DEFAULT 0,
    last_passing_at TIMESTAMPTZ,
    lap_reached_at TIMESTAMPTZ,
    last_lap_ms BIGINT,
    fastest_lap_ms BIGINT,
    status TEXT NOT NULL DEFAULT 'ingeschreven',
    finish_rank INTEGER,
    finish_time TIMESTAMPTZ,
    PRIMARY KEY (race_id, rider_id)
);

CREATE TABLE IF NOT EXISTS passings (
    id BIGSERIAL PRIMARY KEY,
    race_id UUID NOT NULL REFERENCES races(id) ON DELETE CASCADE,
    rider_id UUID REFERENCES riders(id) ON DELETE SET NULL,
    transponder TEXT NOT NULL,
    passed_at TIMESTAMPTZ NOT NULL,
    hits INTEGER NOT NULL DEFAULT 0,
    strength INTEGER NOT NULL DEFAULT 0,
    decoder TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL,
    counted BOOLEAN NOT NULL DEFAULT FALSE,
    ignore_reason TEXT,
    lap_after INTEGER
);

CREATE INDEX IF NOT EXISTS passings_race_time ON passings (race_id, passed_at, id);

CREATE TABLE IF NOT EXISTS race_events (
    id BIGSERIAL PRIMARY KEY,
    race_id UUID NOT NULL REFERENCES races(id) ON DELETE CASCADE,
    at TIMESTAMPTZ NOT NULL,
    event_type TEXT NOT NULL,
    session_nr INTEGER NOT NULL DEFAULT 0,
    group_nr INTEGER NOT NULL DEFAULT 0,
    note TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS results (
    id UUID PRIMARY KEY,
    race_id UUID NOT NULL REFERENCES races(id) ON DELETE CASCADE,
    rider_id UUID NOT NULL REFERENCES riders(id) ON DELETE CASCADE,
    rank INTEGER,
    laps INTEGER NOT NULL,
    time_ms BIGINT,
    status TEXT NOT NULL,
    voor TEXT NOT NULL DEFAULT '',
    kop TEXT NOT NULL DEFAULT '',
    interval TEXT NOT NULL DEFAULT '',
    UNIQUE (race_id, rider_id)
);
