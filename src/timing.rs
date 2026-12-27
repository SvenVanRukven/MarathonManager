//! Timing inputs. The desk consumes timestamped detections. P3 is read directly;
//! the optional X2 SDK still runs in a separate process.
mod ammc;
mod p3;
mod ubidium_feed;
mod x2;

pub use p3::{P3SerialSource, P3Source};
pub use ubidium_feed::UbidiumSource;
pub use x2::X2Source;

use std::net::IpAddr;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::net::TcpStream;
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::models::PassingInput;

/// One finish-line (or later, loop) detection, independent of vendor protocol.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncomingPassing {
    pub transponder: String,
    pub time: DateTime<Utc>,
    pub hits: i32,
    pub strength: i32,
    pub decoder: String,
    pub source: PassingSourceKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PassingSourceKind {
    Simulated,
    Recorded,
    Decoder,
    Manual,
}

impl PassingSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Simulated => "simulated",
            Self::Recorded => "recorded",
            Self::Decoder => "decoder",
            Self::Manual => "manual",
        }
    }
}

/// Origin of a passing. Lap counting stays in the race engine.
pub trait PassingSource {
    fn kind(&self) -> PassingSourceKind;
    fn describe(&self) -> String;
}

#[derive(Debug, Clone)]
pub struct SimulatedSource;

impl PassingSource for SimulatedSource {
    fn kind(&self) -> PassingSourceKind {
        PassingSourceKind::Simulated
    }

    fn describe(&self) -> String {
        "Gesimuleerde doorkomsten vanaf de wedstrijdtafel".to_string()
    }
}

#[derive(Debug, Clone)]
pub struct RecordedSource {
    pub label: String,
}

impl PassingSource for RecordedSource {
    fn kind(&self) -> PassingSourceKind {
        PassingSourceKind::Recorded
    }

    fn describe(&self) -> String {
        format!(" opgenomen logfile: {}", self.label)
    }
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_LINE_BYTES: usize = 4096; // Excluding the terminating LF.
const FEED_CAPACITY: usize = 128;

/// Receive-only TCP connection to a JSON Lines bridge, not a native P3 decoder port.
#[derive(Debug, Clone)]
pub struct DecoderSource {
    pub host: String,
    pub port: u16,
}

impl Default for DecoderSource {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 5600,
        }
    }
}

impl PassingSource for DecoderSource {
    fn kind(&self) -> PassingSourceKind {
        PassingSourceKind::Decoder
    }

    fn describe(&self) -> String {
        format!("Decoderbridge {}:{} (TCP/JSONL)", self.host, self.port)
    }
}

/// TCP establishment, zero or more live detections, then a terminal reason.
/// A failed connection produces only `Closed`.
#[derive(Debug)]
pub enum DecoderEvent {
    Connected,
    Passing(PassingInput),
    NumberedPassing { input: PassingInput, id: u64 },
    Closed(String),
}

#[derive(Debug, Clone, Copy)]
pub enum FeedCommand {
    /// Ask a feed that can replay stored passings to send them again.
    History { seconds_before_now: u64 },
}

#[derive(Debug)]
pub struct DecoderFeed {
    events: mpsc::Receiver<DecoderEvent>,
    task: tokio::task::JoinHandle<()>,
    commands: Option<mpsc::Sender<FeedCommand>>,
}

impl DecoderFeed {
    fn spawn<F>(handle: &Handle, reader: impl FnOnce(mpsc::Sender<DecoderEvent>) -> F) -> Self
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        Self::spawn_with(handle, None, reader)
    }

    fn spawn_commands<F>(
        handle: &Handle,
        reader: impl FnOnce(mpsc::Sender<DecoderEvent>, mpsc::Receiver<FeedCommand>) -> F,
    ) -> Self
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let (commands, inbox) = mpsc::channel(4);
        Self::spawn_with(handle, Some(commands), move |tx| reader(tx, inbox))
    }

    fn spawn_with<F>(
        handle: &Handle,
        commands: Option<mpsc::Sender<FeedCommand>>,
        reader: impl FnOnce(mpsc::Sender<DecoderEvent>) -> F,
    ) -> Self
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let (tx, events) = mpsc::channel(FEED_CAPACITY);
        let read = reader(tx.clone());
        let task = handle.spawn(async move {
            if let Err(reason) = read.await {
                let _ = tx.send(DecoderEvent::Closed(reason)).await;
            }
        });
        Self {
            events,
            task,
            commands,
        }
    }

    /// Returns false when this feed cannot ask the source for earlier passings.
    pub fn request_history(&self, seconds_before_now: u64) -> bool {
        self.commands.as_ref().is_some_and(|commands| {
            commands
                .try_send(FeedCommand::History { seconds_before_now })
                .is_ok()
        })
    }

    pub fn can_request_history(&self) -> bool {
        self.commands.is_some()
    }

    pub fn try_recv(&mut self) -> Result<DecoderEvent, mpsc::error::TryRecvError> {
        self.events.try_recv()
    }
}

