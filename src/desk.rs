//! Race-desk operations. The desktop window calls these directly.
//! There is no HTTP server in this version.

use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::{laps::Change, Store, StoreError, SyncReport};
use crate::deelnemers::{
    not_ready_rows, participant_rows, stand_export, unknown_chip_rows, NotReadyRow, ParticipantRow,
    UnknownChipRow,
};
use crate::engine::{
    format_gap_ms, EngineError, PassingDecision, RaceEngine, RacePhase, StandRow, LATE,
};
pub use crate::models::Sprint;
use crate::models::{
    racing_time, CentralResultRow, CentralRider, EventRecord, NewEvent, NewRider, PassingInput,
    PassingRecord, RaceEventRecord, RaceRecord, RaceSettingsPatch, RecordedLog, ResultRecord,
    RiderPatch, RiderRecord,
};
use crate::timing::{IncomingPassing, PassingSourceKind, TimingStatus};

const RECENT_PASSINGS: usize = 200;

pub struct Desk {
    pub store: Store,
    loaded: Option<LoadedDesk>,
    active: bool,
    delay_secs: i32,
    central_riders: Vec<CentralRider>,
    central_results: Vec<CentralResultRow>,
}

struct LoadedDesk {
    event_id: Uuid,
    race_id: Uuid,
    engine: RaceEngine,
}

#[derive(Debug, Clone, Default)]
pub struct DeskView {
    pub loaded: bool,
    pub events: Vec<EventRecord>,
    pub event: Option<EventRecord>,
    pub race: Option<RaceRecord>,
    pub phase: String,
    pub counters: CountersView,
    pub clock: String,
    /// One presentation sample for the screen and serial displays. Never used
    /// in scoring, the archive, passings or the published race snapshot.
    pub display_ms: Option<i64>,
    pub riders: Vec<RiderRecord>,
    pub race_riders: Vec<crate::engine::EngineRider>,
    pub stand: Vec<StandRow>,
    pub passings: Vec<PassingView>,
    pub unknown_transponders: Vec<PassingRecord>,
    pub races: Vec<RaceRecord>,
    pub not_ready: Vec<NotReadyRow>,
    pub unknown_chips: Vec<UnknownChipRow>,
    pub participants: Vec<ParticipantRow>,
    pub active: bool,
    pub delay_secs: i32,
    pub race_events: Vec<RaceEventRecord>,
    pub sprints: Vec<Sprint>,
    pub results: Vec<ResultRecord>,
    pub timing: TimingStatus,
    pub central_riders: Vec<CentralRider>,
    pub central_results: Vec<CentralResultRow>,
}

impl DeskView {
    pub(crate) fn displayed_elapsed_ms(&self, now: DateTime<Utc>) -> i64 {
        self.display_ms.unwrap_or_else(|| self.elapsed_ms(now))
    }

    /// Replays and accelerated practice runs can be ahead of the wall clock.
    /// A race clock cannot be behind the last measured crossing.
    pub fn elapsed_ms(&self, now: DateTime<Utc>) -> i64 {
        let Some(race) = &self.race else {
            return 0;
        };
        let last_mark = self
            .race_riders
            .iter()
            .filter_map(|r| r.lap_reached_at)
            .max();
        race.elapsed_ms(last_mark.map_or(now, |last| last.max(now)))
    }

    pub fn leader_lap(&self) -> i32 {
        if self.phase == "finished" {
            self.stand.iter().map(|r| r.laps).max().unwrap_or_default()
        } else {
            self.counters.kop
        }
    }

