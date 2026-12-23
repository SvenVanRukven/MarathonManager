use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

use crate::db::{Store, StoreError};
use crate::engine::{EngineError, RaceEngine, RacePhase};
use crate::models::{
    NewEvent, NewRider, PassingInput, PremieAction, PullRider, RaceSettingsPatch, RecordedLog,
    RiderAction, RiderPatch,
};
use crate::timing::{
    DecoderSource, IncomingPassing, PassingSourceKind, RecordedSource, SimulatedSource, TimingStatus,
};

#[derive(Clone)]
pub struct AppState {
    pub store: Store,
    pub desk: Arc<Mutex<Option<LoadedDesk>>>,
}

pub struct LoadedDesk {
    pub event_id: Uuid,
    pub race_id: Uuid,
    pub engine: RaceEngine,
}

pub fn app(state: AppState) -> Router {
    let static_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static");
    Router::new()
        .route("/api/health", get(health))
        .route("/api/state", get(get_state))
        .route("/api/events", get(list_events).post(create_event))
        .route("/api/events/{id}/load", post(load_event))
        .route("/api/events/{id}/riders", get(list_riders).post(add_rider))
        .route("/api/events/{id}/riders/from-central", post(pull_rider))
        .route("/api/events/{id}/sync", post(sync_event))
        .route("/api/riders/{id}", post(update_rider).delete(delete_rider))
        .route("/api/races/{id}/settings", post(update_settings))
        .route("/api/races/{id}/begin", post(begin_race))
        .route("/api/races/{id}/start", post(start_race))
        .route("/api/races/{id}/pause", post(pause_race))
        .route("/api/races/{id}/finish", post(finish_race))
        .route("/api/races/{id}/finish-rider", post(finish_rider))
        .route("/api/races/{id}/missed", post(missed_passing))
        .route("/api/races/{id}/end", post(end_race))
        .route("/api/races/{id}/passings", post(add_passing))
        .route("/api/races/{id}/replay", post(replay_log))
        .route("/api/races/{id}/simulate-lap", post(simulate_lap))
        .route("/api/races/{id}/premie", post(premie))
        .route("/api/races/{id}/premiebel", post(premiebel))
        .route("/api/decoder/connect", post(connect_decoder))
        .route("/api/central/riders", get(central_riders))
        .route("/api/central/results", get(central_results))
        .route_service("/", ServeFile::new(static_dir.join("index.html")))
        .fallback_service(ServeDir::new(static_dir))
        .with_state(state)
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true }))
}

async fn get_state(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(snapshot(&state).await?))
}

async fn list_events(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let events = state.store.list_events().await?;
    Ok(Json(json!({ "events": events })))
}

async fn create_event(
    State(state): State<AppState>,
    Json(input): Json<NewEvent>,
) -> Result<Json<Value>, ApiError> {
    let (event, race) = state.store.create_event(&input).await?;
    load_into_desk(&state, event.id, race.id).await?;
    Ok(Json(snapshot(&state).await?))
}

async fn load_event(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let races = state.store.races_for_event(id).await?;
    let race = races
        .first()
        .ok_or_else(|| ApiError::bad("Dit evenement heeft geen wedstrijd"))?;
    load_into_desk(&state, id, race.id).await?;
    Ok(Json(snapshot(&state).await?))
}

async fn list_riders(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({ "riders": state.store.list_riders(id).await? })))
}

async fn add_rider(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(input): Json<NewRider>,
) -> Result<Json<Value>, ApiError> {
    ensure_event_loaded(&state, id).await?;
    state.store.add_rider(id, &input).await?;
    reload_riders(&state).await?;
    Ok(Json(snapshot(&state).await?))
}

async fn pull_rider(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(input): Json<PullRider>,
) -> Result<Json<Value>, ApiError> {
    ensure_event_loaded(&state, id).await?;
    let central = state.store.get_central_rider(input.relnr.trim()).await?;
    state
        .store
        .add_rider(
            id,
            &NewRider {
                relnr: central.relnr,
                bib: input.bib,
                name: central.name,
                club: central.club,
                transponder: input.transponder,
                signed_on: true,
                competition: true,
            },
        )
        .await?;
    reload_riders(&state).await?;
    Ok(Json(snapshot(&state).await?))
}

