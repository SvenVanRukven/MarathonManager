use super::*;
use crate::models::RecordedLog;
use crate::simulator::{self, DecoderClient, DecoderConfig, Scenario, SimDecoder};
use crate::timing::{DecoderEvent, DecoderFeed, DecoderSource};
use tokio::sync::{mpsc, oneshot};

enum Feed {
    Bridge(DecoderFeed),
    Simulator {
        handle: simulator::DecoderHandle,
        events: mpsc::Receiver<simulator::DecoderEvent>,
        _server: Option<simulator::SimDecoderHandle>,
    },
}

pub(super) struct Timing {
    simulator: bool,
    host: String,
    port: String,
    chip: String,
    feed: Option<Feed>,
    connected: bool,
    detail: String,
    probe: Option<oneshot::Receiver<String>>,
    delay: String,
    last_read: Option<Instant>,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            simulator: true,
            host: "127.0.0.1".into(),
            port: DecoderConfig::default().port.to_string(),
            chip: String::new(),
            feed: None,
            connected: false,
            detail: String::new(),
            probe: None,
            delay: "14".into(),
            last_read: None,
        }
    }
}

impl Timing {
    pub fn running(&self) -> bool {
        self.feed.is_some()
    }
    pub fn connected(&self) -> bool {
        self.connected
    }
    pub fn badge(&self) -> &'static str {
        if matches!(
            &self.feed,
            Some(Feed::Simulator {
                _server: Some(_),
                ..
            })
        ) {
            if self.connected {
                "Simulator 10×"
            } else {
                "Starten…"
            }
        } else if self.connected {
            "Verbonden"
        } else if self.running() {
            "Verbinden…"
        } else {
            "Uit"
        }
    }
    pub fn disconnect(&mut self) {
        self.feed = None;
        self.connected = false;
        self.last_read = None;
        self.detail.clear();
    }
    fn endpoint(&self) -> Option<DecoderSource> {
        let port = self.port.trim().parse::<u16>().ok().filter(|p| *p > 0)?;
        let host = self.host.trim().to_string();
        (!host.is_empty()).then_some(DecoderSource { host, port })
    }

    fn connect(&mut self, runtime: &Runtime, demo: bool) -> Result<(), String> {
        let source = if demo {
            self.simulator = true;
            DecoderSource::default()
        } else {
            self.endpoint().ok_or("Vul een host en geldige poort in.")?
        };
        if source.port == 5403 && !demo {
            return Err(
                "Poort 5403 is alleen voor de bereikbaarheidstest. Gebruik een compatibele bridge."
                    .into(),
            );
        }
        let feed = if self.simulator || demo {
            let server = if demo {
                let sim = SimDecoder {
                    speed: 10.,
                    scenario: Some(Scenario::demo()),
                    ..Default::default()
                };
                Some(runtime.block_on(sim.start()).map_err(|e| e.to_string())?)
            } else {
                None
            };
            let config = DecoderConfig {
                host: server
                    .as_ref()
                    .map_or(source.host, |s| s.addr.ip().to_string()),
                port: server.as_ref().map_or(source.port, |s| s.addr.port()),
                fetch_all_on_connect: true,
                ..Default::default()
            };
            let _runtime = runtime.enter();
            let (handle, events) = DecoderClient::spawn(config);
            Feed::Simulator {
                handle,
                events,
                _server: server,
            }
        } else {
            Feed::Bridge(
                source
                    .connect(runtime.handle())
                    .map_err(|e| e.to_string())?,
            )
        };
        self.feed = Some(feed);
        self.detail = "Verbinding opzetten…".into();
        Ok(())
    }
}

