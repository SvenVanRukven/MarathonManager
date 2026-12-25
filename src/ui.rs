use std::future::Future;

use chrono::NaiveDate;
use eframe::egui::{self, Color32, CornerRadius, RichText};
use tokio::runtime::Runtime;
use uuid::Uuid;

const INK: Color32 = Color32::from_rgb(11, 18, 26);
const PANEL: Color32 = Color32::from_rgb(18, 27, 38);
const CARD: Color32 = Color32::from_rgb(26, 38, 52);
const LINE: Color32 = Color32::from_rgb(48, 68, 86);
const ICE: Color32 = Color32::from_rgb(110, 206, 232);
const TEXT: Color32 = Color32::from_rgb(232, 238, 244);
const MUTED: Color32 = Color32::from_rgb(154, 172, 188);
const WARN: Color32 = Color32::from_rgb(255, 92, 92);
const OK: Color32 = Color32::from_rgb(86, 204, 146);

use crate::desk::{Desk, DeskView};
use crate::engine::format_gap_ms;
use crate::models::{NewEvent, NewRider, RaceSettingsPatch, RecordedLog};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Instellingen,
    IJsbaan,
    Deelnemers,
    Wedstrijd,
    Live,
    Archief,
}

pub struct DeskApp {
    runtime: Runtime,
    desk: Desk,
    view: DeskView,
    tab: Tab,
    message: String,
    message_error: bool,
    selected_event: Option<Uuid>,
    selected_race: Option<Uuid>,
    selected_rider: Option<Uuid>,
    show_names: bool,
    delay_edit: String,
    event_name: String,
    event_venue: String,
    event_date: String,
    new_laps: String,
    relnr: String,
    bib: String,
    rider_name: String,
    club: String,
    transponder: String,
    signed_on: bool,
    competition: bool,
    pull_relnr: String,
    pull_bib: String,
    pull_chip: String,
    decoder_host: String,
    decoder_port: String,
    sim_chip: String,
    race_name: String,
    planned_laps: String,
    start_at_finish: bool,
    auto_finish: bool,
    laps_behind: String,
    max_interval: String,
}

impl DeskApp {
    pub fn new(runtime: Runtime, desk: Desk) -> Self {
        let mut app = Self {
            runtime,
            desk,
            view: empty_view(),
            tab: Tab::Deelnemers,
            message: String::new(),
            message_error: false,
            selected_event: None,
            selected_race: None,
            selected_rider: None,
            show_names: true,
            delay_edit: "14".into(),
            event_name: String::new(),
            event_venue: String::new(),
            event_date: String::new(),
            new_laps: "3".into(),
            relnr: String::new(),
            bib: String::new(),
            rider_name: String::new(),
            club: String::new(),
            transponder: String::new(),
            signed_on: true,
            competition: true,
            pull_relnr: String::new(),
            pull_bib: String::new(),
            pull_chip: String::new(),
            decoder_host: "localhost".into(),
            decoder_port: "5403".into(),
            sim_chip: String::new(),
            race_name: "Wedstrijd 1".into(),
            planned_laps: "10".into(),
            start_at_finish: true,
            auto_finish: true,
            laps_behind: "1".into(),
            max_interval: "10".into(),
        };
        app.refresh();
        app
    }

    fn refresh(&mut self) {
        match self.runtime.block_on(self.desk.view()) {
            Ok(view) => {
                if let Some(race) = &view.race {
                    self.race_name = race.name.clone();
                    self.planned_laps = race.planned_laps.to_string();
                    self.start_at_finish = race.start_at_finish;
                    self.auto_finish = race.auto_finish;
                    self.laps_behind = race.auto_finish_laps_behind.to_string();
                    self.max_interval = race.auto_finish_max_interval_secs.to_string();
                }
                if self.selected_event.is_none() {
                    self.selected_event = view.event.as_ref().map(|event| event.id);
                }
                if let Some(race) = &view.race {
                    self.selected_race = Some(race.id);
                }
                if self.selected_rider.is_none() {
                    self.selected_rider = view.riders.first().map(|rider| rider.id);
                }
                self.view = view;
            }
            Err(err) => self.fail(err.to_string()),
        }
    }

    fn run_desk<F>(&mut self, action: F)
    where
        F: FnOnce(
            &mut Desk,
        ) -> std::pin::Pin<
            Box<dyn Future<Output = Result<(), crate::desk::DeskError>> + '_>,
        >,
    {
        let result = self.runtime.block_on(action(&mut self.desk));
        match result {
            Ok(()) => {
                self.message.clear();
                self.message_error = false;
                self.refresh();
            }
            Err(err) => self.fail(err.to_string()),
        }
    }

    fn fail(&mut self, message: String) {
        self.message = message;
        self.message_error = true;
    }

    fn ok(&mut self, message: impl Into<String>) {
        self.message = message.into();
        self.message_error = false;
    }
}

