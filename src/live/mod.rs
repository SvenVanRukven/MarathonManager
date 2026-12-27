//! Live Marathon publication with the project URL and publishable key.
//! Changes are coalesced while offline. Local timing never awaits the network.
mod api;
mod snapshot;
#[cfg(test)]
mod tests;

use std::sync::OnceLock;
use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio::{runtime::Handle, sync::watch, task::JoinHandle, time::sleep};
use uuid::Uuid;

use crate::desk::DeskView;
pub use api::{Board, Error, Venue};
pub use snapshot::{average_kmh, Snapshot};

/// Built-in Live Marathon project. The desk does not ask for these values.
/// The repository stores them scrambled. The desk unscrambles them at startup.
const SCRAMBLE: &[u8] = &[
    0x5a, 0xc3, 0x17, 0x8e, 0x41, 0xb6, 0x2d, 0xf0, 0x69, 0x1c, 0xa4, 0x73,
];
const PROJECT_URL_SCRAMBLED: &[u8] = &[
    0x32, 0xb7, 0x63, 0xfe, 0x32, 0x8c, 0x02, 0xdf, 0x01, 0x73, 0xc3, 0x19, 0x36, 0xb3, 0x78, 0xeb,
    0x2b, 0xd3, 0x57, 0x9b, 0x0a, 0x6d, 0xd0, 0x1d, 0x30, 0xb7, 0x7d, 0xf9, 0x6f, 0xc5, 0x58, 0x80,
    0x08, 0x7e, 0xc5, 0x00, 0x3f, 0xed, 0x74, 0xe1,
];
const PUBLISHABLE_KEY_SCRAMBLED: &[u8] = &[
    0x29, 0xa1, 0x48, 0xfe, 0x34, 0xd4, 0x41, 0x99, 0x1a, 0x74, 0xc5, 0x11, 0x36, 0xa6, 0x48, 0xea,
    0x10, 0xc3, 0x63, 0x82, 0x18, 0x2b, 0xd4, 0x18, 0x1f, 0x95, 0x7a, 0xc0, 0x00, 0xd2, 0x1b, 0x82,
    0x24, 0x48, 0x97, 0x34, 0x1b, 0x9c, 0x67, 0xdd, 0x02, 0xc1, 0x59, 0xdd, 0x0c, 0x6f,
];

pub fn project_url() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| unscramble(PROJECT_URL_SCRAMBLED))
}

pub fn publishable_key() -> &'static str {
    static KEY: OnceLock<String> = OnceLock::new();
    KEY.get_or_init(|| unscramble(PUBLISHABLE_KEY_SCRAMBLED))
}

fn unscramble(data: &[u8]) -> String {
    let bytes: Vec<u8> = data
        .iter()
        .enumerate()
        .map(|(index, byte)| byte ^ SCRAMBLE[index % SCRAMBLE.len()])
        .collect();
    String::from_utf8(bytes).expect("scrambled live settings")
}

/// Match the event's baan to one registered live venue, by name or slug.
pub fn venue_index(venues: &[Venue], event_venue: &str) -> Result<usize, String> {
    let needle = event_venue.trim();
    if needle.is_empty() {
        return Err("Het evenement heeft geen baan.".into());
    }
    let matches: Vec<usize> = venues
        .iter()
        .enumerate()
        .filter(|(_, venue)| {
            venue.name.eq_ignore_ascii_case(needle) || venue.slug.eq_ignore_ascii_case(needle)
        })
        .map(|(index, _)| index)
        .collect();
    match matches.as_slice() {
        [index] => Ok(*index),
        [] => Err(format!(
            "Geen live-baan voor {needle}. Gebruik dezelfde baannaam als in het live-project."
        )),
        _ => Err(format!("Meer dan één live-baan past bij {needle}.")),
    }
}

#[derive(Clone)]
pub enum Status {
    Sending,
    Confirmed { revision: i64, at: DateTime<Utc> },
    Reconnecting { delay: u64 },
    Failed(String),
    Hidden,
}

pub struct Publisher {
    pub venue: Venue,
    pub race_id: Uuid,
    pub names: bool,
    tx: watch::Sender<Option<Snapshot>>,
    state: watch::Receiver<Status>,
    worker: JoinHandle<()>,
}

impl Publisher {
    pub fn start(
        runtime: &Handle,
        board: Board,
        venue_index: usize,
        names: bool,
        view: &DeskView,
    ) -> Result<Self, Error> {
        let venue = board
            .venues
            .get(venue_index)
            .cloned()
            .ok_or(Error::Stop("Kies een baan."))?;
        let names = names && venue.allow_names;
        let first = Snapshot::from_view(view, names, Utc::now())
            .ok_or(Error::Stop("Laad eerst de wedstrijd die je wilt delen."))?;
        let race_id = first.race_id;
        let (tx, rx) = watch::channel(Some(first));
        let (state_tx, state) = watch::channel(Status::Sending);
        let worker = runtime.spawn(publish(board, venue.clone(), rx, state_tx));
        Ok(Self {
            venue,
            race_id,
            names,
            tx,
            state,
            worker,
        })
    }

    pub fn update(&self, view: &DeskView) {
        if view.race.as_ref().map(|r| r.id) != Some(self.race_id) || self.hiding() {
            return;
        }
        if let Some(snapshot) = Snapshot::from_view(view, self.names, Utc::now()) {
            self.tx.send_replace(Some(snapshot));
        }
    }

    /// Clearing a public board is itself an acknowledged revision. Never
    /// report it as hidden just because the network task was stopped.
    pub fn hide(&self) {
        self.tx.send_replace(None);
    }

    pub fn hiding(&self) -> bool {
        self.tx.borrow().is_none()
    }

    pub fn status(&self) -> Status {
        self.state.borrow().clone()
    }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

async fn publish(
    mut board: Board,
    venue: Venue,
    mut changes: watch::Receiver<Option<Snapshot>>,
    state: watch::Sender<Status>,
) {
    let mut revision = venue.revision;
    loop {
        // Only one request is in flight. After an uncertain response retry
        // the exact same request ID and content, then send the newest state.
        let mut pending = changes.borrow_and_update().clone();
        let id = Uuid::new_v4();
        if let Some(snapshot) = pending.as_mut() {
            snapshot.heartbeat(Utc::now());
        }
        let mut delay = 1;
        loop {
            match board
                .write(&venue.slug, revision, id, pending.as_ref())
                .await
            {
                Ok(next) => {
                    revision = next;
                    break;
                }
                Err(Error::Retry) => {
                    state.send_replace(Status::Reconnecting { delay });
                    sleep(Duration::from_secs(delay)).await;
                    delay = (delay * 2).min(30);
                }
                Err(error) => {
                    state.send_replace(Status::Failed(error.to_string()));
                    return;
                }
            }
        }
        let Some(snapshot) = pending else {
            state.send_replace(Status::Hidden);
            return;
        };
        state.send_replace(Status::Confirmed {
            revision,
            at: Utc::now(),
        });
        tokio::select! {
            update = changes.changed() => {
                if update.is_err() { return; }
                // Combine the pack's detections into at most four writes a second.
                sleep(Duration::from_millis(250)).await;
            }
            _ = sleep(Duration::from_secs(15)), if snapshot.phase != "finished" => {}
        }
    }
}
