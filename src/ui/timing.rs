use super::*;
use crate::models::RecordedLog;
use crate::simulator::{self, DecoderClient, DecoderConfig, Scenario, SimDecoder};
use crate::timing::{
    DecoderEvent, DecoderFeed, DecoderSource, P3SerialSource, P3Source, UbidiumSource, X2Source,
};
use std::path::PathBuf;
use std::thread;
use tokio::sync::{mpsc, oneshot};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Simulator,
    JsonLines,
    Ammc,
    P3,
    P3Serial,
    Ubidium,
    X2,
}

enum Feed {
    Bridge(DecoderFeed),
    Simulator {
        handle: simulator::DecoderHandle,
        events: mpsc::Receiver<simulator::DecoderEvent>,
        server: Option<simulator::SimDecoderHandle>,
    },
}

pub(super) struct Timing {
    mode: Mode,
    host: String,
    port: String,
    ammc_loop: String,
    p3_utc: bool,
    serial_port: String,
    serial_baud: String,
    serial_scan: Option<thread::JoinHandle<serialport::Result<Vec<serialport::SerialPortInfo>>>>,
    serial_ports: Vec<String>,
    ubidium_id: String,
    ubidium_input: String,
    ubidium_loop: String,
    x2: X2Settings,
    chip: String,
    feed: Option<Feed>,
    connected: bool,
    detail: String,
    probe: Option<oneshot::Receiver<String>>,
    delay: String,
    last_read: Option<Instant>,
    sim_speed: f64,
}

const SIM_SPEEDS: [f64; 3] = [1., 5., 10.];

fn speed_label(speed: f64) -> String {
    if (speed - speed.round()).abs() < f64::EPSILON {
        format!("{}×", speed.round() as i64)
    } else {
        format!("{speed}×")
    }
}

#[derive(Default)]
struct X2Settings {
    host: String,
    finish_loop: String,
    user: String,
    password: String,
    reader: Option<PathBuf>,
}

impl X2Settings {
    fn fields(&mut self, ui: &mut Ui) {
        ui.label(hint("Gebruik de vertrouwde marathon-x2-lezer die met jouw MYLAPS SDK is gebouwd. Zie docs/apparatuur.md."));
        if ui.add(secondary("SDK-lezer kiezen…")).clicked() {
            if let Some(reader) = rfd::FileDialog::new()
                .set_title("Kies marathon-x2")
                .pick_file()
            {
                self.reader = Some(reader);
                self.password.clear();
            }
        }
        if let Some(path) = &self.reader {
            ui.label(hint(path.display().to_string()));
        }
        ui.columns(2, |c| {
            field(&mut c[0], "X2-server", &mut self.host, "Host of IP");
            field(&mut c[1], "Finishlus-ID", &mut self.finish_loop, "Bijv. 7");
        });
        ui.add_enabled_ui(self.reader.is_some(), |ui| {
            ui.columns(2, |c| {
                field(&mut c[0], "X2-gebruiker", &mut self.user, "Gebruikersnaam");
                c[1].label(bold("X2-wachtwoord", 13.).color(LABEL));
                c[1].add(
                    egui::TextEdit::singleline(&mut self.password)
                        .password(true)
                        .margin(Margin::symmetric(10, 9))
                        .desired_width(f32::INFINITY),
                );
            });
        });
    }