impl eframe::App for DeskApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if matches!(self.view.phase.as_str(), "started" | "paused") || self.tab == Tab::Live {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            self.refresh();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("header")
            .frame(
                egui::Frame::new()
                    .fill(INK)
                    .inner_margin(egui::Margin::symmetric(14, 10)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("MarathonManager")
                            .size(22.0)
                            .strong()
                            .color(ICE),
                    );
                    if let Some(event) = &self.view.event {
                        ui.label(RichText::new(&event.name).color(MUTED));
                    }
                    if let Some(race) = &self.view.race {
                        ui.label(RichText::new(&race.name).color(MUTED));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.monospace(
                            RichText::new(&self.view.clock)
                                .size(28.0)
                                .strong()
                                .color(ICE),
                        );
                    });
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Inlezen").clicked() {
                        if let Some(event_id) = self.selected_event {
                            self.run_desk(|desk| Box::pin(desk.load_event(event_id)));
                        } else {
                            self.fail("Kies een evenement".into());
                        }
                    }
                    let events = self.view.events.clone();
                    let selected_label = events
                        .iter()
                        .find(|event| Some(event.id) == self.selected_event)
                        .map(|event| event.name.clone())
                        .unwrap_or_else(|| "Evenement".into());
                    egui::ComboBox::from_id_salt("event")
                        .width(200.0)
                        .selected_text(selected_label)
                        .show_ui(ui, |ui| {
                            for event in &events {
                                ui.selectable_value(
                                    &mut self.selected_event,
                                    Some(event.id),
                                    &event.name,
                                );
                            }
                        });
                    let races = self.view.races.clone();
                    let race_label = races
                        .iter()
                        .find(|race| Some(race.id) == self.selected_race)
                        .map(|race| race.name.clone())
                        .unwrap_or_else(|| "Wedstrijd".into());
                    ui.add_enabled_ui(self.view.loaded, |ui| {
                        let previous = self.selected_race;
                        egui::ComboBox::from_id_salt("race")
                            .width(160.0)
                            .selected_text(race_label)
                            .show_ui(ui, |ui| {
                                for race in &races {
                                    ui.selectable_value(
                                        &mut self.selected_race,
                                        Some(race.id),
                                        &race.name,
                                    );
                                }
                            });
                        if self.selected_race != previous {
                            if let (Some(event_id), Some(race_id)) =
                                (self.selected_event, self.selected_race)
                            {
                                self.run_desk(move |desk| {
                                    Box::pin(desk.load_race(event_id, race_id))
                                });
                            }
                        }
                    });
                    ui.checkbox(&mut self.show_names, "Namen");
                    let active = self.view.active;
                    let active_text =
                        RichText::new("Actief")
                            .strong()
                            .color(if active { INK } else { TEXT });
                    if ui
                        .add(egui::Button::new(active_text).fill(if active { OK } else { CARD }))
                        .clicked()
                    {
                        self.desk.set_active(!active);
                        self.refresh();
                    }
                    ui.add_enabled_ui(self.view.loaded, |ui| {
                        if ui.button("Uitvoer").clicked() {
                            self.write_output();
                        }
                    });
                    if ui.button("Verwerken").clicked() {
                        self.run_desk(|desk| Box::pin(desk.process_race()));
                    }
                    ui.separator();
                    counter_chip(ui, "Kop", &self.view.counters.kop.to_string(), ICE);
                    counter_chip(ui, "Peloton", &self.view.counters.peloton.to_string(), TEXT);
                    counter_chip(ui, "Totaal", &self.view.counters.totaal.to_string(), TEXT);
                    counter_chip(
                        ui,
                        "Ronden te gaan",
                        &self.view.counters.ronden_te_gaan.to_string(),
                        WARN,
                    );
                    ui.label("Vertraging");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.delay_edit)
                            .desired_width(52.0)
                            .clip_text(false),
                    );
                    if ui.button("ok").clicked() {
                        match self.delay_edit.trim().parse::<i32>() {
                            Ok(value) => match self.desk.set_delay_secs(value) {
                                Ok(()) => {
                                    self.ok(format!("Vertraging {value} s"));
                                    self.refresh();
                                }
                                Err(err) => self.fail(err.to_string()),
                            },
                            Err(_) => self.fail("Vertraging moet een getal zijn".into()),
                        }
                    }
                });
            });

        egui::Panel::top("tabs")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| {
                let tab_before = self.tab;
                ui.horizontal(|ui| {
                    tab_button(ui, &mut self.tab, Tab::Instellingen, "Instellingen");
                    tab_button(ui, &mut self.tab, Tab::IJsbaan, "IJsbaan");
                    tab_button(ui, &mut self.tab, Tab::Deelnemers, "Deelnemers");
                    tab_button(ui, &mut self.tab, Tab::Wedstrijd, "Wedstrijd");
                    tab_button(ui, &mut self.tab, Tab::Live, "Live");
                    let archive_selected = self.tab == Tab::Archief;
                    let archive_text = if archive_selected {
                        RichText::new("Archief").strong().color(INK)
                    } else {
                        RichText::new("Archief").color(TEXT)
                    };
                    if ui
                        .add(egui::Button::new(archive_text).fill(if archive_selected {
                            ICE
                        } else {
                            CARD
                        }))
                        .clicked()
                    {
                        self.tab = Tab::Archief;
                        self.refresh();
                    }
                });
                if self.tab != tab_before {
                    self.message.clear();
                    self.message_error = false;
                }
            });

        egui::Panel::bottom("footer")
            .frame(
                egui::Frame::new()
                    .fill(INK)
                    .inner_margin(egui::Margin::symmetric(14, 8)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    status_dot(ui, "Niet verbonden");
                    ui.separator();
                    ui.label(format!("Fase: {}", phase_label(&self.view.phase)));
                    if self.view.active {
                        ui.colored_label(OK, "Actief");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new("Connections: 0").color(MUTED));
                        status_dot(ui, "Niet verbonden");
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(14, 10)),
            )
            .show(ui, |ui| {
                if !self.message.is_empty() {
                    let color = if self.message_error { WARN } else { OK };
                    ui.colored_label(color, self.message.as_str());
                    ui.separator();
                }
                match self.tab {
                    Tab::Instellingen => self.instellingen(ui),
                    Tab::IJsbaan => self.ijsbaan(ui),
                    Tab::Deelnemers => self.deelnemers(ui),
                    Tab::Wedstrijd => self.wedstrijd(ui),
                    Tab::Live => self.live(ui),
                    Tab::Archief => self.archief(ui),
                }
            });
    }
}

