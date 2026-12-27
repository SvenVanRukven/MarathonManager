//! Rows for the Deelnemers tab.
//!
//! These lists use MarathonManager's own rider and passing records.
//! They are not a copy of another race program's database.

use std::collections::{BTreeMap, HashSet};

use chrono::{DateTime, Utc};
use chrono_tz::Europe::Amsterdam;

use crate::engine::{format_gap_ms, EngineRider, StandRow};
use crate::models::{PassingRecord, RiderRecord};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotReadyRow {
    pub relnr: String,
    pub bib: String,
    pub name: String,
    pub signed_on: bool,
    pub last_seen: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownChipRow {
    pub transponder: String,
    pub time: String,
    pub hits: i32,
    pub strength: i32,
    pub in_other_race: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParticipantRow {
    pub relnr: String,
    pub bib: String,
    pub category: String,
    pub name: String,
    pub laps: i32,
    pub time: String,
    pub group: String,
    pub status: String,
    pub signed_on: bool,
    pub competition: bool,
    pub last_seen: String,
    pub kop: String,
    pub interval: String,
    pub last_lap: String,
    pub fastest_lap: String,
}

/// Entered riders who have not signed on, or who have signed on and have not been seen.
pub fn not_ready_rows(riders: &[RiderRecord], race_riders: &[EngineRider]) -> Vec<NotReadyRow> {
    let mut rows = Vec::new();
    for rider in riders {
        let live = race_riders.iter().find(|row| row.id == rider.id);
        let seen = live.and_then(|row| row.last_passing_at);
        if rider.signed_on && seen.is_some() {
            continue;
        }
        rows.push(NotReadyRow {
            relnr: rider.relnr.clone(),
            bib: rider.bib.clone(),
            name: rider.name.clone(),
            signed_on: rider.signed_on,
            last_seen: format_seen(seen),
        });
    }
    rows
}

/// One row per unmatched transponder: total hits, last time and signal strength.
pub fn unknown_chip_rows(
    passings: &[PassingRecord],
    other_event_chips: &HashSet<String>,
) -> Vec<UnknownChipRow> {
    let mut latest: BTreeMap<String, &PassingRecord> = BTreeMap::new();
    let mut hits: BTreeMap<String, i32> = BTreeMap::new();
    for passing in passings.iter().filter(|passing| passing.rider_id.is_none()) {
        let chip = passing.transponder.trim().to_string();
        if chip.is_empty() {
            continue;
        }
        *hits.entry(chip.clone()).or_insert(0) += passing.hits.max(1);
        latest
            .entry(chip)
            .and_modify(|current| {
                if passing.passed_at >= current.passed_at {
                    *current = passing;
                }
            })
            .or_insert(passing);
    }
    latest
        .into_iter()
        .map(|(transponder, passing)| UnknownChipRow {
            in_other_race: other_event_chips.contains(&transponder),
            time: format_seen(Some(passing.passed_at)),
            hits: hits.get(&transponder).copied().unwrap_or(passing.hits),
            strength: passing.strength,
            transponder,
        })
        .collect()
}

pub fn participant_rows(
    riders: &[RiderRecord],
    race_riders: &[EngineRider],
    stand: &[StandRow],
) -> Vec<ParticipantRow> {
    riders
        .iter()
        .map(|rider| {
            let live = race_riders.iter().find(|row| row.id == rider.id);
            let place = stand.iter().find(|row| row.rider_id == rider.id);
            ParticipantRow {
                relnr: rider.relnr.clone(),
                bib: rider.bib.clone(),
                category: rider.category.clone(),
                name: rider.name.clone(),
                laps: live.map(|row| row.laps).unwrap_or(0),
                time: place.map(|row| row.time.clone()).unwrap_or_default(),
                group: place.map(|row| row.group.clone()).unwrap_or_default(),
                status: live
                    .map(|row| row.status.as_str().to_string())
                    .unwrap_or_default(),
                signed_on: rider.signed_on,
                competition: rider.competition,
                last_seen: format_seen(live.and_then(|row| row.last_passing_at)),
                kop: place.map(|row| row.kop.clone()).unwrap_or_default(),
                interval: place.map(|row| row.interval.clone()).unwrap_or_default(),
                last_lap: live
                    .map(|row| format_optional_ms(row.last_lap_ms))
                    .unwrap_or_default(),
                fastest_lap: live
                    .map(|row| format_optional_ms(row.fastest_lap_ms))
                    .unwrap_or_default(),
            }
        })
        .collect()
}

pub fn stand_export(rows: &[ParticipantRow]) -> String {
    let mut out = String::from(
        "Relnr.\tBeennr.\tCategorie\tNaam\tRonde\tTijd\tGroep\tStatus\tGetekend\tComp.\tLaatst gezien\tKop\tInt\tLaatste\tSnelste\n",
    );
    for row in rows {
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            row.relnr,
            row.bib,
            row.category,
            row.name,
            row.laps,
            row.time,
            row.group,
            row.status,
            ja_nee(row.signed_on),
            ja_nee(row.competition),
            row.last_seen,
            row.kop,
            row.interval,
            row.last_lap,
            row.fastest_lap,
        ));
    }
    out
}

