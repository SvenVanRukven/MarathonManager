//! RACE RESULT Ubidium: receive the selected finish point only. The
//! `ubidium-rs` client verifies the device certificate against the device ID.
use super::{FeedCommand, *};
use tokio_stream::wrappers::ReceiverStream;
use ubidium::pb::{
    cmd_get_passings::{End, EndReference, Start, StartReference},
    passing, passing_request, passing_response,
    timing_system_client::TimingSystemClient,
    transponder, CmdGetPassings, Passing, PassingRequest,
};

pub struct UbidiumSource {
    pub endpoint: DecoderSource,
    pub device_id: String,
    pub finish_input: String,
    pub active_loop: Option<u32>,
}

impl UbidiumSource {
    pub fn connect(mut self, runtime: &Handle) -> Result<DecoderFeed, String> {
        let (host, port) = self.endpoint.endpoint().map_err(|e| e.to_string())?;
        self.device_id = self.device_id.trim().to_ascii_uppercase();
        self.finish_input = self.finish_input.trim().to_owned();
        if self.device_id.len() > 63
            || !self
                .device_id
                .strip_prefix("U-")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err("Vul het apparaat-ID van de Ubidium in, bijvoorbeeld U-40153.".into());
        }
        if (self.finish_input.is_empty() && self.active_loop.is_none())
            || self.finish_input.len() > 100
            || self.finish_input.chars().any(char::is_control)
        {
            return Err("Kies een finishingang of actieve lus van de Ubidium.".into());
        }
        let address = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        Ok(DecoderFeed::spawn_commands(runtime, |tx, commands| {
            self.read(address, tx, commands)
        }))
    }

    async fn read(
        self,
        address: String,
        tx: mpsc::Sender<DecoderEvent>,
        mut commands: mpsc::Receiver<FeedCommand>,
    ) -> Result<(), String> {
        // reqwest enables AWS-LC and the SDK enables ring. With two providers
        // rustls cannot pick a default for tonic automatically.
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        }
        let channel = timeout(
            Duration::from_secs(12),
            ubidium::connect(&address, &self.device_id),
        )
        .await
        .map_err(|_| "Time-out bij verbinden met de Ubidium.")?
        .map_err(|_| {
            "Ubidium niet bereikbaar of TLS-controle mislukt. Controleer adres en apparaat-ID."
        })?;
        let mut client = TimingSystemClient::new(channel);
        // Keep the request side open until the feed is dropped. Never send
        // device commands, acknowledgements, time changes or settings.
        let (requests, receiver) = mpsc::channel(1);
        requests
            .send(live_request())
            .await
            .map_err(|_| "Ubidium-aanvraag afgebroken.")?;
        let response = timeout(
            CONNECT_TIMEOUT,
            client.open_passing_stream(ReceiverStream::new(receiver)),
        )
        .await
        .map_err(|_| "Time-out bij openen van de Ubidium-metingen.")?
        .map_err(|e| format!("Ubidium-stream niet beschikbaar: {}.", e.code()))?;
        if let Some(id) = response.metadata().get("device-id") {
            if !id
                .to_str()
                .is_ok_and(|id| id.eq_ignore_ascii_case(&self.device_id))
            {
                return Err("Ubidium meldt een ander apparaat-ID.".into());
            }
        }
        if tx.send(DecoderEvent::Connected).await.is_err() {
            return Ok(());
        }
        let mut stream = response.into_inner();
        // Keep the passing stream uncancellable. History only sends a new get.
        let writer = tokio::spawn(async move {
            while let Some(FeedCommand::History { .. }) = commands.recv().await {
                // A new get request replaces the live subscription. Current-file
                // history is the documented replay; the desk still counts only
                // crossings from Start onward.
                if requests.send(history_request()).await.is_err() {
                    break;
                }
            }
            requests
        });
        let result = async {
            loop {
                let Some(reply) = stream
                    .message()
                    .await
                    .map_err(|e| format!("Ubidium-stream gestopt: {}.", e.code()))?
                else {
                    break;
                };
                match reply.response {
                    Some(passing_response::Response::Passing(row)) => {
                        if let Some(event) = self.crossing(row)? {
                            if tx.send(event).await.is_err() {
                                return Ok(());
                            }
                        }
                    }
                    Some(passing_response::Response::Error(e)) => {
                        return Err(format!("Ubidium-fout {}.", e.code))
                    }
                    Some(passing_response::Response::Welcome(_)) | None => {}
                }
            }
            Err("De Ubidium heeft de metingen gestopt. Verbind opnieuw.".into())
        }
        .await;
        writer.abort();
        result
    }

    fn crossing(&self, p: Passing) -> Result<Option<DecoderEvent>, &'static str> {
        let active_loop = match p.data {
            Some(passing::Data::Active(active)) => Some(active.loop_id),
            Some(passing::Data::Passive(_)) => None,
            Some(passing::Data::Marker(_)) | None => return Ok(None),
        };
        if self.active_loop.is_some() && self.active_loop != active_loop {
            return Ok(None);
        }
        let input = p.src.as_ref().map_or("", |s| s.input.as_str());
        if !self.finish_input.is_empty() && self.finish_input != input {
            return Ok(None);
        }
        let chip = p.transponder.ok_or("Ubidium-meting zonder transponder.")?;
        if matches!(chip.data, Some(transponder::Data::Marker(_))) || chip.id == "-1" {
            return Ok(None);
        }
        let id = chip.id.trim();
        if id.is_empty() || id.len() > 100 || id.chars().any(char::is_control) {
            return Err("Ongeldig Ubidium-transponder-ID.");
        }
        // 'received' is the approximate delivery time. 'offset' is only for
        // the device's local display, never to be added to the UTC instant.
        let stamp = p
            .time
            .and_then(|t| t.utc)
            .ok_or("Ubidium-meting zonder UTC-tijd.")?;
        if !(0..1_000_000_000).contains(&stamp.nanos) {
            return Err("Ongeldige Ubidium-tijd.");
        }
        let time = DateTime::from_timestamp(stamp.seconds, stamp.nanos as u32)
            .ok_or("Ongeldige Ubidium-tijd.")?;
        let input = PassingInput {
            transponder: id.to_owned(),
            time: Some(time),
            offset_ms: None,
            hits: i32::try_from(p.hits).map_err(|_| "Ongeldig aantal Ubidium-hits.")?,
            strength: p.rssi,
            decoder: self.device_id.clone(),
        };
        Ok(Some(DecoderEvent::NumberedPassing { input, id: p.id }))
    }
}

