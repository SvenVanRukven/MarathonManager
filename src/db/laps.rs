//! Recalculate only one rider, and commit the amended detections, timing,
//! log and any resulting finish together. Never delete the original reading.

use super::{passing_from_row, Store, StoreError, PASSING_COLUMNS};
use crate::engine::{PassingDecision, RaceEngine, RacePhase, BASELINE, EXCLUDED, TOO_SOON};
use crate::models::{racing_time, PassingRecord};
use crate::timing::IncomingPassing;
use chrono::Utc;
use uuid::Uuid;

pub(crate) enum Change<'a> {
    Late(&'a IncomingPassing, Option<&'a str>),
    Exclude { id: i64, excluded: bool },
}

impl Store {
    pub(crate) async fn adjust_laps(
        &self,
        previous: &RaceEngine,
        rider_id: Uuid,
        change: Change<'_>,
    ) -> Result<RaceEngine, StoreError> {
        let race_id = previous.race_id;
        let rider = previous
            .riders
            .iter()
            .find(|r| r.id == rider_id && r.status.racing())
            .ok_or_else(|| StoreError::Message("Rijder niet in koers.".into()))?;
        let mut tx = self.local.begin().await?;
        sqlx::query(
            "SELECT id FROM races WHERE id=$1 AND phase=$2 AND started_at IS NOT NULL FOR UPDATE",
        )
        .bind(race_id)
        .bind(previous.phase.as_str())
        .fetch_one(&mut *tx)
        .await?;
        let mut history: Vec<PassingRecord> = sqlx::query(&format!(
            "SELECT {PASSING_COLUMNS} FROM passings WHERE race_id=$1 AND rider_id=$2
             AND (counted OR ignore_reason IN ($3,$4)) ORDER BY passed_at, id"
        ))
        .bind(race_id)
        .bind(rider_id)
        .bind(BASELINE)
        .bind(EXCLUDED)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(passing_from_row)
        .collect();
        if history.iter().filter(|p| p.counted).count() != rider.laps as usize {
            return Err(StoreError::Message(
                "Onvolledige rondehistorie; correctie afgebroken.".into(),
            ));
        }
        let (kind, id) = match change {
            Change::Late(p, external_id) => {
                let too_soon = history.iter().any(|mark| {
                    if mark.ignore_reason.as_deref() == Some(EXCLUDED) {
                        return false;
                    }
                    let (a, b) = (p.time.min(mark.passed_at), p.time.max(mark.passed_at));
                    a == b
                        || racing_time(a, b, &previous.pause_times).num_milliseconds()
                            < previous.duplicate_window_ms
                });
                let decision = PassingDecision {
                    rider_id: Some(rider_id),
                    counted: false,
                    ignore_reason: too_soon.then(|| TOO_SOON.into()),
                    lap_after: Some(rider.laps),
                };
                let Some(row) =
                    Self::write_passing(&mut tx, race_id, p, &decision, external_id).await?
                else {
                    tx.rollback().await?;
                    return Ok(previous.clone());
                };
                if too_soon {
                    tx.commit().await?;
                    return Ok(previous.clone());
                }
                let id = row.id;
                history.push(row);
                ("Vertraagde doorkomst", id)
            }
            Change::Exclude { id, excluded } => {
                let row = history
                    .iter_mut()
                    .find(|p| p.id == id)
                    .ok_or_else(|| StoreError::Message("Geen corrigeerbare meting.".into()))?;
                row.ignore_reason = excluded.then(|| EXCLUDED.to_owned());
                (
                    if excluded {
                        "Meting uitgesloten"
                    } else {
                        "Meting hersteld"
                    },
                    id,
                )
            }
        };
        let mut next = previous.clone();
        next.recount_laps(rider_id, &mut history)
            .map_err(|e| StoreError::Message(e.to_string()))?;
        let ids: Vec<_> = history.iter().map(|p| p.id).collect();
        let laps: Vec<_> = history.iter().map(|p| p.lap_after).collect();
        let reasons: Vec<_> = history.iter().map(|p| p.ignore_reason.as_deref()).collect();
        sqlx::query("UPDATE passings p SET counted = (h.reason IS NULL), ignore_reason = h.reason, lap_after = h.lap
                     FROM unnest($1::bigint[], $2::integer[], $3::text[]) AS h(id,lap,reason)
                     WHERE p.id = h.id AND p.race_id = $4
                       AND (p.lap_after, p.ignore_reason, p.counted) IS DISTINCT FROM (h.lap, h.reason, h.reason IS NULL)")
            .bind(ids).bind(laps).bind(reasons).bind(race_id).execute(&mut *tx).await?;
        Self::write_engine(&mut tx, &next, Some(previous)).await?;
        if next.phase == RacePhase::Finished {
            Self::write_results(&mut tx, &next).await?;
        }
        let note = format!("Meting {id} · beennummer {}", rider.bib);
        Self::write_race_event(&mut tx, race_id, Utc::now(), kind, &note).await?;
        tx.commit().await?;
        Ok(next)
    }
}
