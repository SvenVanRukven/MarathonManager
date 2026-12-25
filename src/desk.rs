//! Race-desk operations. The desktop window calls these directly.
//! There is no HTTP server in this version.

use chrono::{Duration, Utc};
use uuid::Uuid;

use crate::db::{Store, StoreError, SyncReport};
use crate::deelnemers::{
    not_ready_rows, participant_rows, stand_export, unknown_chip_rows, NotReadyRow, ParticipantRow,
    UnknownChipRow,
};
use crate::engine::{EngineError, RaceEngine, RacePhase, StandRow};
use crate::models::{
    CentralResultRow, CentralRider, EventRecord, NewEvent, NewRider, PassingInput, PassingRecord,
    RaceEventRecord, RaceRecord, RaceSettingsPatch, RecordedLog, ResultRecord, RiderRecord,
};
use crate::timing::{DecoderSource, IncomingPassing, PassingSourceKind, TimingStatus};

pub struct Desk {
    pub store: Store,
    loaded: Option<LoadedDesk>,
    active: bool,
    delay_secs: i32,
}

struct LoadedDesk {
    event_id: Uuid,
    race_id: Uuid,
    engine: RaceEngine,
}

#[derive(Debug, Clone)]
pub struct DeskView {
    pub loaded: bool,
    pub events: Vec<EventRecord>,
    pub event: Option<EventRecord>,
    pub race: Option<RaceRecord>,
    pub phase: String,
    pub counters: CountersView,
    pub clock: String,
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
    pub results: Vec<ResultRecord>,
    pub timing: TimingStatus,
    pub central_riders: Vec<CentralRider>,
    pub central_results: Vec<CentralResultRow>,
}

#[derive(Debug, Clone, Default)]
pub struct CountersView {
    pub kop: i32,
    pub peloton: i32,
    pub totaal: i32,
    pub ronden_te_gaan: i32,
}

