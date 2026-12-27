use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventRecord {
    pub id: Uuid,
    pub name: String,
    pub venue: String,
    pub event_date: Option<NaiveDate>,
    pub created_at: DateTime<Utc>,
    pub synced_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiderRecord {
    pub id: Uuid,
    pub event_id: Uuid,
    pub relnr: String,
    pub bib: String,
    pub name: String,
    pub club: String,
    #[serde(default)]
    pub category: String,
    pub transponder: Option<String>,
    pub signed_on: bool,
    pub competition: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaceRecord {
    pub id: Uuid,
    pub event_id: Uuid,
    pub name: String,
    pub planned_laps: i32,
    #[serde(default = "default_lap_length")]
    pub lap_length_m: i32,
    pub start_at_finish: bool,
    pub auto_finish: bool,
    pub auto_finish_laps_behind: i32,
    pub auto_finish_max_interval_secs: i32,
    pub duplicate_window_ms: i32,
    pub phase: String,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    /// Alternating pause/resume instants. A final unpaired pause stops the clock.
    #[serde(default)]
    pub pause_times: Vec<DateTime<Utc>>,
    pub next_finish_rank: i32,
}

fn default_lap_length() -> i32 {
    400
}

impl RaceRecord {
    /// The desk clock, including a finish in a replay ahead of wall-clock time.
    pub fn elapsed_ms(&self, now: DateTime<Utc>) -> i64 {
        let Some(start) = self.started_at else {
            return 0;
        };
        // A replay may put the latest pause/resume ahead of the PC clock.
        // Only the display clock has this floor; historical rider times do not.
        let end = self
            .finished_at
            .unwrap_or_else(|| match self.pause_times.last() {
                Some(&last) if self.pause_times.len() % 2 == 1 => last,
                Some(&last) => now.max(last),
                None => now,
            });
        racing_time(start, end, &self.pause_times)
            .num_milliseconds()
            .max(0)
    }
}

/// Subtract only pauses overlapping this interval. Raw chip and finish timestamps
/// stay in UTC; a later pause must never shorten a previously completed lap.
pub(crate) fn racing_time(
    from: DateTime<Utc>,
    until: DateTime<Utc>,
    pause_times: &[DateTime<Utc>],
) -> Duration {
    let mut elapsed = until - from;
    for pause in pause_times.chunks(2) {
        let start = pause[0].max(from);
        let end = pause.get(1).copied().unwrap_or(until).min(until);
        if end > start {
            elapsed -= end - start;
        }
    }
    elapsed
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sprint {
    pub round: i32,
    pub lap: i32,
    pub bibs: Vec<String>,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PassingRecord {
    pub id: i64,
    pub race_id: Uuid,
    pub rider_id: Option<Uuid>,
    pub transponder: String,
    pub passed_at: DateTime<Utc>,
    pub hits: i32,
    pub strength: i32,
    pub decoder: String,
    pub source: String,
    pub counted: bool,
    pub ignore_reason: Option<String>,
    pub lap_after: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaceEventRecord {
    pub id: i64,
    pub race_id: Uuid,
    pub at: DateTime<Utc>,
    pub event_type: String,
    pub session_nr: i32,
    pub group_nr: i32,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResultRecord {
    pub id: Uuid,
    pub race_id: Uuid,
    pub rider_id: Uuid,
    pub rank: Option<i32>,
    pub laps: i32,
    pub time_ms: Option<i64>,
    pub status: String,
    pub voor: String,
    pub kop: String,
    pub interval: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CentralRider {
    pub relnr: String,
    pub name: String,
    pub club: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CentralResultRow {
    pub event_name: String,
    pub venue: String,
    pub event_date: Option<NaiveDate>,
    pub race_name: String,
    pub relnr: String,
    pub bib: String,
    pub rider_name: String,
    pub rank: Option<i32>,
    pub laps: i32,
    pub time_ms: Option<i64>,
    pub status: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewEvent {
    pub name: String,
    #[serde(default)]
    pub venue: String,
    pub event_date: Option<NaiveDate>,
    #[serde(default = "default_laps")]
    pub planned_laps: i32,
    #[serde(default = "default_race_name")]
    pub race_name: String,
}

fn default_laps() -> i32 {
    10
}

fn default_race_name() -> String {
    "Wedstrijd 1".to_string()
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewRider {
    pub relnr: String,
    pub bib: String,
    pub name: String,
    #[serde(default)]
    pub club: String,
    #[serde(default)]
    pub category: String,
    pub transponder: Option<String>,
    #[serde(default = "default_true")]
    pub signed_on: bool,
    #[serde(default = "default_true")]
    pub competition: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RiderPatch {
    pub relnr: Option<String>,
    pub bib: Option<String>,
    pub name: Option<String>,
    pub club: Option<String>,
    pub category: Option<String>,
    pub transponder: Option<String>,
    pub signed_on: Option<bool>,
    pub competition: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RaceSettingsPatch {
    pub planned_laps: Option<i32>,
    pub lap_length_m: Option<i32>,
    pub start_at_finish: Option<bool>,
    pub auto_finish: Option<bool>,
    pub auto_finish_laps_behind: Option<i32>,
    pub auto_finish_max_interval_secs: Option<i32>,
    pub duplicate_window_ms: Option<i32>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PassingInput {
    pub transponder: String,
    pub time: Option<DateTime<Utc>>,
    pub offset_ms: Option<i64>,
    #[serde(default)]
    pub hits: i32,
    #[serde(default)]
    pub strength: i32,
    #[serde(default = "default_decoder")]
    pub decoder: String,
}

fn default_decoder() -> String {
    "finish".to_string()
}

#[derive(Debug, Clone, Deserialize)]
pub struct RecordedLog {
    #[serde(default)]
    pub passings: Vec<PassingInput>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RiderAction {
    pub rider_id: Uuid,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PremieAction {
    #[serde(default = "default_premie")]
    pub aantal: i32,
}

fn default_premie() -> i32 {
    3
}

#[derive(Debug, Clone, Deserialize)]
pub struct PullRider {
    pub relnr: String,
    pub bib: String,
    pub transponder: Option<String>,
}
