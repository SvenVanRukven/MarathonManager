//! Lap counting, Kop/Peloton, gaps, and a simple finish.
//!
//! These rules are first-version desk rules. They are not official KNSB uitslag
//! rules. See `docs/race-rules.md`.

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::models::{racing_time, PassingRecord, RaceRecord, RiderRecord};
use crate::timing::IncomingPassing;

pub(crate) const BASELINE: &str = "startmeting";
pub(crate) const EXCLUDED: &str = "handmatig uitgesloten";
pub(crate) const LATE: &str = "vertraagde doorkomst";
pub(crate) const TOO_SOON: &str = "dubbele doorkomst binnen het venster";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RacePhase {
    Idle,
    Begun,
    Started,
    Paused,
    Finished,
}

impl RacePhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Begun => "begun",
            Self::Started => "started",
            Self::Paused => "paused",
            Self::Finished => "finished",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "begun" => Self::Begun,
            "started" => Self::Started,
            "paused" => Self::Paused,
            "finished" => Self::Finished,
            _ => Self::Idle,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RiderStatus {
    Ingeschreven,
    Onderweg,
    Finish,
    Achterstand,
    Uitgevallen,
}

impl RiderStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ingeschreven => "ingeschreven",
            Self::Onderweg => "onderweg",
            Self::Finish => "finish",
            Self::Achterstand => "achterstand",
            Self::Uitgevallen => "uitgevallen",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "onderweg" => Self::Onderweg,
            "finish" => Self::Finish,
            "achterstand" => Self::Achterstand,
            "uitgevallen" => Self::Uitgevallen,
            _ => Self::Ingeschreven,
        }
    }

    pub fn racing(self) -> bool {
        matches!(self, Self::Ingeschreven | Self::Onderweg)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EngineRider {
    pub id: Uuid,
    pub relnr: String,
    pub bib: String,
    pub name: String,
    pub club: String,
    pub category: String,
    pub transponder: Option<String>,
    pub signed_on: bool,
    pub competition: bool,
    pub laps: i32,
    pub last_passing_at: Option<DateTime<Utc>>,
    pub lap_reached_at: Option<DateTime<Utc>>,
    pub last_lap_ms: Option<i64>,
    pub fastest_lap_ms: Option<i64>,
    pub status: RiderStatus,
    pub finish_rank: Option<i32>,
    pub finish_time: Option<DateTime<Utc>>,
}

impl EngineRider {
    pub fn chips(&self) -> impl Iterator<Item = &str> {
        self.transponder
            .iter()
            .flat_map(|s| s.split(','))
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// Total riding time at this rider's finish or most recent completed lap.
    pub fn elapsed_ms(&self, race: &RaceRecord) -> Option<i64> {
        self.time_at_mark(race.started_at, &race.pause_times)
    }

    fn complete_lap(
        &mut self,
        started: Option<DateTime<Utc>>,
        pauses: &[DateTime<Utc>],
        at: DateTime<Utc>,
    ) {
        self.last_lap_ms = self
            .last_passing_at
            .or(started)
            .map(|prev| racing_time(prev, at, pauses).num_milliseconds());
        if let Some(ms) = self.last_lap_ms {
            self.fastest_lap_ms = Some(self.fastest_lap_ms.map_or(ms, |best| best.min(ms)));
        }
        self.laps += 1;
        self.last_passing_at = Some(at);
        self.lap_reached_at = Some(at);
        self.status = RiderStatus::Onderweg;
    }

    fn time_at_mark(
        &self,
        started_at: Option<DateTime<Utc>>,
        pauses: &[DateTime<Utc>],
    ) -> Option<i64> {
        let start = started_at?;
        let at = self.finish_time.or(self.lap_reached_at)?;
        (at >= start).then(|| racing_time(start, at, pauses).num_milliseconds())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PassingDecision {
    pub rider_id: Option<Uuid>,
    pub counted: bool,
    pub ignore_reason: Option<String>,
    pub lap_after: Option<i32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Counters {
    pub kop: i32,
    pub peloton: i32,
    pub totaal: i32,
    pub ronden_te_gaan: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct StandRow {
    pub nr: usize,
    pub rider_id: Uuid,
    pub relnr: String,
    pub bib: String,
    pub category: String,
    pub name: String,
    pub laps: i32,
    pub time: String,
    pub group: String,
    pub status: String,
    pub voor: String,
    pub kop: String,
    pub interval: String,
    pub last_lap: String,
    pub fastest_lap: String,
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("{0}")]
    Invalid(String),
}

#[derive(Debug, Clone)]
pub struct RaceEngine {
    pub race_id: Uuid,
    pub planned_laps: i32,
    pub start_at_finish: bool,
    pub auto_finish: bool,
    pub laps_behind: i32,
    pub max_interval_secs: i32,
    pub duplicate_window_ms: i64,
    pub phase: RacePhase,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub pause_times: Vec<DateTime<Utc>>,
    pub next_finish_rank: i32,
    pub riders: Vec<EngineRider>,
    pub last_counted_at: Option<DateTime<Utc>>,
}

impl RaceEngine {
    pub fn from_records(
        race: &RaceRecord,
        riders: &[RiderRecord],
        race_riders: &[StoredRaceRider],
    ) -> Self {
        let stored_by_id: std::collections::HashMap<_, _> =
            race_riders.iter().map(|row| (row.rider_id, row)).collect();
        let mut engine_riders = Vec::new();
        for rider in riders {
            let stored = stored_by_id.get(&rider.id).copied();
            // Begin snapshots the roster. Later entries for another race in
            // this event must not appear in a previous race's standings.
            if race.phase != "idle" && stored.is_none() {
                continue;
            }
            engine_riders.push(EngineRider {
                id: rider.id,
                relnr: rider.relnr.clone(),
                bib: rider.bib.clone(),
                name: rider.name.clone(),
                club: rider.club.clone(),
                category: rider.category.clone(),
                transponder: rider.transponder.clone(),
                signed_on: rider.signed_on,
                competition: rider.competition,
                laps: stored.map(|s| s.laps).unwrap_or(0),
                last_passing_at: stored.and_then(|s| s.last_passing_at),
                lap_reached_at: stored.and_then(|s| s.lap_reached_at),
                last_lap_ms: stored.and_then(|s| s.last_lap_ms),
                fastest_lap_ms: stored.and_then(|s| s.fastest_lap_ms),
                status: stored
                    .map(|s| RiderStatus::parse(&s.status))
                    .unwrap_or(RiderStatus::Ingeschreven),
                finish_rank: stored.and_then(|s| s.finish_rank),
                finish_time: stored.and_then(|s| s.finish_time),
            });
        }
        Self {
            race_id: race.id,
            planned_laps: race.planned_laps,
            start_at_finish: race.start_at_finish,
            auto_finish: race.auto_finish,
            laps_behind: race.auto_finish_laps_behind,
            max_interval_secs: race.auto_finish_max_interval_secs,
            duplicate_window_ms: i64::from(race.duplicate_window_ms),
            phase: RacePhase::parse(&race.phase),
            started_at: race.started_at,
            finished_at: race.finished_at,
            pause_times: race.pause_times.clone(),
            next_finish_rank: race.next_finish_rank,
            riders: engine_riders,
            last_counted_at: race_riders.iter().filter_map(|s| s.last_passing_at).max(),
        }
    }

    pub fn begin(&mut self, _now: DateTime<Utc>) -> Result<(), EngineError> {
        if self.phase != RacePhase::Idle {
            return Err(EngineError::Invalid(
                "Deze wedstrijd is al begonnen. Maak voor een nieuwe start een nieuwe wedstrijd."
                    .into(),
            ));
        }
        if !self.riders.iter().any(|r| r.signed_on && r.competition) {
            return Err(EngineError::Invalid(
                "Geen getekende deelnemers in de wedstrijd".into(),
            ));
        }
        self.phase = RacePhase::Begun;
        self.started_at = None;
        self.finished_at = None;
        self.pause_times.clear();
        self.next_finish_rank = 1;
        self.last_counted_at = None;
        for rider in &mut self.riders {
            rider.laps = 0;
            rider.last_passing_at = None;
            rider.lap_reached_at = None;
            rider.last_lap_ms = None;
            rider.fastest_lap_ms = None;
            rider.finish_rank = None;
            rider.finish_time = None;
            rider.status = if rider.signed_on && rider.competition {
                RiderStatus::Ingeschreven
            } else {
                RiderStatus::Uitgevallen
            };
        }
        Ok(())
    }

    pub fn start(&mut self, now: DateTime<Utc>) -> Result<(), EngineError> {
        match self.phase {
            RacePhase::Begun => self.started_at = Some(now),
            RacePhase::Paused => {
                if self.pause_times.len() % 2 == 1 {
                    self.pause_times.push(self.control_time(now));
                }
            }
            RacePhase::Started => {
                return Err(EngineError::Invalid("De wedstrijd loopt al".into()));
            }
            _ => {
                return Err(EngineError::Invalid(
                    "Start kan na Begin, of na Stil leggen".into(),
                ));
            }
        }
        self.phase = RacePhase::Started;
        for rider in &mut self.riders {
            if rider.status == RiderStatus::Ingeschreven {
                rider.status = RiderStatus::Onderweg;
            }
        }
        Ok(())
    }

    pub fn pause(&mut self) -> Result<(), EngineError> {
        self.pause_at(Utc::now())
    }

    pub fn pause_at(&mut self, now: DateTime<Utc>) -> Result<(), EngineError> {
        if self.phase != RacePhase::Started {
            return Err(EngineError::Invalid(
                "Stil leggen kan alleen terwijl de wedstrijd loopt".into(),
            ));
        }
        self.pause_times.push(self.control_time(now));
        self.phase = RacePhase::Paused;
        Ok(())
    }

    /// A replay can put the latest counted crossing ahead of the PC clock.
    /// Operator actions must not move the race behind that crossing.
    fn control_time(&self, now: DateTime<Utc>) -> DateTime<Utc> {
        now.max(self.started_at.unwrap_or(now))
            .max(self.last_counted_at.unwrap_or(now))
            .max(self.pause_times.last().copied().unwrap_or(now))
    }

    pub fn apply_passing(&mut self, passing: &IncomingPassing) -> PassingDecision {
        let rider_id = self
            .riders
            .iter()
            .find(|r| r.chips().any(|chip| chip == passing.transponder))
            .map(|r| r.id);

        let Some(rider_id) = rider_id else {
            return PassingDecision {
                rider_id: None,
                counted: false,
                ignore_reason: Some("onbekende transponder".into()),
                lap_after: None,
            };
        };

        if self.phase != RacePhase::Started
            || self.pause_times.chunks(2).any(|pause| {
                passing.time >= pause[0] && pause.get(1).is_none_or(|resume| passing.time < *resume)
            })
        {
            return PassingDecision {
                rider_id: Some(rider_id),
                counted: false,
                ignore_reason: Some("wedstrijd loopt niet".into()),
                lap_after: self.rider(rider_id).map(|r| r.laps),
            };
        }

        if let Some(started) = self.started_at {
            if passing.time < started {
                return PassingDecision {
                    rider_id: Some(rider_id),
                    counted: false,
                    ignore_reason: Some("voor de start".into()),
                    lap_after: self.rider(rider_id).map(|r| r.laps),
                };
            }
        }

        let rider = self.rider(rider_id).expect("rider exists");
        if !rider.status.racing() {
            return PassingDecision {
                rider_id: Some(rider_id),
                counted: false,
                ignore_reason: Some("rijder is niet meer onderweg".into()),
                lap_after: Some(rider.laps),
            };
        }

        if let Some(last) = rider.last_passing_at {
            let delta = racing_time(last, passing.time, &self.pause_times);
            if passing.time <= last || delta < Duration::milliseconds(self.duplicate_window_ms) {
                return PassingDecision {
                    rider_id: Some(rider_id),
                    counted: false,
                    ignore_reason: Some(if passing.time < last { LATE } else { TOO_SOON }.into()),
                    lap_after: Some(rider.laps),
                };
            }
        } else if !self.start_at_finish {
            // A start away from the finish line needs a first crossing as
            // baseline, not a lap. Persist it for deduplication and restarts.
            self.riders
                .iter_mut()
                .find(|r| r.id == rider_id)
                .unwrap()
                .last_passing_at = Some(passing.time);
            return PassingDecision {
                rider_id: Some(rider_id),
                counted: false,
                ignore_reason: Some(BASELINE.into()),
                lap_after: Some(0),
            };
        }

        self.count_lap(rider_id, passing.time);
        self.after_progress(passing.time);
        let lap_after = self.rider(rider_id).map(|r| r.laps);
        PassingDecision {
            rider_id: Some(rider_id),
            counted: true,
            ignore_reason: None,
            lap_after,
        }
    }

    pub fn missed(&mut self, rider_id: Uuid, now: DateTime<Utc>) -> Result<(), EngineError> {
        if self.phase != RacePhase::Started && self.phase != RacePhase::Paused {
            return Err(EngineError::Invalid(
                "Gemist kan tijdens of vlak na een lopende wedstrijd".into(),
            ));
        }
        let rider = self
            .rider(rider_id)
            .ok_or_else(|| EngineError::Invalid("Onbekende rijder".into()))?;
        if !rider.status.racing() {
            return Err(EngineError::Invalid(
                "Deze rijder is niet meer onderweg".into(),
            ));
        }
        let now = self.control_time(now);
        self.count_lap(rider_id, now);
        self.after_progress(now);
        Ok(())
    }

    /// Exceptional path for late or corrected crossings. Normal detections
    /// need only the latest mark; here we rederive the affected rider's laps
    /// in timestamp order, including the new neighbours of a removed mark.
    pub(crate) fn recount_laps(
        &mut self,
        rider_id: Uuid,
        history: &mut [PassingRecord],
    ) -> Result<(), EngineError> {
        let rider = self
            .riders
            .iter_mut()
            .find(|r| r.id == rider_id && r.status.racing())
            .ok_or_else(|| {
                EngineError::Invalid("Alleen rijders in koers kunnen worden gecorrigeerd.".into())
            })?;
        rider.last_passing_at = None;
        rider.lap_reached_at = None;
        rider.laps = 0;
        rider.fastest_lap_ms = None;
        rider.last_lap_ms = None;
        history.sort_by_key(|r| (r.passed_at, r.id));
        for record in history.iter_mut() {
            record.counted = false;
            record.lap_after = None;
            if record.ignore_reason.as_deref() == Some(EXCLUDED) {
                continue;
            }
            let at = record.passed_at;
            if !self.start_at_finish && rider.last_passing_at.is_none() && record.source != "manual"
            {
                record.ignore_reason = Some(BASELINE.into());
                rider.last_passing_at = Some(at);
            } else {
                rider.complete_lap(self.started_at, &self.pause_times, at);
                record.counted = true;
                record.ignore_reason = None;
            }
            record.lap_after = Some(rider.laps);
        }
        self.last_counted_at = self.riders.iter().filter_map(|r| r.lap_reached_at).max();
        if let Some(last) = self.last_counted_at {
            self.after_progress(last);
        }
        Ok(())
    }

    pub fn finish_rider(&mut self, rider_id: Uuid, now: DateTime<Utc>) -> Result<(), EngineError> {
        if !matches!(
            self.phase,
            RacePhase::Started | RacePhase::Paused | RacePhase::Begun
        ) {
            return Err(EngineError::Invalid(
                "Finish rijder kan tijdens de wedstrijd".into(),
            ));
        }
        let rider = self
            .rider(rider_id)
            .ok_or_else(|| EngineError::Invalid("Onbekende rijder".into()))?;
        if !rider.status.racing() {
            return Err(EngineError::Invalid("Rijder is al gefinisht".into()));
        }
        let now = self.control_time(now);
        self.mark_finish(rider_id, now, RiderStatus::Finish);
        self.close_if_nobody_racing(now);
        Ok(())
    }

    pub fn finish_remaining(&mut self, now: DateTime<Utc>) -> Result<(), EngineError> {
        if !matches!(
            self.phase,
            RacePhase::Started | RacePhase::Paused | RacePhase::Begun
        ) {
            return Err(EngineError::Invalid(
                "Finish kan tijdens de wedstrijd".into(),
            ));
        }
        let now = self.control_time(now);
        let mut order: Vec<Uuid> = self
            .riders
            .iter()
            .filter(|r| r.status.racing())
            .map(|r| r.id)
            .collect();
        order.sort_by(|a, b| self.compare_progress(*a, *b));
        for rider_id in order {
            self.mark_finish(rider_id, now, RiderStatus::Finish);
        }
        self.phase = RacePhase::Finished;
        self.finished_at = Some(now);
        Ok(())
    }

    pub fn end_race(&mut self, now: DateTime<Utc>) -> Result<(), EngineError> {
        if self.phase != RacePhase::Finished {
            return Err(EngineError::Invalid(
                "Einde kan nadat de wedstrijd is gefinisht".into(),
            ));
        }
        if self.finished_at.is_none() {
            self.finished_at = Some(now);
        }
        Ok(())
    }

    pub(crate) fn auto_finish_due(&self, now: DateTime<Utc>) -> bool {
        if !self.auto_finish || self.phase != RacePhase::Started {
            return false;
        }
        let Some(last) = self.last_counted_at else {
            return false;
        };
        racing_time(last, now, &self.pause_times)
            >= Duration::seconds(i64::from(self.max_interval_secs))
            && self
                .riders
                .iter()
                .any(|r| r.status == RiderStatus::Finish && r.laps >= self.planned_laps)
    }

    pub fn tick(&mut self, now: DateTime<Utc>) {
        if !self.auto_finish_due(now) {
            return;
        }
        let ids: Vec<Uuid> = self
            .riders
            .iter()
            .filter(|r| r.status.racing())
            .map(|r| r.id)
            .collect();
        for id in ids {
            self.mark_finish(id, now, RiderStatus::Uitgevallen);
        }
        self.close_if_nobody_racing(now);
    }

    pub fn counters(&self) -> Counters {
        let racing: Vec<&EngineRider> = self.riders.iter().filter(|r| r.status.racing()).collect();
        let kop = racing.iter().map(|r| r.laps).max().unwrap_or(0);
        let peloton = peloton_lap(&racing, kop);
        let totaal = racing.len() as i32;
        let ronden_te_gaan = (self.planned_laps - kop).max(0);
        Counters {
            kop,
            peloton,
            totaal,
            ronden_te_gaan,
        }
    }

    pub fn stand(&self) -> Vec<StandRow> {
        let mut order: Vec<_> = self.riders.iter().collect();
        order.sort_by(|a, b| Self::compare_stand(a, b));
        let leader = order.first().copied();
        let counters = self.counters();
        let mut rows = Vec::with_capacity(order.len());
        let mut prev = None;
        for (index, rider) in order.into_iter().enumerate() {
            let gap = gap_with_pauses(leader, rider, &self.pause_times);
            rows.push(StandRow {
                nr: index + 1,
                rider_id: rider.id,
                relnr: rider.relnr.clone(),
                bib: rider.bib.clone(),
                category: rider.category.clone(),
                name: rider.name.clone(),
                laps: rider.laps,
                time: format_ms(self.rider_elapsed_ms(rider)),
                group: group_label(rider, counters.kop, counters.peloton),
                status: rider.status.as_str().to_string(),
                voor: gap.clone(),
                kop: gap,
                interval: gap_with_pauses(prev, rider, &self.pause_times),
                last_lap: format_ms(rider.last_lap_ms),
                fastest_lap: format_ms(rider.fastest_lap_ms),
            });
            prev = Some(rider);
        }
        rows
    }

    pub(crate) fn rider_elapsed_ms(&self, rider: &EngineRider) -> Option<i64> {
        rider.time_at_mark(self.started_at, &self.pause_times)
    }

    fn count_lap(&mut self, rider_id: Uuid, at: DateTime<Utc>) {
        if let Some(rider) = self.riders.iter_mut().find(|r| r.id == rider_id) {
            rider.complete_lap(self.started_at, &self.pause_times, at);
        }
        self.last_counted_at = Some(self.last_counted_at.map_or(at, |last| last.max(at)));
    }

    fn after_progress(&mut self, now: DateTime<Utc>) {
        if self.auto_finish {
            let finishers: Vec<Uuid> = self
                .riders
                .iter()
                .filter(|r| r.status.racing() && r.laps >= self.planned_laps)
                .map(|r| r.id)
                .collect();
            for id in finishers {
                self.mark_finish(id, now, RiderStatus::Finish);
            }
            if self
                .riders
                .iter()
                .any(|r| r.status == RiderStatus::Finish && r.laps >= self.planned_laps)
            {
                let leader_laps = self
                    .riders
                    .iter()
                    .filter(|r| r.laps >= self.planned_laps)
                    .map(|r| r.laps)
                    .max()
                    .unwrap_or(self.planned_laps);
                let dropped: Vec<Uuid> = self
                    .riders
                    .iter()
                    .filter(|r| {
                        r.status.racing() && leader_laps - r.laps >= self.laps_behind.max(1)
                    })
                    .map(|r| r.id)
                    .collect();
                // Documented rule: after a rider completes the planned laps,
                // anyone still racing and at least `ronden achterstand` laps
                // behind that finisher is closed as achterstand.
                for id in dropped {
                    self.mark_finish(id, now, RiderStatus::Achterstand);
                }
            }
        }
        self.close_if_nobody_racing(now);
    }

    fn mark_finish(&mut self, rider_id: Uuid, now: DateTime<Utc>, status: RiderStatus) {
        if let Some(rider) = self.riders.iter_mut().find(|r| r.id == rider_id) {
            if !rider.status.racing() {
                return;
            }
            rider.status = status;
            rider.finish_rank = Some(self.next_finish_rank);
            rider.finish_time = Some(rider.lap_reached_at.unwrap_or(now));
            self.next_finish_rank += 1;
        }
    }

    fn close_if_nobody_racing(&mut self, now: DateTime<Utc>) {
        if self
            .riders
            .iter()
            .any(|r| r.status.racing() && r.signed_on && r.competition)
        {
            return;
        }
        if matches!(
            self.phase,
            RacePhase::Started | RacePhase::Paused | RacePhase::Begun
        ) {
            self.phase = RacePhase::Finished;
            self.finished_at = Some(self.control_time(now));
        }
    }

    fn rider(&self, id: Uuid) -> Option<&EngineRider> {
        self.riders.iter().find(|r| r.id == id)
    }

    fn compare_progress(&self, a: Uuid, b: Uuid) -> std::cmp::Ordering {
        let ra = self.rider(a).unwrap();
        let rb = self.rider(b).unwrap();
        rb.laps
            .cmp(&ra.laps)
            .then_with(|| time_key(ra.lap_reached_at).cmp(&time_key(rb.lap_reached_at)))
            .then_with(|| ra.bib.cmp(&rb.bib))
            .then_with(|| ra.category.cmp(&rb.category))
            .then_with(|| ra.relnr.cmp(&rb.relnr))
    }

    fn compare_stand(ra: &EngineRider, rb: &EngineRider) -> std::cmp::Ordering {
        stand_bucket(ra)
            .cmp(&stand_bucket(rb))
            .then_with(|| match (ra.finish_rank, rb.finish_rank) {
                (Some(x), Some(y)) if !ra.status.racing() && !rb.status.racing() => x.cmp(&y),
                _ => rb.laps.cmp(&ra.laps),
            })
            .then_with(|| time_key(ra.lap_reached_at).cmp(&time_key(rb.lap_reached_at)))
            .then_with(|| ra.bib.cmp(&rb.bib))
            .then_with(|| ra.category.cmp(&rb.category))
            .then_with(|| ra.relnr.cmp(&rb.relnr))
    }

    /// Finish every rider still racing who has reached `lap`. Riders below that
    /// lap stay in the race. The race closes when nobody eligible remains.
    pub fn finish_ronde(&mut self, lap: i32, now: DateTime<Utc>) -> Result<(), EngineError> {
        if !matches!(
            self.phase,
            RacePhase::Started | RacePhase::Paused | RacePhase::Begun
        ) {
            return Err(EngineError::Invalid(
                "Finish ronde kan tijdens de wedstrijd".into(),
            ));
        }
        if lap < 1 {
            return Err(EngineError::Invalid(
                "Vul een finishronde van minstens 1 in.".into(),
            ));
        }
        let now = self.control_time(now);
        let mut order: Vec<Uuid> = self
            .riders
            .iter()
            .filter(|rider| rider.status.racing() && rider.laps >= lap)
            .map(|rider| rider.id)
            .collect();
        if order.is_empty() {
            return Err(EngineError::Invalid(
                "Geen rijder heeft deze ronde al bereikt.".into(),
            ));
        }
        order.sort_by(|a, b| self.compare_progress(*a, *b));
        for rider_id in order {
            self.mark_finish(rider_id, now, RiderStatus::Finish);
        }
        self.close_if_nobody_racing(now);
        Ok(())
    }
}

fn stand_bucket(rider: &EngineRider) -> i32 {
    match rider.status {
        RiderStatus::Finish => 0,
        RiderStatus::Onderweg | RiderStatus::Ingeschreven => 1,
        RiderStatus::Achterstand => 2,
        RiderStatus::Uitgevallen => 3,
    }
}

fn time_key(value: Option<DateTime<Utc>>) -> i64 {
    value.map(|t| t.timestamp_millis()).unwrap_or(i64::MAX)
}

fn peloton_lap(racing: &[&EngineRider], kop: i32) -> i32 {
    if racing.is_empty() {
        return 0;
    }
    let mut counts = std::collections::BTreeMap::<i32, usize>::new();
    for rider in racing {
        *counts.entry(rider.laps).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
        .map(|(lap, _)| lap)
        .unwrap_or(kop)
}

fn group_label(rider: &EngineRider, kop: i32, peloton: i32) -> String {
    if !rider.status.racing() {
        return rider.status.as_str().to_string();
    }
    if rider.laps == kop && kop > peloton {
        "Kop".to_string()
    } else if rider.laps == peloton {
        "Peloton".to_string()
    } else {
        "Veld".to_string()
    }
}

/// Gap of `rider` behind `ahead`.
/// Same lap: time between the moments they reached that lap.
/// Otherwise: whole laps behind, written as `+N ronde` / `+N ronden`.
pub fn gap_label(ahead: Option<&EngineRider>, rider: &EngineRider) -> String {
    gap_with_pauses(ahead, rider, &[])
}

fn gap_with_pauses(
    ahead: Option<&EngineRider>,
    rider: &EngineRider,
    pauses: &[DateTime<Utc>],
) -> String {
    let Some(ahead) = ahead else {
        return String::new();
    };
    if ahead.id == rider.id {
        return String::new();
    }
    if ahead.laps == rider.laps {
        match (ahead.lap_reached_at, rider.lap_reached_at) {
            (Some(a), Some(b)) if b >= a => {
                format_gap_ms(racing_time(a, b, pauses).num_milliseconds())
            }
            _ => String::new(),
        }
    } else if ahead.laps > rider.laps {
        let n = ahead.laps - rider.laps;
        if n == 1 {
            "+1 ronde".to_string()
        } else {
            format!("+{n} ronden")
        }
    } else {
        String::new()
    }
}

pub fn format_race_time(started: Option<DateTime<Utc>>, at: Option<DateTime<Utc>>) -> String {
    match (started, at) {
        (Some(start), Some(at)) if at >= start => format_gap_ms((at - start).num_milliseconds()),
        _ => String::new(),
    }
}

pub fn format_gap_ms(ms: i64) -> String {
    let ms = ms.max(0);
    let minutes = ms / 60_000;
    let seconds = (ms % 60_000) / 1000;
    let millis = ms % 1000;
    if minutes > 0 {
        format!("{minutes}:{seconds:02}.{millis:03}")
    } else {
        format!("{seconds}.{millis:03}")
    }
}

pub fn format_ms(value: Option<i64>) -> String {
    value.map(format_gap_ms).unwrap_or_default()
}

#[derive(Debug, Clone)]
pub struct StoredRaceRider {
    pub rider_id: Uuid,
    pub laps: i32,
    pub last_passing_at: Option<DateTime<Utc>>,
    pub lap_reached_at: Option<DateTime<Utc>>,
    pub last_lap_ms: Option<i64>,
    pub fastest_lap_ms: Option<i64>,
    pub status: String,
    pub finish_rank: Option<i32>,
    pub finish_time: Option<DateTime<Utc>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timing::PassingSourceKind;
    use chrono::TimeZone;

    fn rider(bib: &str, chip: &str) -> EngineRider {
        EngineRider {
            id: Uuid::new_v4(),
            relnr: format!("R{bib}"),
            bib: bib.to_string(),
            name: format!("Rijder {bib}"),
            club: String::new(),
            category: String::new(),
            transponder: Some(chip.to_string()),
            signed_on: true,
            competition: true,
            laps: 0,
            last_passing_at: None,
            lap_reached_at: None,
            last_lap_ms: None,
            fastest_lap_ms: None,
            status: RiderStatus::Ingeschreven,
            finish_rank: None,
            finish_time: None,
        }
    }

    fn engine(laps: i32) -> RaceEngine {
        RaceEngine {
            race_id: Uuid::new_v4(),
            planned_laps: laps,
            start_at_finish: true,
            auto_finish: true,
            laps_behind: 1,
            max_interval_secs: 10,
            duplicate_window_ms: 8000,
            phase: RacePhase::Idle,
            started_at: None,
            finished_at: None,
            pause_times: Vec::new(),
            next_finish_rank: 1,
            riders: vec![rider("1", "1001"), rider("2", "1002"), rider("3", "1003")],
            last_counted_at: None,
        }
    }

    fn passing(chip: &str, at: DateTime<Utc>) -> IncomingPassing {
        IncomingPassing {
            transponder: chip.to_string(),
            time: at,
            hits: 1,
            strength: 1,
            decoder: "finish".into(),
            source: PassingSourceKind::Simulated,
        }
    }

    #[test]
    fn start_then_passing_counts_a_lap() {
        let mut race = engine(3);
        let t0 = Utc.with_ymd_and_hms(2026, 12, 23, 18, 0, 0).unwrap();
        race.begin(t0).unwrap();
        race.start(t0).unwrap();
        let decision = race.apply_passing(&passing("1001", t0 + Duration::seconds(30)));
        assert!(decision.counted);
        assert_eq!(decision.lap_after, Some(1));
        assert_eq!(race.counters().kop, 1);
        assert_eq!(race.counters().ronden_te_gaan, 2);
    }

    #[test]
    fn duplicate_passing_inside_window_is_ignored() {
        let mut race = engine(3);
        let t0 = Utc.with_ymd_and_hms(2026, 12, 23, 18, 0, 0).unwrap();
        race.begin(t0).unwrap();
        race.start(t0).unwrap();
        race.apply_passing(&passing("1001", t0 + Duration::seconds(30)));
        let again = race.apply_passing(&passing("1001", t0 + Duration::seconds(33)));
        assert!(!again.counted);
        assert_eq!(race.riders[0].laps, 1);
    }

    #[test]
    fn unknown_transponder_is_not_counted() {
        let mut race = engine(3);
        let t0 = Utc.with_ymd_and_hms(2026, 12, 23, 18, 0, 0).unwrap();
        race.begin(t0).unwrap();
        race.start(t0).unwrap();
        let decision = race.apply_passing(&passing("9999", t0 + Duration::seconds(30)));
        assert!(!decision.counted);
        assert!(decision.rider_id.is_none());
    }

    #[test]
    fn pauses_are_subtracted_from_crossing_intervals_not_earlier_laps() {
        let mut race = engine(4);
        let start = Utc.with_ymd_and_hms(2026, 12, 23, 18, 0, 0).unwrap();
        let at = |seconds| start + Duration::seconds(seconds);
        race.begin(start).unwrap();
        race.start(start).unwrap();
        race.apply_passing(&passing("1001", at(30)));
        race.pause_at(at(35)).unwrap();
        assert!(!race.apply_passing(&passing("1002", at(36))).counted);
        race.start(at(135)).unwrap();
        // Late decoder delivery with a timestamp inside the pause.
        assert!(!race.apply_passing(&passing("1002", at(90))).counted);
        assert!(race.apply_passing(&passing("1002", at(137))).counted);
        let rows = race.stand();
        assert_eq!(rows[0].time, "30.000");
        assert_eq!(rows[1].time, "37.000");
        assert_eq!(rows[1].interval, "7.000");

        race.pause_at(at(140)).unwrap();
        race.start(at(150)).unwrap();
        race.apply_passing(&passing("1001", at(165)));
        assert_eq!(race.riders[0].last_lap_ms, Some(25_000));
        assert_eq!(race.riders[0].fastest_lap_ms, Some(25_000));
        assert_eq!(race.riders[0].last_passing_at, Some(at(165)));
        race.pause_at(at(166)).unwrap();
        race.finish_remaining(at(200)).unwrap();
        assert_eq!(race.rider_elapsed_ms(&race.riders[0]), Some(55_000));
        assert_eq!(race.rider_elapsed_ms(&race.riders[1]), Some(37_000));
        assert_eq!(race.rider_elapsed_ms(&race.riders[2]), Some(56_000));
        assert!(race.begin(at(201)).is_err());
    }

    #[test]
    fn maximum_interval_uses_active_time_after_the_winner() {
        let mut race = engine(1);
        race.laps_behind = 2;
        let start = Utc.with_ymd_and_hms(2026, 12, 23, 18, 0, 0).unwrap();
        let at = |seconds| start + Duration::seconds(seconds);
        race.begin(start).unwrap();
        race.start(start).unwrap();
        race.apply_passing(&passing("1001", at(30)));
        race.pause_at(at(34)).unwrap();
        race.tick(at(130));
        assert_eq!(race.phase, RacePhase::Paused);
        race.start(at(134)).unwrap();
        race.tick(at(139));
        assert_eq!(race.phase, RacePhase::Started);
        race.tick(at(140));
        assert_eq!(race.phase, RacePhase::Finished);
        assert_eq!(race.rider_elapsed_ms(&race.riders[0]), Some(30_000));
        assert_eq!(race.riders[1].status, RiderStatus::Uitgevallen);
        assert_eq!(race.rider_elapsed_ms(&race.riders[1]), Some(40_000));
    }

    #[test]
    fn kop_moves_ahead_of_peloton() {
        let mut race = engine(5);
        let t0 = Utc.with_ymd_and_hms(2026, 12, 23, 18, 0, 0).unwrap();
        race.begin(t0).unwrap();
        race.start(t0).unwrap();
        race.apply_passing(&passing("1001", t0 + Duration::seconds(30)));
        race.apply_passing(&passing("1002", t0 + Duration::seconds(31)));
        race.apply_passing(&passing("1003", t0 + Duration::seconds(32)));
        race.apply_passing(&passing("1001", t0 + Duration::seconds(60)));
        let counters = race.counters();
        assert_eq!(counters.kop, 2);
        assert_eq!(counters.peloton, 1);
        let stand = race.stand();
        assert_eq!(stand[0].bib, "1");
        assert_eq!(stand[1].kop, "+1 ronde");
    }

    #[test]
    fn auto_finish_and_laps_behind() {
        let mut race = engine(2);
        race.laps_behind = 1;
        let t0 = Utc.with_ymd_and_hms(2026, 12, 23, 18, 0, 0).unwrap();
        race.begin(t0).unwrap();
        race.start(t0).unwrap();
        race.apply_passing(&passing("1001", t0 + Duration::seconds(30)));
        race.apply_passing(&passing("1001", t0 + Duration::seconds(60)));
        assert_eq!(race.riders[0].status, RiderStatus::Finish);
        assert_eq!(race.riders[1].status, RiderStatus::Achterstand);
        assert_eq!(race.riders[2].status, RiderStatus::Achterstand);
        assert_eq!(race.phase, RacePhase::Finished);
    }

    #[test]
    fn manual_finish_ranks_by_laps_then_time() {
        let mut race = engine(5);
        race.auto_finish = false;
        let t0 = Utc.with_ymd_and_hms(2026, 12, 23, 18, 0, 0).unwrap();
        race.begin(t0).unwrap();
        race.start(t0).unwrap();
        race.apply_passing(&passing("1002", t0 + Duration::seconds(30)));
        race.apply_passing(&passing("1001", t0 + Duration::seconds(31)));
        race.finish_remaining(t0 + Duration::seconds(40)).unwrap();
        assert_eq!(
            race.riders
                .iter()
                .find(|r| r.bib == "2")
                .unwrap()
                .finish_rank,
            Some(1)
        );
        assert_eq!(
            race.riders
                .iter()
                .find(|r| r.bib == "1")
                .unwrap()
                .finish_rank,
            Some(2)
        );
        assert_eq!(race.phase, RacePhase::Finished);
    }

    #[test]
    fn finish_ronde_closes_only_riders_who_reached_that_lap() {
        let t0 = Utc.with_ymd_and_hms(2026, 12, 23, 18, 0, 0).unwrap();
        let mut race = engine(10);
        race.begin(t0).unwrap();
        race.start(t0).unwrap();
        race.apply_passing(&passing("1001", t0 + Duration::seconds(30)));
        race.apply_passing(&passing("1002", t0 + Duration::seconds(31)));
        race.apply_passing(&passing("1001", t0 + Duration::seconds(60)));
        race.finish_ronde(2, t0 + Duration::seconds(61)).unwrap();
        assert_eq!(
            race.riders.iter().find(|r| r.bib == "1").unwrap().status,
            RiderStatus::Finish
        );
        assert!(race
            .riders
            .iter()
            .find(|r| r.bib == "2")
            .unwrap()
            .status
            .racing());
        assert_eq!(race.phase, RacePhase::Started);
    }
}