    fn connect(&mut self, runtime: &Runtime) -> Result<DecoderFeed, String> {
        let password = std::mem::take(&mut self.password);
        let source = X2Source {
            reader: self
                .reader
                .clone()
                .ok_or("Kies eerst de vertrouwde SDK-lezer.")?,
            host: self.host.trim().to_owned(),
            user: self.user.trim().to_owned(),
            finish_loop: self
                .finish_loop
                .trim()
                .parse()
                .map_err(|_| "Vul het nummer van de finishlus in.")?,
        };
        source
            .connect(runtime.handle(), password)
            .map_err(str::to_owned)
    }
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            mode: Mode::Simulator,
            host: "127.0.0.1".into(),
            port: DecoderConfig::default().port.to_string(),
            ammc_loop: String::new(),
            p3_utc: false,
            serial_port: String::new(),
            serial_baud: "9600".into(),
            serial_scan: None,
            serial_ports: Vec::new(),
            ubidium_id: String::new(),
            ubidium_input: String::new(),
            ubidium_loop: String::new(),
            x2: X2Settings::default(),
            chip: String::new(),
            feed: None,
            connected: false,
            detail: String::new(),
            probe: None,
            delay: "14".into(),
            last_read: None,
            sim_speed: 10.,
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
    pub fn playback_ms(&self) -> Option<i64> {
        match &self.feed {
            Some(Feed::Simulator {
                server: Some(server),
                ..
            }) => server.playback_ms(),
            _ => None,
        }
    }
    fn builtin_simulator(&self) -> bool {
        matches!(
            &self.feed,
            Some(Feed::Simulator {
                server: Some(_),
                ..
            })
        )
    }
    pub fn badge(&self) -> String {
        if self.builtin_simulator() {
            if self.connected {
                format!("Simulator {}", speed_label(self.sim_speed))
            } else {
                "Starten…".into()
            }
        } else if self.connected {
            "Verbonden".into()
        } else if self.running() {
            "Verbinden…".into()
        } else {
            "Uit".into()
        }
    }
    fn set_sim_speed(&mut self, speed: f64) -> Result<(), String> {
        if !SIM_SPEEDS.contains(&speed) {
            return Err("Kies 1×, 5× of 10×.".into());
        }
        if let Some(Feed::Simulator {
            server: Some(server),
            ..
        }) = &self.feed
        {
            server
                .set_speed(speed)
                .map_err(|_| "De simulatorsnelheid kon niet worden gewijzigd.".to_string())?;
        } else if self.running() {
            return Err("Snelheid geldt alleen voor de simulator van deze desk.".into());
        }
        self.sim_speed = speed;
        Ok(())
    }
    pub fn disconnect(&mut self) {
        self.feed = None;
        self.x2.password.clear();
        self.connected = false;
        self.last_read = None;
        self.detail.clear();
    }
    fn endpoint(&self) -> Option<DecoderSource> {
        let port = self.port.trim().parse::<u16>().ok().filter(|p| *p > 0)?;
        let host = self.host.trim().to_string();
        (!host.is_empty()).then_some(DecoderSource { host, port })
    }

    fn connect(&mut self, runtime: &Runtime, scenario: Option<Scenario>) -> Result<(), String> {
        let demo = scenario.is_some();
        if demo {
            self.mode = Mode::Simulator;
            self.port = DecoderConfig::default().port.to_string();
            self.x2.password.clear();
        }
        let endpoint = || self.endpoint().ok_or("Vul een host en geldige poort in.");
        let feed = match self.mode {
            Mode::X2 => Feed::Bridge(self.x2.connect(runtime)?),
            Mode::Ubidium => {
                let active_loop = self.ubidium_loop.trim();
                let source = UbidiumSource {
                    endpoint: endpoint()?,
                    device_id: self.ubidium_id.clone(),
                    finish_input: self.ubidium_input.clone(),
                    active_loop: if active_loop.is_empty() {
                        None
                    } else {
                        Some(
                            active_loop
                                .parse()
                                .map_err(|_| "Vul een numeriek lus-ID in.")?,
                        )
                    },
                };
                Feed::Bridge(source.connect(runtime.handle())?)
            }
            Mode::Simulator => {
                let source = if demo {
                    DecoderSource::default()
                } else {
                    endpoint()?
                };
                if source.port == 5403 {
                    return Err(crate::timing::DecoderConnectError::ProbeOnly.to_string());
                }
                Self::simulator(runtime, source, scenario, self.sim_speed)?
            }
            Mode::JsonLines => Feed::Bridge(
                endpoint()?
                    .connect(runtime.handle())
                    .map_err(|e| e.to_string())?,
            ),
            Mode::Ammc => Feed::Bridge(
                endpoint()?
                    .connect_ammc(runtime.handle(), &self.ammc_loop)
                    .map_err(|e| e.to_string())?,
            ),
            Mode::P3 => {
                let source = endpoint()?;
                Feed::Bridge(
                    P3Source {
                        host: source.host,
                        port: source.port,
                        rtc_utc: self.p3_utc,
                    }
                    .connect(runtime.handle())?,
                )
            }
            Mode::P3Serial => Feed::Bridge(
                P3SerialSource {
                    port: self.serial_port.clone(),
                    baud: self
                        .serial_baud
                        .trim()
                        .parse()
                        .map_err(|_| "Vul een geldige seriële snelheid in.")?,
                    rtc_utc: self.p3_utc,
                }
                .connect(runtime.handle())?,
            ),
        };
        self.feed = Some(feed);
        self.detail = "Verbinding opzetten…".into();
        Ok(())
    }

