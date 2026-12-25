//! Passing ingest.
//!
//! Version 1 accepts simulated passings from the race desk and recorded logs.
//! A live AMB/MYLAPS decoder is intentionally not connected yet. Plug one in by
//! implementing [`PassingSource`] for a decoder client and feeding the same
//! [`IncomingPassing`] values into the race desk. Do not depend on vendor DLLs.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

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
    /// Reserved for a future decoder on port 5403 or an X2 feed.
    Decoder,
}

impl PassingSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Simulated => "simulated",
            Self::Recorded => "recorded",
            Self::Decoder => "decoder",
        }
    }
}

/// Adapter boundary for timing hardware.
///
/// Version 1 ships [`SimulatedSource`] and [`RecordedSource`]. A decoder
/// implementation should open the timing feed, translate detections into
/// [`IncomingPassing`], and leave lap counting to the race engine.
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

/// Placeholder for AMB/MYLAPS decoder ingest (classically `host:5403`) and X2.
///
/// Connecting is refused in this version so the desk can run without hardware.
/// Replace [`DecoderSource::connect`] with a real client later; keep emitting
/// [`IncomingPassing`] so start, laps, and finish stay unchanged.
#[derive(Debug, Clone)]
pub struct DecoderSource {
    pub host: String,
    pub port: u16,
}

impl Default for DecoderSource {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 5403,
        }
    }
}

impl PassingSource for DecoderSource {
    fn kind(&self) -> PassingSourceKind {
        PassingSourceKind::Decoder
    }

    fn describe(&self) -> String {
        format!(
            "Decoder {}:{} (niet aangesloten in versie 1)",
            self.host, self.port
        )
    }
}

#[derive(Debug, thiserror::Error)]
#[error(
    "decoder {host}:{port} is nog niet aangesloten; gebruik gesimuleerde of opgenomen doorkomsten"
)]
pub struct DecoderNotConnected {
    pub host: String,
    pub port: u16,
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
    pub fn connect(&self) -> Result<(), DecoderNotConnected> {
        Err(DecoderNotConnected {
            host: self.host.clone(),
            port: self.port,
        })
    }

    /// Check whether something accepts TCP on the decoder address.
    /// This does not read passings. The P3 protocol is not implemented.
    pub fn probe(&self) -> Result<(), DecoderProbeError> {
        use std::net::ToSocketAddrs;
        let address = format!("{}:{}", self.host, self.port);
        let socket = address
            .to_socket_addrs()
            .ok()
            .and_then(|mut addrs| addrs.next())
            .ok_or_else(|| DecoderProbeError::Unreachable {
                host: self.host.clone(),
                port: self.port,
                source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "ongeldig adres"),
            })?;
        std::net::TcpStream::connect_timeout(&socket, std::time::Duration::from_millis(800))
            .map(|_| ())
            .map_err(|source| DecoderProbeError::Unreachable {
                host: self.host.clone(),
                port: self.port,
                source,
            })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TimingStatus {
    pub decoder_host: String,
    pub decoder_port: u16,
    pub decoder_connected: bool,
    pub decoder_note: String,
    pub sources: Vec<String>,
}

impl TimingStatus {
    pub fn version1() -> Self {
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
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoder_connect_stays_refused() {
        let decoder = DecoderSource::default();
        let err = decoder
            .connect()
            .expect_err("decoder protocol is not implemented");
        assert!(err.to_string().contains("nog niet aangesloten"));
        assert!(!TimingStatus::version1().decoder_connected);
    }

    #[test]
    fn decoder_probe_reports_a_closed_port() {
        let decoder = DecoderSource {
            host: "127.0.0.1".into(),
            port: 1,
        };
        let err = decoder.probe().expect_err("port 1 should be closed");
        assert!(err.to_string().contains("niet bereikbaar"));
    }
}