    pub fn remaining_laps(&self) -> i32 {
        if self.phase == "finished" {
            0
        } else {
            self.counters.ronden_te_gaan
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CountersView {
    pub kop: i32,
    pub peloton: i32,
    pub totaal: i32,
    pub ronden_te_gaan: i32,
}

#[derive(Debug, Clone, Default)]
pub struct PassingView {
    pub id: i64,
    pub rider_id: Option<Uuid>,
    pub passed_at: DateTime<Utc>,
    pub tijd: String,
    pub lap: Option<i32>,
    pub bib: String,
    pub relnr: String,
    pub naam: String,
    pub transponder: String,
    pub counted: bool,
    pub reden: String,
    pub hits: i32,
    pub strength: i32,
    pub decoder: String,
    pub source: String,
}

#[derive(Debug, thiserror::Error)]
pub enum DeskError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error("{0}")]
    Message(String),
}

impl Desk {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            loaded: None,
            active: false,
            delay_secs: 14,
            central_riders: Vec::new(),
            central_results: Vec::new(),
        }
    }

    /// Leave the last complete snapshot intact if the archive is unavailable.
    pub async fn refresh_archive(&mut self) -> Result<(), DeskError> {
        (self.central_riders, self.central_results) = self.store.fetch_archive().await?;
        Ok(())
    }

    pub async fn view(&mut self) -> Result<DeskView, DeskError> {
        self.tick_auto_finish().await?;
        let events = self.store.list_events().await?;
        let central_riders = self.central_riders.clone();
        let central_results = self.central_results.clone();
        let Some(loaded) = self.loaded.as_ref() else {
            return Ok(DeskView {
                events,
                phase: "idle".into(),
                clock: "0.000".into(),
                active: self.active,
                delay_secs: self.delay_secs,
                central_riders,
                central_results,
                ..Default::default()
            });
        };

        let event = events
            .iter()
            .find(|e| e.id == loaded.event_id)
            .cloned()
            .ok_or_else(|| DeskError::Message("Evenement niet gevonden".into()))?;
        let mut riders = self.store.list_riders(loaded.event_id).await?;
        let races = self.store.races_for_event(loaded.event_id).await?;
        let race = races
            .iter()
            .find(|r| r.id == loaded.race_id)
            .cloned()
            .ok_or_else(|| DeskError::Message("Wedstrijd niet gevonden".into()))?;
        let passings = self
            .store
            .desk_passings(loaded.race_id, RECENT_PASSINGS as i64)
            .await?;
        let other_chips = if passings.iter().any(|p| p.rider_id.is_none()) {
            self.store
                .transponders_outside_event(loaded.event_id)
                .await?
                .into_iter()
                .collect()
        } else {
            HashSet::new()
        };
        let race_events = self.store.list_race_events(loaded.race_id).await?;
        let results = self.store.list_results(loaded.race_id).await?;
        let counters = loaded.engine.counters();
        let rider_by_id: std::collections::HashMap<_, _> = loaded
            .engine
            .riders
            .iter()
            .map(|rider| (rider.id, rider))
            .collect();
        riders.retain(|rider| rider_by_id.contains_key(&rider.id));
        let passing_views = passings
            .iter()
            .rev()
            .take(RECENT_PASSINGS)
            .map(|passing| {
                let rider = passing.rider_id.and_then(|id| rider_by_id.get(&id));
                PassingView {
                    id: passing.id,
                    rider_id: passing.rider_id,
                    passed_at: passing.passed_at,
                    tijd: match race.started_at {
                        Some(start)
                            if passing.source != "decoder" && passing.passed_at >= start =>
                        {
                            let elapsed = racing_time(start, passing.passed_at, &race.pause_times);
                            format!("+{}", format_gap_ms(elapsed.num_milliseconds()))
                        }
                        _ => passing
                            .passed_at
                            .with_timezone(&chrono_tz::Europe::Amsterdam)
                            .format("%H:%M:%S%.3f")
                            .to_string(),
                    },
                    lap: passing.lap_after,
                    bib: rider.map(|r| r.bib.clone()).unwrap_or_default(),
                    relnr: rider.map(|r| r.relnr.clone()).unwrap_or_default(),
                    naam: rider.map(|r| r.name.clone()).unwrap_or_default(),
                    transponder: passing.transponder.clone(),
                    counted: passing.counted,
                    reden: passing.ignore_reason.clone().unwrap_or_default(),
                    hits: passing.hits,
                    strength: passing.strength,
                    decoder: passing.decoder.clone(),
                    source: passing.source.clone(),
                }
            })
            .collect();

        let stand = loaded.engine.stand();
        let not_ready = not_ready_rows(&riders, &loaded.engine.riders);
        let unknown_chips = unknown_chip_rows(&passings, &other_chips);
        let participants = participant_rows(&riders, &loaded.engine.riders, &stand);
        let now = Utc::now();
        let clock = format_gap_ms(
            race.elapsed_ms(loaded.engine.last_counted_at.map_or(now, |t| t.max(now))),
        );

        Ok(DeskView {
            loaded: true,
            events,
            event: Some(event),
            race: Some(race),
            races,
            phase: loaded.engine.phase.as_str().to_string(),
            counters: CountersView {
                kop: counters.kop,
                peloton: counters.peloton,
                totaal: counters.totaal,
                ronden_te_gaan: counters.ronden_te_gaan,
            },
            clock,
            display_ms: None,
            riders,
            race_riders: loaded.engine.riders.clone(),
            stand,
            passings: passing_views,
            unknown_transponders: passings
                .into_iter()
                .filter(|passing| passing.rider_id.is_none())
                .collect(),
            not_ready,
            unknown_chips,
            participants,
            active: self.active,
            delay_secs: self.delay_secs,
            sprints: sprint_rows(&race_events),
            race_events,
            results,
            timing: TimingStatus::default(),
            central_riders,
            central_results,
        })
    }

    pub async fn create_event(&mut self, input: NewEvent) -> Result<(), DeskError> {
        let (event, race) = self.store.create_event(&input).await?;
        self.load_into_desk(event.id, race.id).await
    }

    pub async fn add_race(&mut self, name: String, planned_laps: i32) -> Result<(), DeskError> {
        let event_id = self.loaded_event()?;
        if !matches!(self.engine()?.phase, RacePhase::Idle | RacePhase::Finished) {
            return Err(DeskError::Message(
                "Sluit eerst de lopende wedstrijd af".into(),
            ));
        }
        let race_id = self.store.add_race(event_id, &name, planned_laps).await?;
        self.load_into_desk(event_id, race_id).await
    }

    /// Keep the finished result and open a new idle race with the same rink settings.
    pub async fn restart_finished(&mut self) -> Result<(), DeskError> {
        let previous = self.store.get_race(self.loaded_race()?).await?;
        if previous.phase != "finished" {
            return Err(DeskError::Message(
                "Alleen een gefinishte wedstrijd kan opnieuw starten.".into(),
            ));
        }
        let races = self.store.races_for_event(previous.event_id).await?;
        let mut number = races.len() + 1;
        let name = loop {
            let candidate = format!("Wedstrijd {number}");
            if races
                .iter()
                .all(|race| !race.name.eq_ignore_ascii_case(&candidate))
            {
                break candidate;
            }
            number += 1;
        };
        self.add_race(name, previous.planned_laps).await?;
        self.update_settings(RaceSettingsPatch {
            planned_laps: Some(previous.planned_laps),
            lap_length_m: Some(previous.lap_length_m),
            start_at_finish: Some(previous.start_at_finish),
            auto_finish: Some(previous.auto_finish),
            auto_finish_laps_behind: Some(previous.auto_finish_laps_behind),
            auto_finish_max_interval_secs: Some(previous.auto_finish_max_interval_secs),
            duplicate_window_ms: Some(previous.duplicate_window_ms),
            name: None,
        })
        .await
    }

    pub async fn load_event(&mut self, event_id: Uuid) -> Result<(), DeskError> {
        let races = self.store.races_for_event(event_id).await?;
        let race = races
            .iter()
            .min_by_key(|race| match race.phase.as_str() {
                "started" | "paused" => 0,
                "begun" => 1,
                "idle" => 2,
                _ => 3,
            })
            .ok_or_else(|| DeskError::Message("Dit evenement heeft geen wedstrijd".into()))?;
        self.load_into_desk(event_id, race.id).await
    }

    pub async fn load_race(&mut self, event_id: Uuid, race_id: Uuid) -> Result<(), DeskError> {
        self.load_into_desk(event_id, race_id).await
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    pub fn set_delay_secs(&mut self, delay_secs: i32) -> Result<(), DeskError> {
        if !(0..=120).contains(&delay_secs) {
            return Err(DeskError::Message(
                "Vertraging moet tussen 0 en 120 seconden liggen".into(),
            ));
        }
        self.delay_secs = delay_secs;
        Ok(())
    }

    pub async fn process_race(&mut self) -> Result<(), DeskError> {
        if !self.active {
            return Err(DeskError::Message("Zet de desk eerst op Actief".into()));
        }
        self.begin().await
    }

    pub fn export_participants(&self, rows: &[ParticipantRow]) -> Result<String, DeskError> {
        if self.loaded.is_none() {
            return Err(DeskError::Message("Laad eerst een evenement".into()));
        }
        Ok(stand_export(rows))
    }

    pub async fn add_rider(&mut self, input: NewRider) -> Result<(), DeskError> {
        let event_id = self.loaded_event()?;
        self.ensure_riders_editable()?;
        self.store.add_rider(event_id, &input).await?;
        self.reload_riders().await
    }

    /// Add confirmed Vantage riders. Existing relation numbers, bibs and chips stay unchanged.
    pub async fn import_riders(
        &mut self,
        riders: Vec<NewRider>,
    ) -> Result<(usize, usize), DeskError> {
        let event_id = self.loaded_event()?;
        self.ensure_riders_editable()?;
        let existing = self.store.list_riders(event_id).await?;
        let mut relnrs: HashSet<String> =
            existing.iter().map(|rider| rider.relnr.clone()).collect();
        let mut bibs: HashSet<(String, String)> = existing
            .iter()
            .map(|rider| (category_key(&rider.category), rider.bib.clone()))
            .collect();
        let mut chips: HashSet<String> = existing
            .iter()
            .flat_map(|rider| {
                rider
                    .transponder
                    .as_deref()
                    .unwrap_or_default()
                    .split(',')
                    .map(str::trim)
                    .filter(|chip| !chip.is_empty())
                    .map(str::to_owned)
            })
            .collect();
        let mut added = 0;
        let mut skipped = 0;
        for rider in riders {
            let rider_chips: Vec<String> = rider
                .transponder
                .as_deref()
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|chip| !chip.is_empty())
                .map(str::to_owned)
                .collect();
            let bib_key = (category_key(&rider.category), rider.bib.trim().to_owned());
            if relnrs.contains(rider.relnr.trim())
                || bibs.contains(&bib_key)
                || rider_chips.iter().any(|chip| chips.contains(chip))
            {
                skipped += 1;
                continue;
            }
            self.store.add_rider(event_id, &rider).await?;
            relnrs.insert(rider.relnr.trim().to_owned());
            bibs.insert(bib_key);
            chips.extend(rider_chips);
            added += 1;
        }
        self.reload_riders().await?;
        Ok((added, skipped))
    }

    pub async fn update_rider(&mut self, id: Uuid, patch: RiderPatch) -> Result<(), DeskError> {
        self.ensure_editable_member(id)?;
        self.store.update_rider(id, &patch).await?;
        self.reload_riders().await
    }

    pub async fn pull_rider(
        &mut self,
        relnr: &str,
        bib: &str,
        transponder: Option<String>,
    ) -> Result<(), DeskError> {
        let event_id = self.loaded_event()?;
        self.ensure_riders_editable()?;
        if relnr.trim().is_empty() || bib.trim().is_empty() {
            return Err(DeskError::Message(
                "Relnr. en beennummer zijn verplicht".into(),
            ));
        }
        let central = self.store.get_central_rider(relnr.trim()).await?;
        self.store
            .add_rider(
                event_id,
                &NewRider {
                    relnr: central.relnr,
                    bib: bib.to_string(),
                    name: central.name,
                    club: central.club,
                    category: String::new(),
                    transponder,
                    signed_on: true,
                    competition: true,
                },
            )
            .await?;
        self.reload_riders().await
    }

    pub async fn delete_rider(&mut self, rider_id: Uuid) -> Result<(), DeskError> {
        self.ensure_editable_member(rider_id)?;
        self.store.delete_rider(rider_id).await?;
        self.reload_riders().await
    }

    pub async fn update_settings(&mut self, patch: RaceSettingsPatch) -> Result<(), DeskError> {
        let race_id = self.loaded_race()?;
        let race = self.store.update_race_settings(race_id, &patch).await?;
        if let Some(loaded) = self.loaded.as_mut() {
            loaded.engine.planned_laps = race.planned_laps;
            loaded.engine.start_at_finish = race.start_at_finish;
            loaded.engine.auto_finish = race.auto_finish;
            loaded.engine.laps_behind = race.auto_finish_laps_behind;
            loaded.engine.max_interval_secs = race.auto_finish_max_interval_secs;
            loaded.engine.duplicate_window_ms = i64::from(race.duplicate_window_ms);
        }
        Ok(())
    }

    pub async fn begin(&mut self) -> Result<(), DeskError> {
        self.change_engine("Begin", RaceEngine::begin).await
    }

    pub async fn start(&mut self) -> Result<(), DeskError> {
        self.change_engine("Start", RaceEngine::start).await
    }

    pub async fn pause(&mut self) -> Result<(), DeskError> {
        self.change_engine("Stil leggen", RaceEngine::pause_at)
            .await
    }

    pub async fn finish(&mut self) -> Result<(), DeskError> {
        self.change_engine("Finish", RaceEngine::finish_remaining)
            .await
    }

    pub async fn finish_rider(&mut self, rider_id: Uuid) -> Result<(), DeskError> {
        self.change_engine("Finish rijder", |race, now| {
            race.finish_rider(rider_id, now)
        })
        .await
    }

    pub async fn finish_ronde(&mut self, lap: i32) -> Result<(), DeskError> {
        self.change_engine("Finish ronde", move |race, now| race.finish_ronde(lap, now))
            .await
    }

    pub async fn missed(&mut self, rider_id: Uuid) -> Result<(), DeskError> {
        let previous = self.engine()?;
        let mut next = previous.clone();
        let now = postgres_time(Utc::now());
        next.missed(rider_id, now)?;
        let rider = next
            .riders
            .iter()
            .find(|r| r.id == rider_id)
            .expect("validated rider");
        let passing = IncomingPassing {
            transponder: rider.chips().next().unwrap_or_default().to_owned(),
            time: rider.lap_reached_at.unwrap_or(now),
            hits: 0,
            strength: 0,
            decoder: "desk".into(),
            source: PassingSourceKind::Manual,
        };
        let decision = PassingDecision {
            rider_id: Some(rider_id),
            counted: true,
            ignore_reason: None,
            lap_after: Some(rider.laps),
        };
        self.store
            .commit_change(
                previous,
                &next,
                Some((&passing, &decision, None)),
                Some((now, "Gemist", &rider.bib)),
            )
            .await?;
        *self.engine_mut()? = next;
        Ok(())
    }

    pub async fn set_excluded(
        &mut self,
        rider: Uuid,
        id: i64,
        excluded: bool,
    ) -> Result<(), DeskError> {
        let previous = self.engine()?;
        if previous.phase != RacePhase::Paused {
            return Err(DeskError::Message(
                "Leg de wedstrijd stil om een meting te corrigeren.".into(),
            ));
        }
        let next = self
            .store
            .adjust_laps(previous, rider, Change::Exclude { id, excluded })
            .await?;
        *self.engine_mut()? = next;
        Ok(())
    }

    pub async fn end_race(&mut self) -> Result<(), DeskError> {
        self.change_engine("Einde", RaceEngine::end_race).await
    }

    pub async fn decoder_passing(&mut self, input: PassingInput) -> Result<(), DeskError> {
        self.decoder_reading(input, None).await
    }

    pub async fn decoder_reading(
        &mut self,
        input: PassingInput,
        passing_id: Option<u64>,
    ) -> Result<(), DeskError> {
        let (Some(at), None) = (input.time, input.offset_ms) else {
            return Err(DeskError::Message(
                "Decoder vereist een tijdstip zonder offset_ms".into(),
            ));
        };
        // Ubidium IDs are unique per device. An X2 resend can have a different
        // sequence number, so use the loop, UTC instant and chip instead.
        let key = match passing_id {
            Some(id) => format!("id:{id}"),
            None => format!("{}:{}", at.timestamp_micros(), input.transponder.trim()),
        };
        self.apply_passing_with_id(input, PassingSourceKind::Decoder, Some(&key))
            .await
    }

    pub async fn simulator_passing(
        &mut self,
        p: crate::simulator::Passing,
    ) -> Result<(), DeskError> {
        let range = |_| DeskError::Message("Meting van simulator buiten bereik".into());
        let input = PassingInput {
            transponder: p.transponder,
            time: None,
            offset_ms: Some(i64::try_from(p.time_ms).map_err(range)?),
            hits: i32::try_from(p.hits).map_err(range)?,
            strength: i32::try_from(p.strength).map_err(range)?,
            decoder: p.decoder,
        };
        self.apply_passing_with_id(input, PassingSourceKind::Simulated, Some(&p.id.to_string()))
            .await
    }

    pub async fn simulate_passing(&mut self, transponder: &str) -> Result<(), DeskError> {
        self.apply_passing(
            PassingInput {
                transponder: transponder.to_string(),
                time: None,
                offset_ms: None,
                hits: 8,
                strength: 70,
                decoder: "finish".into(),
            },
            PassingSourceKind::Simulated,
        )
        .await
    }

    pub async fn simulate_lap(&mut self) -> Result<(), DeskError> {
        let jobs = {
            let engine = self.engine()?;
            let window = engine.duplicate_window_ms;
            let now = Utc::now();
            engine
                .riders
                .iter()
                .filter(|rider| rider.status.racing())
                .filter_map(|rider| {
                    let chip = rider.chips().next()?.to_owned();
                    let earliest = rider
                        .last_passing_at
                        .map(|time| {
                            now + (Duration::milliseconds(window + 250)
                                - racing_time(time, now, &engine.pause_times))
                        })
                        .unwrap_or(now);
                    Some((chip, earliest.max(now)))
                })
                .enumerate()
                .map(|(index, (chip, at))| (chip, at + Duration::milliseconds(index as i64 * 300)))
                .collect::<Vec<_>>()
        };
        for (chip, at) in jobs {
            self.apply_passing(
                PassingInput {
                    transponder: chip,
                    time: Some(at),
                    offset_ms: None,
                    hits: 10,
                    strength: 80,
                    decoder: "finish".into(),
                },
                PassingSourceKind::Simulated,
            )
            .await?;
        }
        Ok(())
    }

    pub async fn replay_log(&mut self, mut log: RecordedLog) -> Result<(), DeskError> {
        // Reconstruct the pack in race-time order, including mixed absolute
        // and relative timestamps. Validate the entire log before counting.
        let start = self.engine()?.started_at;
        for p in &mut log.passings {
            if p.transponder.trim().is_empty() || p.time.is_some() == p.offset_ms.is_some() {
                return Err(DeskError::Message(
                    "Elke regel vereist een transponder en óf time óf offset_ms.".into(),
                ));
            }
            if let Some(ms) = p.offset_ms.take() {
                p.time = Some(
                    start
                        .and_then(|t| t.checked_add_signed(Duration::try_milliseconds(ms)?))
                        .ok_or_else(|| {
                            DeskError::Message(
                                "Controleer de start en de tijd in de logfile.".into(),
                            )
                        })?,
                );
            }
        }
        log.passings.sort_by_key(|p| p.time);
        for passing in log.passings {
            self.apply_passing(passing, PassingSourceKind::Recorded)
                .await?;
        }
        Ok(())
    }

    pub async fn record_sprint(&mut self, bibs: Vec<String>) -> Result<(), DeskError> {
        self.record_sprint_at(self.engine()?.counters().kop, bibs)
            .await
    }

    pub async fn record_sprint_at(&mut self, lap: i32, bibs: Vec<String>) -> Result<(), DeskError> {
        let engine = self.engine()?;
        if engine.phase != RacePhase::Started {
            return Err(DeskError::Message(
                "Een sprint kan alleen tijdens de wedstrijd".into(),
            ));
        }
        if !(1..=10).contains(&bibs.len()) {
            return Err(DeskError::Message(
                "Geef 1 tot en met 10 beennummers op".into(),
            ));
        }
        let tokens: Vec<_> = bibs.into_iter().map(|bib| bib.trim().to_owned()).collect();
        let mut bibs = Vec::new();
        let mut seen = HashSet::new();
        for token in &tokens {
            let label = sprint_label(engine, token)?;
            if !seen.insert(label.clone()) {
                return Err(DeskError::Message(
                    "Geef unieke, niet-lege beennummers op".into(),
                ));
            }
            bibs.push(label);
        }
        if lap < 0
            || lap
                > engine
                    .riders
                    .iter()
                    .map(|r| r.laps)
                    .max()
                    .unwrap_or_default()
        {
            return Err(DeskError::Message("Ongeldige premieronde.".into()));
        }
        let order = SprintOrder { lap, bibs };
        let note =
            serde_json::to_string(&order).map_err(|err| DeskError::Message(err.to_string()))?;
        self.store
            .add_race_event(engine.race_id, Utc::now(), "Sprint", &note)
            .await?;
        Ok(())
    }

    pub async fn premie(&mut self, aantal: i32) -> Result<(), DeskError> {
        if !(1..=10).contains(&aantal) {
            return Err(DeskError::Message(
                "Het aantal premies moet tussen 1 en 10 liggen.".into(),
            ));
        }
        if self.engine()?.phase != RacePhase::Started {
            return Err(DeskError::Message(
                "Een premie kan alleen tijdens de wedstrijd".into(),
            ));
        }
        let race_id = self.loaded_race()?;
        self.store
            .add_race_event(race_id, Utc::now(), "Premie", &format!("aantal {aantal}"))
            .await?;
        Ok(())
    }

    pub async fn premiebel(&mut self) -> Result<(), DeskError> {
        if self.engine()?.phase != RacePhase::Started {
            return Err(DeskError::Message(
                "De premiebel kan alleen tijdens de wedstrijd".into(),
            ));
        }
        let race_id = self.loaded_race()?;
        self.store
            .add_race_event(race_id, Utc::now(), "PremieBel", "Premie aangekondigd")
            .await?;
        Ok(())
    }

    pub async fn update_log(&mut self, id: i64, note: &str) -> Result<(), DeskError> {
        let event = self.editable_log(id).await?;
        let note = note.trim();
        if note.is_empty() {
            return Err(DeskError::Message("Vul een notitie in.".into()));
        }
        let stored = if event.event_type == "Sprint" {
            let previous: SprintOrder = serde_json::from_str(&event.note).map_err(|_| {
                DeskError::Message("Deze premie-uitslag kan niet worden gelezen.".into())
            })?;
            let bibs = if note.starts_with('{') {
                let order: SprintOrder = serde_json::from_str(note).map_err(|_| {
                    DeskError::Message(
                        "Een premie-uitslag moet de vastgelegde volgorde houden.".into(),
                    )
                })?;
                order.bibs
            } else {
                note.split(',')
                    .map(str::trim)
                    .filter(|bib| !bib.is_empty())
                    .map(str::to_owned)
                    .collect()
            };
            if bibs.is_empty() || bibs.len() > 10 {
                return Err(DeskError::Message(
                    "Geef 1 tot en met 10 beennummers op".into(),
                ));
            }
            serde_json::to_string(&SprintOrder {
                lap: previous.lap,
                bibs,
            })
            .map_err(|err| DeskError::Message(err.to_string()))?
        } else {
            note.to_owned()
        };
        self.store
            .update_race_event(event.race_id, id, &stored)
            .await?;
        Ok(())
    }

    pub async fn delete_log(&mut self, id: i64) -> Result<(), DeskError> {
        let event = self.editable_log(id).await?;
        self.store.delete_race_event(event.race_id, id).await?;
        Ok(())
    }

    async fn editable_log(&self, id: i64) -> Result<RaceEventRecord, DeskError> {
        let race_id = self.loaded_race()?;
        let event = self
            .store
            .list_race_events(race_id)
            .await?
            .into_iter()
            .find(|event| event.id == id)
            .ok_or_else(|| DeskError::Message("Deze logregel bestaat niet.".into()))?;
        if !matches!(event.event_type.as_str(), "Premie" | "PremieBel" | "Sprint") {
            return Err(DeskError::Message(
                "Alleen Premie, PremieBel en Sprint kunnen worden gewijzigd of verwijderd.".into(),
            ));
        }
        Ok(event)
    }

    pub async fn sync(&mut self) -> Result<SyncReport, DeskError> {
        let event_id = self.loaded_event()?;
        Ok(self.store.sync_event(event_id).await?)
    }

    async fn change_engine(
        &mut self,
        kind: &str,
        change: impl FnOnce(&mut RaceEngine, DateTime<Utc>) -> Result<(), EngineError>,
    ) -> Result<(), DeskError> {
        let previous = self.engine()?;
        let mut next = previous.clone();
        let now = postgres_time(Utc::now());
        change(&mut next, now)?;
        let note = if previous.phase != RacePhase::Finished && next.phase == RacePhase::Finished {
            "uitslag opgeslagen"
        } else {
            ""
        };
        self.store
            .commit_change(previous, &next, None, Some((now, kind, note)))
            .await?;
        *self.engine_mut()? = next;
        Ok(())
    }

    async fn apply_passing(
        &mut self,
        input: PassingInput,
        source: PassingSourceKind,
    ) -> Result<(), DeskError> {
        self.apply_passing_with_id(input, source, None).await
    }

    async fn apply_passing_with_id(
        &mut self,
        input: PassingInput,
        source: PassingSourceKind,
        external_id: Option<&str>,
    ) -> Result<(), DeskError> {
        if input.transponder.trim().is_empty() {
            return Err(DeskError::Message("Transponder is verplicht".into()));
        }
        if !self.active {
            return Err(DeskError::Message(
                "Doorkomsten worden pas verwerkt als de desk Actief is".into(),
            ));
        }
        let previous = self.engine()?;
        let time = if let Some(time) = input.time {
            time
        } else if let Some(offset) = input.offset_ms {
            let started = previous.started_at.ok_or_else(|| {
                DeskError::Message("Start de wedstrijd voordat een logfile wordt ingelezen".into())
            })?;
            Duration::try_milliseconds(offset)
                .and_then(|duration| started.checked_add_signed(duration))
                .ok_or_else(|| DeskError::Message("Ongeldige tijd in de logfile".into()))?
        } else {
            Utc::now()
        };
        let passing = IncomingPassing {
            transponder: input.transponder.trim().to_string(),
            time: postgres_time(time),
            hits: input.hits,
            strength: input.strength,
            decoder: if input.decoder.is_empty() {
                "finish".into()
            } else {
                input.decoder
            },
            source,
        };
        let mut next = previous.clone();
        let decision = next.apply_passing(&passing);
        if decision.ignore_reason.as_deref() == Some(LATE) {
            let rider = decision
                .rider_id
                .expect("late detection belongs to a rider");
            let corrected = self
                .store
                .adjust_laps(previous, rider, Change::Late(&passing, external_id))
                .await?;
            *self.engine_mut()? = corrected;
            return Ok(());
        }
        let event = (previous.phase != RacePhase::Finished && next.phase == RacePhase::Finished)
            .then_some((passing.time, "Auto finish", "uitslag opgeslagen"));
        if self
            .store
            .commit_change(
                previous,
                &next,
                Some((&passing, &decision, external_id)),
                event,
            )
            .await?
        {
            *self.engine_mut()? = next;
        }
        Ok(())
    }

    /// Safe to poll without loading a view. No I/O until a timeout is due.
    pub async fn tick_auto_finish(&mut self) -> Result<bool, DeskError> {
        let Some(loaded) = self.loaded.as_mut() else {
            return Ok(false);
        };
        let now = postgres_time(Utc::now());
        if !loaded.engine.auto_finish_due(now) {
            return Ok(false);
        }
        let mut next = loaded.engine.clone();
        next.tick(now);
        self.store
            .commit_change(
                &loaded.engine,
                &next,
                None,
                Some((now, "Auto finish", "maximum interval")),
            )
            .await?;
        loaded.engine = next;
        Ok(true)
    }

    async fn load_into_desk(&mut self, event_id: Uuid, race_id: Uuid) -> Result<(), DeskError> {
        let race = self.store.get_race(race_id).await?;
        if race.event_id != event_id {
            return Err(DeskError::Message(
                "Deze wedstrijd hoort niet bij het gekozen evenement".into(),
            ));
        }
        let riders = self.store.list_riders(event_id).await?;
        let race_riders = self.store.load_race_riders(race_id).await?;
        self.loaded = Some(LoadedDesk {
            event_id,
            race_id,
            engine: RaceEngine::from_records(&race, &riders, &race_riders),
        });
        Ok(())
    }

    async fn reload_riders(&mut self) -> Result<(), DeskError> {
        if let Some(loaded) = self.loaded.as_ref() {
            let event_id = loaded.event_id;
            let race_id = loaded.race_id;
            self.load_into_desk(event_id, race_id).await?;
        }
        Ok(())
    }

    fn loaded_event(&self) -> Result<Uuid, DeskError> {
        self.loaded
            .as_ref()
            .map(|loaded| loaded.event_id)
            .ok_or_else(|| DeskError::Message("Laad eerst een evenement".into()))
    }

    fn loaded_race(&self) -> Result<Uuid, DeskError> {
        self.loaded
            .as_ref()
            .map(|loaded| loaded.race_id)
            .ok_or_else(|| DeskError::Message("Laad eerst een evenement".into()))
    }

    fn engine(&self) -> Result<&RaceEngine, DeskError> {
        self.loaded
            .as_ref()
            .map(|loaded| &loaded.engine)
            .ok_or_else(|| DeskError::Message("Laad eerst een evenement".into()))
    }

    fn engine_mut(&mut self) -> Result<&mut RaceEngine, DeskError> {
        self.loaded
            .as_mut()
            .map(|loaded| &mut loaded.engine)
            .ok_or_else(|| DeskError::Message("Laad eerst een evenement".into()))
    }

    fn ensure_riders_editable(&self) -> Result<(), DeskError> {
        if self.engine()?.phase != RacePhase::Idle {
            return Err(DeskError::Message(
                "Deelnemers wijzigen kan alleen vóór Begin".into(),
            ));
        }
        Ok(())
    }

    fn ensure_editable_member(&self, id: Uuid) -> Result<(), DeskError> {
        self.ensure_riders_editable()?;
        if !self.engine()?.riders.iter().any(|r| r.id == id) {
            return Err(DeskError::Message(
                "Deze rijder hoort niet bij dit evenement".into(),
            ));
        }
        Ok(())
    }
}