impl Drop for DecoderFeed {
    fn drop(&mut self) {
        // A detached task could otherwise wait forever on an idle bridge.
        self.task.abort();
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DecoderConnectError {
    #[error("Vul een geldige hostnaam of een IP-adres in, zonder poortnummer")]
    InvalidHost,
    #[error("Vul een poortnummer van 1 tot en met 65535 in")]
    InvalidPort,
    #[error("Poort 5403 is de P3-decoderpoort. Kies AMB · P3, of de poort van de uitvoerbridge")]
    ProbeOnly,
}

#[derive(Debug, thiserror::Error)]
pub enum DecoderProbeError {
    #[error("decoder {host}:{port} is niet bereikbaar: {source}")]
    Unreachable {
        host: String,
        port: u16,
        source: std::io::Error,
    },
}

impl DecoderSource {
    fn endpoint(&self) -> Result<(String, u16), DecoderConnectError> {
        let host = self.host.trim();
        if !valid_host(host) {
            return Err(DecoderConnectError::InvalidHost);
        }
        let port = match self.port {
            0 => return Err(DecoderConnectError::InvalidPort),
            5403 => return Err(DecoderConnectError::ProbeOnly),
            port => port,
        };
        Ok((host.to_owned(), port))
    }

    /// Validate locally; DNS, connect and reads all run on the supplied runtime.
    /// Only `DecoderEvent::Connected` confirms that TCP connected.
    pub fn connect(&self, handle: &Handle) -> Result<DecoderFeed, DecoderConnectError> {
        let (host, port) = self.endpoint()?;
        Ok(DecoderFeed::spawn(handle, |tx| async move {
            read_feed(&host, port, &tx).await
        }))
    }

    /// Separate blocking reachability check. Does not read or write any data.
    pub fn probe(&self) -> Result<(), DecoderProbeError> {
        use std::net::ToSocketAddrs;
        let socket = (self.host.trim(), self.port)
            .to_socket_addrs()
            .ok()
            .and_then(|mut addrs| addrs.next())
            .ok_or_else(|| DecoderProbeError::Unreachable {
                host: self.host.clone(),
                port: self.port,
                source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "ongeldig adres"),
            })?;
        std::net::TcpStream::connect_timeout(&socket, Duration::from_millis(800))
            .map(|_| ())
            .map_err(|source| DecoderProbeError::Unreachable {
                host: self.host.clone(),
                port: self.port,
                source,
            })
    }
}

fn valid_host(host: &str) -> bool {
    if host.contains(':') || host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return host.parse::<IpAddr>().is_ok();
    }
    let name = host.strip_suffix('.').unwrap_or(host);
    name.len() <= 253
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

async fn read_feed(host: &str, port: u16, tx: &mpsc::Sender<DecoderEvent>) -> Result<(), String> {
    let stream = timeout(CONNECT_TIMEOUT, TcpStream::connect((host, port)))
        .await
        .map_err(|_| format!("Time-out bij verbinden met decoderbridge {host}:{port}"))?
        .map_err(|err| format!("Decoderbridge {host}:{port} is niet bereikbaar: {err}"))?;
    let mut reader = BufReader::new(stream);
    let mut line = Vec::with_capacity(MAX_LINE_BYTES + 1);
    let mut number = 0_u64;
    let mut event = DecoderEvent::Connected;
    // A slow desk must slow down the socket reader, never lose or reorder a passing.
    while tx.send(event).await.is_ok() {
        number += 1;
        line.clear();
        // Cap each read even if the bridge never sends a line ending.
        let len = (&mut reader)
            .take((MAX_LINE_BYTES + 1) as u64)
            .read_until(b'\n', &mut line)
            .await
            .map_err(|err| format!("Leesfout bij decoderregel {number}: {err}"))?;
        if len == 0 {
            return Err("De decoderbridge heeft de verbinding gesloten (EOF)".into());
        }
        if !line.ends_with(b"\n") {
            return Err(if len > MAX_LINE_BYTES {
                format!("Decoderregel {number} is langer dan {MAX_LINE_BYTES} bytes")
            } else {
                format!("Decoderregel {number} is onvolledig (EOF zonder regeleinde)")
            });
        }
        let input = parse_passing(&line).map_err(|err| format!("Decoderregel {number}: {err}"))?;
        event = DecoderEvent::Passing(input);
    }
    Ok(())
}

fn parse_passing(line: &[u8]) -> Result<PassingInput, &'static str> {
    // Stricter than log replay: no offset_ms, implicit desk time or source override.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct LivePassing {
        transponder: String,
        time: String,
        #[serde(default)]
        hits: i32,
        #[serde(default)]
        strength: i32,
        #[serde(default)]
        decoder: String,
    }

    if !line.trim_ascii_start().starts_with(b"{") {
        return Err("verwacht één JSON-object per regel");
    }
    let raw: LivePassing = serde_json::from_slice(line)
        .map_err(|_| "ongeldig JSON-object: gebruik transponder en time, geen offset_ms")?;
    let chip = raw.transponder.trim();
    if chip.is_empty() {
        return Err("transponder mag niet leeg zijn");
    }
    let time = DateTime::parse_from_rfc3339(&raw.time)
        .map_err(|_| "time moet een RFC3339-tijdstip met tijdzone zijn")?;
    Ok(PassingInput {
        transponder: chip.to_owned(),
        time: Some(time.to_utc()),
        offset_ms: None,
        hits: raw.hits,
        strength: raw.strength,
        decoder: if raw.decoder.is_empty() {
            "finish".into()
        } else {
            raw.decoder
        },
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct TimingStatus {
    pub decoder_host: String,
    pub decoder_port: u16,
    pub decoder_connected: bool,
    pub decoder_note: String,
    pub sources: Vec<String>,
}

impl Default for TimingStatus {
    /// Initial desk defaults only. Connection state comes from the active feed.
    fn default() -> Self {
        let decoder = DecoderSource::default();
        Self {
            decoder_host: decoder.host.clone(),
            decoder_port: decoder.port,
            decoder_connected: false,
            decoder_note: decoder.describe(),
            sources: vec![
                SimulatedSource.describe(),
                "Opgenomen logfile (JSON met transponder en tijd of offset_ms)".to_string(),
                decoder.describe(),
                "AMB via AMM Converter (WebSocket)".into(),
                "AMB/MYLAPS P3 via TCP of serieel".into(),
                "MYLAPS X2 via SDK-lezer".into(),
                "RACE RESULT Ubidium (gRPC/TLS)".into(),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;
    use tokio::net::{TcpListener, TcpSocket};
    use tokio::sync::mpsc::error::TryRecvError;

    const WAIT: Duration = Duration::from_secs(3);
    const TRACE: &str = include_str!("../samples/decoder.jsonl");

    fn local(port: u16) -> DecoderSource {
        DecoderSource {
            host: "127.0.0.1".into(),
            port,
        }
    }

    async fn next(feed: &mut DecoderFeed) -> DecoderEvent {
        timeout(WAIT, feed.events.recv()).await.unwrap().unwrap()
    }

    async fn bridge() -> (TcpStream, DecoderFeed) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let source = local(listener.local_addr().unwrap().port());
        let mut feed = source.connect(&Handle::current()).unwrap();
        let (socket, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
        assert!(matches!(next(&mut feed).await, DecoderEvent::Connected));
        assert!(matches!(feed.try_recv(), Err(TryRecvError::Empty)));
        (socket, feed)
    }

    #[test]
    fn validates_the_bridge_address_before_spawning() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        assert_eq!(DecoderSource::default().port, 5600);
        assert_eq!(DecoderSource::default().kind(), PassingSourceKind::Decoder);
        assert!(!TimingStatus::default().decoder_connected);
        for host in [" ", "host:5403", "tcp://host", "bad host", "127.0.0.999"] {
            let source = DecoderSource {
                host: host.into(),
                port: 5600,
            };
            assert!(source.connect(runtime.handle()).is_err());
        }
        assert!(local(0).connect(runtime.handle()).is_err());
        let err = local(5403).connect(runtime.handle()).unwrap_err();
        assert!(err.to_string().contains("5403"));
    }

    #[test]
    fn probe_only_checks_tcp_reachability() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        local(listener.local_addr().unwrap().port())
            .probe()
            .unwrap();
    }

    #[tokio::test]
    async fn failed_connection_only_reports_closed() {
        // Reserve the port without listening so no other process can claim it.
        let socket = TcpSocket::new_v4().unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let source = local(socket.local_addr().unwrap().port());
        let mut feed = source.connect(&Handle::current()).unwrap();
        assert!(matches!(next(&mut feed).await, DecoderEvent::Closed(_)));
    }

    #[tokio::test]
    async fn reads_split_and_coalesced_passings_in_order_then_reports_eof() {
        let (mut socket, mut feed) = bridge().await;
        let (prefix, rest) = TRACE.as_bytes().split_at(16);
        socket.write_all(prefix).await.unwrap();
        socket.write_all(rest).await.unwrap();
        socket.shutdown().await.unwrap();

        let DecoderEvent::Passing(first) = next(&mut feed).await else {
            panic!("missing first passing");
        };
        assert_eq!(first.transponder, "1001");
        assert_eq!((first.hits, first.strength), (12, 88));
        assert_eq!(first.time.unwrap().timestamp_subsec_millis(), 125);
        assert_eq!(first.offset_ms, None);
        let DecoderEvent::Passing(second) = next(&mut feed).await else {
            panic!("missing second passing");
        };
        assert_eq!(second.transponder, "1002");
        assert_eq!(
            second.time.unwrap().to_rfc3339(),
            "2026-12-25T14:00:32.200+00:00"
        );
        assert_eq!((second.hits, second.strength), (0, 0));
        assert_eq!(second.decoder, "finish");
        assert!(matches!(next(&mut feed).await, DecoderEvent::Closed(s) if s.contains("EOF")));
        assert!(matches!(feed.try_recv(), Err(TryRecvError::Disconnected)));
    }

    #[tokio::test]
    async fn a_burst_larger_than_the_queue_does_not_drop_passings() {
        let (mut socket, mut feed) = bridge().await;
        for i in 0..=FEED_CAPACITY {
            let line = format!("{{\"transponder\":\"{i}\",\"time\":\"2026-12-25T14:00:00Z\"}}\r\n");
            socket.write_all(line.as_bytes()).await.unwrap();
        }
        socket.shutdown().await.unwrap();
        for i in 0..=FEED_CAPACITY {
            assert!(
                matches!(next(&mut feed).await, DecoderEvent::Passing(p) if p.transponder == i.to_string())
            );
        }
        assert!(matches!(next(&mut feed).await, DecoderEvent::Closed(_)));
    }

    #[test]
    fn live_data_requires_a_chip_and_absolute_time() {
        for invalid in [
            r#"{"transponder":"  ","time":"2026-12-25T14:00:00Z"}"#,
            r#"{"transponder":"1001"}"#,
            r#"{"transponder":"1001","time":"2026-12-25T14:00:00"}"#,
            r#"{"transponder":"1001","time":"2026-12-25T14:00:00Z","offset_ms":0}"#,
            r#"{"transponder":"1001","time":"2026-12-25T14:00:00Z","source":"recorded"}"#,
        ] {
            assert!(parse_passing(invalid.as_bytes()).is_err(), "{invalid}");
        }
    }

    #[tokio::test]
    async fn malformed_partial_and_oversized_lines_stop_the_feed() {
        let (mut socket, mut feed) = bridge().await;
        socket
            .write_all(format!("{{oops}}\n{TRACE}").as_bytes())
            .await
            .unwrap();
        assert!(matches!(next(&mut feed).await, DecoderEvent::Closed(s) if s.contains("JSON")));

        let (mut socket, mut feed) = bridge().await;
        socket
            .write_all(TRACE.lines().next().unwrap().as_bytes())
            .await
            .unwrap();
        socket.shutdown().await.unwrap();
        assert!(
            matches!(next(&mut feed).await, DecoderEvent::Closed(s) if s.contains("onvolledig"))
        );

        let (mut socket, mut feed) = bridge().await;
        socket.write_all(&[b'x'; MAX_LINE_BYTES + 1]).await.unwrap();
        // No EOF or newline: the byte limit alone must stop the read.
        assert!(matches!(next(&mut feed).await, DecoderEvent::Closed(s) if s.contains("langer")));
    }

    #[tokio::test]
    async fn dropping_an_idle_feed_closes_the_socket() {
        let (mut socket, feed) = bridge().await;
        drop(feed);
        let n = timeout(WAIT, socket.read(&mut [0])).await.unwrap().unwrap();
        assert_eq!(n, 0);
    }
}
