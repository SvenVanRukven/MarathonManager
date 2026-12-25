//! Newline-delimited UTF-8 messages shared by the simulator and its client.

use std::io;
use thiserror::Error;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};

pub const CMD_GETALL: &str = "GETALL\n";
pub const CMD_PING: &str = "PING\n";
pub(super) const MAX_LINE: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passing {
    pub id: u64,
    pub transponder: String,
    /// Milliseconds from race start, independent of playback speed.
    pub time_ms: u64,
    pub hits: u32,
    pub strength: u32,
    pub decoder: String,
}

impl Passing {
    pub fn to_line(&self) -> String {
        format!(
            "PASSING;{};{};{};{};{};{}",
            self.id, self.transponder, self.time_ms, self.hits, self.strength, self.decoder
        )
    }

    pub fn parse(line: &str) -> Option<Self> {
        match parse_line(line).ok()? {
            Message::Passing(p) => Some(p),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Hello { decoder_id: String },
    Passing(Passing),
    Pong,
    End,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ParseError {
    #[error("empty line")]
    Empty,
    #[error("unknown message: {0}")]
    Unknown(String),
    #[error("malformed {kind}: {line}")]
    Malformed { kind: &'static str, line: String },
}

pub(super) fn valid_field(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.trim() == value
        && !value.contains(';')
        && !value.chars().any(char::is_control)
}

pub fn parse_line(line: &str) -> Result<Message, ParseError> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.trim().is_empty() {
        return Err(ParseError::Empty);
    }
    let bad = |kind| ParseError::Malformed {
        kind,
        line: line.into(),
    };
    let fields: Vec<_> = line.splitn(8, ';').collect();
    match fields.as_slice() {
        ["HELLO", id] if valid_field(id) => Ok(Message::Hello {
            decoder_id: (*id).into(),
        }),
        ["PONG"] => Ok(Message::Pong),
        ["END"] => Ok(Message::End),
        ["PASSING", id, tag, time, hits, strength, decoder]
            if valid_field(tag) && valid_field(decoder) =>
        {
            let invalid = |_| bad("PASSING");
            Ok(Message::Passing(Passing {
                id: id.parse().map_err(invalid)?,
                transponder: (*tag).into(),
                time_ms: time.parse().map_err(invalid)?,
                hits: hits.parse().map_err(invalid)?,
                strength: strength.parse().map_err(invalid)?,
                decoder: (*decoder).into(),
            }))
        }
        ["HELLO", ..] => Err(bad("HELLO")),
        ["PASSING", ..] => Err(bad("PASSING")),
        ["PONG", ..] => Err(bad("PONG")),
        ["END", ..] => Err(bad("END")),
        _ => Err(ParseError::Unknown(fields[0].into())),
    }
}

// Keep partial bytes across select! cancellations. Limit the read itself, not
// just the resulting string, so even an unterminated frame stays bounded.
pub(super) async fn read_line(
    reader: &mut (impl AsyncBufRead + Unpin),
    partial: &mut Vec<u8>,
) -> io::Result<String> {
    let mut limited = reader.take((MAX_LINE - partial.len()) as u64);
    if limited.read_until(b'\n', partial).await? == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "connection closed",
        ));
    }
    if partial.pop() != Some(b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "overlong or incomplete line",
        ));
    }
    if partial.last() == Some(&b'\r') {
        partial.pop();
    }
    String::from_utf8(std::mem::take(partial))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}