    fn simulator(
        runtime: &Runtime,
        source: DecoderSource,
        scenario: Option<Scenario>,
        speed: f64,
    ) -> Result<Feed, String> {
        let server = if let Some(scenario) = scenario {
            let sim = SimDecoder {
                speed,
                scenario: Some(scenario),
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
        Ok(Feed::Simulator {
            handle,
            events,
            server,
        })
    }
}

impl DeskApp {
    fn request_passing_history(&mut self) {
        let seconds = self
            .view
            .race
            .as_ref()
            .and_then(|race| race.started_at)
            .map(|start| (Utc::now() - start).num_seconds().max(0) as u64 + 10)
            .unwrap_or(3600);
        match &self.timing.feed {
            Some(Feed::Simulator { handle, .. }) => {
                handle.fetch_all();
                self.ok("Eerdere simulatorpassings worden opnieuw opgevraagd.");
            }
            Some(Feed::Bridge(feed)) if feed.request_history(seconds.max(1)) => {
                self.ok("Eerdere passings worden opgevraagd. Al getelde metingen blijven één keer staan.");
            }
            _ => self.error(
                "Deze bron kan geen eerdere passings opvragen. Controleer de ontbrekende periode zelf.",
            ),
        }
    }

    fn roster_scenario(&self) -> Result<Scenario, String> {
        let laps = self
            .view
            .race
            .as_ref()
            .map(|race| race.planned_laps)
            .filter(|laps| *laps > 0)
            .ok_or("Laad eerst een wedstrijd met een aantal ronden.")? as u32;
        let chips: Vec<String> = self
            .view
            .riders
            .iter()
            .filter(|rider| rider.signed_on && rider.competition)
            .filter_map(|rider| {
                rider.transponder.as_deref().and_then(|value| {
                    value
                        .split(',')
                        .map(str::trim)
                        .find(|chip| !chip.is_empty())
                        .map(str::to_owned)
                })
            })
            .collect();
        if chips.is_empty() {
            return Err("Geen transponders op de startlijst.".into());
        }
        Ok(Scenario::from_chips(laps, chips))
    }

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
        if let Some(scan) = self.timing.serial_scan.take_if(|task| task.is_finished()) {
            self.timing.serial_ports.clear();
            match scan.join() {
                Ok(Ok(ports)) => {
                    self.timing.serial_ports = ports.into_iter().map(|p| p.port_name).collect();
                    self.timing.serial_ports.sort();
                    self.timing.serial_ports.dedup();
                    if self.timing.serial_port.is_empty() {
                        if let Some(port) = self.timing.serial_ports.first() {
                            self.timing.serial_port = port.clone();
                        }
                    }
                }
                Ok(Err(e)) => self.timing.detail = format!("Kan de poorten niet ophalen: {e}"),
                Err(_) => self.timing.detail = "Zoeken naar poorten is onderbroken.".into(),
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
                        self.timing.detail = match self.timing.mode {
                            Mode::Ammc => "AMMC-WebSocket verbonden · wacht op doorkomsten",
                            Mode::P3 => "P3-decoder verbonden · wacht op doorkomsten",
                            Mode::P3Serial => "Seriële P3-decoder verbonden · wacht op doorkomsten",
                            Mode::Ubidium => "Ubidium verbonden via TLS · wacht op doorkomsten",
                            Mode::X2 => "X2 aangemeld · abonnement op doorkomsten actief",
                            _ => "TCP verbonden · wacht op JSONL-doorkomsten",
                        }
                        .into();
                        self.timing.last_read = Some(Instant::now());
                        continue;
                    }
                    Ok(DecoderEvent::Passing(p)) => {
                        self.runtime.block_on(self.desk.decoder_passing(p))
                    }
                    Ok(DecoderEvent::NumberedPassing { input, id }) => self
                        .runtime
                        .block_on(self.desk.decoder_reading(input, Some(id))),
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
            ui.label(hint("Zet de desk op Actief en kies Begin bij Wedstrijd. Je kunt de decoder dan al verbinden. Ronden tellen pas na Start."));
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
                    ui.horizontal_wrapped(|ui| {
                        for (mode, title, port) in [
                            (Mode::Simulator, "Simulator", 5601),
                            (Mode::JsonLines, "JSONL-bridge", 5600),
                            (Mode::Ammc, "AMB · AMMC", 9000),
                            (Mode::P3, "AMB · P3", 5403),
                            (Mode::P3Serial, "P3 serieel", 0),
                            (Mode::Ubidium, "Ubidium", ubidium::DEFAULT_PORT),
                            (Mode::X2, "X2 SDK", 0),
                        ] {
                            if tab(ui, title, self.timing.mode == mode) && self.timing.mode != mode
                            {
                                self.timing.mode = mode;
                                self.timing.x2.password.clear();
                                self.timing.port = port.to_string();
                                self.timing.detail.clear();
                            }
                        }
                    });
                    if self.timing.mode == Mode::X2 {
                        self.timing.x2.fields(ui);
                        return;
                    }
                    if self.timing.mode == Mode::P3Serial {
                        ui.horizontal_wrapped(|ui| {
                            field(
                                ui,
                                "Seriële poort",
                                &mut self.timing.serial_port,
                                "COM3 of /dev/ttyUSB0",
                            );
                            field(ui, "Baud", &mut self.timing.serial_baud, "9600");
                            if ui.add(secondary("Poorten zoeken")).clicked()
                                && self.timing.serial_scan.is_none()
                            {
                                match thread::Builder::new()
                                    .name("p3-poortlijst".into())
                                    .spawn(serialport::available_ports)
                                {
                                    Ok(task) => self.timing.serial_scan = Some(task),
                                    Err(e) => {
                                        self.timing.detail =
                                            format!("Kan het zoeken niet starten: {e}");
                                    }
                                }
                            }
                        });
                        if !self.timing.serial_ports.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                for port in self.timing.serial_ports.clone() {
                                    if ui
                                        .selectable_label(self.timing.serial_port == port, &port)
                                        .clicked()
                                    {
                                        self.timing.serial_port = port;
                                    }
                                }
                            });
                        }
                    } else {
                        ui.columns(2, |c| {
                            field(&mut c[0], "Host of IP", &mut self.timing.host, "127.0.0.1");
                            field(&mut c[1], "Poort", &mut self.timing.port, "Poort");
                        });
                    }
                    if matches!(self.timing.mode, Mode::P3 | Mode::P3Serial) {
                        ui.checkbox(&mut self.timing.p3_utc, "Decoderklok staat op UTC");
                    }
                    if self.timing.mode == Mode::Ammc {
                        field(
                            ui,
                            "Finishlus-ID",
                            &mut self.timing.ammc_loop,
                            "Leeg bij één finishlus zonder loop_id",
                        );
                    } else if self.timing.mode == Mode::Ubidium {
                        field(
                            ui,
                            "Apparaat-ID voor TLS",
                            &mut self.timing.ubidium_id,
                            "U-40153",
                        );
                        ui.columns(2, |c| {
                            field(
                                &mut c[0],
                                "Finishingang",
                                &mut self.timing.ubidium_input,
                                "Exacte ingangnaam",
                            );
                            field(
                                &mut c[1],
                                "Actieve lus-ID",
                                &mut self.timing.ubidium_loop,
                                "Bijv. 1",
                            );
                        });
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if free {
                        let idle = self.timing.probe.is_none();
                        let can_connect = ready
                            || (self.timing.mode != Mode::Simulator
                                && self.view.active
                                && self.view.phase == "begun");
                        if ui
                            .add_enabled(can_connect && idle, action("Verbinden"))
                            .clicked()
                        {
                            if let Err(e) = self.timing.connect(&self.runtime, None) {
                                self.error(e);
                            }
                        }
                        if !matches!(self.timing.mode, Mode::X2 | Mode::P3Serial)
                            && ui.add_enabled(idle, secondary("Test poort")).clicked()
                        {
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
                        let can_history = match &self.timing.feed {
                            Some(Feed::Simulator { .. }) => true,
                            Some(Feed::Bridge(feed)) => feed.can_request_history(),
                            None => false,
                        };
                        if can_history
                            && ui
                                .add_enabled(self.timing.connected, action("Alle passings ophalen"))
                                .clicked()
                        {
                            self.request_passing_history();
                        } else if self.timing.connected
                            && matches!(self.timing.mode, Mode::Ammc | Mode::JsonLines)
                        {
                            ui.label(hint(
                                "Deze bron stuurt alleen wat het andere programma doorgeeft. Eerdere passings kunnen niet worden opgevraagd.",
                            ));
                        }
                    }
                });
                if !self.timing.detail.is_empty() {
                    ui.label(&self.timing.detail);
                }
                ui.label(hint(match self.timing.mode {
                    Mode::Simulator => "Tekstprotocol met HELLO en GETALL. Tijd in milliseconden vanaf de start.",
                    Mode::JsonLines => "Een externe decoderbridge levert JSON-regels met een absoluut tijdstip en tijdzone. Eerdere regels komen alleen mee als de bridge ze opnieuw stuurt.",
                    Mode::Ammc => "Verbind met de WebSocket van AMM Converter (ammc-amb -w), niet met de decoderpoort. Vul het exacte loop_id in als het wordt meegestuurd. De converter levert geen opvraagbare geschiedenis.",
                    Mode::P3 => "Directe P3-verbinding, standaard poort 5403. Zet de decoderklok op UTC of laat het vinkje uit voor Amsterdamse tijd. Alle passings ophalen vraagt de decoder om opgeslagen doorkomsten.",
                    Mode::P3Serial => "Zelfde P3-protocol via een seriële kabel of USB-adapter. Standaard 9600 baud, 8N1. Gebruik niet tegelijk dezelfde poort als een bord.",
                    Mode::Ubidium => "RACE RESULT · eerst nieuwe metingen. Alle passings ophalen vraagt daarna het huidige bestand opnieuw op. Kies een ingang of lus.",
                    Mode::X2 => "Eerst nieuwe doorkomsten op de gekozen finishlus. Alle passings ophalen vraagt de X2-server om passings vanaf de start. Gebruik het numerieke transponder-ID.",
                }));
            });
            card(right, |ui| {
                title(ui, icon::PLAY_CIRCLE, "Simulatie & logfile");
                let has_chips = self.view.riders.iter().any(|rider| {
                    rider.signed_on
                        && rider.competition
                        && rider.transponder.as_deref().is_some_and(|value| {
                            value.split(',').any(|chip| !chip.trim().is_empty())
                        })
                });
                let builtin = self.timing.builtin_simulator();
                let can_choose_speed = free || builtin;
                let mut chosen = None;
                ui.add_enabled_ui(can_choose_speed, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(bold("Snelheid", 13.));
                        for speed in SIM_SPEEDS {
                            if tab(ui, speed_label(speed), self.timing.sim_speed == speed)
                                && self.timing.sim_speed != speed
                            {
                                chosen = Some(speed);
                            }
                        }
                    });
                });
                if let Some(speed) = chosen {
                    if let Err(error) = self.timing.set_sim_speed(speed) {
                        self.error(error);
                    }
                }
                ui.label(hint(if builtin {
                    "Wissel de snelheid tijdens de wedstrijd. De klok loopt door vanaf de huidige tijd."
                } else {
                    "Kies 1×, 5× of 10× voordat je de simulator start."
                }));
                if ui
                    .add_enabled(
                        has_chips && ready && free,
                        action("Start simulator"),
                    )
                    .on_disabled_hover_text(
                        "Start de wedstrijd. De simulator gebruikt de transponders van de startlijst.",
                    )
                    .clicked()
                {
                    match self.roster_scenario() {
                        Ok(scenario) => {
                            if let Err(e) = self.timing.connect(&self.runtime, Some(scenario)) {
                                self.error(e);
                            }
                        }
                        Err(e) => self.error(e),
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
