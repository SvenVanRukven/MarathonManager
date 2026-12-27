//! Read MYLAPS/AMB P3 records directly from a decoder on TCP or serial.
//! Framing, escaping and CRC follow the publicly described P3 record layout.
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use chrono_tz::Europe::Amsterdam;
use serialport::{DataBits, FlowControl, Parity, SerialPort, StopBits};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use super::*;
use crate::models::PassingInput;

const SOR: u8 = 0x8e;
const EOR: u8 = 0x8f;
const ESC: u8 = 0x8d;
const VERSION: u8 = 0x02;
const HEADER: usize = 10;
const MAX_RECORD: usize = MAX_LINE_BYTES;
const PING_EVERY: Duration = Duration::from_secs(1);
const TOR_PASSING: u16 = 0x0001;
const TOR_RESEND: u16 = 0x0004;
const TOR_PING: u16 = 0x0020;
const FIELD_PASSING_NUMBER: u8 = 0x01;
const FIELD_TRANSPONDER: u8 = 0x03;
const FIELD_RTC_TIME: u8 = 0x04;
const FIELD_STRENGTH: u8 = 0x05;
const FIELD_HITS: u8 = 0x06;
const FIELD_TRAN_CODE: u8 = 0x0a;
const FIELD_UTC_TIME: u8 = 0x10;
const FIELD_DECODER_ID: u8 = 0x81;
const FIELD_RESEND_FROM: u8 = 0x01;
const FIELD_RESEND_UNTIL: u8 = 0x02;

/// Direct TCP client for a P3 decoder. Default port is 5403.
#[derive(Debug, Clone)]
pub struct P3Source {
    pub host: String,
    pub port: u16,
    pub rtc_utc: bool,
}

/// Direct serial client for a P3 decoder. Default speed is 9600 baud.
#[derive(Debug, Clone)]
pub struct P3SerialSource {
    pub port: String,
    pub baud: u32,
    pub rtc_utc: bool,
}

impl P3Source {
    pub fn connect(self, handle: &Handle) -> Result<DecoderFeed, String> {
        let host = self.host.trim().to_owned();
        if !valid_host(&host) {
            return Err(DecoderConnectError::InvalidHost.to_string());
        }
        if self.port == 0 {
            return Err(DecoderConnectError::InvalidPort.to_string());
        }
        Ok(DecoderFeed::spawn_commands(handle, |tx, commands| {
            self.read_tcp(host, tx, commands)
        }))
    }

    async fn read_tcp(
        self,
        host: String,
        tx: mpsc::Sender<DecoderEvent>,
        commands: mpsc::Receiver<FeedCommand>,
    ) -> Result<(), String> {
        let stream = timeout(
            CONNECT_TIMEOUT,
            TcpStream::connect((host.as_str(), self.port)),
        )
        .await
        .map_err(|_| format!("Time-out bij verbinden met P3-decoder {host}:{}", self.port))?
        .map_err(|err| format!("P3-decoder {host}:{} is niet bereikbaar: {err}", self.port))?;
        let (reader, writer) = stream.into_split();
        session(reader, writer, self.rtc_utc, tx, commands).await
    }
}

impl P3SerialSource {
    pub fn connect(self, handle: &Handle) -> Result<DecoderFeed, String> {
        let port = self.port.trim().to_owned();
        if port.is_empty() || port.len() > 120 || port.chars().any(char::is_control) {
            return Err("Vul een seriële P3-poort in, bijvoorbeeld COM3 of /dev/ttyUSB0.".into());
        }
        if !(1200..=230_400).contains(&self.baud) {
            return Err("Kies een seriële snelheid tussen 1200 en 230400 baud.".into());
        }
        Ok(DecoderFeed::spawn_commands(handle, |tx, commands| {
            self.read_serial(port, tx, commands)
        }))
    }