async fn update_rider(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(patch): Json<RiderPatch>,
) -> Result<Json<Value>, ApiError> {
    state.store.update_rider(id, &patch).await?;
    reload_riders(&state).await?;
    Ok(Json(snapshot(&state).await?))
}

async fn delete_rider(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    state.store.delete_rider(id).await?;
    reload_riders(&state).await?;
    Ok(Json(snapshot(&state).await?))
}

async fn update_settings(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(patch): Json<RaceSettingsPatch>,
) -> Result<Json<Value>, ApiError> {
    let race = state.store.update_race_settings(id, &patch).await?;
    let mut desk = state.desk.lock().await;
    if let Some(loaded) = desk.as_mut() {
        if loaded.race_id == id {
            loaded.engine.planned_laps = race.planned_laps;
            loaded.engine.start_at_finish = race.start_at_finish;
            loaded.engine.auto_finish = race.auto_finish;
            loaded.engine.laps_behind = race.auto_finish_laps_behind;
            loaded.engine.max_interval_secs = race.auto_finish_max_interval_secs;
            loaded.engine.duplicate_window_ms = i64::from(race.duplicate_window_ms);
        }
    }
    drop(desk);
    Ok(Json(snapshot(&state).await?))
}

async fn begin_race(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    with_race(&state, id, |engine| {
        engine.begin(Utc::now()).map_err(ApiError::from)
    })
    .await?;
    state.store.clear_race_progress(id).await?;
    persist_desk(&state).await?;
    state
        .store
        .add_race_event(id, Utc::now(), "Begin", "")
        .await?;
    Ok(Json(snapshot(&state).await?))
}

async fn start_race(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    with_race(&state, id, |engine| {
        engine.start(Utc::now()).map_err(ApiError::from)
    })
    .await?;
    persist_desk(&state).await?;
    state
        .store
        .add_race_event(id, Utc::now(), "Start", "")
        .await?;
    Ok(Json(snapshot(&state).await?))
}

async fn pause_race(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    with_race(&state, id, |engine| engine.pause().map_err(ApiError::from)).await?;
    persist_desk(&state).await?;
    state
        .store
        .add_race_event(id, Utc::now(), "Stil leggen", "")
        .await?;
    Ok(Json(snapshot(&state).await?))
}

async fn finish_race(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    with_race(&state, id, |engine| {
        engine.finish_remaining(Utc::now()).map_err(ApiError::from)
    })
    .await?;
    persist_finished(&state, id, "Finish").await?;
    Ok(Json(snapshot(&state).await?))
}

async fn finish_rider(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(action): Json<RiderAction>,
) -> Result<Json<Value>, ApiError> {
    with_race(&state, id, |engine| {
        engine
            .finish_rider(action.rider_id, Utc::now())
            .map_err(ApiError::from)
    })
    .await?;
    let finished = {
        let desk = state.desk.lock().await;
        desk.as_ref()
            .map(|d| d.engine.phase == RacePhase::Finished)
            .unwrap_or(false)
    };
    if finished {
        persist_finished(&state, id, "Finish rijder").await?;
    } else {
        persist_desk(&state).await?;
        state
            .store
            .add_race_event(id, Utc::now(), "Finish rijder", "")
            .await?;
    }
    Ok(Json(snapshot(&state).await?))
}

async fn missed_passing(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(action): Json<RiderAction>,
) -> Result<Json<Value>, ApiError> {
    with_race(&state, id, |engine| {
        engine
            .missed(action.rider_id, Utc::now())
            .map_err(ApiError::from)
    })
    .await?;
    let finished = desk_finished(&state).await;
    if finished {
        persist_finished(&state, id, "Gemist").await?;
    } else {
        persist_desk(&state).await?;
        state
            .store
            .add_race_event(id, Utc::now(), "Gemist", "")
            .await?;
    }
    Ok(Json(snapshot(&state).await?))
}