// Compute intervals at the precision Postgres can reload, including the first
// crossing at an exact millisecond offset from an operator-initiated Start.
fn category_key(category: &str) -> String {
    category.trim().to_lowercase()
}

fn sprint_label(engine: &RaceEngine, token: &str) -> Result<String, DeskError> {
    let token = token.trim();
    if token.is_empty() {
        return Err(DeskError::Message(
            "Geef unieke, niet-lege beennummers op".into(),
        ));
    }
    let racing: Vec<_> = engine
        .riders
        .iter()
        .filter(|rider| rider.status.racing())
        .collect();
    if let Some(rider) = racing.iter().find(|rider| rider.relnr == token) {
        return Ok(sprint_display(engine, rider));
    }
    let (bib, category) = split_sprint_token(token);
    let matches: Vec<_> = racing
        .iter()
        .copied()
        .filter(|rider| rider.bib == bib)
        .filter(|rider| {
            category.is_none_or(|wanted| category_key(&rider.category) == category_key(wanted))
        })
        .collect();
    match matches.as_slice() {
        [rider] => Ok(sprint_display(engine, rider)),
        [] => Err(DeskError::Message(format!(
            "Beennummer {token} is niet onderweg"
        ))),
        _ => Err(DeskError::Message(format!(
            "Beennummer {bib} hoort bij meer dan één rijder. Gebruik het relatienummer of beennummer en categorie."
        ))),
    }
}

