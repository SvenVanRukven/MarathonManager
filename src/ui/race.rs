use super::*;
use crate::live::average_kmh;

#[derive(Default)]
pub(super) struct RaceControls {
    pub rider: Option<Uuid>,
    sprint: String,
    sprint_lap: i32,
    panel: usize,
    finish_lap: String,
    premie_count: String,
    log_note: String,
}

impl DeskApp {
    pub(super) fn metrics(&self, ui: &mut Ui) {
        let counters = &self.view.counters;
        ui.columns(4, |cols| {
            metric(
                &mut cols[0],
                "Ronden te gaan",
                self.view.remaining_laps().to_string(),
                icon::FLAG_CHECKERED,
                BLUE,
            );
            metric(
                &mut cols[1],
                "Kop · ronde",
                self.view.leader_lap().to_string(),
                icon::LIGHTNING,
                ORANGE,
            );
            metric(
                &mut cols[2],
                "Peloton · ronde",
                counters.peloton.to_string(),
                icon::USERS_THREE,
                BLUE,
            );
            metric(
                &mut cols[3],
                "Totaal in koers",
                counters.totaal.to_string(),
                icon::USER_CHECK,
                GREEN,
            );
        });
    }

    fn clock_panel(&mut self, ui: &mut Ui) {
        Frame::new()
            .fill(NAVY)
            .inner_margin(Margin::symmetric(21, 14))
            .corner_radius(13)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let clock = self.view.clock.clone();
                sides(
                    ui,
                    |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.;
                            ui.label(eyebrow("WEDSTRIJDTIJD").color(NAV_TEXT));
                            ui.label(bold(clock, 37.).color(WHITE));
                        });
                    },
                    |ui| {
                        let active = self.view.active;
                        let started = self.view.phase == "started";
                        if self.view.phase == "finished" {
                            ui.horizontal(|ui| {
                                if ui.add(action("Bekijk uitslag")).clicked() {
                                    self.page = Page::Results;
                                }
                                if ui
                                    .add_enabled(self.can_switch(), secondary("Opnieuw starten"))
                                    .clicked()
                                {
                                    self.open(Dialog::Restart);
                                }
                            });
                            return;
                        }
                        // Reserve a separate position before Start so a second
                        // click at the same coordinates cannot trigger Finish.
                        if ui
                            .add_enabled(
                                matches!(self.view.phase.as_str(), "started" | "paused"),
                                action(format!("{}  Finish", icon::FLAG_CHECKERED)).fill(RED),
                            )
                            .clicked()
                        {
                            self.open(Dialog::Finish);
                        }
                        if started {
                            if ui
                                .add(secondary(format!("{}  Stil leggen", icon::PAUSE)))
                                .clicked()
                            {
                                self.run(async |d| d.pause().await);
                            }
                            if ui
                                .add_enabled(
                                    active && !self.timing.running(),
                                    secondary("Simuleer ronde"),
                                )
                                .clicked()
                            {
                                self.run(async |d| d.simulate_lap().await);
                            }
                        } else if !active {
                            if ui.add(action("Desk activeren")).clicked() {
                                self.desk.set_active(true);
                                self.view.active = true;
                            }
                        } else if self.view.phase == "idle" {
                            if ui.add(action("Begin · Verwerken")).clicked() {
                                self.run(async |d| d.process_race().await);
                            }
                        } else {
                            let label = if self.view.phase == "paused" {
                                "Hervatten"
                            } else {
                                "Start"
                            };
                            if ui
                                .add(action(format!("{}  {label}", icon::PLAY)).fill(GREEN))
                                .clicked()
                            {
                                self.run(async |d| d.start().await);
                            }
                        }
                    },
                );
            });
    }

    pub(super) fn race_page(&mut self, ui: &mut Ui) {
        let info = self.event_info();
        heading(ui, "Wedstrijd", &info, |ui| {
            if ui
                .add(secondary(format!("{}  Tijdwaarneming", icon::PULSE)))
                .clicked()
            {
                self.page = Page::Timing;
            }
            if ui
                .add(secondary(format!("{}  Live", icon::BROADCAST)))
                .clicked()
            {
                self.page = Page::Live;
            }
        });
        self.clock_panel(ui);
        self.metrics(ui);
        if self.view.phase == "idle" {
            ui.label(hint("Controleer eerst de startlijst. Met Begin · Verwerken sluit je de inschrijving. Start zet de klok aan."));
        }
        if self.view.phase == "started" && !self.view.active {
            ui.colored_label(
                RED,
                "De klok loopt, maar de desk is niet Actief. Nieuwe doorkomsten worden geweigerd.",
            );
        }
        let height = (ui.ctx().content_rect().height() - 554.).max(140.);
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (i, label) in [
                    "Huidige stand",
                    "Doorkomsten",
                    "Premies",
                    "Klassement",
                    "Logboek",
                    "Baanbeeld",
                ]
                .iter()
                .enumerate()
                {
                    if tab(ui, *label, self.race.panel == i) {
                        self.race.panel = i;
                    }
                }
                ui.checkbox(&mut self.show_names, "Namen");
            });
            match self.race.panel {
                0 => self.stand_table(ui, height),
                1 => self.passing_table(ui, height, false),
                2 => self.sprint_table(ui),
                3 => self.klassement_table(ui, height),
                5 => track::show(ui, &self.view, self.show_names, height),
                _ => self.log_table(ui, height),
            }
        });
        if matches!(self.view.phase.as_str(), "started" | "paused") {
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let label = |r: &crate::engine::EngineRider| {
                        if self.show_names {
                            format!("{}   {}", r.bib, r.name)
                        } else {
                            r.bib.clone()
                        }
                    };
                    let selected = self
                        .view
                        .race_riders
                        .iter()
                        .find(|r| Some(r.id) == self.race.rider)
                        .map(label)
                        .unwrap_or_else(|| "Rijder kiezen".into());
                    egui::ComboBox::from_id_salt("selected-rider")
                        .width(175.)
                        .truncate()
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            for r in self.view.race_riders.iter().filter(|r| r.status.racing()) {
                                ui.selectable_value(&mut self.race.rider, Some(r.id), label(r));
                            }
                        });
                    if let Some(id) = self.race.rider {
                        if ui
                            .add(secondary("Gemist +1"))
                            .on_hover_text("Voeg één gemiste ronde toe voor deze rijder")
                            .clicked()
                        {
                            self.run(async move |d| d.missed(id).await);
                        }
                        if ui.add(secondary("Finish rijder")).clicked() {
                            self.run(async move |d| d.finish_rider(id).await);
                        }
                    }
                    ui.separator();
                    let running = self.view.phase == "started";
                    if self.race.premie_count.is_empty() {
                        self.race.premie_count = "3".into();
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.race.premie_count)
                            .desired_width(36.)
                            .hint_text("3"),
                    );
                    if ui
                        .add_enabled(running, secondary("Premie"))
                        .on_hover_text("Leg het aangekondigde aantal premies vast")
                        .clicked()
                    {
                        match self.race.premie_count.trim().parse::<i32>() {
                            Ok(count) => {
                                self.run(async move |d| d.premie(count).await);
                            }
                            Err(_) => self.error("Vul een aantal premies tussen 1 en 10 in."),
                        }
                    }
                    if ui
                        .add_enabled(running, secondary(format!("{}  Premiebel", icon::BELL)))
                        .clicked()
                    {
                        self.run(async |d| d.premiebel().await);
                    }
                    if ui
                        .add_enabled(running, action("Premie vastleggen"))
                        .clicked()
                    {
                        self.race.sprint.clear();
                        self.race.sprint_lap = self.view.counters.kop;
                        self.open(Dialog::Sprint);
                    }
                    ui.separator();
                    if self.race.finish_lap.is_empty() {
                        self.race.finish_lap = self.view.counters.kop.max(1).to_string();
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.race.finish_lap)
                            .desired_width(36.)
                            .hint_text("Ronde"),
                    );
                    if ui.button("Ververs").clicked() {
                        self.race.finish_lap = self.view.counters.kop.max(1).to_string();
                    }
                    if ui
                        .add(secondary("Finish ronde"))
                        .on_hover_text(
                            "Finish rijders die deze ronde al hebben bereikt. Wie lager rijdt, blijft in de wedstrijd.",
                        )
                        .clicked()
                    {
                        match self.race.finish_lap.trim().parse::<i32>() {
                            Ok(lap) => {
                                self.run(async move |d| d.finish_ronde(lap).await);
                            }
                            Err(_) => self.error("Vul een finishronde in."),
                        }
                    }
                });
            });
        }
    }

    pub(super) fn event_info(&self) -> String {
        match (&self.view.event, &self.view.race) {
            (Some(e), Some(r)) => format!(
                "{}   /   {}   /   {} ronden",
                e.venue, r.name, r.planned_laps
            ),
            _ => "Geen wedstrijd geladen".into(),
        }
    }

    pub(super) fn stand_table(&self, ui: &mut Ui, height: f32) {
        if self.view.stand.is_empty() {
            empty(
                ui,
                icon::LIST_NUMBERS,
                "Geen startlijst",
                "Voeg eerst rijders toe bij Deelnemers.",
            );
            return;
        }
        if ui.available_width() < 1110. {
            // The right-hand operator controls stay visible on a laptop.
            // Group already contains the finish status for classified riders.
            let compact = ui.available_width() < 835.;
            let mut columns = vec![
                ("Nr.", 43.),
                ("Been", 55.),
                ("Relnr.", 88.),
                ("Naam", 107.),
                ("Rnd", 49.),
                ("Tijd", 88.),
                ("Groep", 105.),
                ("Kop", 87.),
                ("Int", 87.),
            ];
            if !compact {
                columns.extend([("Laatste", 85.), ("Snelste", 85.)]);
            }
            table(
                ui,
                "compact-stand",
                &columns,
                self.view.stand.len(),
                height,
                false,
                |i| {
                    let r = &self.view.stand[i];
                    let mut out = vec![
                        r.nr.to_string(),
                        r.bib.clone(),
                        r.relnr.clone(),
                        self.rider_name(&r.name),
                        r.laps.to_string(),
                        r.time.clone(),
                        r.group.clone(),
                        r.kop.clone(),
                        r.interval.clone(),
                    ];
                    if !compact {
                        out.extend([r.last_lap.clone(), r.fastest_lap.clone()]);
                    }
                    out
                },
            );
            return;
        }
        table(
            ui,
            "stand",
            &[
                ("Pos.", 54.),
                ("Been", 62.),
                ("Relnr.", 96.),
                ("Naam", 140.),
                ("Ronde", 72.),
                ("Tijd", 98.),
                ("Groep", 105.),
                ("Status", 115.),
                ("Voor", 88.),
                ("Kop", 88.),
                ("Int", 88.),
                ("Laatste", 88.),
                ("Snelste", 88.),
            ],
            self.view.stand.len(),
            height,
            false,
            |i| {
                let r = &self.view.stand[i];
                vec![
                    r.nr.to_string(),
                    r.bib.clone(),
                    r.relnr.clone(),
                    self.rider_name(&r.name),
                    r.laps.to_string(),
                    r.time.clone(),
                    r.group.clone(),
                    r.status.clone(),
                    r.voor.clone(),
                    r.kop.clone(),
                    r.interval.clone(),
                    r.last_lap.clone(),
                    r.fastest_lap.clone(),
                ]
            },
        );
    }

    pub(super) fn passing_table(&mut self, ui: &mut Ui, height: f32, technical: bool) {
        if self.view.passings.is_empty() {
            empty(
                ui,
                icon::PULSE,
                "Nog geen doorkomsten",
                "Na de start zie je hier de nieuwste doorkomst bovenaan.",
            );
            return;
        }
        let mut columns = vec![
            ("Tijd / +race", 115.),
            ("Been", 57.),
            ("Relnr.", 96.),
            ("Naam", 119.),
            ("Ronde", 65.),
        ];
        if technical {
            columns.extend([
                ("Transponder", 126.),
                ("Hits", 54.),
                ("Sterkte", 74.),
                ("Decoder", 94.),
                ("Bron", 87.),
            ]);
        }
        columns.push(("Verwerking", if technical { 190. } else { 140. }));
        let editable = self.view.phase == "paused" && self.page != Page::Live;
        if editable {
            ui.label(hint("Klik op een meting om deze uit te sluiten of te herstellen. De ronden worden opnieuw berekend."));
        }
        let picked = table(
            ui,
            "passings",
            &columns,
            self.view.passings.len(),
            height,
            editable,
            |i| {
                let p = &self.view.passings[i];
                let mut out = vec![
                    p.tijd.clone(),
                    p.bib.clone(),
                    p.relnr.clone(),
                    self.rider_name(&p.naam),
                    p.lap.map(|v| v.to_string()).unwrap_or_default(),
                ];
                if technical {
                    out.extend([
                        p.transponder.clone(),
                        p.hits.to_string(),
                        p.strength.to_string(),
                        p.decoder.clone(),
                        p.source.clone(),
                    ]);
                }
                out.push(if p.counted {
                    "Geteld".into()
                } else {
                    p.reden.clone()
                });
                out
            },
        );
        if let Some(i) = picked {
            let p = &self.view.passings[i];
            let exclude = p.reden != crate::engine::EXCLUDED;
            if let Some(rider) = p
                .rider_id
                .filter(|_| p.counted || !exclude || p.reden == crate::engine::BASELINE)
            {
                self.open(Dialog::Passing {
                    rider,
                    id: p.id,
                    exclude,
                });
            } else {
                self.error("Deze doorkomst is al door de tijdwaarneming genegeerd.");
            }
        }
    }

    pub(super) fn passing_dialog(&mut self, ui: &mut Ui, rider: Uuid, id: i64, exclude: bool) {
        let action_name = if exclude { "Uitsluiten" } else { "Herstellen" };
        ui.label(bold(format!("Meting {id} · {action_name}"), 21.));
        if let Some(p) = self.view.passings.iter().find(|p| p.id == id) {
            ui.label(format!(
                "Beennummer {} · Relnr. {} · {}",
                p.bib, p.relnr, p.tijd
            ));
        }
        ui.label("De oorspronkelijke meting blijft bewaard. Deze correctie verschijnt in het logboek en op het livebord als je publiceert.");
        ui.horizontal(|ui| {
            if ui.add(action(action_name)).clicked()
                && self.run(async move |d| d.set_excluded(rider, id, exclude).await)
            {
                self.dialog = None;
                self.ok("Ronden opnieuw berekend.");
            }
            if ui.add(secondary("Annuleren")).clicked() {
                ui.close();
            }
        });
    }

    fn sprint_table(&self, ui: &mut Ui) {
        if self.view.sprints.is_empty() {
            ui.label(hint("Er zijn nog geen premie-uitslagen vastgelegd."));
        } else {
            table(
                ui,
                "sprints",
                &[
                    ("Premie", 82.),
                    ("Ronde", 85.),
                    ("Tijd", 95.),
                    ("Volgorde (beennummers)", 350.),
                ],
                self.view.sprints.len(),
                200.,
                false,
                |i| {
                    let sprint = &self.view.sprints[i];
                    vec![
                        sprint.round.to_string(),
                        sprint.lap.to_string(),
                        sprint
                            .at
                            .with_timezone(&Amsterdam)
                            .format("%H:%M:%S")
                            .to_string(),
                        sprint.bibs.join("   /   "),
                    ]
                },
            );
        }
    }

    pub(super) fn race_dialog(&mut self, ui: &mut Ui, dialog: Dialog) {
        if dialog == Dialog::Finish {
            ui.label(bold("Wedstrijd finishen?", 22.));
            ui.label("De overgebleven rijders worden geklasseerd en de uitslag wordt opgeslagen. Daarna kun je het evenement opnieuw starten of een nieuw evenement maken.");
        } else if let Dialog::Log(id) = dialog {
            ui.label(bold("Logregel wijzigen", 22.));
            ui.label("Alleen Premie, PremieBel en Sprint kunnen worden aangepast.");
            field(ui, "Notitie", &mut self.race.log_note, "Notitie");
            ui.horizontal(|ui| {
                if ui.add(action("Opslaan")).clicked() {
                    let note = self.race.log_note.clone();
                    if self.run(async move |d| d.update_log(id, &note).await) {
                        self.dialog = None;
                        self.ok("Logregel opgeslagen.");
                    }
                }
                if ui.add(secondary("Verwijderen").fill(RED)).clicked()
                    && self.run(async move |d| d.delete_log(id).await)
                {
                    self.dialog = None;
                    self.ok("Logregel verwijderd.");
                }
                if ui.add(secondary("Annuleren")).clicked() {
                    ui.close();
                }
            });
            return;
        } else {
            ui.label(bold("Premie vastleggen", 22.));
            ui.label(format!(
                "Ronde {} · Voer maximaal tien beennummers in op volgorde van binnenkomst.",
                self.race.sprint_lap
            ));
            field(
                ui,
                "Beennummers",
                &mut self.race.sprint,
                "Bijv. 12, 05, 7. Bij hetzelfde beennummer: relatienummer of 12/Dames",
            );
        }
        ui.horizontal(|ui| {
            let confirmed = if dialog == Dialog::Finish {
                ui.add(action("Finish bevestigen").fill(RED)).clicked()
                    && self.run(async |d| d.finish().await)
            } else if ui.add(action("Uitslag vastleggen")).clicked() {
                let bibs = self.race.sprint.split(',').map(str::to_owned).collect();
                let lap = self.race.sprint_lap;
                self.run(async move |d| d.record_sprint_at(lap, bibs).await)
            } else {
                false
            };
            if confirmed {
                self.dialog = None;
                if dialog == Dialog::Finish {
                    self.page = Page::Results;
                } else {
                    self.race.panel = 2;
                }
            }
            if ui.add(secondary("Annuleren")).clicked() {
                ui.close();
            }
        });
    }

    fn log_table(&mut self, ui: &mut Ui, height: f32) {
        let events = self.view.race_events.clone();
        if events.is_empty() {
            empty(
                ui,
                icon::LIST,
                "Nog geen logboek",
                "Begin, start en premies verschijnen hier.",
            );
            return;
        }
        ui.label(hint(
            "Klik op Premie, PremieBel of Sprint om de notitie te wijzigen of de regel te verwijderen.",
        ));
        let picked = table(
            ui,
            "race-log",
            &[
                ("Tijd", 102.),
                ("Actie", 126.),
                ("Sessie", 80.),
                ("Groep", 75.),
                ("Notitie", 330.),
            ],
            events.len(),
            height,
            true,
            |i| {
                let e = &events[events.len() - 1 - i];
                vec![
                    e.at.with_timezone(&Amsterdam)
                        .format("%H:%M:%S")
                        .to_string(),
                    e.event_type.clone(),
                    e.session_nr.to_string(),
                    e.group_nr.to_string(),
                    e.note.clone(),
                ]
            },
        );
        if let Some(i) = picked {
            let event = &events[events.len() - 1 - i];
            if matches!(event.event_type.as_str(), "Premie" | "PremieBel" | "Sprint") {
                self.race.log_note = if event.event_type == "Sprint" {
                    serde_json::from_str::<serde_json::Value>(&event.note)
                        .ok()
                        .and_then(|value| {
                            value.get("bibs").and_then(|bibs| {
                                bibs.as_array().map(|items| {
                                    items
                                        .iter()
                                        .filter_map(|item| item.as_str())
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                })
                            })
                        })
                        .unwrap_or_else(|| event.note.clone())
                } else {
                    event.note.clone()
                };
                self.open(Dialog::Log(event.id));
            } else {
                self.error(
                    "Alleen Premie, PremieBel en Sprint kunnen worden gewijzigd of verwijderd.",
                );
            }
        }
    }

    fn klassement_rows(&self) -> Vec<Vec<String>> {
        if self.view.phase == "finished" && !self.view.results.is_empty() {
            self.view
                .results
                .iter()
                .map(|result| {
                    let rider = self
                        .view
                        .riders
                        .iter()
                        .find(|rider| rider.id == result.rider_id);
                    vec![
                        result.rank.map(|rank| rank.to_string()).unwrap_or_default(),
                        rider.map(|rider| rider.bib.clone()).unwrap_or_default(),
                        rider.map(|rider| rider.relnr.clone()).unwrap_or_default(),
                        rider
                            .map(|rider| rider.category.clone())
                            .unwrap_or_default(),
                        rider
                            .map(|rider| self.rider_name(&rider.name))
                            .unwrap_or_default(),
                        result.laps.to_string(),
                        result
                            .time_ms
                            .map(crate::engine::format_gap_ms)
                            .unwrap_or_default(),
                        result.status.clone(),
                        result.kop.clone(),
                        result.interval.clone(),
                    ]
                })
                .collect()
        } else {
            self.view
                .stand
                .iter()
                .map(|row| {
                    vec![
                        row.nr.to_string(),
                        row.bib.clone(),
                        row.relnr.clone(),
                        row.category.clone(),
                        self.rider_name(&row.name),
                        row.laps.to_string(),
                        row.time.clone(),
                        row.status.clone(),
                        row.kop.clone(),
                        row.interval.clone(),
                    ]
                })
                .collect()
        }
    }

    fn klassement_table(&mut self, ui: &mut Ui, height: f32) {
        ui.label(hint(
            "Klassement van de desk. Dit is geen officiële federatie-uitslag.",
        ));
        self.export_buttons(ui, crate::export::Report::Klassement);
        let rows = self.klassement_rows();
        if rows.is_empty() {
            empty(
                ui,
                icon::LIST_NUMBERS,
                "Nog geen klassement",
                "Laad een wedstrijd met rijders.",
            );
            return;
        }
        table(
            ui,
            "klassement",
            &[
                ("Pos.", 54.),
                ("Been", 62.),
                ("Relnr.", 96.),
                ("Cat.", 80.),
                ("Naam", 140.),
                ("Ronde", 72.),
                ("Tijd", 98.),
                ("Status", 115.),
                ("Kop", 88.),
                ("Int", 88.),
            ],
            rows.len(),
            height,
            false,
            |i| rows[i].clone(),
        );
    }

    pub(super) fn results(&mut self, ui: &mut Ui) {
        let finished = self.view.phase == "finished";
        heading(ui, "Uitslag", &self.event_info(), |ui| {
            if ui
                .add_enabled(
                    finished,
                    action(format!("{}  Synchroniseer archief", icon::CLOUD_ARROW_UP)),
                )
                .clicked()
            {
                self.sync_archive();
            }
            if finished {
                self.export_buttons(ui, crate::export::Report::Results);
            }
            self.export_buttons(ui, crate::export::Report::Klassement);
        });
        if finished {
            card(ui, |ui| {
                sides(
                    ui,
                    |ui| title(ui, icon::MEDAL, "Eindstand"),
                    |ui| {
                        ui.checkbox(&mut self.show_names, "Namen");
                        if ui.add(secondary("Einde")).clicked()
                            && self.run(async |d| d.end_race().await)
                        {
                            self.ok("Einde vastgelegd in het logboek.");
                        }
                    },
                );
                let length = self.view.race.as_ref().unwrap().lap_length_m;
                table(
                    ui,
                    "results",
                    &[
                        ("Rang", 65.),
                        ("Been", 64.),
                        ("Relnr.", 96.),
                        ("Naam", 162.),
                        ("Ronden", 81.),
                        ("Tijd", 108.),
                        ("km/u", 75.),
                        ("Status", 106.),
                        ("Kop", 98.),
                        ("Int", 88.),
                    ],
                    self.view.results.len(),
                    410.,
                    false,
                    |i| {
                        let r = &self.view.results[i];
                        let rider = self.view.riders.iter().find(|v| v.id == r.rider_id);
                        vec![
                            r.rank.map(|v| v.to_string()).unwrap_or_default(),
                            rider.map(|v| v.bib.clone()).unwrap_or_default(),
                            rider.map(|v| v.relnr.clone()).unwrap_or_default(),
                            rider.map(|v| self.rider_name(&v.name)).unwrap_or_default(),
                            r.laps.to_string(),
                            r.time_ms.map(format_gap_ms).unwrap_or_default(),
                            average_kmh(r.laps, length, r.time_ms)
                                .map(|v| format!("{v:.1}"))
                                .unwrap_or_default(),
                            r.status.clone(),
                            r.kop.clone(),
                            r.interval.clone(),
                        ]
                    },
                );
            });
            card(ui, |ui| {
                title(ui, icon::BELL, "Premies");
                self.sprint_table(ui);
            });
        } else {
            card(ui, |ui| {
                empty(
                    ui,
                    icon::TROPHY,
                    "Nog geen uitslag",
                    "Na de finish verschijnt de lokale uitslag hier.",
                );
            });
        }
        card(ui, |ui| {
            title(ui, icon::TROPHY, "Klassement");
            self.klassement_table(ui, 280.);
        });
    }
}