async fn end_race(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    with_race(&state, id, |engine| {
        engine.end_race(Utc::now()).map_err(ApiError::from)
    })
    .await?;
    persist_desk(&state).await?;
    state
        .store
        .add_race_event(id, Utc::now(), "Einde", "")
        .await?;
    Ok(Json(snapshot(&state).await?))
}

async fn add_passing(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(input): Json<PassingInput>,
) -> Result<Json<Value>, ApiError> {
    apply_one_passing(&state, id, input, PassingSourceKind::Simulated).await?;
    Ok(Json(snapshot(&state).await?))
}

async fn replay_log(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(log): Json<RecordedLog>,
) -> Result<Json<Value>, ApiError> {
    let _source = RecordedSource {
        label: "upload".into(),
    };
    for passing in log.passings {
        apply_one_passing(&state, id, passing, PassingSourceKind::Recorded).await?;
    }
    Ok(Json(snapshot(&state).await?))
}

async fn simulate_lap(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let jobs: Vec<(String, chrono::DateTime<Utc>)> = {
        let desk = state.desk.lock().await;
        let loaded = desk
            .as_ref()
            .ok_or_else(|| ApiError::bad("Laad eerst een evenement"))?;
        if loaded.race_id != id {
            return Err(ApiError::bad("Deze wedstrijd is niet geladen"));
        }
        let window = loaded.engine.duplicate_window_ms;
        let now = Utc::now();
        loaded
            .engine
            .riders
            .iter()
            .filter(|r| r.status.racing())
            .filter_map(|r| {
                let chip = r.transponder.clone()?;
                let earliest = r
                    .last_passing_at
                    .map(|t| t + Duration::milliseconds(window + 250))
                    .unwrap_or(now);
                Some((chip, earliest.max(now)))
            })
            .enumerate()
            .map(|(index, (chip, at))| (chip, at + Duration::milliseconds(index as i64 * 300)))
            .collect()
    };
    for (chip, at) in jobs {
        let input = PassingInput {
            transponder: chip,
            time: Some(at),
            offset_ms: None,
            hits: 10,
            strength: 80,
            decoder: "finish".into(),
        };
        apply_one_passing(&state, id, input, PassingSourceKind::Simulated).await?;
    }
    Ok(Json(snapshot(&state).await?))
}

async fn premie(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(action): Json<PremieAction>,
) -> Result<Json<Value>, ApiError> {
    ensure_race_loaded(&state, id).await?;
    state
        .store
        .add_race_event(id, Utc::now(), "Premie", &format!("aantal {}", action.aantal))
        .await?;
    Ok(Json(snapshot(&state).await?))
}

async fn premiebel(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    ensure_race_loaded(&state, id).await?;
    state
        .store
        .add_race_event(id, Utc::now(), "PremieBel", "geen puntentelling in versie 1")
        .await?;
    Ok(Json(snapshot(&state).await?))
}

async fn connect_decoder(Json(body): Json<DecoderConnect>) -> Result<Json<Value>, ApiError> {
    let decoder = DecoderSource {
        host: body.host.unwrap_or_else(|| "localhost".into()),
        port: body.port.unwrap_or(5403),
    };
    match decoder.connect() {
        Ok(()) => Ok(Json(json!({ "connected": true }))),
        Err(err) => Err(ApiError::bad(&err.to_string())),
    }
}

#[derive(serde::Deserialize)]
struct DecoderConnect {
    host: Option<String>,
    port: Option<u16>,
}

async fn sync_event(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let report = state.store.sync_event(id).await?;
    Ok(Json(json!({ "sync": report, "state": snapshot(&state).await? })))
}

async fn central_riders(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({ "riders": state.store.list_central_riders().await? })))
}

async fn central_results(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({ "results": state.store.list_central_results().await? }),
    ))
}