impl DeskApp {
    fn instellingen(&mut self, ui: &mut egui::Ui) {
        ui.columns(3, |columns| {
            columns[0].group(|ui| {
                ui.label(RichText::new("Decoder").strong());
                ui.horizontal(|ui| {
                    ui.label("IP");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.decoder_host).desired_width(160.0),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Poort");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.decoder_port).desired_width(80.0),
                    );
                });
                status_dot(ui, "Niet verbonden");
                if ui.button("Verbinden").clicked() {
                    let port = self.decoder_port.parse().unwrap_or(5403);
                    match self.desk.connect_decoder(&self.decoder_host, port) {
                        Ok(()) => self.fail(
                            "De decoder blijft niet verbonden. Gebruik gesimuleerde of opgenomen doorkomsten.".into(),
                        ),
                        Err(err) => self.fail(err.to_string()),
                    }
                }
                ui.label(
                    RichText::new(
                        "Een MYLAPS-decoder op poort 5403 spreekt P3. MYLAPS geeft dat protocol alleen via de officiële SDK onder licentie. Deze desk leest het niet en telt ronden uit gesimuleerde of opgenomen doorkomsten.",
                    )
                    .color(MUTED),
                );
            });
            columns[1].group(|ui| {
                ui.label(RichText::new("Logfile inlezen").strong());
                if ui.button("Logfile inlezen").clicked() {
                    self.read_logfile();
                }
                ui.label("JSON met passings: transponder en time of offset_ms na Start.");
            });
            columns[2].group(|ui| {
                ui.label(RichText::new("Doorkomst simuleren").strong());
                ui.horizontal(|ui| {
                    ui.label("Transponder");
                    ui.text_edit_singleline(&mut self.sim_chip);
                });
                if ui.button("Doorkomst").clicked() {
                    let chip = self.sim_chip.clone();
                    self.run_desk(move |desk| Box::pin(async move { desk.simulate_passing(&chip).await }));
                }
                if ui.button("Simuleer ronde").clicked() {
                    self.run_desk(|desk| Box::pin(desk.simulate_lap()));
                }
            });
        });

        ui.add_space(8.0);
        ui.label(format!(
            "Doorkomst gegevens  Aantal {}",
            self.view.passings.len()
        ));
        egui::ScrollArea::vertical()
            .max_height(360.0)
            .show(ui, |ui| {
                egui::Grid::new("passings").striped(true).show(ui, |ui| {
                    for header in [
                        "Transponder",
                        "Time",
                        "Hits",
                        "Strength",
                        "Decoder",
                        "Bron",
                        "Geteld",
                    ] {
                        ui.strong(header);
                    }
                    ui.end_row();
                    for passing in &self.view.passings {
                        ui.label(&passing.transponder);
                        ui.label(&passing.tijd);
                        ui.label(passing.hits.to_string());
                        ui.label(passing.strength.to_string());
                        ui.label(&passing.decoder);
                        ui.label(&passing.source);
                        ui.label(if passing.counted {
                            "ja".into()
                        } else if passing.reden.is_empty() {
                            "nee".into()
                        } else {
                            passing.reden.clone()
                        });
                        ui.end_row();
                    }
                });
            });
    }

    fn ijsbaan(&mut self, ui: &mut egui::Ui) {
        ui.group(|ui| {
            ui.label(RichText::new("IJsbaan").strong());
            ui.checkbox(&mut self.start_at_finish, "Start bij finish");
            ui.horizontal(|ui| {
                ui.label("Ronden");
                ui.text_edit_singleline(&mut self.planned_laps);
            });
            ui.horizontal(|ui| {
                ui.label("Wedstrijdnaam");
                ui.text_edit_singleline(&mut self.race_name);
            });
            if ui.button("Opslaan").clicked() {
                let planned = self.planned_laps.parse().unwrap_or(0);
                let patch = RaceSettingsPatch {
                    planned_laps: Some(planned),
                    start_at_finish: Some(self.start_at_finish),
                    auto_finish: None,
                    auto_finish_laps_behind: None,
                    auto_finish_max_interval_secs: None,
                    duplicate_window_ms: None,
                    name: Some(self.race_name.clone()),
                };
                self.run_desk(move |desk| Box::pin(desk.update_settings(patch)));
            }
            ui.label("Secties en meerdere lussen horen bij een latere versie. Versie 1 telt doorkomsten op de finishlijn.");
        });
    }

    fn deelnemers(&mut self, ui: &mut egui::Ui) {
        ui.columns(3, |columns| {
            columns[0].group(|ui| {
                ui.label(RichText::new("Evenement").strong());
                labeled(ui, "Naam", &mut self.event_name);
                labeled(ui, "Baan", &mut self.event_venue);
                labeled(ui, "Datum", &mut self.event_date);
                labeled(ui, "Ronden", &mut self.new_laps);
                if ui.button("Evenement aanmaken").clicked() {
                    let date = if self.event_date.trim().is_empty() {
                        None
                    } else {
                        NaiveDate::parse_from_str(self.event_date.trim(), "%Y-%m-%d").ok()
                    };
                    if !self.event_date.trim().is_empty() && date.is_none() {
                        self.fail("Datum moet JJJJ-MM-DD zijn".into());
                    } else {
                        let input = NewEvent {
                            name: self.event_name.clone(),
                            venue: self.event_venue.clone(),
                            event_date: date,
                            planned_laps: self.new_laps.parse().unwrap_or(0),
                            race_name: "Wedstrijd 1".into(),
                        };
                        self.run_desk(move |desk| Box::pin(desk.create_event(input)));
                        self.selected_event = self.view.event.as_ref().map(|event| event.id);
                    }
                }
            });
            columns[1].group(|ui| {
                ui.label(RichText::new("Deelnemer toevoegen").strong());
                labeled(ui, "Relnr.", &mut self.relnr);
                labeled(ui, "Beennr.", &mut self.bib);
                labeled(ui, "Naam", &mut self.rider_name);
                labeled(ui, "Club", &mut self.club);
                labeled(ui, "Transponder", &mut self.transponder);
                ui.checkbox(&mut self.signed_on, "Getekend");
                ui.checkbox(&mut self.competition, "Comp.");
                if ui.button("Toevoegen").clicked() {
                    let input = NewRider {
                        relnr: self.relnr.clone(),
                        bib: self.bib.clone(),
                        name: self.rider_name.clone(),
                        club: self.club.clone(),
                        transponder: Some(self.transponder.clone()),
                        signed_on: self.signed_on,
                        competition: self.competition,
                    };
                    let bib = input.bib.clone();
                    self.run_desk(move |desk| Box::pin(desk.add_rider(input)));
                    if !self.message_error && self.view.riders.iter().any(|rider| rider.bib == bib)
                    {
                        self.relnr.clear();
                        self.bib.clear();
                        self.rider_name.clear();
                        self.club.clear();
                        self.transponder.clear();
                    }
                }
            });
            columns[2].group(|ui| {
                ui.label(RichText::new("Uit landelijk archief").strong());
                labeled(ui, "Relnr.", &mut self.pull_relnr);
                labeled(ui, "Beennr.", &mut self.pull_bib);
                labeled(ui, "Transponder", &mut self.pull_chip);
                if ui.button("Ophalen").clicked() {
                    let relnr = self.pull_relnr.clone();
                    let bib = self.pull_bib.clone();
                    let chip = self.pull_chip.clone();
                    self.run_desk(move |desk| {
                        Box::pin(async move { desk.pull_rider(&relnr, &bib, Some(chip)).await })
                    });
                }
            });
        });

        ui.add_space(8.0);
        let show_names = self.show_names;
        let not_ready = self.view.not_ready.clone();
        let unknown_chips = self.view.unknown_chips.clone();
        let participants = self.view.participants.clone();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(470.0);
                ui.group(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Niet getekend / Niet gedetecteerd").strong());
                        egui::ScrollArea::vertical()
                            .id_salt("not-ready")
                            .max_height(180.0)
                            .show(ui, |ui| {
                                egui::Grid::new("not-ready-grid")
                                    .striped(true)
                                    .show(ui, |ui| {
                                        for header in
                                            ["Relnr.", "Beennr.", "Naam", "Getekend", "Laatst"]
                                        {
                                            ui.strong(header);
                                        }
                                        ui.end_row();
                                        for row in &not_ready {
                                            ui.label(&row.relnr);
                                            ui.label(&row.bib);
                                            ui.label(if show_names {
                                                row.name.as_str()
                                            } else {
                                                ""
                                            });
                                            ui.label(crate::deelnemers::ja_nee(row.signed_on));
                                            ui.label(&row.last_seen);
                                            ui.end_row();
                                        }
                                    });
                            });
                    });
                });
                ui.add_space(8.0);
                ui.group(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Onbekende transponders").strong());
                        egui::ScrollArea::both()
                            .id_salt("unknown")
                            .max_height(180.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                egui::Grid::new("unknown-grid")
                                    .striped(true)
                                    .show(ui, |ui| {
                                        for header in [
                                            "Transponder",
                                            "Time",
                                            "Hits",
                                            "Strength",
                                            "In andere wedstrijd",
                                        ] {
                                            ui.strong(header);
                                        }
                                        ui.end_row();
                                        for row in &unknown_chips {
                                            ui.label(&row.transponder);
                                            ui.label(&row.time);
                                            ui.label(row.hits.to_string());
                                            ui.label(row.strength.to_string());
                                            ui.label(crate::deelnemers::ja_nee(row.in_other_race));
                                            ui.end_row();
                                        }
                                    });
                            });
                    });
                });
            });
            ui.separator();
            ui.group(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Deelnemers aan de wedstrijd").strong());
                    egui::ScrollArea::both()
                        .id_salt("participants")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Grid::new("participants-grid")
                                .striped(true)
                                .show(ui, |ui| {
                                    for header in [
                                        "Relnr.",
                                        "Beennr.",
                                        "Naam",
                                        "Ronde",
                                        "Tijd",
                                        "Groep",
                                        "Status",
                                        "Getekend",
                                        "Comp.",
                                        "Laatst gezien",
                                        "Rnd",
                                        "Kop",
                                        "Int",
                                        "Laatste",
                                        "Snelste",
                                    ] {
                                        ui.strong(header);
                                    }
                                    ui.end_row();
                                    for row in &participants {
                                        ui.label(&row.relnr);
                                        ui.label(&row.bib);
                                        ui.label(if show_names { row.name.as_str() } else { "" });
                                        ui.label(row.laps.to_string());
                                        ui.label(&row.time);
                                        ui.label(&row.group);
                                        ui.label(&row.status);
                                        ui.label(crate::deelnemers::ja_nee(row.signed_on));
                                        ui.label(crate::deelnemers::ja_nee(row.competition));
                                        ui.label(&row.last_seen);
                                        ui.label(row.laps.to_string());
                                        ui.label(&row.kop);
                                        ui.label(&row.interval);
                                        ui.label(&row.last_lap);
                                        ui.label(&row.fastest_lap);
                                        ui.end_row();
                                    }
                                });
                        });
                });
            });
        });
    }

    fn wedstrijd(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                if ui.button("Begin").clicked() {
                    self.run_desk(|desk| Box::pin(desk.begin()));
                }
                if ui.button("Einde").clicked() {
                    self.run_desk(|desk| Box::pin(desk.end_race()));
                }
                if ui.button("Start").clicked() {
                    self.run_desk(|desk| Box::pin(desk.start()));
                }
                if ui.button("Stil leggen").clicked() {
                    self.run_desk(|desk| Box::pin(desk.pause()));
                }
                if ui.button("Gemist").clicked() {
                    if let Some(rider_id) = self.selected_rider {
                        self.run_desk(move |desk| Box::pin(desk.missed(rider_id)));
                    }
                }
                if ui.button("Premie").clicked() {
                    self.run_desk(|desk| Box::pin(desk.premie(3)));
                }
                if ui.button("PremieBel").clicked() {
                    self.run_desk(|desk| Box::pin(desk.premiebel()));
                }
                let riders = self.view.riders.clone();
                let selected = riders
                    .iter()
                    .find(|rider| Some(rider.id) == self.selected_rider)
                    .map(|rider| format!("{} {}", rider.bib, rider.name))
                    .unwrap_or_else(|| "Rijder".into());
                egui::ComboBox::from_id_salt("rider")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for rider in &riders {
                            ui.selectable_value(
                                &mut self.selected_rider,
                                Some(rider.id),
                                format!("{} {}", rider.bib, rider.name),
                            );
                        }
                    });
                if ui.button("Finish rijder").clicked() {
                    if let Some(rider_id) = self.selected_rider {
                        self.run_desk(move |desk| Box::pin(desk.finish_rider(rider_id)));
                    }
                }
                if ui.button("Finish").clicked() {
                    self.run_desk(|desk| Box::pin(desk.finish()));
                }
                ui.checkbox(&mut self.auto_finish, "Auto finish");
                ui.horizontal(|ui| {
                    ui.label("ronden achterstand");
                    ui.add(egui::TextEdit::singleline(&mut self.laps_behind).desired_width(40.0));
                });
                ui.horizontal(|ui| {
                    ui.label("maximum interval");
                    ui.add(egui::TextEdit::singleline(&mut self.max_interval).desired_width(40.0));
                });
                if ui.button("Opslaan").clicked() {
                    let patch = RaceSettingsPatch {
                        planned_laps: None,
                        start_at_finish: None,
                        auto_finish: Some(self.auto_finish),
                        auto_finish_laps_behind: self.laps_behind.parse().ok(),
                        auto_finish_max_interval_secs: self.max_interval.parse().ok(),
                        duplicate_window_ms: None,
                        name: None,
                    };
                    self.run_desk(move |desk| Box::pin(desk.update_settings(patch)));
                }
                if ui.button("Synchroniseer archief").clicked() {
                    match self.runtime.block_on(self.desk.sync()) {
                        Ok(report) => {
                            self.refresh();
                            self.ok(format!(
                                "Archief bijgewerkt: {} rijders, {} uitslagen",
                                report.riders, report.results
                            ));
                        }
                        Err(err) => self.fail(err.to_string()),
                    }
                }
            });

            ui.separator();
            ui.vertical(|ui| {
                ui.label(RichText::new("events").strong());
                egui::ScrollArea::vertical()
                    .max_height(280.0)
                    .show(ui, |ui| {
                        egui::Grid::new("race-events").striped(true).show(ui, |ui| {
                            for header in ["Tijd", "Type", "Sessie", "Grp/Nr", "Noot"] {
                                ui.strong(header);
                            }
                            ui.end_row();
                            for event in &self.view.race_events {
                                ui.label(event.at.format("%H:%M:%S").to_string());
                                ui.label(&event.event_type);
                                ui.label(event.session_nr.to_string());
                                ui.label(event.group_nr.to_string());
                                ui.label(&event.note);
                                ui.end_row();
                            }
                        });
                    });
            });
        });

        ui.separator();
        ui.columns(2, |columns| {
            columns[0].label(RichText::new("Doorkomsten rijders").strong());
            egui::ScrollArea::vertical()
                .id_salt("laps")
                .max_height(220.0)
                .show(&mut columns[0], |ui| {
                    egui::Grid::new("lap-grid").striped(true).show(ui, |ui| {
                        for header in ["Tijd", "Lap", "Bnr.", "Naam", "Reden"] {
                            ui.strong(header);
                        }
                        ui.end_row();
                        for passing in &self.view.passings {
                            ui.label(&passing.tijd);
                            ui.label(passing.lap.map(|lap| lap.to_string()).unwrap_or_default());
                            ui.label(&passing.bib);
                            ui.label(&passing.naam);
                            ui.label(if passing.counted {
                                String::new()
                            } else {
                                passing.reden.clone()
                            });
                            ui.end_row();
                        }
                    });
                });

            columns[1].label(RichText::new("Huidige stand").strong());
            egui::ScrollArea::vertical()
                .id_salt("stand")
                .max_height(220.0)
                .show(&mut columns[1], |ui| {
                    egui::Grid::new("stand-grid").striped(true).show(ui, |ui| {
                        for header in [
                            "Nr.", "Beennr.", "Naam", "Ronde", "Tijd", "Groep", "Status", "Voor",
                            "Kop", "Int",
                        ] {
                            ui.strong(header);
                        }
                        ui.end_row();
                        for row in &self.view.stand {
                            ui.label(row.nr.to_string());
                            ui.label(&row.bib);
                            ui.label(&row.name);
                            ui.label(row.laps.to_string());
                            ui.label(&row.time);
                            ui.label(&row.group);
                            ui.label(&row.status);
                            ui.label(&row.voor);
                            ui.label(&row.kop);
                            ui.label(&row.interval);
                            ui.end_row();
                        }
                    });
                });
        });

        ui.add_space(6.0);
        ui.label(RichText::new("Uitslag").strong());
        let riders = self.view.riders.clone();
        egui::Grid::new("results").striped(true).show(ui, |ui| {
            for header in [
                "Rang", "Relnr.", "Beennr.", "Naam", "Ronde", "Tijd", "Status", "Kop", "Int",
            ] {
                ui.strong(header);
            }
            ui.end_row();
            for result in &self.view.results {
                let rider = riders.iter().find(|rider| rider.id == result.rider_id);
                ui.label(result.rank.map(|rank| rank.to_string()).unwrap_or_default());
                ui.label(rider.map(|rider| rider.relnr.as_str()).unwrap_or(""));
                ui.label(rider.map(|rider| rider.bib.as_str()).unwrap_or(""));
                ui.label(rider.map(|rider| rider.name.as_str()).unwrap_or(""));
                ui.label(result.laps.to_string());
                ui.label(result.time_ms.map(format_gap_ms).unwrap_or_default());
                ui.label(&result.status);
                ui.label(&result.kop);
                ui.label(&result.interval);
                ui.end_row();
            }
        });
    }

    fn live(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new(
                "Live stand van deze desk. Dit venster volgt de geladen wedstrijd. Het is geen koppeling met schaatsen.nl/livemarathon.",
            )
            .color(MUTED),
        );
        ui.add_space(8.0);
        if !self.view.loaded {
            ui.label("Laad eerst een evenement met Inlezen.");
            return;
        }
        ui.horizontal_wrapped(|ui| {
            metric_card(ui, "Klok", &self.view.clock, ICE);
            metric_card(ui, "Kop", &self.view.counters.kop.to_string(), ICE);
            metric_card(ui, "Peloton", &self.view.counters.peloton.to_string(), TEXT);
            metric_card(ui, "Totaal", &self.view.counters.totaal.to_string(), TEXT);
            metric_card(
                ui,
                "Ronden te gaan",
                &self.view.counters.ronden_te_gaan.to_string(),
                WARN,
            );
            metric_card(ui, "Fase", phase_label(&self.view.phase), OK);
        });
        ui.add_space(12.0);
        let show_names = self.show_names;
        let stand = self.view.stand.clone();
        let passings = self.view.passings.clone();
        ui.columns(2, |columns| {
            columns[0].group(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Huidige stand").strong().color(ICE));
                    egui::ScrollArea::vertical()
                        .id_salt("live-stand")
                        .max_height(460.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            egui::Grid::new("live-stand-grid")
                                .striped(true)
                                .show(ui, |ui| {
                                    for header in [
                                        "Nr.", "Beennr.", "Naam", "Ronde", "Tijd", "Groep",
                                        "Status", "Voor", "Kop", "Int",
                                    ] {
                                        ui.strong(header);
                                    }
                                    ui.end_row();
                                    for row in &stand {
                                        ui.label(row.nr.to_string());
                                        ui.label(&row.bib);
                                        ui.label(if show_names { row.name.as_str() } else { "" });
                                        ui.label(row.laps.to_string());
                                        ui.label(&row.time);
                                        ui.label(&row.group);
                                        ui.label(&row.status);
                                        ui.label(&row.voor);
                                        ui.label(&row.kop);
                                        ui.label(&row.interval);
                                        ui.end_row();
                                    }
                                });
                        });
                });
            });
            columns[1].group(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Laatste doorkomsten").strong().color(ICE));
                    egui::ScrollArea::vertical()
                        .id_salt("live-passings")
                        .max_height(460.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            egui::Grid::new("live-passings-grid")
                                .striped(true)
                                .show(ui, |ui| {
                                    for header in ["Tijd", "Ronde", "Beennr.", "Naam", "Chip"] {
                                        ui.strong(header);
                                    }
                                    ui.end_row();
                                    for passing in passings.iter().rev().take(40) {
                                        ui.label(&passing.tijd);
                                        ui.label(
                                            passing
                                                .lap
                                                .map(|lap| lap.to_string())
                                                .unwrap_or_default(),
                                        );
                                        ui.label(&passing.bib);
                                        ui.label(if show_names {
                                            passing.naam.as_str()
                                        } else {
                                            ""
                                        });
                                        ui.label(&passing.transponder);
                                        ui.end_row();
                                    }
                                });
                        });
                });
            });
        });
    }

    fn archief(&mut self, ui: &mut egui::Ui) {
        ui.label("Landelijk archief van rijders en uitslagen. Dit is geen live beeld van meerdere banen.");
        if ui.button("Archief vernieuwen").clicked() {
            self.refresh();
        }
        ui.label(RichText::new("Rijders").strong());
        egui::Grid::new("central-riders")
            .striped(true)
            .show(ui, |ui| {
                for header in ["Relnr.", "Naam", "Club"] {
                    ui.strong(header);
                }
                ui.end_row();
                for rider in &self.view.central_riders {
                    ui.label(&rider.relnr);
                    ui.label(&rider.name);
                    ui.label(&rider.club);
                    ui.end_row();
                }
            });
        ui.add_space(8.0);
        ui.label(RichText::new("Uitslagen").strong());
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("central-results")
                .striped(true)
                .show(ui, |ui| {
                    for header in [
                        "Evenement",
                        "Wedstrijd",
                        "Rang",
                        "Relnr.",
                        "Naam",
                        "Ronde",
                        "Status",
                    ] {
                        ui.strong(header);
                    }
                    ui.end_row();
                    for row in &self.view.central_results {
                        ui.label(&row.event_name);
                        ui.label(&row.race_name);
                        ui.label(row.rank.map(|rank| rank.to_string()).unwrap_or_default());
                        ui.label(&row.relnr);
                        ui.label(&row.rider_name);
                        ui.label(row.laps.to_string());
                        ui.label(&row.status);
                        ui.end_row();
                    }
                });
        });
    }

    fn write_output(&mut self) {
        let rows = self.view.participants.clone();
        match self.desk.export_participants(&rows) {
            Ok(text) => {
                let Some(path) = rfd::FileDialog::new()
                    .set_file_name("deelnemers.txt")
                    .save_file()
                else {
                    return;
                };
                match std::fs::write(&path, text) {
                    Ok(()) => self.ok(format!("Uitvoer geschreven naar {}", path.display())),
                    Err(err) => self.fail(err.to_string()),
                }
            }
            Err(err) => self.fail(err.to_string()),
        }
    }

    fn read_logfile(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("JSON", &["json"])
            .set_directory(std::env::current_dir().unwrap_or_else(|_| ".".into()))
            .pick_file()
        else {
            return;
        };
        match std::fs::read_to_string(&path)
            .map_err(|err| err.to_string())
            .and_then(|text| {
                serde_json::from_str::<RecordedLog>(&text).map_err(|err| err.to_string())
            }) {
            Ok(log) => self.run_desk(move |desk| Box::pin(desk.replay_log(log))),
            Err(err) => self.fail(err),
        }
    }
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.override_text_color = Some(TEXT);
    visuals.weak_text_color = Some(MUTED);
    visuals.panel_fill = PANEL;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = INK;
    visuals.text_edit_bg_color = Some(Color32::from_rgb(8, 14, 20));
    visuals.faint_bg_color = Color32::from_rgb(22, 32, 44);
    visuals.hyperlink_color = ICE;
    visuals.selection.bg_fill = Color32::from_rgb(28, 84, 108);
    visuals.widgets.noninteractive.bg_fill = CARD;
    visuals.widgets.noninteractive.weak_bg_fill = CARD;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, LINE);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, TEXT);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(32, 48, 64);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(32, 48, 64);
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, LINE);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(40, 68, 88);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(40, 68, 88);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, ICE);
    visuals.widgets.active.bg_fill = Color32::from_rgb(24, 92, 118);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(24, 92, 118);
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.5, ICE);
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = CornerRadius::same(8);
    }
    ctx.set_visuals(visuals);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 28.0;
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(16.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(16.0));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(22.0));
    });
}