impl DeskApp {
    pub(super) fn drain_timing(&mut self) {
        if let Some(probe) = &mut self.timing.probe {
            match probe.try_recv() {
                Ok(message) => {
                    self.timing.detail = message;
                    self.timing.probe = None;
                }
                Err(oneshot::error::TryRecvError::Closed) => self.timing.probe = None,
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }
        // One DB snapshot and one public update per batch, never per repaint.
        let mut changed = false;
        for _ in 0..32 {
            let Some(feed) = &mut self.timing.feed else {
                break;
            };
            let result = match feed {
                Feed::Bridge(rx) => match rx.try_recv() {
                    Ok(DecoderEvent::Connected) => {
                        self.timing.connected = true;
                        self.timing.detail = "TCP verbonden · wacht op JSONL-doorkomsten".into();
                        continue;
                    }
                    Ok(DecoderEvent::Passing(p)) => {
                        self.runtime.block_on(self.desk.decoder_passing(p))
                    }
                    Ok(DecoderEvent::Closed(reason)) => {
                        self.timing.disconnect();
                        self.timing.detail = reason;
                        break;
                    }
                    Err(mpsc::error::TryRecvError::Empty) => break,
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        self.timing.disconnect();
                        self.error("De decoderverbinding is gestopt.");
                        break;
                    }
                },
                Feed::Simulator { events, .. } => {
                    use simulator::DecoderEvent as Event;
                    match events.try_recv() {
                        Ok(Event::Connecting) => continue,
                        Ok(Event::Connected { decoder_id }) => {
                            self.timing.connected = true;
                            self.timing.detail = format!("Verbonden met {decoder_id}");
                            continue;
                        }
                        Ok(Event::Disconnected { reason }) => {
                            self.timing.connected = false;
                            self.timing.detail = format!("Opnieuw verbinden · {reason}");
                            continue;
                        }
                        Ok(Event::BadLine(_)) => {
                            self.error("Ongeldige regel van de simulator overgeslagen.");
                            continue;
                        }
                        Ok(Event::ReplayComplete { count }) => {
                            self.timing.detail =
                                format!("Historie opgehaald · {count} nieuwe doorkomsten");
                            continue;
                        }
                        Ok(Event::Passing(p)) => {
                            self.runtime.block_on(self.desk.simulator_passing(p))
                        }
                        Err(mpsc::error::TryRecvError::Empty) => break,
                        Err(mpsc::error::TryRecvError::Disconnected) => {
                            self.timing.disconnect();
                            self.error("De simulatorverbinding is gestopt.");
                            break;
                        }
                    }
                }
            };
            if let Err(error) = result {
                self.timing.disconnect();
                self.error(error);
                break;
            }
            changed = true;
            self.timing.last_read = Some(Instant::now());
        }
        if changed {
            self.refresh();
        }
    }