async fn apply_one_passing(
    state: &AppState,
    race_id: Uuid,
    input: PassingInput,
    source: PassingSourceKind,
) -> Result<(), ApiError> {
    let _ = SimulatedSource;
    if input.transponder.trim().is_empty() {
        return Err(ApiError::bad("Transponder is verplicht"));
    }
    let passing = {
        let desk = state.desk.lock().await;
        let loaded = desk
            .as_ref()
            .ok_or_else(|| ApiError::bad("Laad eerst een evenement"))?;
        if loaded.race_id != race_id {
            return Err(ApiError::bad("Deze wedstrijd is niet geladen"));
        }
        let time = if let Some(time) = input.time {
            time
        } else if let Some(offset) = input.offset_ms {
            let started = loaded
                .engine
                .started_at
                .ok_or_else(|| ApiError::bad("Start de wedstrijd voordat een logfile wordt ingelezen"))?;
            started + Duration::milliseconds(offset)
        } else {
            Utc::now()
        };
        IncomingPassing {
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
        }
    };

    let decision = {
        let mut desk = state.desk.lock().await;
        let loaded = desk
            .as_mut()
            .ok_or_else(|| ApiError::bad("Laad eerst een evenement"))?;
        loaded.engine.apply_passing(&passing)
    };
    state
        .store
        .insert_passing(
            race_id,
            decision.rider_id,
            &passing,
            decision.counted,
            decision.ignore_reason.as_deref(),
            decision.lap_after,
        )
        .await?;
    if desk_finished(state).await {
        persist_finished(state, race_id, "Auto finish").await?;
    } else {
        persist_desk(state).await?;
    }
    Ok(())
}

async fn load_into_desk(state: &AppState, event_id: Uuid, race_id: Uuid) -> Result<(), ApiError> {
    let race = state.store.get_race(race_id).await?;
    let riders = state.store.list_riders(event_id).await?;
    let race_riders = state.store.load_race_riders(race_id).await?;
    let engine = RaceEngine::from_records(&race, &riders, &race_riders);
    let mut desk = state.desk.lock().await;
    *desk = Some(LoadedDesk {
        event_id,
        race_id,
        engine,
    });
    Ok(())
}

async fn reload_riders(state: &AppState) -> Result<(), ApiError> {
    let ids = {
        let desk = state.desk.lock().await;
        desk.as_ref().map(|d| (d.event_id, d.race_id))
    };
    if let Some((event_id, race_id)) = ids {
        let phase_running = {
            let desk = state.desk.lock().await;
            desk.as_ref()
                .map(|d| matches!(d.engine.phase, RacePhase::Started | RacePhase::Paused))
                .unwrap_or(false)
        };
        if phase_running {
            return Err(ApiError::bad(
                "Deelnemers wijzigen kan niet tijdens een lopende wedstrijd",
            ));
        }
        load_into_desk(state, event_id, race_id).await?;
    }
    Ok(())
}

async fn persist_desk(state: &AppState) -> Result<(), ApiError> {
    let engine = {
        let desk = state.desk.lock().await;
        desk.as_ref().map(|d| d.engine.clone())
    };
    if let Some(engine) = engine {
        state.store.save_engine(&engine).await?;
    }
    Ok(())
}

async fn persist_finished(state: &AppState, race_id: Uuid, note: &str) -> Result<(), ApiError> {
    persist_desk(state).await?;
    let engine = {
        let desk = state.desk.lock().await;
        desk.as_ref().map(|d| d.engine.clone())
    };
    if let Some(engine) = engine {
        state.store.replace_results(race_id, &engine).await?;
    }
    state
        .store
        .add_race_event(race_id, Utc::now(), note, "uitslag opgeslagen")
        .await?;
    Ok(())
}

async fn desk_finished(state: &AppState) -> bool {
    let desk = state.desk.lock().await;
    desk.as_ref()
        .map(|d| d.engine.phase == RacePhase::Finished)
        .unwrap_or(false)
}

async fn with_race<F>(state: &AppState, race_id: Uuid, f: F) -> Result<(), ApiError>
where
    F: FnOnce(&mut RaceEngine) -> Result<(), ApiError>,
{
    let mut desk = state.desk.lock().await;
    let loaded = desk
        .as_mut()
        .ok_or_else(|| ApiError::bad("Laad eerst een evenement"))?;
    if loaded.race_id != race_id {
        return Err(ApiError::bad("Deze wedstrijd is niet geladen"));
    }
    f(&mut loaded.engine)
}