fn counter_chip(ui: &mut egui::Ui, label: &str, value: &str, accent: Color32) {
    egui::Frame::new()
        .fill(CARD)
        .stroke(egui::Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).size(13.0).color(MUTED));
                ui.label(RichText::new(value).strong().monospace().color(accent));
            });
        });
}

fn phase_label(phase: &str) -> &str {
    match phase {
        "begun" => "begonnen",
        "started" => "gestart",
        "paused" => "stil",
        "finished" => "finish",
        _ => "idle",
    }
}

fn status_dot(ui: &mut egui::Ui, label: &str) {
    ui.colored_label(WARN, "●");
    ui.colored_label(WARN, label);
}

fn tab_button(ui: &mut egui::Ui, current: &mut Tab, tab: Tab, label: &str) {
    let selected = *current == tab;
    let text = if selected {
        RichText::new(label).strong().color(INK)
    } else {
        RichText::new(label).color(TEXT)
    };
    if ui
        .add(egui::Button::new(text).fill(if selected { ICE } else { CARD }))
        .clicked()
    {
        *current = tab;
    }
}

fn metric_card(ui: &mut egui::Ui, label: &str, value: &str, accent: Color32) {
    egui::Frame::new()
        .fill(CARD)
        .stroke(egui::Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_min_width(140.0);
            ui.label(RichText::new(label).size(13.0).color(MUTED));
            ui.label(
                RichText::new(value)
                    .size(30.0)
                    .strong()
                    .monospace()
                    .color(accent),
            );
        });
}

fn labeled(ui: &mut egui::Ui, label: &str, value: &mut String) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.text_edit_singleline(value);
    });
}

fn empty_view() -> DeskView {
    DeskView {
        loaded: false,
        events: Vec::new(),
        event: None,
        race: None,
        phase: "idle".into(),
        counters: Default::default(),
        clock: "0.000".into(),
        riders: Vec::new(),
        race_riders: Vec::new(),
        stand: Vec::new(),
        passings: Vec::new(),
        unknown_transponders: Vec::new(),
        races: Vec::new(),
        not_ready: Vec::new(),
        unknown_chips: Vec::new(),
        participants: Vec::new(),
        active: false,
        delay_secs: 14,
        race_events: Vec::new(),
        results: Vec::new(),
        timing: crate::timing::TimingStatus::version1(),
        central_riders: Vec::new(),
        central_results: Vec::new(),
    }
}