    fn read_log(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Doorkomsten", &["json"])
            .pick_file()
        else {
            return;
        };
        match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| serde_json::from_str::<RecordedLog>(&text).map_err(|e| e.to_string()))
        {
            Ok(log) => {
                let count = log.passings.len();
                if self.run(async move |d| d.replay_log(log).await) {
                    self.ok(format!("{count} doorkomsten ingelezen."));
                } else {
                    // A bad later line does not undo earlier committed passings.
                    self.refresh();
                }
            }
            Err(err) => self.error(err),
        }
    }

    pub(super) fn timing_page(&mut self, ui: &mut Ui) {
        let started = self.view.phase == "started";
        let ready = started && self.view.active;
        let free = !self.timing.running();
        heading(
            ui,
            "Tijdwaarneming",
            "Instellingen voor live doorkomsten, simulatie en opnamen.",
            |ui| {
                if ui
                    .add_enabled(
                        self.view.loaded,
                        secondary(format!("{}  Wedstrijd", icon::TIMER)),
                    )
                    .clicked()
                {
                    self.page = Page::Race;
                }
            },
        );
        if !ready && self.view.phase != "finished" {
            ui.label(hint("Voor live metingen: laad een evenement, zet de desk op Actief en kies Begin en Start bij Wedstrijd."));
        }
        split(ui, ui.available_width() * 0.52, |left, right| {
            card(left, |ui| {
                sides(
                    ui,
                    |ui| title(ui, icon::PLUGS, "Decoder"),
                    |ui| {
                        let (fg, bg) = if self.timing.connected {
                            (GREEN, MINT)
                        } else {
                            (MUTED, BG)
                        };
                        pill(ui, self.timing.badge(), fg, bg);
                    },
                );
                ui.add_enabled_ui(free && self.timing.probe.is_none(), |ui| {
                    ui.horizontal(|ui| {
                        for (mode, title, port) in
                            [(true, "Simulator", 5601), (false, "JSONL-bridge", 5600)]
                        {
                            if tab(ui, title, self.timing.simulator == mode)
                                && self.timing.simulator != mode
                            {
                                self.timing.simulator = mode;
                                self.timing.port = port.to_string();
                                self.timing.detail.clear();
                            }
                        }
                    });
                    ui.columns(2, |c| {
                        field(&mut c[0], "Host of IP", &mut self.timing.host, "127.0.0.1");
                        field(&mut c[1], "Poort", &mut self.timing.port, "5601");
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    if free {
                        let idle = self.timing.probe.is_none();
                        if ui.add_enabled(ready && idle, action("Verbinden")).clicked() {
                            if let Err(e) = self.timing.connect(&self.runtime, false) {
                                self.error(e);
                            }
                        }
                        if ui.add_enabled(idle, secondary("Test poort")).clicked() {
                            if let Some(source) = self.timing.endpoint() {
                                let (tx, rx) = oneshot::channel();
                                self.timing.probe = Some(rx);
                                self.timing.detail = "Poort controleren…".into();
                                self.runtime.spawn_blocking(move || {
                                    let message = source.probe().map_or_else(
                                        |e| e.to_string(),
                                        |_| "TCP bereikbaar. Nog geen gegevensverbinding.".into(),
                                    );
                                    let _ = tx.send(message);
                                });
                            } else {
                                self.error("Controleer host en poort.");
                            }
                        }
                    } else {
                        if ui.add(secondary("Verbreken")).clicked() {
                            self.timing.disconnect();
                        }
                        if let Some(Feed::Simulator { handle, .. }) = &self.timing.feed {
                            if ui
                                .add_enabled(self.timing.connected, action("Alle passings ophalen"))
                                .clicked()
                            {
                                handle.fetch_all();
                            }
                        }
                    }
                });
                if !self.timing.detail.is_empty() {
                    ui.label(&self.timing.detail);
                }
                ui.label(hint(if self.timing.simulator {
                    "Tekstprotocol met HELLO en GETALL. Tijd in milliseconden vanaf de start."
                } else {
                    "Gebruik een externe decoderbridge die JSON-regels met tijdzone levert. Geen rechtstreekse P3- of X2-ingang."
                }));
            });
            card(right, |ui| {
                title(ui, icon::PLAY_CIRCLE, "Simulatie & logfile");
                let demo = self.view.riders.len() == 5
                    && self
                        .view
                        .riders
                        .iter()
                        .all(|r| r.relnr.starts_with("DEMO-"));
                if ui
                    .add_enabled(demo && ready && free, action("Start oefensimulator · 10×"))
                    .on_disabled_hover_text("Start de oefenwedstrijd met de chips T001–T005.")
                    .clicked()
                {
                    if let Err(e) = self.timing.connect(&self.runtime, true) {
                        self.error(e);
                    }
                }
                ui.label(hint(
                    "Speel de oefenserie af of voer een transponder handmatig in.",
                ));
                ui.horizontal(|ui| {
                    input(ui, &mut self.timing.chip, "Transponder", 135.);
                    if ui
                        .add_enabled(ready && free, secondary("Doorkomst"))
                        .clicked()
                    {
                        let chip = self.timing.chip.clone();
                        self.run(async move |d| d.simulate_passing(&chip).await);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(ready && free, secondary("Simuleer ronde"))
                        .clicked()
                    {
                        self.run(async |d| d.simulate_lap().await);
                    }
                    if ui
                        .add_enabled(ready && free, secondary("Logfile inlezen"))
                        .clicked()
                    {
                        self.read_log();
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(hint("Vertraging (s)"));
                    input(ui, &mut self.timing.delay, "14", 62.);
                    if ui.button("Instellen").clicked() {
                        let secs = self.timing.delay.trim().parse().unwrap_or(-1);
                        match self.desk.set_delay_secs(secs) {
                            Ok(()) => {
                                self.view.delay_secs = secs;
                                self.ok("Waarschuwing voor vertraging ingesteld.");
                            }
                            Err(err) => self.error(err),
                        }
                    }
                });
                ui.label(hint(
                    "Waarschuwing bij uitblijvende metingen. De telling zelf is direct.",
                ));
            });
        });
        card(ui, |ui| {
            sides(
                ui,
                |ui| {
                    title(
                        ui,
                        icon::ACTIVITY,
                        &format!("Laatste doorkomsten ({})", self.view.passings.len()),
                    )
                },
                |ui| {
                    ui.label(hint("+ = wedstrijdtijd bij simulatie of opname"));
                },
            );
            if ready
                && self.timing.connected
                && self.view.delay_secs > 0
                && self
                    .timing
                    .last_read
                    .is_some_and(|t| t.elapsed().as_secs() >= self.view.delay_secs as u64)
            {
                ui.colored_label(
                    ORANGE,
                    format!(
                        "Al {} s geen nieuwe metingen ontvangen.",
                        self.view.delay_secs
                    ),
                );
            }
            self.passing_table(
                ui,
                if ui.ctx().content_rect().height() < 810. {
                    175.
                } else {
                    280.
                },
                true,
            );
        });
    }
}