async fn ensure_event_loaded(state: &AppState, event_id: Uuid) -> Result<(), ApiError> {
    let desk = state.desk.lock().await;
    match desk.as_ref() {
        Some(loaded) if loaded.event_id == event_id => Ok(()),
        Some(_) => Err(ApiError::bad("Laad eerst dit evenement")),
        None => Err(ApiError::bad("Laad eerst een evenement")),
    }
}

async fn ensure_race_loaded(state: &AppState, race_id: Uuid) -> Result<(), ApiError> {
    let desk = state.desk.lock().await;
    match desk.as_ref() {
        Some(loaded) if loaded.race_id == race_id => Ok(()),
        _ => Err(ApiError::bad("Deze wedstrijd is niet geladen")),
    }
}

async fn snapshot(state: &AppState) -> Result<Value, ApiError> {
    {
        let mut desk = state.desk.lock().await;
        if let Some(loaded) = desk.as_mut() {
            let before = loaded.engine.phase;
            loaded.engine.tick(Utc::now());
            if before != RacePhase::Finished && loaded.engine.phase == RacePhase::Finished {
                let race_id = loaded.race_id;
                let engine = loaded.engine.clone();
                drop(desk);
                state.store.save_engine(&engine).await?;
                state.store.replace_results(race_id, &engine).await?;
                state
                    .store
                    .add_race_event(race_id, Utc::now(), "Auto finish", "maximum interval")
                    .await?;
            }
        }
    }

    let events = state.store.list_events().await?;
    let desk = state.desk.lock().await;
    let Some(loaded) = desk.as_ref() else {
        return Ok(json!({
            "loaded": false,
            "events": events,
            "timing": TimingStatus::version1(),
        }));
    };
    let event = state.store.get_event(loaded.event_id).await?;
    let race = state.store.get_race(loaded.race_id).await?;
    let riders = state.store.list_riders(loaded.event_id).await?;
    let passings = state.store.list_passings(loaded.race_id).await?;
    let race_events = state.store.list_race_events(loaded.race_id).await?;
    let results = state.store.list_results(loaded.race_id).await?;
    let unknown: Vec<_> = passings
        .iter()
        .filter(|p| p.rider_id.is_none())
        .cloned()
        .collect();
    let rider_names: std::collections::HashMap<_, _> =
        loaded.engine.riders.iter().map(|r| (r.id, r.clone())).collect();
    let doorkomsten: Vec<Value> = passings
        .iter()
        .rev()
        .take(200)
        .map(|p| {
            let rider = p.rider_id.and_then(|id| rider_names.get(&id));
            json!({
                "id": p.id,
                "tijd": p.passed_at,
                "lap": p.lap_after,
                "bib": rider.map(|r| r.bib.clone()),
                "naam": rider.map(|r| r.name.clone()),
                "ronde": p.lap_after,
                "transponder": p.transponder,
                "counted": p.counted,
                "reden": p.ignore_reason,
                "hits": p.hits,
                "strength": p.strength,
                "decoder": p.decoder,
                "source": p.source,
            })
        })
        .collect();

    Ok(json!({
        "loaded": true,
        "events": events,
        "event": event,
        "race": race,
        "phase": loaded.engine.phase,
        "counters": loaded.engine.counters(),
        "stand": loaded.engine.stand(),
        "riders": riders,
        "race_riders": loaded.engine.riders,
        "passings": doorkomsten,
        "unknown_transponders": unknown,
        "race_events": race_events,
        "results": results,
        "timing": TimingStatus::version1(),
        "clock": clock_label(&loaded.engine),
    }))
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

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn bad(message: &str) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.to_string(),
        }
    }
}

impl From<StoreError> for ApiError {
    fn from(value: StoreError) -> Self {
        let status = match &value {
            StoreError::Message(_) => StatusCode::BAD_REQUEST,
            StoreError::Sqlx(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self {
            status,
            message: value.to_string(),
        }
    }
}

impl From<EngineError> for ApiError {
    fn from(value: EngineError) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: value.to_string(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}
