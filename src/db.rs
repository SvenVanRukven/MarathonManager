use chrono::{DateTime, NaiveDate, Utc};
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::engine::{RaceEngine, StoredRaceRider};
use crate::models::{
    CentralResultRow, CentralRider, EventRecord, NewEvent, NewRider, PassingRecord, RaceEventRecord,
    RaceRecord, RaceSettingsPatch, ResultRecord, RiderPatch, RiderRecord,
};

#[derive(Clone)]
pub struct Store {
    pub local: PgPool,
    pub central: PgPool,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
    #[error("{0}")]
    Message(String),
}

impl Store {
    pub async fn connect(local_url: &str, central_url: &str) -> Result<Self, StoreError> {
        let local = PgPoolOptions::new()
            .max_connections(5)
            .connect(local_url)
            .await?;
        let central = PgPoolOptions::new()
            .max_connections(5)
            .connect(central_url)
            .await?;
        Ok(Self { local, central })
    }

    pub async fn migrate(&self) -> Result<(), StoreError> {
        sqlx::raw_sql(include_str!("../migrations/local.sql"))
            .execute(&self.local)
            .await?;
        sqlx::raw_sql(include_str!("../migrations/central.sql"))
            .execute(&self.central)
            .await?;
        Ok(())
    }

    pub async fn list_events(&self) -> Result<Vec<EventRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, name, venue, event_date, created_at, synced_at FROM events ORDER BY created_at DESC",
        )
        .fetch_all(&self.local)
        .await?;
        Ok(rows.into_iter().map(event_from_row).collect())
    }

    pub async fn create_event(&self, input: &NewEvent) -> Result<(EventRecord, RaceRecord), StoreError> {
        if input.name.trim().is_empty() {
            return Err(StoreError::Message("Evenementnaam is verplicht".into()));
        }
        if input.planned_laps < 1 {
            return Err(StoreError::Message("Aantal ronden moet minstens 1 zijn".into()));
        }
        let event_id = Uuid::new_v4();
        let race_id = Uuid::new_v4();
        let mut tx = self.local.begin().await?;
        sqlx::query(
            "INSERT INTO events (id, name, venue, event_date) VALUES ($1, $2, $3, $4)",
        )
        .bind(event_id)
        .bind(input.name.trim())
        .bind(input.venue.trim())
        .bind(input.event_date)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO races (id, event_id, name, planned_laps) VALUES ($1, $2, $3, $4)",
        )
        .bind(race_id)
        .bind(event_id)
        .bind(if input.race_name.trim().is_empty() {
            "Wedstrijd 1"
        } else {
            input.race_name.trim()
        })
        .bind(input.planned_laps)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        let event = self.get_event(event_id).await?;
        let race = self.get_race(race_id).await?;
        Ok((event, race))
    }

    pub async fn get_event(&self, id: Uuid) -> Result<EventRecord, StoreError> {
        let row = sqlx::query(
            "SELECT id, name, venue, event_date, created_at, synced_at FROM events WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.local)
        .await?
        .ok_or_else(|| StoreError::Message("Evenement niet gevonden".into()))?;
        Ok(event_from_row(row))
    }

    pub async fn races_for_event(&self, event_id: Uuid) -> Result<Vec<RaceRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, event_id, name, planned_laps, start_at_finish, auto_finish, auto_finish_laps_behind, auto_finish_max_interval_secs, duplicate_window_ms, phase, started_at, finished_at, next_finish_rank FROM races WHERE event_id = $1 ORDER BY name",
        )
        .bind(event_id)
        .fetch_all(&self.local)
        .await?;
        Ok(rows.into_iter().map(race_from_row).collect())
    }

    pub async fn get_race(&self, id: Uuid) -> Result<RaceRecord, StoreError> {
        let row = sqlx::query(
            "SELECT id, event_id, name, planned_laps, start_at_finish, auto_finish, auto_finish_laps_behind, auto_finish_max_interval_secs, duplicate_window_ms, phase, started_at, finished_at, next_finish_rank FROM races WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.local)
        .await?
        .ok_or_else(|| StoreError::Message("Wedstrijd niet gevonden".into()))?;
        Ok(race_from_row(row))
    }

    pub async fn update_race_settings(
        &self,
        race_id: Uuid,
        patch: &RaceSettingsPatch,
    ) -> Result<RaceRecord, StoreError> {
        let current = self.get_race(race_id).await?;
        if current.phase == "started" || current.phase == "paused" {
            return Err(StoreError::Message(
                "Instellingen wijzigen kan niet tijdens een lopende wedstrijd".into(),
            ));
        }
        sqlx::query(
            "UPDATE races SET name = $2, planned_laps = $3, start_at_finish = $4, auto_finish = $5, auto_finish_laps_behind = $6, auto_finish_max_interval_secs = $7, duplicate_window_ms = $8 WHERE id = $1",
        )
        .bind(race_id)
        .bind(patch.name.clone().unwrap_or(current.name))
        .bind(patch.planned_laps.unwrap_or(current.planned_laps))
        .bind(patch.start_at_finish.unwrap_or(current.start_at_finish))
        .bind(patch.auto_finish.unwrap_or(current.auto_finish))
        .bind(
            patch
                .auto_finish_laps_behind
                .unwrap_or(current.auto_finish_laps_behind),
        )
        .bind(
            patch
                .auto_finish_max_interval_secs
                .unwrap_or(current.auto_finish_max_interval_secs),
        )
        .bind(patch.duplicate_window_ms.unwrap_or(current.duplicate_window_ms))
        .execute(&self.local)
        .await?;
        self.get_race(race_id).await
    }

    pub async fn transponders_outside_event(
        &self,
        event_id: Uuid,
    ) -> Result<Vec<String>, StoreError> {
        let rows = sqlx::query(
            "SELECT DISTINCT transponder FROM riders WHERE event_id <> $1 AND transponder IS NOT NULL AND transponder <> ''",
        )
        .bind(event_id)
        .fetch_all(&self.local)
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| row.get::<Option<String>, _>("transponder"))
            .collect())
    }

    pub async fn list_riders(&self, event_id: Uuid) -> Result<Vec<RiderRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, event_id, relnr, bib, name, club, transponder, signed_on, competition FROM riders WHERE event_id = $1 ORDER BY bib",
        )
        .bind(event_id)
        .fetch_all(&self.local)
        .await?;
        Ok(rows.into_iter().map(rider_from_row).collect())
    }

    pub async fn add_rider(&self, event_id: Uuid, input: &NewRider) -> Result<RiderRecord, StoreError> {
        if input.relnr.trim().is_empty() || input.bib.trim().is_empty() || input.name.trim().is_empty()
        {
            return Err(StoreError::Message(
                "Relnr., beennummer en naam zijn verplicht".into(),
            ));
        }
        let id = Uuid::new_v4();
        let transponder = normalize_chip(input.transponder.as_deref());
        sqlx::query(
            "INSERT INTO riders (id, event_id, relnr, bib, name, club, transponder, signed_on, competition) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        )
        .bind(id)
        .bind(event_id)
        .bind(input.relnr.trim())
        .bind(input.bib.trim())
        .bind(input.name.trim())
        .bind(input.club.trim())
        .bind(transponder.as_deref())
        .bind(input.signed_on)
        .bind(input.competition)
        .execute(&self.local)
        .await
        .map_err(map_unique)?;
        self.get_rider(id).await
    }

    pub async fn get_rider(&self, id: Uuid) -> Result<RiderRecord, StoreError> {
        let row = sqlx::query(
            "SELECT id, event_id, relnr, bib, name, club, transponder, signed_on, competition FROM riders WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.local)
        .await?
        .ok_or_else(|| StoreError::Message("Rijder niet gevonden".into()))?;
        Ok(rider_from_row(row))
    }

    pub async fn update_rider(&self, id: Uuid, patch: &RiderPatch) -> Result<RiderRecord, StoreError> {
        let current = self.get_rider(id).await?;
        let transponder = match &patch.transponder {
            Some(value) => normalize_chip(Some(value)),
            None => current.transponder.clone(),
        };
        sqlx::query(
            "UPDATE riders SET relnr = $2, bib = $3, name = $4, club = $5, transponder = $6, signed_on = $7, competition = $8 WHERE id = $1",
        )
        .bind(id)
        .bind(patch.relnr.clone().unwrap_or(current.relnr).trim().to_string())
        .bind(patch.bib.clone().unwrap_or(current.bib).trim().to_string())
        .bind(patch.name.clone().unwrap_or(current.name).trim().to_string())
        .bind(patch.club.clone().unwrap_or(current.club))
        .bind(transponder.as_deref())
        .bind(patch.signed_on.unwrap_or(current.signed_on))
        .bind(patch.competition.unwrap_or(current.competition))
        .execute(&self.local)
        .await
        .map_err(map_unique)?;
        self.get_rider(id).await
    }

    pub async fn delete_rider(&self, id: Uuid) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM riders WHERE id = $1")
            .bind(id)
            .execute(&self.local)
            .await?;
        Ok(())
    }

    pub async fn load_race_riders(&self, race_id: Uuid) -> Result<Vec<StoredRaceRider>, StoreError> {
        let rows = sqlx::query(
            "SELECT rider_id, laps, last_passing_at, lap_reached_at, last_lap_ms, fastest_lap_ms, status, finish_rank, finish_time FROM race_riders WHERE race_id = $1",
        )
        .bind(race_id)
        .fetch_all(&self.local)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| StoredRaceRider {
                rider_id: row.get("rider_id"),
                laps: row.get("laps"),
                last_passing_at: row.get("last_passing_at"),
                lap_reached_at: row.get("lap_reached_at"),
                last_lap_ms: row.get("last_lap_ms"),
                fastest_lap_ms: row.get("fastest_lap_ms"),
                status: row.get("status"),
                finish_rank: row.get("finish_rank"),
                finish_time: row.get("finish_time"),
            })
            .collect())
    }

    pub async fn save_engine(&self, engine: &RaceEngine) -> Result<(), StoreError> {
        let mut tx = self.local.begin().await?;
        sqlx::query(
            "UPDATE races SET phase = $2, started_at = $3, finished_at = $4, next_finish_rank = $5, planned_laps = $6, start_at_finish = $7, auto_finish = $8, auto_finish_laps_behind = $9, auto_finish_max_interval_secs = $10, duplicate_window_ms = $11 WHERE id = $1",
        )
        .bind(engine.race_id)
        .bind(engine.phase.as_str())
        .bind(engine.started_at)
        .bind(engine.finished_at)
        .bind(engine.next_finish_rank)
        .bind(engine.planned_laps)
        .bind(engine.start_at_finish)
        .bind(engine.auto_finish)
        .bind(engine.laps_behind)
        .bind(engine.max_interval_secs)
        .bind(engine.duplicate_window_ms as i32)
        .execute(&mut *tx)
        .await?;

        for rider in &engine.riders {
            sqlx::query(
                "INSERT INTO race_riders (race_id, rider_id, laps, last_passing_at, lap_reached_at, last_lap_ms, fastest_lap_ms, status, finish_rank, finish_time)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
                 ON CONFLICT (race_id, rider_id) DO UPDATE SET
                    laps = EXCLUDED.laps,
                    last_passing_at = EXCLUDED.last_passing_at,
                    lap_reached_at = EXCLUDED.lap_reached_at,
                    last_lap_ms = EXCLUDED.last_lap_ms,
                    fastest_lap_ms = EXCLUDED.fastest_lap_ms,
                    status = EXCLUDED.status,
                    finish_rank = EXCLUDED.finish_rank,
                    finish_time = EXCLUDED.finish_time",
            )
            .bind(engine.race_id)
            .bind(rider.id)
            .bind(rider.laps)
            .bind(rider.last_passing_at)
            .bind(rider.lap_reached_at)
            .bind(rider.last_lap_ms)
            .bind(rider.fastest_lap_ms)
            .bind(rider.status.as_str())
            .bind(rider.finish_rank)
            .bind(rider.finish_time)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn insert_passing(
        &self,
        race_id: Uuid,
        rider_id: Option<Uuid>,
        passing: &crate::timing::IncomingPassing,
        counted: bool,
        ignore_reason: Option<&str>,
        lap_after: Option<i32>,
    ) -> Result<PassingRecord, StoreError> {
        let row = sqlx::query(
            "INSERT INTO passings (race_id, rider_id, transponder, passed_at, hits, strength, decoder, source, counted, ignore_reason, lap_after)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)
             RETURNING id, race_id, rider_id, transponder, passed_at, hits, strength, decoder, source, counted, ignore_reason, lap_after",
        )
        .bind(race_id)
        .bind(rider_id)
        .bind(&passing.transponder)
        .bind(passing.time)
        .bind(passing.hits)
        .bind(passing.strength)
        .bind(&passing.decoder)
        .bind(passing.source.as_str())
        .bind(counted)
        .bind(ignore_reason)
        .bind(lap_after)
        .fetch_one(&self.local)
        .await?;
        Ok(passing_from_row(row))
    }

    pub async fn list_passings(&self, race_id: Uuid) -> Result<Vec<PassingRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, race_id, rider_id, transponder, passed_at, hits, strength, decoder, source, counted, ignore_reason, lap_after FROM passings WHERE race_id = $1 ORDER BY passed_at, id",
        )
        .bind(race_id)
        .fetch_all(&self.local)
        .await?;
        Ok(rows.into_iter().map(passing_from_row).collect())
    }

    pub async fn add_race_event(
        &self,
        race_id: Uuid,
        at: DateTime<Utc>,
        event_type: &str,
        note: &str,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO race_events (race_id, at, event_type, note) VALUES ($1, $2, $3, $4)",
        )
        .bind(race_id)
        .bind(at)
        .bind(event_type)
        .bind(note)
        .execute(&self.local)
        .await?;
        Ok(())
    }

    pub async fn list_race_events(&self, race_id: Uuid) -> Result<Vec<RaceEventRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, race_id, at, event_type, session_nr, group_nr, note FROM race_events WHERE race_id = $1 ORDER BY id",
        )
        .bind(race_id)
        .fetch_all(&self.local)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| RaceEventRecord {
                id: row.get("id"),
                race_id: row.get("race_id"),
                at: row.get("at"),
                event_type: row.get("event_type"),
                session_nr: row.get("session_nr"),
                group_nr: row.get("group_nr"),
                note: row.get("note"),
            })
            .collect())
    }

    pub async fn replace_results(
        &self,
        race_id: Uuid,
        engine: &RaceEngine,
    ) -> Result<Vec<ResultRecord>, StoreError> {
        let stand = engine.stand();
        let mut tx = self.local.begin().await?;
        sqlx::query("DELETE FROM results WHERE race_id = $1")
            .bind(race_id)
            .execute(&mut *tx)
            .await?;
        let mut out = Vec::new();
        for row in &stand {
            let rider = engine
                .riders
                .iter()
                .find(|r| r.id == row.rider_id)
                .expect("stand rider");
            let time_ms = match (engine.started_at, rider.finish_time.or(rider.lap_reached_at)) {
                (Some(start), Some(at)) => Some((at - start).num_milliseconds()),
                _ => None,
            };
            let id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO results (id, race_id, rider_id, rank, laps, time_ms, status, voor, kop, interval) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
            )
            .bind(id)
            .bind(race_id)
            .bind(row.rider_id)
            .bind(rider.finish_rank)
            .bind(row.laps)
            .bind(time_ms)
            .bind(&row.status)
            .bind(&row.voor)
            .bind(&row.kop)
            .bind(&row.interval)
            .execute(&mut *tx)
            .await?;
            out.push(ResultRecord {
                id,
                race_id,
                rider_id: row.rider_id,
                rank: rider.finish_rank,
                laps: row.laps,
                time_ms,
                status: row.status.clone(),
                voor: row.voor.clone(),
                kop: row.kop.clone(),
                interval: row.interval.clone(),
            });
        }
        tx.commit().await?;
        Ok(out)
    }

    pub async fn list_results(&self, race_id: Uuid) -> Result<Vec<ResultRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, race_id, rider_id, rank, laps, time_ms, status, voor, kop, interval FROM results WHERE race_id = $1 ORDER BY rank NULLS LAST, laps DESC",
        )
        .bind(race_id)
        .fetch_all(&self.local)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| ResultRecord {
                id: row.get("id"),
                race_id: row.get("race_id"),
                rider_id: row.get("rider_id"),
                rank: row.get("rank"),
                laps: row.get("laps"),
                time_ms: row.get("time_ms"),
                status: row.get("status"),
                voor: row.get("voor"),
                kop: row.get("kop"),
                interval: row.get("interval"),
            })
            .collect())
    }

    pub async fn clear_race_progress(&self, race_id: Uuid) -> Result<(), StoreError> {
        let mut tx = self.local.begin().await?;
        sqlx::query("DELETE FROM passings WHERE race_id = $1")
            .bind(race_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM race_events WHERE race_id = $1")
            .bind(race_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM results WHERE race_id = $1")
            .bind(race_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM race_riders WHERE race_id = $1")
            .bind(race_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn sync_event(&self, event_id: Uuid) -> Result<SyncReport, StoreError> {
        let event = self.get_event(event_id).await?;
        let riders = self.list_riders(event_id).await?;
        let races = self.races_for_event(event_id).await?;
        if races.iter().any(|race| race.phase != "finished") {
            return Err(StoreError::Message(
                "Synchroniseren kan nadat elke wedstrijd van dit evenement is gefinisht".into(),
            ));
        }

        let mut tx = self.central.begin().await?;
        for rider in &riders {
            sqlx::query(
                "INSERT INTO riders (relnr, name, club, updated_at) VALUES ($1, $2, $3, now())
                 ON CONFLICT (relnr) DO UPDATE SET name = EXCLUDED.name, club = EXCLUDED.club, updated_at = now()",
            )
            .bind(&rider.relnr)
            .bind(&rider.name)
            .bind(&rider.club)
            .execute(&mut *tx)
            .await?;
        }

        let existing = sqlx::query("SELECT id FROM events WHERE source_event_id = $1")
            .bind(event.id)
            .fetch_optional(&mut *tx)
            .await?;
        let archive_id = if let Some(row) = existing {
            let id: Uuid = row.get("id");
            sqlx::query(
                "UPDATE events SET name = $2, venue = $3, event_date = $4, archived_at = now() WHERE id = $1",
            )
            .bind(id)
            .bind(&event.name)
            .bind(&event.venue)
            .bind(event.event_date)
            .execute(&mut *tx)
            .await?;
            sqlx::query("DELETE FROM results WHERE event_id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            id
        } else {
            let id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO events (id, source_event_id, name, venue, event_date) VALUES ($1,$2,$3,$4,$5)",
            )
            .bind(id)
            .bind(event.id)
            .bind(&event.name)
            .bind(&event.venue)
            .bind(event.event_date)
            .execute(&mut *tx)
            .await?;
            id
        };

        let mut result_count = 0usize;
        for race in &races {
            let results = self.list_results(race.id).await?;
            if results.is_empty() {
                return Err(StoreError::Message(format!(
                    "Wedstrijd {} heeft nog geen uitslag in de lokale database",
                    race.name
                )));
            }
            for result in results {
                let rider = riders
                    .iter()
                    .find(|r| r.id == result.rider_id)
                    .ok_or_else(|| StoreError::Message("Uitslagrijder ontbreekt".into()))?;
                sqlx::query(
                    "INSERT INTO results (id, event_id, race_name, relnr, bib, rider_name, rank, laps, time_ms, status, voor, kop, interval)
                     VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)",
                )
                .bind(Uuid::new_v4())
                .bind(archive_id)
                .bind(&race.name)
                .bind(&rider.relnr)
                .bind(&rider.bib)
                .bind(&rider.name)
                .bind(result.rank)
                .bind(result.laps)
                .bind(result.time_ms)
                .bind(&result.status)
                .bind(&result.voor)
                .bind(&result.kop)
                .bind(&result.interval)
                .execute(&mut *tx)
                .await?;
                result_count += 1;
            }
        }
        tx.commit().await?;

        sqlx::query("UPDATE events SET synced_at = now() WHERE id = $1")
            .bind(event_id)
            .execute(&self.local)
            .await?;

        Ok(SyncReport {
            riders: riders.len(),
            results: result_count,
        })
    }

    pub async fn list_central_riders(&self) -> Result<Vec<CentralRider>, StoreError> {
        let rows = sqlx::query("SELECT relnr, name, club, updated_at FROM riders ORDER BY relnr")
            .fetch_all(&self.central)
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| CentralRider {
                relnr: row.get("relnr"),
                name: row.get("name"),
                club: row.get("club"),
                updated_at: row.get("updated_at"),
            })
            .collect())
    }

    pub async fn get_central_rider(&self, relnr: &str) -> Result<CentralRider, StoreError> {
        let row = sqlx::query("SELECT relnr, name, club, updated_at FROM riders WHERE relnr = $1")
            .bind(relnr)
            .fetch_optional(&self.central)
            .await?
            .ok_or_else(|| StoreError::Message("Relatienummer staat niet in het landelijk archief".into()))?;
        Ok(CentralRider {
            relnr: row.get("relnr"),
            name: row.get("name"),
            club: row.get("club"),
            updated_at: row.get("updated_at"),
        })
    }

    pub async fn list_central_results(&self) -> Result<Vec<CentralResultRow>, StoreError> {
        let rows = sqlx::query(
            "SELECT e.name AS event_name, e.venue, e.event_date, r.race_name, r.relnr, r.bib, r.rider_name, r.rank, r.laps, r.time_ms, r.status
             FROM results r JOIN events e ON e.id = r.event_id
             ORDER BY e.archived_at DESC, r.race_name, r.rank NULLS LAST",
        )
        .fetch_all(&self.central)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| CentralResultRow {
                event_name: row.get("event_name"),
                venue: row.get("venue"),
                event_date: row.get("event_date"),
                race_name: row.get("race_name"),
                relnr: row.get("relnr"),
                bib: row.get("bib"),
                rider_name: row.get("rider_name"),
                rank: row.get("rank"),
                laps: row.get("laps"),
                time_ms: row.get("time_ms"),
                status: row.get("status"),
            })
            .collect())
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SyncReport {
    pub riders: usize,
    pub results: usize,
}

fn normalize_chip(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToString::to_string)
}

