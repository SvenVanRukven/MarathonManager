use chrono::{DateTime, NaiveDate, Utc};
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
    pub start_at_finish: bool,
    pub auto_finish: bool,
    pub auto_finish_laps_behind: i32,
    pub auto_finish_max_interval_secs: i32,
    pub duplicate_window_ms: i32,
    pub phase: String,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub next_finish_rank: i32,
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
    pub transponder: Option<String>,
    #[serde(default = "default_true")]
    pub signed_on: bool,
    #[serde(default = "default_true")]
    pub competition: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct RiderPatch {
    pub relnr: Option<String>,
    pub bib: Option<String>,
    pub name: Option<String>,
    pub club: Option<String>,
    pub transponder: Option<String>,
    pub signed_on: Option<bool>,
    pub competition: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RaceSettingsPatch {
    pub planned_laps: Option<i32>,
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
