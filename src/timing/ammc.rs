//! Read the documented JSON WebSocket output of AMM Converter (`ammc-amb`).
//! The converter, not MarathonManager, owns the physical decoder connection.
use futures_util::StreamExt;
use serde::Deserialize;
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
};

use super::*;

impl DecoderSource {
    pub fn connect_ammc(
        &self,
        handle: &Handle,
        finish_loop: &str,
    ) -> Result<DecoderFeed, DecoderConnectError> {
        let (host, port) = self.endpoint()?;
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host
        };
        let url = format!("ws://{host}:{port}/");
        let finish_loop = finish_loop.trim().to_owned();
        Ok(DecoderFeed::spawn(handle, |tx| async move {
            let config = WebSocketConfig::default()
                .max_frame_size(Some(MAX_LINE_BYTES))
                .max_message_size(Some(MAX_LINE_BYTES));
            let (mut socket, _) = timeout(
                CONNECT_TIMEOUT,
                connect_async_with_config(url, Some(config), false),
            )
            .await
            .map_err(|_| "Time-out bij verbinden met AMM Converter.")?
            .map_err(|_| "Geen AMMC-WebSocket. Controleer host, poort en de optie -w.")?;
            if tx.send(DecoderEvent::Connected).await.is_err() {
                return Ok(());
            }
            while let Some(message) = socket.next().await {
                let message =
                    message.map_err(|_| "AMMC-verbinding onderbroken of bericht te groot.")?;
                match message {
                    Message::Text(_) | Message::Binary(_) => {
                        if let Some(passing) = parse(&message.into_data(), &finish_loop)? {
                            if tx.send(DecoderEvent::Passing(passing)).await.is_err() {
                                return Ok(());
                            }
                        }
                    }
                    Message::Close(_) => break,
                    _ => {} // tungstenite handles WebSocket ping/pong.
                }
            }
            Err("AMM Converter heeft de verbinding gesloten.".into())
        }))
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Id {
    Text(String),
    Number(u64),
}

impl Id {
    fn value(self) -> Result<String, &'static str> {
        let s = match self {
            Id::Text(v) => v.trim().to_owned(),
            Id::Number(n) => n.to_string(),
        };
        if s.is_empty() || s.len() > 100 || s.chars().any(char::is_control) {
            return Err("Ongeldige identificatie in AMMC-meting.");
        }
        Ok(s)
    }
}

#[derive(Deserialize)]
#[serde(tag = "msg")]
enum Record {
    #[serde(rename = "PASSING")]
    Passing {
        transponder: Option<Id>,
        #[serde(alias = "trans_code")]
        tran_code: Option<Id>,
        decoder_id: Option<Id>,
        loop_id: Option<Id>,
        rtc_time: Option<String>,
        utc_time: Option<String>,
        #[serde(default)]
        hits: u16,
        #[serde(default)]
        strength: f64,
    },
    #[serde(other)]
    Other,
}

fn parse(data: &[u8], finish_loop: &str) -> Result<Option<PassingInput>, &'static str> {
    let Record::Passing {
        transponder,
        tran_code,
        decoder_id,
        loop_id,
        rtc_time,
        utc_time,
        hits,
        strength,
    } = serde_json::from_slice(data).map_err(|_| "Ongeldig AMMC-bericht.")?
    else {
        return Ok(None);
    };
    // A sector detection must never complete a lap. A missing loop identifier
    // is valid only for a dedicated, single finish-line connection.
    let loop_id = loop_id.map(Id::value).transpose()?.unwrap_or_default();
    if loop_id.is_empty() != finish_loop.is_empty() {
        return Err("Controleer het finishlus-ID: vul het alleen in als AMMC loop_id meestuurt.");
    }
    if loop_id != finish_loop {
        return Ok(None);
    }
    let chip = transponder
        .or(tran_code)
        .ok_or("AMMC-meting zonder transponder.")?
        .value()?;
    let stamp = utc_time
        .or(rtc_time)
        .ok_or("AMMC-meting zonder tijdstip.")?;
    let time = DateTime::parse_from_rfc3339(&stamp)
        .or_else(|_| DateTime::parse_from_str(&stamp, "%Y-%m-%d %H:%M:%S%.f %:z"))
        .map_err(|_| "AMMC vereist een absoluut tijdstip met tijdzone.")?;
    if !strength.is_finite() || !(i32::MIN as f64..=i32::MAX as f64).contains(&strength) {
        return Err("Ongeldige signaalsterkte ontvangen van AMMC.");
    }
    let device = decoder_id
        .map(Id::value)
        .transpose()?
        .unwrap_or_else(|| "finish".into());
    let mut decoder = format!("AMB:{device}");
    if !loop_id.is_empty() {
        decoder.push('/');
        decoder.push_str(&loop_id);
    }
    Ok(Some(PassingInput {
        transponder: chip,
        time: Some(time.to_utc()),
        offset_ms: None,
        hits: i32::from(hits),
        strength: strength.round() as i32,
        decoder,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::SinkExt;
    use tokio::net::TcpListener;

    const MARK: &str = r#"{"msg":"PASSING","passing_number":122,"decoder_id":"041350","rtc_time":"2026-08-09 10:17:07.376639 +02:00","hits":80,"strength":109.0,"transponder":5625887,"resend":true}"#;

    #[test]
    fn reads_converter_formats_without_treating_sections_as_laps() {
        let mark = parse(MARK.as_bytes(), "").unwrap().unwrap();
        assert_eq!(
            mark.time.unwrap().to_rfc3339(),
            "2026-08-09T08:17:07.376639+00:00"
        );
        assert_eq!((mark.hits, mark.strength), (80, 109));
        assert_eq!(mark.decoder, "AMB:041350");
        assert!(parse(MARK.as_bytes(), "7").is_err());
        let loop_mark = br#"{"msg":"PASSING","loop_id":7,"utc_time":"2026-08-09T08:17:07.377Z","tran_code":"009"}"#;
        assert!(parse(loop_mark, "").is_err());
        assert!(parse(loop_mark, "8").unwrap().is_none());
        let mark = parse(loop_mark, "7").unwrap().unwrap();
        assert_eq!(mark.transponder, "009");
        assert_eq!(mark.decoder, "AMB:finish/7");
        assert!(parse(MARK.replace(" +02:00", "").as_bytes(), "").is_err());
        assert!(parse(br#"{"msg":"PASSING"}"#, "").is_err());
    }

    #[tokio::test]
    async fn websocket_skips_status_and_preserves_detection_order_until_disconnect() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = DecoderSource {
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
        };
        let mut feed = endpoint.connect_ammc(&Handle::current(), "").unwrap();
        timeout(Duration::from_secs(4), async {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            assert!(matches!(
                feed.events.recv().await,
                Some(DecoderEvent::Connected)
            ));
            socket
                .send(Message::text(r#"{"msg":"STATUS"}"#))
                .await
                .unwrap();
            for chip in ["1001", "1002"] {
                socket
                    .send(Message::text(MARK.replace("5625887", chip)))
                    .await
                    .unwrap();
            }
            socket.close(None).await.unwrap();
            for chip in ["1001", "1002"] {
                let Some(DecoderEvent::Passing(p)) = feed.events.recv().await else {
                    panic!("missing passing")
                };
                assert_eq!(p.transponder, chip);
            }
            assert!(matches!(
                feed.events.recv().await,
                Some(DecoderEvent::Closed(_))
            ));
        })
        .await
        .unwrap();
    }
}