pub fn ja_nee(value: bool) -> &'static str {
    if value {
        "ja"
    } else {
        "nee"
    }
}

fn format_seen(at: Option<DateTime<Utc>>) -> String {
    at.map(|time| {
        time.with_timezone(&Amsterdam)
            .format("%H:%M:%S")
            .to_string()
    })
    .unwrap_or_default()
}

fn format_optional_ms(ms: Option<i64>) -> String {
    ms.map(format_gap_ms).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::RiderStatus;
    use uuid::Uuid;

    fn rider(signed_on: bool, chip: &str) -> RiderRecord {
        RiderRecord {
            id: Uuid::new_v4(),
            event_id: Uuid::new_v4(),
            relnr: "10".into(),
            bib: "1".into(),
            name: "Anna".into(),
            club: String::new(),
            category: String::new(),
            transponder: Some(chip.into()),
            signed_on,
            competition: true,
        }
    }

    fn live(id: Uuid, seen: bool) -> EngineRider {
        EngineRider {
            id,
            relnr: "10".into(),
            bib: "1".into(),
            name: "Anna".into(),
            club: String::new(),
            category: String::new(),
            transponder: Some("1001".into()),
            signed_on: true,
            competition: true,
            laps: if seen { 1 } else { 0 },
            last_passing_at: seen.then(Utc::now),
            lap_reached_at: None,
            last_lap_ms: None,
            fastest_lap_ms: None,
            status: RiderStatus::Ingeschreven,
            finish_rank: None,
            finish_time: None,
        }
    }

    #[test]
    fn unsigned_and_unseen_riders_stay_on_the_not_ready_list() {
        let unsigned = rider(false, "1001");
        let unseen = rider(true, "1002");
        let seen = rider(true, "1003");
        let race = vec![live(unseen.id, false), live(seen.id, true)];
        let rows = not_ready_rows(&[unsigned.clone(), unseen.clone(), seen], &race);
        assert_eq!(rows.len(), 2);
        assert!(rows
            .iter()
            .any(|row| row.bib == unsigned.bib && !row.signed_on));
        assert!(rows
            .iter()
            .any(|row| row.relnr == unseen.relnr && row.last_seen.is_empty()));
    }

    #[test]
    fn unknown_chips_keep_the_latest_passing_and_mark_another_event() {
        let t0 = Utc::now();
        let passings = vec![
            passing("9999", t0, 2, 40),
            passing("9999", t0 + chrono::Duration::seconds(5), 3, 55),
            passing("1001", t0, 1, 70),
        ];
        let mut other = HashSet::new();
        other.insert("9999".into());
        let mut matched = passings.clone();
        matched[2].rider_id = Some(Uuid::new_v4());
        let rows = unknown_chip_rows(&matched, &other);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].transponder, "9999");
        assert_eq!(rows[0].hits, 5);
        assert_eq!(rows[0].strength, 55);
        assert!(rows[0].in_other_race);
    }

    fn passing(chip: &str, at: DateTime<Utc>, hits: i32, strength: i32) -> PassingRecord {
        PassingRecord {
            id: 1,
            race_id: Uuid::new_v4(),
            rider_id: None,
            transponder: chip.into(),
            passed_at: at,
            hits,
            strength,
            decoder: "finish".into(),
            source: "simulated".into(),
            counted: false,
            ignore_reason: Some("onbekend".into()),
            lap_after: None,
        }
    }
}