fn live_request() -> PassingRequest {
    passing_request(StartReference::Now)
}

fn history_request() -> PassingRequest {
    passing_request(StartReference::BeginningOfCurrentFile)
}

fn passing_request(start: StartReference) -> PassingRequest {
    PassingRequest {
        cmd: Some(passing_request::Cmd::Get(CmdGetPassings {
            start: Some(Start::StartRef(start as i32)),
            end: Some(End::EndRef(EndReference::UntilStopped as i32)),
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ubidium::pb::{Time, Transponder};

    fn source() -> UbidiumSource {
        UbidiumSource {
            endpoint: DecoderSource {
                host: "127.0.0.1".into(),
                port: ubidium::DEFAULT_PORT,
            },
            device_id: "U-12345".into(),
            finish_input: "Finish".into(),
            active_loop: Some(7),
        }
    }

    fn mark() -> Passing {
        let mut time = Time {
            utc: Some(Default::default()),
            offset: 7200,
        };
        let utc = time.utc.as_mut().unwrap();
        utc.seconds = 1_800_000_000;
        utc.nanos = 123_456_789;
        Passing {
            id: u64::MAX,
            hits: 33,
            rssi: -71,
            src: Some(passing::Src {
                input: "Finish".into(),
                ..Default::default()
            }),
            transponder: Some(Transponder {
                id: "009A".into(),
                ..Default::default()
            }),
            time: Some(time),
            received: Some(Time::default()),
            data: Some(passing::Data::Active(passing::ActiveData {
                loop_id: 7,
                ..Default::default()
            })),
            ..Default::default()
        }
    }

    #[test]
    fn only_requests_new_passings_and_keeps_utc_precision_and_device_id() {
        let Some(passing_request::Cmd::Get(command)) = live_request().cmd else {
            panic!()
        };
        assert_eq!(
            command.start,
            Some(Start::StartRef(StartReference::Now as i32))
        );
        let Some(passing_request::Cmd::Get(history)) = history_request().cmd else {
            panic!()
        };
        assert_eq!(
            history.start,
            Some(Start::StartRef(
                StartReference::BeginningOfCurrentFile as i32
            ))
        );
        assert_eq!(
            history.end,
            Some(End::EndRef(EndReference::UntilStopped as i32))
        );
        assert_eq!(
            command.end,
            Some(End::EndRef(EndReference::UntilStopped as i32))
        );
        let Some(DecoderEvent::NumberedPassing { input, id }) = source().crossing(mark()).unwrap()
        else {
            panic!()
        };
        assert_eq!(id, u64::MAX);
        assert_eq!(input.decoder, "U-12345");
        assert_eq!(input.transponder, "009A");
        assert_eq!(
            input.time,
            DateTime::from_timestamp(1_800_000_000, 123_456_789)
        );
        assert_eq!((input.hits, input.strength), (33, -71));
        assert!(input.offset_ms.is_none());
    }

    #[test]
    fn filters_loop_input_and_markers_and_never_uses_the_received_time() {
        let mut device = source();
        let mut p = mark();
        p.src.as_mut().unwrap().input = "Split".into();
        assert!(device.crossing(p).unwrap().is_none());
        device.active_loop = Some(8);
        assert!(device.crossing(mark()).unwrap().is_none());
        let mut p = mark();
        p.data = Some(passing::Data::Passive(Default::default()));
        assert!(device.crossing(p.clone()).unwrap().is_none());
        device.active_loop = None;
        assert!(device.crossing(p.clone()).unwrap().is_some());
        p.data = Some(passing::Data::Marker(Default::default()));
        assert!(device.crossing(p).unwrap().is_none());
        let mut p = mark();
        p.received = p.time.take();
        assert!(device.crossing(p).is_err());
        let mut p = mark();
        p.time.as_mut().unwrap().utc.as_mut().unwrap().nanos = 1_000_000_000;
        assert!(device.crossing(p).is_err());
    }

    #[tokio::test]
    async fn requires_a_selected_finish_and_never_reports_plain_tcp_as_a_device() {
        let mut invalid = source();
        invalid.finish_input.clear();
        invalid.active_loop = None;
        assert!(invalid.connect(&Handle::current()).is_err());
        let mut invalid = source();
        invalid.device_id = "127.0.0.1".into();
        assert!(invalid.connect(&Handle::current()).is_err());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut local = source();
        local.endpoint.port = listener.local_addr().unwrap().port();
        let mut feed = local.connect(&Handle::current()).unwrap();
        timeout(Duration::from_secs(4), async {
            let (stream, _) = listener.accept().await.unwrap();
            drop(stream);
            assert!(matches!(
                feed.events.recv().await,
                Some(DecoderEvent::Closed(_))
            ));
        })
        .await
        .unwrap();
    }
}
