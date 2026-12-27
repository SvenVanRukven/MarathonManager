//! Public v1 data contract. Never serialize a DeskView, EngineRider or raw passing
//! to the network: those also contain identifiers, timing hardware and archive data.

use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::desk::DeskView;
use crate::engine::RiderStatus;

#[derive(Clone, Serialize)]
pub struct Snapshot {
    schema_version: u8,
    event_id: Uuid,
    event_name: String,
    event_date: Option<NaiveDate>,
    pub race_id: Uuid,
    race_name: String,
    pub phase: String,
    lap_length_m: i32,
    planned_laps: i32,
    elapsed_ms: i64,
    captured_at: DateTime<Utc>,
    kop: i32,
    peloton: i32,
    remaining: i32,
    active: usize,
    standings: Vec<Standing>,
    passings: Vec<Passing>,
    sprints: Vec<Sprint>,
}

#[derive(Clone, Serialize)]
struct Standing {
    position: usize,
    bib: String,
    name: Option<String>,
    laps: i32,
    time_ms: Option<i64>,
    last_lap_ms: Option<i64>,
    fastest_lap_ms: Option<i64>,
    average_kmh: Option<f64>,
    group: String,
    status: RiderStatus,
    behind: String,
    interval: String,
    finish_rank: Option<i32>,
}

#[derive(Clone, Serialize)]
struct Passing {
    bib: String,
    lap: i32,
    at: DateTime<Utc>,
}

#[derive(Clone, Serialize)]
struct Sprint {
    lap: i32,
    bibs: Vec<String>,
}

pub fn average_kmh(laps: i32, lap_length_m: i32, time_ms: Option<i64>) -> Option<f64> {
    let ms = time_ms.filter(|ms| *ms > 0 && laps > 0)?;
    let speed = f64::from(laps) * f64::from(lap_length_m) * 3600.0 / ms as f64;
    Some((speed * 10.0).round() / 10.0)
}

impl Snapshot {
    pub fn from_view(view: &DeskView, names: bool, now: DateTime<Utc>) -> Option<Self> {
        let event = view.event.as_ref()?;
        let race = view.race.as_ref().filter(|r| r.event_id == event.id)?;
        let eligible: HashMap<_, _> = view
            .race_riders
            .iter()
            .filter(|r| r.competition && r.signed_on)
            .map(|r| (r.id, r))
            .collect();
        let standings: Vec<_> = view
            .stand
            .iter()
            .filter_map(|row| eligible.get(&row.rider_id).map(|rider| (row, *rider)))
            .enumerate()
            .map(|(index, (row, rider))| {
                let time_ms = rider.elapsed_ms(race);
                Standing {
                    position: index + 1,
                    bib: rider.bib.clone(),
                    name: names.then(|| rider.name.clone()),
                    laps: rider.laps,
                    time_ms,
                    last_lap_ms: rider.last_lap_ms,
                    fastest_lap_ms: rider.fastest_lap_ms,
                    average_kmh: average_kmh(rider.laps, race.lap_length_m, time_ms),
                    group: row.group.clone(),
                    status: rider.status,
                    behind: row.kop.clone(),
                    interval: row.interval.clone(),
                    finish_rank: rider.finish_rank,
                }
            })
            .collect();
        let passings = view
            .passings
            .iter()
            .filter(|p| p.counted && p.rider_id.is_some_and(|id| eligible.contains_key(&id)))
            .filter_map(|p| {
                Some(Passing {
                    bib: p.bib.clone(),
                    lap: p.lap?,
                    at: p.passed_at,
                })
            })
            .take(40)
            .collect();
        let sprints = view
            .sprints
            .iter()
            .map(|s| Sprint {
                lap: s.lap,
                bibs: s.bibs.clone(),
            })
            .collect();
        Some(Self {
            schema_version: 1,
            event_id: event.id,
            event_name: event.name.clone(),
            event_date: event.event_date,
            race_id: race.id,
            race_name: race.name.clone(),
            phase: race.phase.clone(),
            lap_length_m: race.lap_length_m,
            planned_laps: race.planned_laps,
            elapsed_ms: view.elapsed_ms(now),
            captured_at: now,
            kop: view.leader_lap(),
            peloton: view.counters.peloton,
            remaining: view.remaining_laps(),
            active: eligible.values().filter(|r| r.status.racing()).count(),
            standings,
            passings,
            sprints,
        })
    }

    pub(super) fn heartbeat(&mut self, now: DateTime<Utc>) {
        if self.phase == "started" {
            self.elapsed_ms += (now - self.captured_at).num_milliseconds().max(0);
        }
        self.captured_at = now;
    }
}