fn split_sprint_token(token: &str) -> (&str, Option<&str>) {
    if let Some((bib, category)) = token.split_once('/') {
        (bib.trim(), Some(category.trim()))
    } else {
        (token, None)
    }
}

fn sprint_display(engine: &RaceEngine, rider: &crate::engine::EngineRider) -> String {
    let shared = engine
        .riders
        .iter()
        .filter(|other| other.bib == rider.bib)
        .count()
        > 1;
    if !shared {
        rider.bib.clone()
    } else if rider.category.trim().is_empty() {
        format!("{} ({})", rider.bib, rider.relnr)
    } else {
        format!("{} ({})", rider.bib, rider.category.trim())
    }
}

fn postgres_time(at: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp_micros(at.timestamp_micros()).unwrap_or(at)
}

#[derive(Serialize, Deserialize)]
struct SprintOrder {
    lap: i32,
    bibs: Vec<String>,
}

// The log is ordered by immutable event id, so round numbers need no separate
// counter or read-before-insert. JSON preserves arbitrary bibs and their order.
fn sprint_rows(events: &[RaceEventRecord]) -> Vec<Sprint> {
    events
        .iter()
        .filter(|event| event.event_type == "Sprint")
        .filter_map(|event| {
            let order: SprintOrder = serde_json::from_str(&event.note).ok()?;
            Some((event.at, order))
        })
        .enumerate()
        .map(|(index, (at, order))| Sprint {
            round: index as i32 + 1,
            lap: order.lap,
            bibs: order.bibs,
            at,
        })
        .collect()
}
