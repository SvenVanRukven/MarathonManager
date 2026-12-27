pub use super::protocol::Passing;
use super::protocol::{read_line, valid_field};
use super::Scenario;
use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::{sleep_until, Duration, Instant};

pub struct SimDecoder {
    /// Used for both the greeting and every passing, including scenario data.
    pub decoder_id: String,
    /// Zero lets the OS choose an available loopback port.
    pub port: u16,
    /// Zero preloads history for GETALL. Positive speeds scale wall time only.
    pub speed: f64,
    pub scenario: Option<Scenario>,
}

impl Default for SimDecoder {
    fn default() -> Self {
        Self {
            decoder_id: "SIM1".into(),
            port: 0,
            speed: 0.0,
            scenario: None,
        }
    }
}

struct Shared {
    decoder_id: String,
    history: Mutex<Vec<Passing>>,
    // Signal just the length: even a slow client can catch up from history.
    available: watch::Sender<usize>,
}

impl Shared {
    fn publish(&self, mut passing: Passing) -> Passing {
        // Timed playback and manual injection share one ID sequence.
        let mut history = self.history.lock().unwrap();
        passing.id = history.len() as u64 + 1;
        history.push(passing.clone());
        self.available.send_replace(history.len());
        passing
    }
}

/// Race time advances from `race_ms` at `speed` after wall instant `at`.
/// A speed change reanchors here so the race clock does not jump.
struct PlaybackClock {
    race_ms: f64,
    at: Instant,
    speed: f64,
}

impl PlaybackClock {
    fn race_at(&self, now: Instant) -> f64 {
        self.race_ms + now.saturating_duration_since(self.at).as_secs_f64() * self.speed * 1000.0
    }

    fn set_speed(&mut self, speed: f64, now: Instant) {
        self.race_ms = self.race_at(now);
        self.at = now;
        self.speed = speed;
    }
}

struct Playback {
    clock: Mutex<PlaybackClock>,
    speed: watch::Sender<f64>,
    last_ms: u64,
}

impl Playback {
    fn race_ms(&self) -> f64 {
        self.clock.lock().unwrap().race_at(Instant::now())
    }

    fn speed(&self) -> f64 {
        self.clock.lock().unwrap().speed
    }
}

#[must_use = "dropping the handle stops the simulator"]
pub struct SimDecoderHandle {
    pub addr: SocketAddr,
    shared: Arc<Shared>,
    stop: oneshot::Sender<()>,
    playback: Option<Arc<Playback>>,
}

fn positive_speed(speed: f64) -> io::Result<()> {
    if speed.is_finite() && speed > 0.0 {
        Ok(())
    } else {
        Err(io::Error::new(
            ErrorKind::InvalidInput,
            "speed must be finite and positive",
        ))
    }
}

fn wait_until(race_ms: f64, time_ms: u64, speed: f64) -> io::Result<Option<Duration>> {
    let remaining = time_ms as f64 - race_ms;
    if remaining <= 0.0 {
        return Ok(None);
    }
    Duration::try_from_secs_f64(remaining / 1000.0 / speed)
        .map(Some)
        .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "playback duration out of range"))
}