#[derive(Debug, Clone)]
pub struct PassingView {
    pub tijd: String,
    pub lap: Option<i32>,
    pub bib: String,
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
        }
    }

    pub async fn view(&mut self) -> Result<DeskView, DeskError> {
        self.tick_auto_finish().await?;
        let events = self.store.list_events().await?;
        let central_riders = self.store.list_central_riders().await.unwrap_or_default();
        let central_results = self.store.list_central_results().await.unwrap_or_default();
        let Some(loaded) = self.loaded.as_ref() else {
            return Ok(DeskView {
                loaded: false,
                events,
                event: None,
                race: None,
                phase: "idle".into(),
                counters: CountersView::default(),
                clock: "0.000".into(),
                riders: Vec::new(),
                race_riders: Vec::new(),
                stand: Vec::new(),
                passings: Vec::new(),
                unknown_transponders: Vec::new(),
                races: Vec::new(),
                not_ready: Vec::new(),
                unknown_chips: Vec::new(),
                participants: Vec::new(),
                active: self.active,
                delay_secs: self.delay_secs,
                race_events: Vec::new(),
                results: Vec::new(),
                timing: TimingStatus::version1(),
                central_riders,
                central_results,
            });
        };

        let event = self.store.get_event(loaded.event_id).await?;
        let race = self.store.get_race(loaded.race_id).await?;
        let riders = self.store.list_riders(loaded.event_id).await?;
        let races = self.store.races_for_event(loaded.event_id).await?;
        let other_chips: std::collections::HashSet<String> = self
            .store
            .transponders_outside_event(loaded.event_id)
            .await?
            .into_iter()
            .collect();
        let passings = self.store.list_passings(loaded.race_id).await?;
        let race_events = self.store.list_race_events(loaded.race_id).await?;
        let results = self.store.list_results(loaded.race_id).await?;
        let counters = loaded.engine.counters();
        let rider_by_id: std::collections::HashMap<_, _> = loaded
            .engine
            .riders
            .iter()
            .map(|rider| (rider.id, rider.clone()))
            .collect();
        let passing_views = passings
            .iter()
            .rev()
            .take(200)
            .map(|passing| {
                let rider = passing.rider_id.and_then(|id| rider_by_id.get(&id));
                PassingView {
                    tijd: passing.passed_at.format("%H:%M:%S%.3f").to_string(),
                    lap: passing.lap_after,
                    bib: rider.map(|r| r.bib.clone()).unwrap_or_default(),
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
            clock: clock_label(&loaded.engine),
            riders,
            race_riders: loaded.engine.riders.clone(),
            stand,
            passings: passing_views,
            unknown_transponders: passings
                .iter()
                .filter(|passing| passing.rider_id.is_none())
                .cloned()
                .collect(),
            not_ready,
            unknown_chips,
            participants,
            active: self.active,
            delay_secs: self.delay_secs,
            race_events,
            results,
            timing: TimingStatus::version1(),
            central_riders,
            central_results,
        })
    }

    pub async fn create_event(&mut self, input: NewEvent) -> Result<(), DeskError> {
        let (event, race) = self.store.create_event(&input).await?;
        self.load_into_desk(event.id, race.id).await
    }

    pub async fn load_event(&mut self, event_id: Uuid) -> Result<(), DeskError> {
        let races = self.store.races_for_event(event_id).await?;
        let race = races
            .first()
            .ok_or_else(|| DeskError::Message("Dit evenement heeft geen wedstrijd".into()))?;
        self.load_into_desk(event_id, race.id).await
    }

    pub async fn load_race(&mut self, event_id: Uuid, race_id: Uuid) -> Result<(), DeskError> {
        let race = self.store.get_race(race_id).await?;
        if race.event_id != event_id {
            return Err(DeskError::Message(
                "Deze wedstrijd hoort niet bij het gekozen evenement".into(),
            ));
        }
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

    pub async fn pull_rider(
        &mut self,
        relnr: &str,
        bib: &str,
        transponder: Option<String>,
    ) -> Result<(), DeskError> {
        let event_id = self.loaded_event()?;
        self.ensure_riders_editable()?;
        let central = self.store.get_central_rider(relnr.trim()).await?;
        self.store
            .add_rider(
                event_id,
                &NewRider {
                    relnr: central.relnr,
                    bib: bib.to_string(),
                    name: central.name,
                    club: central.club,
                    transponder,
                    signed_on: true,
                    competition: true,
                },
            )
            .await?;
        self.reload_riders().await
    }

    pub async fn delete_rider(&mut self, rider_id: Uuid) -> Result<(), DeskError> {
        self.ensure_riders_editable()?;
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
        let race_id = self.loaded_race()?;
        self.engine_mut()?.begin(Utc::now())?;
        self.store.clear_race_progress(race_id).await?;
        self.persist().await?;
        self.store
            .add_race_event(race_id, Utc::now(), "Begin", "")
            .await?;
        Ok(())
    }

    pub async fn start(&mut self) -> Result<(), DeskError> {
        let race_id = self.loaded_race()?;
        self.engine_mut()?.start(Utc::now())?;
        self.persist().await?;
        self.store
            .add_race_event(race_id, Utc::now(), "Start", "")
            .await?;
        Ok(())
    }

    pub async fn pause(&mut self) -> Result<(), DeskError> {
        let race_id = self.loaded_race()?;
        self.engine_mut()?.pause()?;
        self.persist().await?;
        self.store
            .add_race_event(race_id, Utc::now(), "Stil leggen", "")
            .await?;
        Ok(())
    }

    pub async fn finish(&mut self) -> Result<(), DeskError> {
        let race_id = self.loaded_race()?;
        self.engine_mut()?.finish_remaining(Utc::now())?;
        self.persist_finished(race_id, "Finish").await
    }

    pub async fn finish_rider(&mut self, rider_id: Uuid) -> Result<(), DeskError> {
        let race_id = self.loaded_race()?;
        self.engine_mut()?.finish_rider(rider_id, Utc::now())?;
        if self.finished() {
            self.persist_finished(race_id, "Finish rijder").await
        } else {
            self.persist().await?;
            self.store
                .add_race_event(race_id, Utc::now(), "Finish rijder", "")
                .await?;
            Ok(())
        }
    }

    pub async fn missed(&mut self, rider_id: Uuid) -> Result<(), DeskError> {
        let race_id = self.loaded_race()?;
        self.engine_mut()?.missed(rider_id, Utc::now())?;
        if self.finished() {
            self.persist_finished(race_id, "Gemist").await
        } else {
            self.persist().await?;
            self.store
                .add_race_event(race_id, Utc::now(), "Gemist", "")
                .await?;
            Ok(())
        }
    }

    pub async fn end_race(&mut self) -> Result<(), DeskError> {
        let race_id = self.loaded_race()?;
        self.engine_mut()?.end_race(Utc::now())?;
        self.persist().await?;
        self.store
            .add_race_event(race_id, Utc::now(), "Einde", "")
            .await?;
        Ok(())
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
                    let chip = rider.transponder.clone()?;
                    let earliest = rider
                        .last_passing_at
                        .map(|time| time + Duration::milliseconds(window + 250))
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

    pub async fn replay_log(&mut self, log: RecordedLog) -> Result<(), DeskError> {
        for passing in log.passings {
            self.apply_passing(passing, PassingSourceKind::Recorded)
                .await?;
        }
        Ok(())
    }

    pub async fn premie(&mut self, aantal: i32) -> Result<(), DeskError> {
        let race_id = self.loaded_race()?;
        self.store
            .add_race_event(race_id, Utc::now(), "Premie", &format!("aantal {aantal}"))
            .await?;
        Ok(())
    }

    pub async fn premiebel(&mut self) -> Result<(), DeskError> {
        let race_id = self.loaded_race()?;
        self.store
            .add_race_event(
                race_id,
                Utc::now(),
                "PremieBel",
                "geen puntentelling in versie 1",
            )
            .await?;
        Ok(())
    }

    pub fn connect_decoder(&self, host: &str, port: u16) -> Result<(), DeskError> {
        let decoder = DecoderSource {
            host: host.to_string(),
            port,
        };
        match decoder.probe() {
            Ok(()) => Err(DeskError::Message(format!(
                "{host}:{port} is bereikbaar, maar deze versie leest het decoderprotocol niet. Gebruik gesimuleerde of opgenomen doorkomsten."
            ))),
            Err(err) => Err(DeskError::Message(format!(
                "{err}. Deze versie leest het decoderprotocol niet; gebruik gesimuleerde of opgenomen doorkomsten."
            ))),
        }
    }

    pub async fn sync(&mut self) -> Result<SyncReport, DeskError> {
        let event_id = self.loaded_event()?;
        Ok(self.store.sync_event(event_id).await?)
    }

    async fn apply_passing(
        &mut self,
        input: PassingInput,
        source: PassingSourceKind,
    ) -> Result<(), DeskError> {
        if input.transponder.trim().is_empty() {
            return Err(DeskError::Message("Transponder is verplicht".into()));
        }
        if !self.active {
            return Err(DeskError::Message(
                "Doorkomsten worden pas verwerkt als de desk Actief is".into(),
            ));
        }
        let race_id = self.loaded_race()?;
        let time = if let Some(time) = input.time {
            time
        } else if let Some(offset) = input.offset_ms {
            let started = self.engine()?.started_at.ok_or_else(|| {
                DeskError::Message("Start de wedstrijd voordat een logfile wordt ingelezen".into())
            })?;
            started + Duration::milliseconds(offset)
        } else {
            Utc::now()
        };
        let passing = IncomingPassing {
            transponder: input.transponder.trim().to_string(),
            time,
            hits: input.hits,
            strength: input.strength,
            decoder: if input.decoder.is_empty() {
                "finish".into()
            } else {
                input.decoder
            },
            source,
        };
        let decision = self.engine_mut()?.apply_passing(&passing);
        self.store
            .insert_passing(
                race_id,
                decision.rider_id,
                &passing,
                decision.counted,
                decision.ignore_reason.as_deref(),
                decision.lap_after,
            )
            .await?;
        if self.finished() {
            self.persist_finished(race_id, "Auto finish").await?;
        } else {
            self.persist().await?;
        }
        Ok(())
    }

    async fn tick_auto_finish(&mut self) -> Result<(), DeskError> {
        let Some(loaded) = self.loaded.as_mut() else {
            return Ok(());
        };
        let before = loaded.engine.phase;
        loaded.engine.tick(Utc::now());
        if before != RacePhase::Finished && loaded.engine.phase == RacePhase::Finished {
            let race_id = loaded.race_id;
            let engine = loaded.engine.clone();
            self.store.save_engine(&engine).await?;
            self.store.replace_results(race_id, &engine).await?;
            self.store
                .add_race_event(race_id, Utc::now(), "Auto finish", "maximum interval")
                .await?;
        }
        Ok(())
    }

    async fn load_into_desk(&mut self, event_id: Uuid, race_id: Uuid) -> Result<(), DeskError> {
        let race = self.store.get_race(race_id).await?;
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

    async fn persist(&self) -> Result<(), DeskError> {
        if let Some(loaded) = self.loaded.as_ref() {
            self.store.save_engine(&loaded.engine).await?;
        }
        Ok(())
    }

    async fn persist_finished(&self, race_id: Uuid, note: &str) -> Result<(), DeskError> {
        self.persist().await?;
        if let Some(loaded) = self.loaded.as_ref() {
            self.store.replace_results(race_id, &loaded.engine).await?;
        }
        self.store
            .add_race_event(race_id, Utc::now(), note, "uitslag opgeslagen")
            .await?;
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

    fn finished(&self) -> bool {
        self.loaded
            .as_ref()
            .map(|loaded| loaded.engine.phase == RacePhase::Finished)
            .unwrap_or(false)
    }

    fn ensure_riders_editable(&self) -> Result<(), DeskError> {
        if let Some(loaded) = self.loaded.as_ref() {
            if matches!(loaded.engine.phase, RacePhase::Started | RacePhase::Paused) {
                return Err(DeskError::Message(
                    "Deelnemers wijzigen kan niet tijdens een lopende wedstrijd".into(),
                ));
            }
        }
        Ok(())
    }
}

fn clock_label(engine: &RaceEngine) -> String {
    match (engine.started_at, engine.phase) {
        (Some(start), RacePhase::Started) => {
            crate::engine::format_gap_ms((Utc::now() - start).num_milliseconds())
        }
        (Some(start), RacePhase::Paused | RacePhase::Finished) => {
            let end = engine.finished_at.unwrap_or_else(Utc::now);
            crate::engine::format_gap_ms((end - start).num_milliseconds())
        }
        _ => "0.000".into(),
    }
}
