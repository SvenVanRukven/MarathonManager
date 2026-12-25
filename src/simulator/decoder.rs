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

#[must_use = "dropping the handle stops the simulator"]
pub struct SimDecoderHandle {
    pub addr: SocketAddr,
    shared: Arc<Shared>,
    stop: oneshot::Sender<()>,
    playback: Option<(Instant, f64)>,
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
        let playback = (!scheduled.is_empty()).then_some((start, speed));
        if let Some(last) = scheduled.last() {
            // Absolute deadlines avoid accumulating scheduler delay over many laps.
            let deadline = move |ms: u64| {
                Duration::try_from_secs_f64(ms as f64 / 1000.0 / speed)
                    .ok()
                    .and_then(|delay| start.checked_add(delay))
                    .ok_or_else(|| {
                        io::Error::new(ErrorKind::InvalidInput, "playback duration out of range")
                    })
            };
            deadline(last.time_ms)?;
            let state = shared.clone();
            tasks.spawn(async move {
                for p in scheduled {
                    sleep_until(deadline(p.time_ms)?).await;
                    state.publish(p);
                }
                Ok(())
            });
        }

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
            .map(|(start, speed)| (start.elapsed().as_secs_f64() * speed * 1000.) as i64)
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
