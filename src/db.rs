use std::future::Future;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{PgConnection, PgPool, Postgres, QueryBuilder, Row};
use uuid::Uuid;

use crate::engine::{PassingDecision, RaceEngine, RacePhase, StoredRaceRider};
use crate::models::{
    CentralResultRow, CentralRider, EventRecord, NewEvent, NewRider, PassingRecord,
    RaceEventRecord, RaceRecord, RaceSettingsPatch, ResultRecord, RiderPatch, RiderRecord,
};
use crate::timing::IncomingPassing;

pub(crate) mod laps;

const RACE_COLUMNS: &str = "id, event_id, name, planned_laps, lap_length_m, start_at_finish,
    auto_finish, auto_finish_laps_behind, auto_finish_max_interval_secs, duplicate_window_ms,
    phase, started_at, finished_at, pause_times, next_finish_rank";
const PASSING_COLUMNS: &str = "id, race_id, rider_id, transponder, passed_at, hits, strength,
    decoder, source, counted, ignore_reason, lap_after";
const RIDER_COLUMNS: &str =
    "id, event_id, relnr, bib, name, club, category, signed_on, competition,
    coalesce((select string_agg(c.chip, ', ' order by c.ordinal) from rider_chips c
              where c.rider_id = riders.id), transponder) as transponder";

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
            .acquire_timeout(Duration::from_secs(5))
            .connect(local_url)
            .await?;
        let central = match PgPoolOptions::new()
            .max_connections(2)
            .acquire_timeout(Duration::from_secs(2))
            .connect_lazy(central_url)
        {
            Ok(pool) => pool,
            Err(_) => {
                // A malformed optional URL must neither prevent local timing
                // nor send archive queries to a fallback database.
                let disabled = PgPool::connect_lazy_with(PgConnectOptions::new());
                disabled.close().await;
                disabled
            }
        };
        Ok(Self { local, central })
    }

    pub async fn migrate(&self) -> Result<(), StoreError> {
        sqlx::raw_sql(include_str!("../migrations/local.sql"))
            .execute(&self.local)
            .await?;
        Ok(())
    }

    /// Only explicit archive actions may connect or migrate. Bound the whole
    /// request (including a locked migration), not just connection acquisition.
    async fn with_archive<T>(
        &self,
        deadline: Duration,
        action: impl Future<Output = Result<T, StoreError>>,
    ) -> Result<T, StoreError> {
        if self.central.is_closed() {
            return Err(StoreError::Message(
                "Controleer CENTRAL_DATABASE_URL".into(),
            ));
        }
        tokio::time::timeout(deadline, async {
            sqlx::raw_sql(include_str!("../migrations/central.sql"))
                .execute(&self.central)
                .await?;
            action.await
        })
        .await
        .map_err(|_| StoreError::Message("Het landelijk archief reageert niet op tijd".into()))?
    }

    pub(crate) async fn fetch_archive(
        &self,
    ) -> Result<(Vec<CentralRider>, Vec<CentralResultRow>), StoreError> {
        self.with_archive(Duration::from_secs(5), async {
            Ok((
                self.list_central_riders().await?,
                self.list_central_results().await?,
            ))
        })
        .await
    }

    pub async fn list_events(&self) -> Result<Vec<EventRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, name, venue, event_date, created_at, synced_at FROM events ORDER BY created_at DESC",
        )
        .fetch_all(&self.local)
        .await?;
        Ok(rows.into_iter().map(event_from_row).collect())
    }

    pub async fn create_event(
        &self,
        input: &NewEvent,
    ) -> Result<(EventRecord, RaceRecord), StoreError> {
        if input.name.trim().is_empty() {
            return Err(StoreError::Message("Evenementnaam is verplicht".into()));
        }
        validate_race(&input.race_name, input.planned_laps)?;
        let event_id = Uuid::new_v4();
        let race_id = Uuid::new_v4();
        let mut tx = self.local.begin().await?;
        sqlx::query("INSERT INTO events (id, name, venue, event_date) VALUES ($1, $2, $3, $4)")
            .bind(event_id)
            .bind(input.name.trim())
            .bind(input.venue.trim())
            .bind(input.event_date)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO races (id, event_id, name, planned_laps) VALUES ($1, $2, $3, $4)")
            .bind(race_id)
            .bind(event_id)
            .bind(input.race_name.trim())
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
        let rows = sqlx::query(&format!(
            "SELECT {RACE_COLUMNS} FROM races WHERE event_id = $1 ORDER BY name"
        ))
        .bind(event_id)
        .fetch_all(&self.local)
        .await?;
        Ok(rows.into_iter().map(race_from_row).collect())
    }

    pub async fn get_race(&self, id: Uuid) -> Result<RaceRecord, StoreError> {
        let row = sqlx::query(&format!("SELECT {RACE_COLUMNS} FROM races WHERE id = $1"))
            .bind(id)
            .fetch_optional(&self.local)
            .await?
            .ok_or_else(|| StoreError::Message("Wedstrijd niet gevonden".into()))?;
        Ok(race_from_row(row))
    }

    pub async fn add_race(
        &self,
        event_id: Uuid,
        name: &str,
        planned_laps: i32,
    ) -> Result<Uuid, StoreError> {
        validate_race(name, planned_laps)?;
        let id = Uuid::new_v4();
        let mut tx = self.local.begin().await?;
        sqlx::query("INSERT INTO races (id, event_id, name, planned_laps) VALUES ($1, $2, $3, $4)")
            .bind(id)
            .bind(event_id)
            .bind(name.trim())
            .bind(planned_laps)
            .execute(&mut *tx)
            .await
            .map_err(map_unique)?;
        sqlx::query("UPDATE events SET synced_at = NULL WHERE id = $1")
            .bind(event_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn update_race_settings(
        &self,
        race_id: Uuid,
        patch: &RaceSettingsPatch,
    ) -> Result<RaceRecord, StoreError> {
        let current = self.get_race(race_id).await?;
        let name = patch.name.as_deref().unwrap_or(&current.name).trim();
        let laps = patch.planned_laps.unwrap_or(current.planned_laps);
        validate_race(name, laps)?;
        let length = patch.lap_length_m.unwrap_or(current.lap_length_m);
        let behind = patch
            .auto_finish_laps_behind
            .unwrap_or(current.auto_finish_laps_behind);
        let interval = patch
            .auto_finish_max_interval_secs
            .unwrap_or(current.auto_finish_max_interval_secs);
        let duplicate = patch
            .duplicate_window_ms
            .unwrap_or(current.duplicate_window_ms);
        if length < 1 || behind < 1 || interval < 1 || duplicate < 0 {
            return Err(StoreError::Message("Rondelengte, achterstand en maximuminterval moeten positief zijn; het dubbelvenster mag niet negatief zijn".into()));
        }
        let row = sqlx::query(&format!(
            "UPDATE races SET name = $2, planned_laps = $3, start_at_finish = $4,
             auto_finish = $5, auto_finish_laps_behind = $6, auto_finish_max_interval_secs = $7,
             duplicate_window_ms = $8, lap_length_m = $9
             WHERE id = $1 AND phase IN ('idle', 'begun') RETURNING {RACE_COLUMNS}"
        ))
        .bind(race_id)
        .bind(name)
        .bind(laps)
        .bind(patch.start_at_finish.unwrap_or(current.start_at_finish))
        .bind(patch.auto_finish.unwrap_or(current.auto_finish))
        .bind(behind)
        .bind(interval)
        .bind(duplicate)
        .bind(length)
        .fetch_optional(&self.local)
        .await
        .map_err(map_unique)?
        .ok_or_else(|| {
            StoreError::Message("Instellingen wijzigen kan alleen vóór de start".into())
        })?;
        Ok(race_from_row(row))
    }

    pub async fn transponders_outside_event(
        &self,
        event_id: Uuid,
    ) -> Result<Vec<String>, StoreError> {
        Ok(
            sqlx::query_scalar("SELECT DISTINCT chip FROM rider_chips WHERE event_id <> $1")
                .bind(event_id)
                .fetch_all(&self.local)
                .await?,
        )
    }

    pub async fn list_riders(&self, event_id: Uuid) -> Result<Vec<RiderRecord>, StoreError> {
        let rows = sqlx::query(&format!(
            "SELECT {RIDER_COLUMNS} FROM riders WHERE event_id = $1 ORDER BY category, bib, relnr"
        ))
        .bind(event_id)
        .fetch_all(&self.local)
        .await?;
        Ok(rows.into_iter().map(rider_from_row).collect())
    }

    pub async fn add_rider(
        &self,
        event_id: Uuid,
        input: &NewRider,
    ) -> Result<RiderRecord, StoreError> {
        validate_rider(&input.relnr, &input.bib, &input.name)?;
        let id = Uuid::new_v4();
        let chips = chip_list(input.transponder.as_deref());
        let mut tx = self.local.begin().await?;
        sqlx::query(
            "INSERT INTO riders (id, event_id, relnr, bib, name, club, category, transponder, signed_on, competition) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
        )
        .bind(id)
        .bind(event_id)
        .bind(input.relnr.trim())
        .bind(input.bib.trim())
        .bind(input.name.trim())
        .bind(input.club.trim())
        .bind(input.category.trim())
        .bind(chips.first())
        .bind(input.signed_on)
        .bind(input.competition)
        .execute(&mut *tx)
        .await
        .map_err(map_unique)?;
        Self::assign_chips(&mut tx, event_id, id, &chips).await?;
        tx.commit().await?;
        self.get_rider(id).await
    }

    async fn assign_chips(
        conn: &mut PgConnection,
        event: Uuid,
        rider: Uuid,
        chips: &[String],
    ) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM rider_chips WHERE rider_id = $1")
            .bind(rider)
            .execute(&mut *conn)
            .await?;
        sqlx::query("INSERT INTO rider_chips(event_id, rider_id, chip, ordinal)
                     SELECT $1, $2, chip, ordinal FROM unnest($3::text[]) WITH ORDINALITY AS c(chip,ordinal)")
            .bind(event).bind(rider).bind(chips)
            .execute(conn).await.map_err(map_unique)?;
        Ok(())
    }

    pub async fn get_rider(&self, id: Uuid) -> Result<RiderRecord, StoreError> {
        let row = sqlx::query(&format!("SELECT {RIDER_COLUMNS} FROM riders WHERE id = $1"))
            .bind(id)
            .fetch_optional(&self.local)
            .await?
            .ok_or_else(|| StoreError::Message("Rijder niet gevonden".into()))?;
        Ok(rider_from_row(row))
    }

    // The roster is shared by races. Lock the rider before checking references
    // so a concurrent finish cannot lose its results through ON DELETE CASCADE.
    async fn editable_rider(conn: &mut PgConnection, id: Uuid) -> Result<RiderRecord, StoreError> {
        let row = sqlx::query(&format!(
            "SELECT {RIDER_COLUMNS} FROM riders WHERE id = $1 FOR UPDATE"
        ))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| StoreError::Message("Rijder niet gevonden".into()))?;
        let locked: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM race_riders WHERE rider_id = $1)
                 OR EXISTS (SELECT 1 FROM results WHERE rider_id = $1)",
        )
        .bind(id)
        .fetch_one(conn)
        .await?;
        if locked {
            return Err(StoreError::Message(
                "Deze deelnemer hoort al bij een begonnen wedstrijd of uitslag".into(),
            ));
        }
        Ok(rider_from_row(row))
    }

    pub async fn update_rider(
        &self,
        id: Uuid,
        patch: &RiderPatch,
    ) -> Result<RiderRecord, StoreError> {
        let mut tx = self.local.begin().await?;
        let current = Self::editable_rider(&mut tx, id).await?;
        let relnr = patch.relnr.as_deref().unwrap_or(&current.relnr).trim();
        let bib = patch.bib.as_deref().unwrap_or(&current.bib).trim();
        let name = patch.name.as_deref().unwrap_or(&current.name).trim();
        validate_rider(relnr, bib, name)?;
        let chips = chip_list(
            patch
                .transponder
                .as_deref()
                .or(current.transponder.as_deref()),
        );
        sqlx::query(
            "UPDATE riders SET relnr = $2, bib = $3, name = $4, club = $5, category = $6, transponder = $7,
             signed_on = $8, competition = $9 WHERE id = $1",
        )
        .bind(id)
        .bind(relnr)
        .bind(bib)
        .bind(name)
        .bind(patch.club.as_deref().unwrap_or(&current.club).trim())
        .bind(patch.category.as_deref().unwrap_or(&current.category).trim())
        .bind(chips.first())
        .bind(patch.signed_on.unwrap_or(current.signed_on))
        .bind(patch.competition.unwrap_or(current.competition))
        .execute(&mut *tx)
        .await
        .map_err(map_unique)?;
        Self::assign_chips(&mut tx, current.event_id, id, &chips).await?;
        tx.commit().await?;
        self.get_rider(id).await
    }

    pub async fn delete_rider(&self, id: Uuid) -> Result<(), StoreError> {
        let mut tx = self.local.begin().await?;
        Self::editable_rider(&mut tx, id).await?;
        sqlx::query("DELETE FROM riders WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn load_race_riders(
        &self,
        race_id: Uuid,
    ) -> Result<Vec<StoredRaceRider>, StoreError> {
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
        Self::write_engine(&mut tx, engine, None).await?;
        tx.commit().await?;
        Ok(())
    }

    /// A detection, its consequences for the field, and any final result are
    /// one local operation. The caller publishes `next` only after commit.
    pub(crate) async fn commit_change(
        &self,
        previous: &RaceEngine,
        next: &RaceEngine,
        passing: Option<(&IncomingPassing, &PassingDecision, Option<&str>)>,
        event: Option<(DateTime<Utc>, &str, &str)>,
    ) -> Result<bool, StoreError> {
        let mut tx = self.local.begin().await?;
        if let Some((passing, decision, external_id)) = passing {
            if Self::write_passing(&mut tx, next.race_id, passing, decision, external_id)
                .await?
                .is_none()
            {
                // A reconnect may replay detections from before the desk restarted.
                tx.rollback().await?;
                return Ok(false);
            }
        }
        if passing.is_none() || next.riders != previous.riders {
            Self::write_engine(&mut tx, next, Some(previous)).await?;
        }
        if previous.phase != RacePhase::Finished && next.phase == RacePhase::Finished {
            Self::write_results(&mut tx, next).await?;
        }
        if let Some((at, kind, note)) = event {
            Self::write_race_event(&mut tx, next.race_id, at, kind, note).await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    async fn write_engine(
        conn: &mut PgConnection,
        engine: &RaceEngine,
        previous: Option<&RaceEngine>,
    ) -> Result<(), StoreError> {
        let saved = sqlx::query(
            "UPDATE races SET phase = $2, started_at = $3, finished_at = $4, next_finish_rank = $5,
             planned_laps = $6, start_at_finish = $7, auto_finish = $8, auto_finish_laps_behind = $9,
             auto_finish_max_interval_secs = $10, duplicate_window_ms = $11, pause_times = $12
             WHERE id = $1 AND ($13::text IS NULL OR phase = $13)
               AND (phase <> 'finished' OR $2 = 'finished')
               AND ($2 <> 'begun' OR NOT EXISTS (SELECT 1 FROM results WHERE race_id = $1))",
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
        .bind(&engine.pause_times)
        .bind(previous.map(|race| race.phase.as_str()))
        .execute(&mut *conn)
        .await?;
        if saved.rows_affected() != 1 {
            return Err(StoreError::Message(
                "Wedstrijd is gewijzigd; laad de wedstrijd opnieuw".into(),
            ));
        }

        // Begin writes the full roster, even unchanged entrants. Afterwards a
        // normal lap writes one rider; an auto-finish may change several.
        let previous = previous.filter(|e| e.phase != RacePhase::Idle);
        let changed: Vec<_> = engine
            .riders
            .iter()
            .enumerate()
            .filter_map(|(i, rider)| {
                (previous.and_then(|e| e.riders.get(i)) != Some(rider)).then_some(rider)
            })
            .collect();
        for chunk in changed.chunks(500) {
            let mut query = QueryBuilder::<Postgres>::new(
                "INSERT INTO race_riders (race_id, rider_id, laps, last_passing_at,
                 lap_reached_at, last_lap_ms, fastest_lap_ms, status, finish_rank, finish_time) ",
            );
            query.push_values(chunk, |mut row, rider| {
                row.push_bind(engine.race_id)
                    .push_bind(rider.id)
                    .push_bind(rider.laps)
                    .push_bind(rider.last_passing_at)
                    .push_bind(rider.lap_reached_at)
                    .push_bind(rider.last_lap_ms)
                    .push_bind(rider.fastest_lap_ms)
                    .push_bind(rider.status.as_str())
                    .push_bind(rider.finish_rank)
                    .push_bind(rider.finish_time);
            });
            query.push(
                " ON CONFLICT (race_id, rider_id) DO UPDATE SET
                 laps = EXCLUDED.laps, last_passing_at = EXCLUDED.last_passing_at,
                 lap_reached_at = EXCLUDED.lap_reached_at, last_lap_ms = EXCLUDED.last_lap_ms,
                 fastest_lap_ms = EXCLUDED.fastest_lap_ms, status = EXCLUDED.status,
                 finish_rank = EXCLUDED.finish_rank, finish_time = EXCLUDED.finish_time",
            );
            query.build().execute(&mut *conn).await?;
        }
        Ok(())
    }

    pub async fn insert_passing(
        &self,
        race_id: Uuid,
        rider_id: Option<Uuid>,
        passing: &IncomingPassing,
        counted: bool,
        ignore_reason: Option<&str>,
        lap_after: Option<i32>,
    ) -> Result<PassingRecord, StoreError> {
        let mut conn = self.local.acquire().await?;
        let decision = PassingDecision {
            rider_id,
            counted,
            ignore_reason: ignore_reason.map(str::to_owned),
            lap_after,
        };
        Self::write_passing(&mut conn, race_id, passing, &decision, None)
            .await?
            .ok_or_else(|| StoreError::Message("Dubbele doorkomst".into()))
    }

    async fn write_passing(
        conn: &mut PgConnection,
        race_id: Uuid,
        passing: &IncomingPassing,
        decision: &PassingDecision,
        external_id: Option<&str>,
    ) -> Result<Option<PassingRecord>, StoreError> {
        let row = sqlx::query(
            "INSERT INTO passings (race_id, rider_id, transponder, passed_at, hits, strength, decoder, source, counted, ignore_reason, lap_after, external_id)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
             ON CONFLICT (race_id, source, decoder, external_id) WHERE external_id IS NOT NULL DO NOTHING
             RETURNING id, race_id, rider_id, transponder, passed_at, hits, strength, decoder, source, counted, ignore_reason, lap_after",
        )
        .bind(race_id)
        .bind(decision.rider_id)
        .bind(&passing.transponder)
        .bind(passing.time)
        .bind(passing.hits)
        .bind(passing.strength)
        .bind(&passing.decoder)
        .bind(passing.source.as_str())
        .bind(decision.counted)
        .bind(&decision.ignore_reason)
        .bind(decision.lap_after)
        .bind(external_id)
        .fetch_optional(conn)
        .await?;
        Ok(row.map(passing_from_row))
    }

    pub async fn list_passings(&self, race_id: Uuid) -> Result<Vec<PassingRecord>, StoreError> {
        let rows = sqlx::query(&format!(
            "SELECT {PASSING_COLUMNS} FROM passings WHERE race_id = $1 ORDER BY passed_at, id"
        ))
        .bind(race_id)
        .fetch_all(&self.local)
        .await?;
        Ok(rows.into_iter().map(passing_from_row).collect())
    }

    /// Keep the complete unknown-chip history without rereading every counted
    /// lap on each refresh. The two sets are disjoint, including for equal times.
    pub(crate) async fn desk_passings(
        &self,
        race_id: Uuid,
        recent: i64,
    ) -> Result<Vec<PassingRecord>, StoreError> {
        let rows = sqlx::query(&format!(
            "SELECT {PASSING_COLUMNS} FROM passings WHERE race_id = $1 AND rider_id IS NULL
             UNION ALL
             (SELECT {PASSING_COLUMNS} FROM passings WHERE race_id = $1 AND rider_id IS NOT NULL
              ORDER BY passed_at DESC, id DESC LIMIT $2)
             ORDER BY passed_at, id"
        ))
        .bind(race_id)
        .bind(recent)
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
        let mut conn = self.local.acquire().await?;
        Self::write_race_event(&mut conn, race_id, at, event_type, note).await
    }

    async fn write_race_event(
        conn: &mut PgConnection,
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
        .execute(conn)
        .await?;
        Ok(())
    }

    pub async fn update_race_event(
        &self,
        race_id: Uuid,
        id: i64,
        note: &str,
    ) -> Result<(), StoreError> {
        let updated = sqlx::query(
            "UPDATE race_events SET note = $3 WHERE race_id = $1 AND id = $2
             AND event_type IN ('Premie', 'PremieBel', 'Sprint')",
        )
        .bind(race_id)
        .bind(id)
        .bind(note)
        .execute(&self.local)
        .await?;
        if updated.rows_affected() != 1 {
            return Err(StoreError::Message(
                "Deze logregel kan niet worden gewijzigd.".into(),
            ));
        }
        Ok(())
    }

    pub async fn delete_race_event(&self, race_id: Uuid, id: i64) -> Result<(), StoreError> {
        let deleted = sqlx::query(
            "DELETE FROM race_events WHERE race_id = $1 AND id = $2
             AND event_type IN ('Premie', 'PremieBel', 'Sprint')",
        )
        .bind(race_id)
        .bind(id)
        .execute(&self.local)
        .await?;
        if deleted.rows_affected() != 1 {
            return Err(StoreError::Message(
                "Deze logregel kan niet worden verwijderd.".into(),
            ));
        }
        Ok(())
    }

    pub async fn list_race_events(
        &self,
        race_id: Uuid,
    ) -> Result<Vec<RaceEventRecord>, StoreError> {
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
        if engine.race_id != race_id || engine.phase != RacePhase::Finished {
            return Err(StoreError::Message(
                "Geen uitslag voor deze wedstrijd".into(),
            ));
        }
        let mut tx = self.local.begin().await?;
        Self::write_results(&mut tx, engine).await?;
        tx.commit().await?;
        self.list_results(race_id).await
    }

    async fn write_results(conn: &mut PgConnection, engine: &RaceEngine) -> Result<(), StoreError> {
        let riders: std::collections::HashMap<_, _> =
            engine.riders.iter().map(|r| (r.id, r)).collect();
        for chunk in engine.stand().chunks(500) {
            let mut query = QueryBuilder::<Postgres>::new(
                "INSERT INTO results (id, race_id, rider_id, rank, laps, time_ms, status, voor, kop, interval) ",
            );
            query.push_values(chunk, |mut row, place| {
                let rider = riders[&place.rider_id];
                row.push_bind(Uuid::new_v4())
                    .push_bind(engine.race_id)
                    .push_bind(place.rider_id)
                    .push_bind(rider.finish_rank)
                    .push_bind(place.laps)
                    .push_bind(engine.rider_elapsed_ms(rider))
                    .push_bind(&place.status)
                    .push_bind(&place.voor)
                    .push_bind(&place.kop)
                    .push_bind(&place.interval);
            });
            query.push(
                " ON CONFLICT (race_id, rider_id) DO UPDATE SET rank = EXCLUDED.rank,
                 laps = EXCLUDED.laps, time_ms = EXCLUDED.time_ms, status = EXCLUDED.status,
                 voor = EXCLUDED.voor, kop = EXCLUDED.kop, interval = EXCLUDED.interval",
            );
            query.build().execute(&mut *conn).await?;
        }
        Ok(())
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
        let idle = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM races WHERE id = $1 AND phase = 'idle'
             AND NOT EXISTS (SELECT 1 FROM results WHERE race_id = $1) FOR UPDATE",
        )
        .bind(race_id)
        .fetch_optional(&mut *tx)
        .await?;
        if idle.is_none() {
            return Err(StoreError::Message(
                "Een begonnen wedstrijd kan niet worden gewist".into(),
            ));
        }
        sqlx::query("DELETE FROM passings WHERE race_id = $1")
            .bind(race_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM race_events WHERE race_id = $1")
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

        // Resolve and validate all local results before opening the archive
        // transaction. Re-syncing an event must not erase earlier races.
        let by_id: std::collections::HashMap<_, _> = riders.iter().map(|r| (r.id, r)).collect();
        let mut archive_rows = Vec::new();
        for race in &races {
            let results = self.list_results(race.id).await?;
            if results.is_empty() {
                return Err(StoreError::Message(format!(
                    "Wedstrijd {} heeft nog geen uitslag in de lokale database",
                    race.name
                )));
            }
            for result in results {
                let rider = by_id
                    .get(&result.rider_id)
                    .ok_or_else(|| StoreError::Message("Uitslagrijder ontbreekt".into()))?;
                archive_rows.push((&race.name, *rider, result));
            }
        }
        self.with_archive(Duration::from_secs(20), async {
            let mut tx = self.central.begin().await?;
            for chunk in riders.chunks(500) {
                let mut query = QueryBuilder::<Postgres>::new("INSERT INTO riders (relnr, name, club) ");
                query.push_values(chunk, |mut row, rider| {
                    row.push_bind(&rider.relnr).push_bind(&rider.name).push_bind(&rider.club);
                });
                query.push(" ON CONFLICT (relnr) DO UPDATE SET name = EXCLUDED.name, club = EXCLUDED.club, updated_at = now()");
                query.build().execute(&mut *tx).await?;
            }
            let archive_id: Uuid = sqlx::query_scalar(
                "INSERT INTO events (id, source_event_id, name, venue, event_date) VALUES ($1,$2,$3,$4,$5)
                 ON CONFLICT (source_event_id) DO UPDATE SET name = EXCLUDED.name, venue = EXCLUDED.venue,
                 event_date = EXCLUDED.event_date, archived_at = now() RETURNING id",
            )
            .bind(Uuid::new_v4())
            .bind(event.id)
            .bind(&event.name)
            .bind(&event.venue)
            .bind(event.event_date)
            .fetch_one(&mut *tx)
            .await?;
            for chunk in archive_rows.chunks(500) {
                let mut query = QueryBuilder::<Postgres>::new(
                    "INSERT INTO results (id, event_id, race_name, relnr, bib, rider_name, rank,
                     laps, time_ms, status, voor, kop, interval) ",
                );
                query.push_values(chunk, |mut row, (race_name, rider, result)| {
                    row.push_bind(Uuid::new_v4())
                        .push_bind(archive_id)
                        .push_bind(*race_name)
                        .push_bind(&rider.relnr)
                        .push_bind(&rider.bib)
                        .push_bind(&rider.name)
                        .push_bind(result.rank)
                        .push_bind(result.laps)
                        .push_bind(result.time_ms)
                        .push_bind(&result.status)
                        .push_bind(&result.voor)
                        .push_bind(&result.kop)
                        .push_bind(&result.interval);
                });
                query.push(
                    " ON CONFLICT (event_id, race_name, relnr) DO UPDATE SET bib = EXCLUDED.bib,
                     rider_name = EXCLUDED.rider_name, rank = EXCLUDED.rank, laps = EXCLUDED.laps,
                     time_ms = EXCLUDED.time_ms, status = EXCLUDED.status, voor = EXCLUDED.voor,
                     kop = EXCLUDED.kop, interval = EXCLUDED.interval",
                );
                query.build().execute(&mut *tx).await?;
            }
            tx.commit().await?;
            Ok(())
        }).await?;

        sqlx::query("UPDATE events SET synced_at = now() WHERE id = $1")
            .bind(event_id)
            .execute(&self.local)
            .await?;

        Ok(SyncReport {
            riders: riders.len(),
            results: archive_rows.len(),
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
        self.with_archive(Duration::from_secs(5), async {
            let row =
                sqlx::query("SELECT relnr, name, club, updated_at FROM riders WHERE relnr = $1")
                    .bind(relnr)
                    .fetch_optional(&self.central)
                    .await?
                    .ok_or_else(|| {
                        StoreError::Message(
                            "Relatienummer staat niet in het landelijk archief".into(),
                        )
                    })?;
            Ok(CentralRider {
                relnr: row.get("relnr"),
                name: row.get("name"),
                club: row.get("club"),
                updated_at: row.get("updated_at"),
            })
        })
        .await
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

fn validate_race(name: &str, planned_laps: i32) -> Result<(), StoreError> {
    if name.trim().is_empty() {
        return Err(StoreError::Message("Wedstrijdnaam is verplicht".into()));
    }
    if planned_laps < 1 {
        return Err(StoreError::Message(
            "Aantal ronden moet minstens 1 zijn".into(),
        ));
    }
    Ok(())
}

fn validate_rider(relnr: &str, bib: &str, name: &str) -> Result<(), StoreError> {
    if relnr.trim().is_empty() || bib.trim().is_empty() || name.trim().is_empty() {
        return Err(StoreError::Message(
            "Relnr., beennummer en naam zijn verplicht".into(),
        ));
    }
    Ok(())
}

fn chip_list(value: Option<&str>) -> Vec<String> {
    value
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|chip| !chip.is_empty())
        .map(str::to_owned)
        .collect()
}

fn map_unique(err: sqlx::Error) -> StoreError {
    if let sqlx::Error::Database(db) = &err {
        if db.constraint() == Some("races_event_name") {
            return StoreError::Message("Deze wedstrijdnaam bestaat al bij dit evenement".into());
        }
        if db.is_unique_violation() {
            return StoreError::Message(
                "Relnr., transponder, of beennummer in deze categorie is al in gebruik bij dit evenement".into(),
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
        lap_length_m: row.get("lap_length_m"),
        start_at_finish: row.get("start_at_finish"),
        auto_finish: row.get("auto_finish"),
        auto_finish_laps_behind: row.get("auto_finish_laps_behind"),
        auto_finish_max_interval_secs: row.get("auto_finish_max_interval_secs"),
        duplicate_window_ms: row.get("duplicate_window_ms"),
        phase: row.get("phase"),
        started_at: row.get("started_at"),
        finished_at: row.get("finished_at"),
        pause_times: row.get("pause_times"),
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
        category: row.get("category"),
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
