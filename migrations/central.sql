-- Nationwide archive. Not a live multi-rink view.
-- Relnr is the rider key across events. Transponders stay local to an event.

CREATE TABLE IF NOT EXISTS riders (
    relnr TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    club TEXT NOT NULL DEFAULT '',
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS events (
    id UUID PRIMARY KEY,
    source_event_id UUID NOT NULL UNIQUE,
    name TEXT NOT NULL,
    venue TEXT NOT NULL DEFAULT '',
    event_date DATE,
    archived_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS results (
    id UUID PRIMARY KEY,
    event_id UUID NOT NULL REFERENCES events(id) ON DELETE CASCADE,
    race_name TEXT NOT NULL,
    relnr TEXT NOT NULL REFERENCES riders(relnr),
    bib TEXT NOT NULL,
    rider_name TEXT NOT NULL,
    rank INTEGER,
    laps INTEGER NOT NULL,
    time_ms BIGINT,
    status TEXT NOT NULL,
    voor TEXT NOT NULL DEFAULT '',
    kop TEXT NOT NULL DEFAULT '',
    interval TEXT NOT NULL DEFAULT '',
    UNIQUE (event_id, race_name, relnr)
);
