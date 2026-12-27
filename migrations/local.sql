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
    UNIQUE (event_id, relnr)
);

ALTER TABLE riders
    ADD COLUMN IF NOT EXISTS category TEXT NOT NULL DEFAULT '';

ALTER TABLE riders DROP CONSTRAINT IF EXISTS riders_event_id_bib_key;

-- Men and Ladies may share a bib. The same bib stays unique inside one category.
CREATE UNIQUE INDEX IF NOT EXISTS riders_event_category_bib
    ON riders (event_id, lower(btrim(category)), bib);

CREATE UNIQUE INDEX IF NOT EXISTS riders_event_transponder
    ON riders (event_id, transponder)
    WHERE transponder IS NOT NULL AND transponder <> '';

-- Keep the original primary chip for existing installations. Enforce
-- event-wide uniqueness across primary and spare chips in the same index.
CREATE TABLE IF NOT EXISTS rider_chips (
    event_id UUID NOT NULL REFERENCES events(id) ON DELETE CASCADE,
    rider_id UUID NOT NULL REFERENCES riders(id) ON DELETE CASCADE,
    chip TEXT NOT NULL CHECK (btrim(chip) <> ''),
    ordinal INTEGER NOT NULL CHECK (ordinal > 0),
    PRIMARY KEY (event_id, chip),
    UNIQUE (rider_id, ordinal)
);
INSERT INTO rider_chips (event_id, rider_id, chip, ordinal)
    SELECT event_id, id, transponder, 1 FROM riders
    WHERE btrim(transponder) <> ''
    ON CONFLICT (rider_id, ordinal) DO NOTHING;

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

ALTER TABLE races
    ADD COLUMN IF NOT EXISTS lap_length_m INTEGER NOT NULL DEFAULT 400 CHECK (lap_length_m > 0),
    ADD COLUMN IF NOT EXISTS pause_times TIMESTAMPTZ[] NOT NULL DEFAULT '{}';

CREATE UNIQUE INDEX IF NOT EXISTS races_event_name
    ON races (event_id, lower(btrim(name)));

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

CREATE INDEX IF NOT EXISTS race_riders_rider ON race_riders (rider_id);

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

-- Simulator sequence numbers are unsigned 64 bit values, scoped to the
-- source and race. Manual detections and legacy rows have no sequence.
ALTER TABLE passings ADD COLUMN IF NOT EXISTS external_id TEXT;
CREATE UNIQUE INDEX IF NOT EXISTS passings_external_id
    ON passings (race_id, source, decoder, external_id) WHERE external_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS passings_race_time ON passings (race_id, passed_at, id);
CREATE INDEX IF NOT EXISTS passings_rider ON passings (rider_id) WHERE rider_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS passings_unknown_race ON passings (race_id) WHERE rider_id IS NULL;

CREATE TABLE IF NOT EXISTS race_events (
    id BIGSERIAL PRIMARY KEY,
    race_id UUID NOT NULL REFERENCES races(id) ON DELETE CASCADE,
    at TIMESTAMPTZ NOT NULL,
    event_type TEXT NOT NULL,
    session_nr INTEGER NOT NULL DEFAULT 0,
    group_nr INTEGER NOT NULL DEFAULT 0,
    note TEXT NOT NULL DEFAULT ''
);

CREATE INDEX IF NOT EXISTS race_events_race_id ON race_events (race_id, id);

-- Older desks only recorded pauses in the event log. The first Start starts
-- the race; subsequent Starts are resumes. Never replace a saved clock.
UPDATE races r
SET pause_times = ARRAY(
    SELECT e.at FROM race_events e
    WHERE e.race_id = r.id AND e.event_type IN ('Start', 'Stil leggen')
    ORDER BY e.id OFFSET 1
)
WHERE cardinality(r.pause_times) = 0
  AND EXISTS (
      SELECT 1 FROM race_events e WHERE e.race_id = r.id AND e.event_type = 'Stil leggen'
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

CREATE INDEX IF NOT EXISTS results_rider ON results (rider_id);
