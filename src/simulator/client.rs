use super::protocol::{parse_line, read_line, Message, Passing, CMD_GETALL, CMD_PING};
use anyhow::{bail, Context, Result};
use std::collections::HashSet;
use std::time::Duration;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{
    interval_at, sleep, sleep_until, timeout, timeout_at, Instant, MissedTickBehavior,
};

#[derive(Clone, Debug)]
pub struct DecoderConfig {
    pub host: String,
    pub port: u16,
    pub connect_timeout: Duration,
    pub ping_interval: Duration,
    /// Maximum silence, including waiting for HELLO or PONG.
    pub idle_timeout: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
    /// Request history after each successful greeting, including reconnects.
    pub fetch_all_on_connect: bool,
}

impl Default for DecoderConfig {
    fn default() -> Self {
        Self {
            host: "localhost".into(),
            port: 5601,
            connect_timeout: Duration::from_secs(3),
            ping_interval: Duration::from_secs(5),
            idle_timeout: Duration::from_secs(15),
            backoff_min: Duration::from_millis(250),
            backoff_max: Duration::from_secs(10),
            fetch_all_on_connect: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecoderEvent {
    Connecting,
    Connected {
        decoder_id: String,
    },
    Disconnected {
        reason: String,
    },
    Passing(Passing),
    /// Number of previously unseen passings delivered during this replay.
    ReplayComplete {
        count: usize,
    },
    BadLine(String),
}

pub struct DecoderClient;

#[must_use = "dropping the handle stops the client"]
pub struct DecoderHandle {
    fetch: mpsc::Sender<()>,
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl DecoderClient {
    /// Spawn on the current Tokio runtime. A slow UI applies backpressure
    /// instead of losing passings or growing an unbounded event queue.
    pub fn spawn(cfg: DecoderConfig) -> (DecoderHandle, mpsc::Receiver<DecoderEvent>) {
        let (events, rx) = mpsc::channel(256);
        let (fetch, requests) = mpsc::channel(1);
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            // Dropping the sender also resolves `stopped`, even during a
            // connect, a blocked event send, or a long reconnect delay.
            tokio::select! {
                biased;
                _ = stopped => {}
                _ = events.closed() => {}
                _ = run(cfg, &events, requests) => {}
            }
        });
        (DecoderHandle { fetch, stop, task }, rx)
    }
}

impl DecoderHandle {
    /// Queue one GETALL without blocking the UI. Pending requests coalesce.
    pub fn fetch_all(&self) {
        let _ = self.fetch.try_send(());
    }

    pub async fn shutdown(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
    }
}

async fn run(
    mut cfg: DecoderConfig,
    events: &mpsc::Sender<DecoderEvent>,
    mut requests: mpsc::Receiver<()>,
) -> Result<()> {
    // Reject neither a zero timer nor an overflowing deadline by panicking.
    for timer in [
        &mut cfg.connect_timeout,
        &mut cfg.ping_interval,
        &mut cfg.idle_timeout,
        &mut cfg.backoff_min,
        &mut cfg.backoff_max,
    ] {
        *timer = (*timer).clamp(Duration::from_millis(10), Duration::from_secs(86_400));
    }
    cfg.backoff_max = cfg.backoff_max.max(cfg.backoff_min);
    let mut backoff = cfg.backoff_min;
    let mut seen = HashSet::new();
    loop {
        events.send(DecoderEvent::Connecting).await?;
        let Err(error) = session(&cfg, events, &mut requests, &mut seen, &mut backoff).await else {
            return Ok(());
        };
        events
            .send(DecoderEvent::Disconnected {
                reason: error.to_string(),
            })
            .await?;
        sleep(backoff).await;
        backoff = backoff.saturating_mul(2).min(cfg.backoff_max);
    }
}

async fn session(
    cfg: &DecoderConfig,
    events: &mpsc::Sender<DecoderEvent>,
    requests: &mut mpsc::Receiver<()>,
    seen: &mut HashSet<(String, u64)>,
    backoff: &mut Duration,
) -> Result<()> {
    let socket = timeout(
        cfg.connect_timeout,
        TcpStream::connect((cfg.host.as_str(), cfg.port)),
    )
    .await
    .context("connect timeout")??;
    let (rd, mut wr) = socket.into_split();
    let mut reader = BufReader::new(rd);
    let mut partial = Vec::new();
    let greeting = timeout(cfg.idle_timeout, read_line(&mut reader, &mut partial))
        .await
        .context("HELLO timeout")??;
    let Ok(Message::Hello { decoder_id }) = parse_line(&greeting) else {
        events.send(DecoderEvent::BadLine(greeting)).await?;
        bail!("expected HELLO");
    };
    *backoff = cfg.backoff_min;
    events
        .send(DecoderEvent::Connected {
            decoder_id: decoder_id.clone(),
        })
        .await?;

    let mut replay_count = None;
    if requests.try_recv().is_ok() || cfg.fetch_all_on_connect {
        wr.write_all(CMD_GETALL.as_bytes()).await?;
        replay_count = Some(0);
    }
    let mut ping = interval_at(Instant::now() + cfg.ping_interval, cfg.ping_interval);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut idle = Instant::now() + cfg.idle_timeout;
    loop {
        let command = tokio::select! {
            _ = sleep_until(idle) => bail!("idle timeout"),
            _ = ping.tick() => CMD_PING,
            request = requests.recv(), if replay_count.is_none() => {
                if request.is_none() { return Ok(()); }
                replay_count = Some(0);
                CMD_GETALL
            }
            line = read_line(&mut reader, &mut partial) => {
                let line = line?;
                match parse_line(&line) {
                    Ok(Message::Passing(p)) if p.decoder == decoder_id => {
                        if seen.insert((p.decoder.clone(), p.id)) {
                            if let Some(count) = &mut replay_count { *count += 1; }
                            events.send(DecoderEvent::Passing(p)).await?;
                        }
                    }
                    Ok(Message::End) if replay_count.is_some() => {
                        let count = replay_count.take().unwrap();
                        events.send(DecoderEvent::ReplayComplete { count }).await?;
                    }
                    Ok(Message::Pong) => {}
                    _ => events.send(DecoderEvent::BadLine(line)).await?,
                }
                idle = Instant::now() + cfg.idle_timeout;
                continue;
            }
        };
        timeout_at(idle, wr.write_all(command.as_bytes()))
            .await
            .context("write timeout")??;
    }
}