    async fn read_serial(
        self,
        port: String,
        tx: mpsc::Sender<DecoderEvent>,
        mut commands: mpsc::Receiver<FeedCommand>,
    ) -> Result<(), String> {
        let baud = self.baud;
        let rtc_utc = self.rtc_utc;
        let opened = tokio::task::spawn_blocking({
            let port = port.clone();
            move || open_serial(&port, baud)
        })
        .await
        .map_err(|_| "Seriële P3-verbinding is onderbroken.".to_string())??;
        let stop = Arc::new(AtomicBool::new(false));
        let (bytes_tx, mut bytes_rx) = mpsc::channel::<Result<Vec<u8>, String>>(8);
        let (write_tx, write_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let reader_stop = stop.clone();
        let writer_stop = stop.clone();
        let mut reader_port = opened
            .try_clone()
            .map_err(|err| format!("Seriële P3-poort {port} kan niet worden gedeeld: {err}"))?;
        let mut writer_port = opened;
        let reader = tokio::task::spawn_blocking(move || {
            let mut buf = [0_u8; 256];
            while !reader_stop.load(Ordering::Relaxed) {
                match reader_port.read(&mut buf) {
                    Ok(0) => {
                        let _ = bytes_tx.blocking_send(Err("Seriële P3-poort is gesloten.".into()));
                        break;
                    }
                    Ok(n) => {
                        if bytes_tx.blocking_send(Ok(buf[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                    Err(err)
                        if err.kind() == std::io::ErrorKind::TimedOut
                            || err.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(err) => {
                        let _ = bytes_tx.blocking_send(Err(format!(
                            "Lezen van de seriële P3-poort is mislukt: {err}"
                        )));
                        break;
                    }
                }
            }
        });
        let writer = tokio::task::spawn_blocking(move || {
            while !writer_stop.load(Ordering::Relaxed) {
                match write_rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(packet) => {
                        if writer_port.write_all(&packet).is_err() || writer_port.flush().is_err() {
                            break;
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        let result = serial_session(rtc_utc, &tx, &mut commands, &mut bytes_rx, &write_tx).await;
        stop.store(true, Ordering::Relaxed);
        drop(write_tx);
        let _ = reader.await;
        let _ = writer.await;
        result
    }
}

fn open_serial(port: &str, baud: u32) -> Result<Box<dyn SerialPort>, String> {
    serialport::new(port, baud)
        .data_bits(DataBits::Eight)
        .parity(Parity::None)
        .stop_bits(StopBits::One)
        .flow_control(FlowControl::None)
        .timeout(Duration::from_millis(200))
        .open()
        .map_err(|err| format!("Seriële P3-poort {port} kan niet worden geopend: {err}"))
}

async fn serial_session(
    rtc_utc: bool,
    tx: &mpsc::Sender<DecoderEvent>,
    commands: &mut mpsc::Receiver<FeedCommand>,
    bytes_rx: &mut mpsc::Receiver<Result<Vec<u8>, String>>,
    write_tx: &std::sync::mpsc::Sender<Vec<u8>>,
) -> Result<(), String> {
    write_tx
        .send(ping_record())
        .map_err(|_| "Seriële P3-poort is gesloten.".to_string())?;
    if tx.send(DecoderEvent::Connected).await.is_err() {
        return Ok(());
    }
    let mut framer = Framer::default();
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            command = commands.recv() => {
                match command {
                    Some(FeedCommand::History { .. }) => {
                        write_tx
                            .send(resend_record())
                            .map_err(|_| "Seriële P3-poort is gesloten.".to_string())?;
                    }
                    None => return Ok(()),
                }
            }
            _ = ping.tick() => {
                write_tx
                    .send(ping_record())
                    .map_err(|_| "Seriële P3-poort is gesloten.".to_string())?;
            }
            chunk = bytes_rx.recv() => {
                let Some(chunk) = chunk else {
                    return Err("Seriële P3-verbinding is gestopt.".into());
                };
                for record in framer.push(&chunk?)? {
                    if let Some(event) = record_event(&record, rtc_utc)? {
                        if tx.send(event).await.is_err() {
                            return Ok(());
                        }
                    }
                }
            }
        }
    }
}

async fn session<R, W>(
    mut reader: R,
    mut writer: W,
    rtc_utc: bool,
    tx: mpsc::Sender<DecoderEvent>,
    mut commands: mpsc::Receiver<FeedCommand>,
) -> Result<(), String>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    writer
        .write_all(&ping_record())
        .await
        .map_err(|_| "P3-decoder heeft de verbinding gesloten.".to_string())?;
    if tx.send(DecoderEvent::Connected).await.is_err() {
        return Ok(());
    }
    let mut framer = Framer::default();
    let mut buf = [0_u8; 512];
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            command = commands.recv() => {
                match command {
                    Some(FeedCommand::History { .. }) => {
                        writer
                            .write_all(&resend_record())
                            .await
                            .map_err(|_| "P3-decoder heeft de verbinding gesloten.".to_string())?;
                    }
                    None => return Ok(()),
                }
            }
            _ = ping.tick() => {
                writer
                    .write_all(&ping_record())
                    .await
                    .map_err(|_| "P3-decoder heeft de verbinding gesloten.".to_string())?;
            }
            read = reader.read(&mut buf) => {
                let n = read.map_err(|err| format!("P3-verbinding onderbroken: {err}"))?;
                if n == 0 {
                    return Err("P3-decoder heeft de verbinding gesloten.".into());
                }
                for record in framer.push(&buf[..n])? {
                    if let Some(event) = record_event(&record, rtc_utc)? {
                        if tx.send(event).await.is_err() {
                            return Ok(());
                        }
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct Framer {
    buf: Vec<u8>,
    escaped: bool,
}

impl Framer {
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
        let mut records = Vec::new();
        for &byte in bytes {
            if self.buf.is_empty() {
                if byte == SOR {
                    self.buf.push(byte);
                    self.escaped = false;
                }
                continue;
            }
            self.buf.push(byte);
            if self.buf.len() > MAX_RECORD * 2 {
                return Err("P3-bericht is langer dan 4096 bytes.".into());
            }
            if self.escaped {
                self.escaped = false;
                continue;
            }
            if byte == ESC {
                self.escaped = true;
                continue;
            }
            if byte == EOR {
                records.push(finish_record(&self.buf)?);
                self.buf.clear();
            }
        }
        Ok(records)
    }
}

fn finish_record(escaped: &[u8]) -> Result<Vec<u8>, String> {
    let record = unescape(escaped)?;
    if record.len() < HEADER + 1 || record[0] != SOR || record[record.len() - 1] != EOR {
        return Err("Ongeldig P3-bericht.".into());
    }
    if record[1] != VERSION {
        return Err("P3-decoder gebruikt een onbekende protocolversie.".into());
    }
    let length = u16::from_le_bytes([record[2], record[3]]) as usize;
    if length != record.len() {
        return Err("P3-bericht heeft een ongeldige lengte.".into());
    }
    if record.len() > MAX_RECORD {
        return Err("P3-bericht is langer dan 4096 bytes.".into());
    }
    let expected = u16::from_le_bytes([record[4], record[5]]);
    if crc16_record(&record) != expected {
        return Err("P3-bericht heeft een ongeldige CRC.".into());
    }
    Ok(record)
}

fn unescape(escaped: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(escaped.len());
    let mut i = 0;
    while i < escaped.len() {
        if escaped[i] == ESC {
            let Some(&next) = escaped.get(i + 1) else {
                return Err("P3-bericht eindigt midden in een escape.".into());
            };
            out.push(next.wrapping_sub(0x20));
            i += 2;
        } else {
            out.push(escaped[i]);
            i += 1;
        }
    }
    Ok(out)
}

fn escape(record: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(record.len() + 4);
    for (i, &byte) in record.iter().enumerate() {
        if i != 0 && i + 1 != record.len() && matches!(byte, ESC | SOR | EOR) {
            out.push(ESC);
            out.push(byte.wrapping_add(0x20));
        } else {
            out.push(byte);
        }
    }
    out
}

fn crc16_record(record: &[u8]) -> u16 {
    let mut data = record.to_vec();
    if data.len() >= 6 {
        data[4] = 0;
        data[5] = 0;
    }
    crc16(&data)
}

fn crc16(data: &[u8]) -> u16 {
    static TABLE: std::sync::OnceLock<[u16; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = [0_u16; 256];
        for (i, slot) in table.iter_mut().enumerate() {
            let mut crc = (i as u16) << 8;
            for _ in 0..8 {
                crc = if crc & 0x8000 != 0 {
                    (crc << 1) ^ 0x1021
                } else {
                    crc << 1
                };
            }
            *slot = crc;
        }
        table
    });
    let mut crc = 0xffff_u16;
    for &byte in data {
        crc = table[usize::from((crc >> 8) as u8)] ^ (crc << 8) ^ u16::from(byte);
    }
    crc
}

fn encode(tor: u16, fields: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut record = vec![SOR, VERSION, 0, 0, 0, 0, 0, 0];
    record.extend_from_slice(&tor.to_le_bytes());
    for (id, value) in fields {
        record.push(*id);
        record.push(value.len() as u8);
        record.extend_from_slice(value);
    }
    record.push(EOR);
    let length = record.len() as u16;
    record[2..4].copy_from_slice(&length.to_le_bytes());
    let crc = crc16_record(&record);
    record[4..6].copy_from_slice(&crc.to_le_bytes());
    escape(&record)
}

fn ping_record() -> Vec<u8> {
    encode(TOR_PING, &[])
}

fn resend_record() -> Vec<u8> {
    encode(
        TOR_RESEND,
        &[
            (FIELD_RESEND_FROM, 1_u32.to_le_bytes().to_vec()),
            (FIELD_RESEND_UNTIL, u32::MAX.to_le_bytes().to_vec()),
        ],
    )
}

fn record_event(record: &[u8], rtc_utc: bool) -> Result<Option<DecoderEvent>, String> {
    let tor = u16::from_le_bytes([record[8], record[9]]);
    if tor != TOR_PASSING {
        return Ok(None);
    }
    let passing = parse_passing(record, rtc_utc)?;
    Ok(Some(match passing.number {
        Some(id) => DecoderEvent::NumberedPassing {
            input: passing.input,
            id,
        },
        None => DecoderEvent::Passing(passing.input),
    }))
}

struct ParsedPassing {
    input: PassingInput,
    number: Option<u64>,
}

fn parse_passing(record: &[u8], rtc_utc: bool) -> Result<ParsedPassing, String> {
    let mut number = None;
    let mut transponder = None;
    let mut tran_code = None;
    let mut rtc = None;
    let mut utc = None;
    let mut hits = 0_i32;
    let mut strength = 0_i32;
    let mut decoder_id = None;
    let mut offset = HEADER;
    while offset + 1 < record.len() - 1 {
        let id = record[offset];
        let len = record[offset + 1] as usize;
        let start = offset + 2;
        let end = start + len;
        if end > record.len() - 1 {
            return Err("P3-passing heeft een onvolledig veld.".into());
        }
        let value = &record[start..end];
        match id {
            FIELD_PASSING_NUMBER => number = Some(u64::from(read_u32(value)?)),
            FIELD_TRANSPONDER => transponder = Some(read_u32(value)?),
            FIELD_RTC_TIME => rtc = Some(read_u64(value)?),
            FIELD_UTC_TIME => utc = Some(read_u64(value)?),
            FIELD_STRENGTH => strength = i32::from(read_u16(value)?),
            FIELD_HITS => hits = i32::from(read_u16(value)?),
            FIELD_TRAN_CODE => tran_code = Some(tran_code_text(value)?),
            FIELD_DECODER_ID => decoder_id = Some(read_u32(value)?),
            _ => {}
        }
        offset = end;
    }
    let chip = match (transponder, tran_code) {
        (Some(id), _) if id != 0 => id.to_string(),
        (_, Some(code)) => code,
        (Some(id), None) => id.to_string(),
        (None, None) => return Err("P3-passing zonder transponder.".into()),
    };
    if chip.is_empty() || chip.len() > 100 || chip.chars().any(char::is_control) {
        return Err("Ongeldige transponder in P3-passing.".into());
    }
    let time = if let Some(micros) = utc {
        utc_from_micros(micros)?
    } else if let Some(micros) = rtc {
        rtc_from_micros(micros, rtc_utc)?
    } else {
        return Err("P3-passing zonder tijdstip.".into());
    };
    let decoder = decoder_id
        .map(|id| format!("P3:{id:06X}"))
        .unwrap_or_else(|| "P3:finish".into());
    Ok(ParsedPassing {
        input: PassingInput {
            transponder: chip,
            time: Some(time),
            offset_ms: None,
            hits,
            strength,
            decoder,
        },
        number,
    })
}

fn read_u16(value: &[u8]) -> Result<u16, String> {
    value
        .try_into()
        .map(u16::from_le_bytes)
        .map_err(|_| "P3-veld heeft een ongeldige lengte.".into())
}

fn read_u32(value: &[u8]) -> Result<u32, String> {
    match value.len() {
        4 => Ok(u32::from_le_bytes(value.try_into().unwrap())),
        _ => Err("P3-veld heeft een ongeldige lengte.".into()),
    }
}

fn read_u64(value: &[u8]) -> Result<u64, String> {
    match value.len() {
        8 => Ok(u64::from_le_bytes(value.try_into().unwrap())),
        _ => Err("P3-veld heeft een ongeldige lengte.".into()),
    }
}

fn tran_code_text(value: &[u8]) -> Result<String, String> {
    if value.is_empty() {
        return Err("P3-passing zonder transpondercode.".into());
    }
    if value.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        let text = String::from_utf8_lossy(value).trim().to_owned();
        if text.is_empty() {
            return Err("P3-passing zonder transpondercode.".into());
        }
        Ok(text)
    } else {
        Ok(value.iter().map(|b| format!("{b:02X}")).collect())
    }
}

fn utc_from_micros(micros: u64) -> Result<DateTime<Utc>, String> {
    let secs = i64::try_from(micros / 1_000_000).map_err(|_| "P3-tijd valt buiten bereik.")?;
    let nsecs = ((micros % 1_000_000) * 1_000) as u32;
    DateTime::from_timestamp(secs, nsecs).ok_or_else(|| "P3-tijd valt buiten bereik.".into())
}

fn rtc_from_micros(micros: u64, rtc_utc: bool) -> Result<DateTime<Utc>, String> {
    let stamp = utc_from_micros(micros)?;
    if rtc_utc {
        return Ok(stamp);
    }
    // AMMC reads decoder RTC as local time unless the decoder clock is UTC.
    let local = stamp.naive_utc();
    Amsterdam
        .from_local_datetime(&local)
        .single()
        .or_else(|| Amsterdam.from_local_datetime(&local).earliest())
        .map(|time| time.with_timezone(&Utc))
        .ok_or_else(|| "P3-tijd valt in een ongeldige lokale klokwissel.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    const GOOD: &[u8] = &[
        0x8e, 0x02, 0x33, 0x00, 0x9e, 0xc7, 0x00, 0x00, 0x01, 0x00, 0x01, 0x04, 0x48, 0xbc, 0x01,
        0x00, 0x03, 0x04, 0x1d, 0x58, 0x2c, 0x00, 0x04, 0x08, 0xe8, 0x05, 0xbf, 0xc4, 0xa4, 0x1b,
        0x05, 0x00, 0x05, 0x02, 0x6a, 0x00, 0x06, 0x02, 0x32, 0x00, 0x08, 0x02, 0x00, 0x00, 0x81,
        0x04, 0x93, 0x0f, 0x02, 0x00, 0x8f,
    ];
    const RC4: &[u8] = &[
        0x8e, 0x02, 0x33, 0x00, 0xcf, 0x02, 0x00, 0x00, 0x01, 0x00, 0x01, 0x04, 0xb2, 0x9b, 0x01,
        0x00, 0x03, 0x04, 0x27, 0xfc, 0x70, 0x00, 0x04, 0x08, 0xe8, 0x19, 0xe6, 0xbd, 0x8a, 0x75,
        0x04, 0x00, 0x05, 0x02, 0x33, 0x00, 0x06, 0x02, 0x10, 0x00, 0x08, 0x02, 0x00, 0x00, 0x81,
        0x04, 0xfc, 0x05, 0x04, 0x00, 0x8f,
    ];
    const ESCAPED_STATUS: &[u8] = &[
        0x8e, 0x02, 0x1f, 0x00, 0xca, 0x8d, 0xaf, 0x00, 0x00, 0x02, 0x00, 0x01, 0x02, 0x1e, 0x00,
        0x07, 0x02, 0x25, 0x00, 0x0c, 0x01, 0x78, 0x06, 0x01, 0x00, 0x81, 0x04, 0x93, 0x0f, 0x02,
        0x00, 0x8f,
    ];

    fn passing(record: &[u8], rtc_utc: bool) -> PassingInput {
        match record_event(&finish_record(record).unwrap(), rtc_utc)
            .unwrap()
            .unwrap()
        {
            DecoderEvent::NumberedPassing { input, .. } | DecoderEvent::Passing(input) => input,
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn reads_public_passing_samples_and_escaped_status() {
        let mark = passing(GOOD, true);
        assert_eq!(mark.transponder, "2906141");
        assert_eq!((mark.hits, mark.strength), (50, 106));
        assert_eq!(mark.decoder, "P3:020F93");
        assert_eq!(mark.time.unwrap().timestamp_micros(), 1_437_769_372_993_000);
        let rc4 = passing(RC4, true);
        assert_eq!(rc4.transponder, "7404583");
        assert_eq!((rc4.hits, rc4.strength), (16, 51));
        assert!(record_event(&finish_record(ESCAPED_STATUS).unwrap(), true)
            .unwrap()
            .is_none());
        let mut bad = GOOD.to_vec();
        bad[4] ^= 1;
        assert!(finish_record(&bad).unwrap_err().contains("CRC"));
    }

    #[test]
    fn local_rtc_uses_amsterdam_unless_the_decoder_clock_is_utc() {
        let utc = passing(RC4, true).time.unwrap();
        let local = passing(RC4, false).time.unwrap();
        assert_eq!(utc.to_rfc3339(), "2009-10-10T01:37:38.753+00:00");
        assert_eq!(local.to_rfc3339(), "2009-10-09T23:37:38.753+00:00");
    }

    #[test]
    fn ping_and_resend_round_trip_through_the_framer() {
        let mut framer = Framer::default();
        let ping = ping_record();
        let resend = resend_record();
        let mut bytes = ping.clone();
        bytes.extend_from_slice(&resend);
        let records = framer.push(&bytes).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(u16::from_le_bytes([records[0][8], records[0][9]]), TOR_PING);
        assert_eq!(
            u16::from_le_bytes([records[1][8], records[1][9]]),
            TOR_RESEND
        );
        assert_eq!(unescape(&escape(&records[1])).unwrap(), records[1]);
    }

    #[tokio::test]
    async fn tcp_client_reads_a_passing_and_answers_history() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let source = P3Source {
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
            rtc_utc: true,
        };
        let mut feed = source.connect(&Handle::current()).unwrap();
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut ping = [0_u8; 32];
        let n = timeout(Duration::from_secs(3), socket.read(&mut ping))
            .await
            .unwrap()
            .unwrap();
        assert!(n > 0);
        assert!(matches!(
            timeout(Duration::from_secs(3), feed.events.recv())
                .await
                .unwrap()
                .unwrap(),
            DecoderEvent::Connected
        ));
        socket.write_all(GOOD).await.unwrap();
        let DecoderEvent::NumberedPassing { input, id } =
            timeout(Duration::from_secs(3), feed.events.recv())
                .await
                .unwrap()
                .unwrap()
        else {
            panic!("missing passing");
        };
        assert_eq!(id, 113_736);
        assert_eq!(input.transponder, "2906141");
        assert!(feed.request_history(60));
        let mut command = [0_u8; 64];
        let n = timeout(Duration::from_secs(3), socket.read(&mut command))
            .await
            .unwrap()
            .unwrap();
        let records = Framer::default().push(&command[..n]).unwrap();
        assert!(records
            .iter()
            .any(|record| u16::from_le_bytes([record[8], record[9]]) == TOR_RESEND));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn serial_client_reads_a_passing_from_a_pseudo_terminal() {
        use std::io::Write;
        let (mut wire, port) = serialport::TTYPort::pair().unwrap();
        let source = P3SerialSource {
            port: port.name().unwrap(),
            baud: 9600,
            rtc_utc: true,
        };
        let mut feed = source.connect(&Handle::current()).unwrap();
        assert!(matches!(
            timeout(Duration::from_secs(3), feed.events.recv())
                .await
                .unwrap()
                .unwrap(),
            DecoderEvent::Connected
        ));
        wire.write_all(GOOD).unwrap();
        let DecoderEvent::NumberedPassing { input, .. } =
            timeout(Duration::from_secs(3), feed.events.recv())
                .await
                .unwrap()
                .unwrap()
        else {
            panic!("missing serial passing");
        };
        assert_eq!(input.transponder, "2906141");
    }
}
