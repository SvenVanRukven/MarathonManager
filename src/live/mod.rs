//! Live Marathon publication with the project URL and publishable key.
//! Changes are coalesced while offline. Local timing never awaits the network.
mod api;
mod snapshot;
#[cfg(test)]
mod tests;

use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio::{runtime::Handle, sync::watch, task::JoinHandle, time::sleep};
use uuid::Uuid;

use crate::desk::DeskView;
pub use api::{Board, Error, Venue};
pub use snapshot::{average_kmh, Snapshot};

/// Built-in Live Marathon project. The desk does not ask for these values.
pub const PROJECT_URL: &str = "https://scrambled.invalid";
pub const PUBLISHABLE_KEY: &str = "sb_publishable_scrambled";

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