impl SimDecoder {
    pub async fn start(self) -> io::Result<SimDecoderHandle> {
        let speed = self.speed;
        if !speed.is_finite() || speed < 0.0 {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "speed must be finite and nonnegative",
            ));
        }
        if !valid_field(&self.decoder_id) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "invalid decoder ID",
            ));
        }
        let mut history = Vec::new();
        if let Some(mut scenario) = self.scenario {
            if scenario
                .riders
                .iter()
                .any(|r| !valid_field(&r.transponder) || r.lap_ms == 0)
            {
                return Err(io::Error::new(
                    ErrorKind::InvalidInput,
                    "invalid rider or lap time",
                ));
            }
            scenario.decoder_id.clone_from(&self.decoder_id);
            history = scenario.generate();
        }
        let scheduled = if speed > 0.0 {
            std::mem::take(&mut history)
        } else {
            Vec::new()
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, self.port)).await?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Shared {
            decoder_id: self.decoder_id,
            available: watch::channel(history.len()).0,
            history: Mutex::new(history),
        });

        let mut tasks = JoinSet::new();
        let start = Instant::now();
        let playback = if scheduled.is_empty() {
            None
        } else {
            if let Some(last) = scheduled.last() {
                wait_until(0.0, last.time_ms, speed)?;
            }
            let last_ms = scheduled.last().map(|passing| passing.time_ms).unwrap_or(0);
            let playback = Arc::new(Playback {
                clock: Mutex::new(PlaybackClock {
                    race_ms: 0.0,
                    at: start,
                    speed,
                }),
                speed: watch::channel(speed).0,
                last_ms,
            });
            let state = shared.clone();
            let timeline = playback.clone();
            tasks.spawn(async move {
                let mut changed = timeline.speed.subscribe();
                let mut next = 0;
                while next < scheduled.len() {
                    let time_ms = scheduled[next].time_ms;
                    loop {
                        let race_ms = timeline.race_ms();
                        let speed = timeline.speed();
                        let Some(wait) = wait_until(race_ms, time_ms, speed)? else {
                            break;
                        };
                        let deadline = Instant::now().checked_add(wait).ok_or_else(|| {
                            io::Error::new(
                                ErrorKind::InvalidInput,
                                "playback duration out of range",
                            )
                        })?;
                        tokio::select! {
                            _ = sleep_until(deadline) => {}
                            changed = changed.changed() => {
                                if changed.is_err() {
                                    return Ok(());
                                }
                            }
                        }
                    }
                    let race_ms = timeline.race_ms();
                    while next < scheduled.len() && scheduled[next].time_ms as f64 <= race_ms {
                        state.publish(scheduled[next].clone());
                        next += 1;
                    }
                }
                Ok(())
            });
            Some(playback)
        };

        let (stop, mut stopped) = oneshot::channel();
        let state = shared.clone();
        tokio::spawn(async move {
            // Sending or dropping `stop` drops the listener and the entire
            // JoinSet, including clients blocked on a read or a replay write.
            loop {
                tokio::select! {
                    biased;
                    _ = &mut stopped => break,
                    _ = tasks.join_next(), if !tasks.is_empty() => {}
                    accepted = listener.accept() => {
                        let Ok((socket, _)) = accepted else { break };
                        tasks.spawn(handle_client(socket, state.clone()));
                    }
                }
            }
        });
        Ok(SimDecoderHandle {
            addr,
            shared,
            stop,
            playback,
        })
    }
}

impl SimDecoderHandle {
    /// The same monotonic timeline used to schedule the practice detections.
    /// No passing is created, and its recorded time never depends on a repaint.
    pub fn playback_ms(&self) -> Option<i64> {
        self.playback
            .as_ref()
            .map(|playback| playback.race_ms().max(0.0) as i64)
    }

    /// Current playback speed. `None` when this server only preloaded history.
    pub fn speed(&self) -> Option<f64> {
        self.playback.as_ref().map(|playback| playback.speed())
    }

    /// Change playback speed without restarting. Already published passings stay
    /// published, and the race timeline continues from the current race time.
    pub fn set_speed(&self, speed: f64) -> io::Result<()> {
        positive_speed(speed)?;
        let Some(playback) = &self.playback else {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "this simulator is not playing a timed scenario",
            ));
        };
        let race_ms = playback.race_ms();
        wait_until(race_ms, playback.last_ms, speed)?;
        playback
            .clock
            .lock()
            .unwrap()
            .set_speed(speed, Instant::now());
        playback.speed.send_replace(speed);
        Ok(())
    }

    /// Inject a live passing. Panics for an invalid protocol field.
    pub fn inject(&self, transponder: &str, time_ms: u64) -> Passing {
        assert!(valid_field(transponder), "invalid simulator transponder");
        self.shared.publish(Passing {
            id: 0,
            transponder: transponder.into(),
            time_ms,
            hits: 25,
            strength: 120,
            decoder: self.shared.decoder_id.clone(),
        })
    }

    pub fn history(&self) -> Vec<Passing> {
        self.shared.history.lock().unwrap().clone()
    }

    pub fn shutdown(self) {
        let _ = self.stop.send(());
    }
}

async fn handle_client(socket: TcpStream, state: Arc<Shared>) -> io::Result<()> {
    let (rd, mut wr) = socket.into_split();
    let mut reader = BufReader::new(rd);
    let mut partial = Vec::new();
    let mut available = state.available.subscribe();
    let mut next = *available.borrow_and_update();
    wr.write_all(format!("HELLO;{}\n", state.decoder_id).as_bytes())
        .await?;
    loop {
        let replay = tokio::select! {
            line = read_line(&mut reader, &mut partial) => match line?.as_str() {
                "GETALL" => true,
                "PING" => {
                    wr.write_all(b"PONG\n").await?;
                    continue;
                }
                _ => continue,
            },
            changed = available.changed() => {
                if changed.is_err() { return Ok(()); }
                false
            }
        };
        // Snapshot the end, not the entire history. New arrivals follow END.
        let end = *available.borrow_and_update();
        if replay {
            next = 0;
        }
        for i in next..end {
            let line = state.history.lock().unwrap()[i].to_line() + "\n";
            wr.write_all(line.as_bytes()).await?;
        }
        next = end;
        if replay {
            wr.write_all(b"END\n").await?;
        }
    }
}