fn map_unique(err: sqlx::Error) -> StoreError {
    if let sqlx::Error::Database(db) = &err {
        if db.constraint().is_some() {
            return StoreError::Message(
                "Relnr., beennummer of transponder is al in gebruik bij dit evenement".into(),
            );
        }
    }
    StoreError::Sqlx(err)
}

fn event_from_row(row: sqlx::postgres::PgRow) -> EventRecord {
    EventRecord {
        id: row.get("id"),
        name: row.get("name"),
        venue: row.get("venue"),
        event_date: row.get::<Option<NaiveDate>, _>("event_date"),
        created_at: row.get("created_at"),
        synced_at: row.get("synced_at"),
    }
}

fn race_from_row(row: sqlx::postgres::PgRow) -> RaceRecord {
    RaceRecord {
        id: row.get("id"),
        event_id: row.get("event_id"),
        name: row.get("name"),
        planned_laps: row.get("planned_laps"),
        start_at_finish: row.get("start_at_finish"),
        auto_finish: row.get("auto_finish"),
        auto_finish_laps_behind: row.get("auto_finish_laps_behind"),
        auto_finish_max_interval_secs: row.get("auto_finish_max_interval_secs"),
        duplicate_window_ms: row.get("duplicate_window_ms"),
        phase: row.get("phase"),
        started_at: row.get("started_at"),
        finished_at: row.get("finished_at"),
        next_finish_rank: row.get("next_finish_rank"),
    }
}

fn rider_from_row(row: sqlx::postgres::PgRow) -> RiderRecord {
    RiderRecord {
        id: row.get("id"),
        event_id: row.get("event_id"),
        relnr: row.get("relnr"),
        bib: row.get("bib"),
        name: row.get("name"),
        club: row.get("club"),
        transponder: row.get("transponder"),
        signed_on: row.get("signed_on"),
        competition: row.get("competition"),
    }
}

fn passing_from_row(row: sqlx::postgres::PgRow) -> PassingRecord {
    PassingRecord {
        id: row.get("id"),
        race_id: row.get("race_id"),
        rider_id: row.get("rider_id"),
        transponder: row.get("transponder"),
        passed_at: row.get("passed_at"),
        hits: row.get("hits"),
        strength: row.get("strength"),
        decoder: row.get("decoder"),
        source: row.get("source"),
        counted: row.get("counted"),
        ignore_reason: row.get("ignore_reason"),
        lap_after: row.get("lap_after"),
    }
}
