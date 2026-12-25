use super::*;
use crate::deelnemers::ja_nee;
use crate::models::{NewRider, RiderPatch};

#[derive(Default)]
pub(super) struct Roster {
    filter: usize,
    search: String,
    edit: Option<Uuid>,
    form: RiderForm,
    archive_search: String,
    archive_loaded: bool,
    archive_results: bool,
}

impl Roster {
    pub(super) fn reset_race(&mut self) {
        self.filter = 0;
        self.search.clear();
        self.edit = None;
        self.form = Default::default();
    }
}

#[derive(Default)]
struct RiderForm {
    number: String,
    bib: String,
    name: String,
    club: String,
    chip: String,
    signed: bool,
    competition: bool,
}

fn matches(term: &str, values: &[&str]) -> bool {
    term.is_empty() || values.iter().any(|v| v.to_lowercase().contains(term))
}

impl DeskApp {
    pub(super) fn rider_name(&self, name: &str) -> String {
        if self.show_names {
            name.to_owned()
        } else {
            "—".into()
        }
    }

    fn new_rider(&mut self, dialog: Dialog, number: &str) {
        self.roster.edit = None;
        self.roster.form = RiderForm {
            number: number.to_string(),
            signed: true,
            competition: true,
            ..Default::default()
        };
        self.open(dialog);
    }

    fn edit_rider(&mut self, number: &str) {
        if let Some(r) = self.view.riders.iter().find(|r| r.relnr == number) {
            self.roster.edit = Some(r.id);
            self.roster.form = RiderForm {
                number: r.relnr.clone(),
                bib: r.bib.clone(),
                name: r.name.clone(),
                club: r.club.clone(),
                chip: r.transponder.clone().unwrap_or_default(),
                signed: r.signed_on,
                competition: r.competition,
            };
            self.open(Dialog::Rider);
        }
    }

    pub(super) fn people(&mut self, ui: &mut Ui) {
        let editable = self.view.phase == "idle";
        heading(
            ui,
            "Deelnemers",
            if editable {
                "Klik op een rij om de inschrijving of transponder te wijzigen."
            } else {
                "De startlijst is gesloten. De tijden volgen de wedstrijd."
            },
            |ui| {
                if ui
                    .add_enabled(editable, action(format!("{}  Deelnemer", icon::PLUS)))
                    .clicked()
                {
                    self.new_rider(Dialog::Rider, "");
                }
                if ui.add_enabled(editable, secondary("Uit archief")).clicked() {
                    self.new_rider(Dialog::Pull, "");
                }
                if save_file(ui, "Uitvoer") {
                    match self.desk.export_participants(&self.view.participants) {
                        Ok(text) => self.save("deelnemers.tsv", text),
                        Err(err) => self.error(err),
                    }
                }
            },
        );
        let total = self.view.riders.len();
        let signed = self
            .view
            .riders
            .iter()
            .filter(|r| r.signed_on && r.competition)
            .count();
        ui.columns(4, |c| {
            metric(
                &mut c[0],
                "Ingeschreven",
                total.to_string(),
                icon::USERS_THREE,
                BLUE,
            );
            metric(
                &mut c[1],
                "Startgerechtigd",
                signed.to_string(),
                icon::CHECK_CIRCLE,
                GREEN,
            );
            metric(
                &mut c[2],
                "Nog te controleren",
                self.view.not_ready.len().to_string(),
                icon::LIST_CHECKS,
                ORANGE,
            );
            metric(
                &mut c[3],
                "Onbekende chips",
                self.view.unknown_chips.len().to_string(),
                icon::RADIO,
                MUTED,
            );
        });
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (i, label) in [
                    "Startlijst",
                    "Rondetijden",
                    "Niet getekend / niet gezien",
                    "Onbekende chips",
                ]
                .iter()
                .enumerate()
                {
                    if tab(ui, *label, self.roster.filter == i) {
                        self.roster.filter = i;
                    }
                }
                ui.checkbox(&mut self.show_names, "Namen");
                input(ui, &mut self.roster.search, "Zoeken…", 180.);
            });
            let term = self.roster.search.trim().to_lowercase();
            let height = (ui.ctx().content_rect().height() - 400.).max(220.);
            match self.roster.filter {
                0 | 1 => {
                    let rows: Vec<_> = self
                        .view
                        .participants
                        .iter()
                        .filter(|r| matches(&term, &[&r.name, &r.bib, &r.relnr]))
                        .collect();
                    if rows.is_empty() {
                        empty(
                            ui,
                            icon::USERS_THREE,
                            "Geen deelnemers gevonden",
                            "Voeg een deelnemer toe of pas de zoekopdracht aan.",
                        );
                        return;
                    }
                    let split_times = self.roster.filter == 1;
                    let headers = if split_times {
                        &[
                            ("Been", 56.),
                            ("Naam", 125.),
                            ("Rnd", 52.),
                            ("Tijd", 95.),
                            ("Kop", 91.),
                            ("Int", 91.),
                            ("Laatste", 94.),
                            ("Snelste", 94.),
                        ][..]
                    } else {
                        &[
                            ("Been", 55.),
                            ("Naam", 126.),
                            ("Relnr.", 83.),
                            ("Transponder", 110.),
                            ("Getekend", 83.),
                            ("Comp.", 63.),
                            ("Ronde", 63.),
                            ("Groep", 104.),
                            ("Status", 110.),
                            ("Laatst gezien", 108.),
                        ][..]
                    };
                    let picked = table(
                        ui,
                        if split_times {
                            "participant-times"
                        } else {
                            "participants"
                        },
                        headers,
                        rows.len(),
                        height,
                        editable,
                        |i| {
                            let r = rows[i];
                            if split_times {
                                return vec![
                                    r.bib.clone(),
                                    self.rider_name(&r.name),
                                    r.laps.to_string(),
                                    r.time.clone(),
                                    r.kop.clone(),
                                    r.interval.clone(),
                                    r.last_lap.clone(),
                                    r.fastest_lap.clone(),
                                ];
                            }
                            let chip = self
                                .view
                                .riders
                                .iter()
                                .find(|v| v.relnr == r.relnr)
                                .and_then(|v| v.transponder.clone())
                                .unwrap_or_default();
                            vec![
                                r.bib.clone(),
                                self.rider_name(&r.name),
                                r.relnr.clone(),
                                chip,
                                ja_nee(r.signed_on).into(),
                                ja_nee(r.competition).into(),
                                r.laps.to_string(),
                                r.group.clone(),
                                r.status.clone(),
                                r.last_seen.clone(),
                            ]
                        },
                    );
                    if let Some(i) = picked {
                        self.edit_rider(&rows[i].relnr.clone());
                    }
                }
                2 => {
                    let rows: Vec<_> = self
                        .view
                        .not_ready
                        .iter()
                        .filter(|r| matches(&term, &[&r.name, &r.bib, &r.relnr]))
                        .collect();
                    if rows.is_empty() {
                        empty(
                            ui,
                            icon::CHECK_CIRCLE,
                            "Geen openstaande controles",
                            "Hier staan niet-getekende en nog niet gedetecteerde rijders.",
                        );
                        return;
                    }
                    let picked = table(
                        ui,
                        "unchecked",
                        &[
                            ("Been", 64.),
                            ("Naam", 170.),
                            ("Relnr.", 105.),
                            ("Getekend", 100.),
                            ("Laatst gezien", 120.),
                        ],
                        rows.len(),
                        height,
                        editable,
                        |i| {
                            let r = rows[i];
                            vec![
                                r.bib.clone(),
                                self.rider_name(&r.name),
                                r.relnr.clone(),
                                ja_nee(r.signed_on).into(),
                                r.last_seen.clone(),
                            ]
                        },
                    );
                    if let Some(i) = picked {
                        self.edit_rider(&rows[i].relnr.clone());
                    }
                }
                _ => {
                    let rows: Vec<_> = self
                        .view
                        .unknown_chips
                        .iter()
                        .filter(|r| matches(&term, &[&r.transponder]))
                        .collect();
                    if rows.is_empty() {
                        empty(
                            ui,
                            icon::CHECK_CIRCLE,
                            "Geen onbekende chips",
                            "Niet-gekoppelde transponders verschijnen hier.",
                        );
                        return;
                    }
                    table(
                        ui,
                        "unknown",
                        &[
                            ("Transponder", 145.),
                            ("Tijd", 100.),
                            ("Hits", 85.),
                            ("Sterkte", 80.),
                            ("In andere wedstrijd", 176.),
                        ],
                        rows.len(),
                        height,
                        false,
                        |i| {
                            let r = rows[i];
                            vec![
                                r.transponder.clone(),
                                r.time.clone(),
                                r.hits.to_string(),
                                r.strength.to_string(),
                                ja_nee(r.in_other_race).into(),
                            ]
                        },
                    );
                }
            }
        });
    }

    pub(super) fn rider_dialog(&mut self, ui: &mut Ui, dialog: Dialog) {
        if let Dialog::Delete(id) = dialog {
            ui.label(bold("Deelnemer verwijderen?", 21.));
            ui.label(format!(
                "Verwijder {} (nr. {}) uit dit evenement.",
                self.roster.form.name, self.roster.form.bib
            ));
            ui.horizontal(|ui| {
                if ui.add(action("Verwijderen").fill(RED)).clicked()
                    && self.run(async move |d| d.delete_rider(id).await)
                {
                    self.dialog = None;
                    self.ok("Deelnemer verwijderd.");
                }
                if ui.add(secondary("Annuleren")).clicked() {
                    ui.close();
                }
            });
            return;
        }
        let pull = dialog == Dialog::Pull;
        let id = self.roster.edit;
        ui.label(bold(
            if pull {
                "Uit landelijk archief"
            } else if id.is_some() {
                "Deelnemer bewerken"
            } else {
                "Deelnemer toevoegen"
            },
            22.,
        ));
        let f = &mut self.roster.form;
        ui.columns(2, |c| {
            field(&mut c[0], "Relatienummer", &mut f.number, "Relnr.");
            field(&mut c[1], "Beennummer", &mut f.bib, "Nr.");
        });
        if !pull {
            field(ui, "Naam", &mut f.name, "Voor- en achternaam");
            field(ui, "Club", &mut f.club, "Vereniging");
        }
        field(ui, "Transponders", &mut f.chip, "Bijv. T001, T101");
        if !pull {
            ui.horizontal(|ui| {
                ui.checkbox(&mut f.signed, "Getekend");
                ui.checkbox(&mut f.competition, "In competitie");
            });
        }
        ui.horizontal(|ui| {
            if ui
                .add(action(if pull {
                    "Ophalen"
                } else if id.is_some() {
                    "Opslaan"
                } else {
                    "Toevoegen"
                }))
                .clicked()
            {
                let f = &self.roster.form;
                let input = NewRider {
                    relnr: f.number.clone(),
                    bib: f.bib.clone(),
                    name: f.name.clone(),
                    club: f.club.clone(),
                    transponder: Some(f.chip.clone()),
                    signed_on: f.signed,
                    competition: f.competition,
                };
                let saved = self.run(async move |d| {
                    if pull {
                        d.pull_rider(&input.relnr, &input.bib, input.transponder)
                            .await
                    } else if let Some(id) = id {
                        d.update_rider(
                            id,
                            RiderPatch {
                                relnr: Some(input.relnr),
                                bib: Some(input.bib),
                                name: Some(input.name),
                                club: Some(input.club),
                                transponder: input.transponder,
                                signed_on: Some(input.signed_on),
                                competition: Some(input.competition),
                            },
                        )
                        .await
                    } else {
                        d.add_rider(input).await
                    }
                });
                if saved {
                    self.dialog = None;
                    self.page = Page::People;
                    self.roster.reset_race();
                    self.ok("Deelnemer opgeslagen.");
                }
            }
            if ui.add(secondary("Annuleren")).clicked() {
                ui.close();
            }
            if let Some(id) = id {
                if ui
                    .add(egui::Button::new(bold("Verwijderen", 13.).color(RED)).frame(false))
                    .clicked()
                {
                    self.open(Dialog::Delete(id));
                }
            }
        });
    }

    pub(super) fn sync_archive(&mut self) {
        match self.runtime.block_on(self.desk.sync()) {
            Ok(report) => {
                self.roster.archive_loaded = false;
                if self.refresh() {
                    self.ok(format!(
                        "Archief bijgewerkt: {} rijders, {} uitslagen.",
                        report.riders, report.results
                    ));
                }
            }
            Err(err) => self.error(err),
        }
    }

    pub(super) fn archive(&mut self, ui: &mut Ui) {
        heading(
            ui,
            "Landelijk archief",
            "Rijders en uitslagen uit de centrale database.",
            |ui| {
                if ui
                    .add(action(format!(
                        "{}  Archief vernieuwen",
                        icon::ARROWS_CLOCKWISE
                    )))
                    .clicked()
                {
                    self.roster.archive_loaded = self.run(async |d| d.refresh_archive().await);
                }
                if ui
                    .add_enabled(self.view.phase == "finished", secondary("Synchroniseren"))
                    .clicked()
                {
                    self.sync_archive();
                }
            },
        );
        card(ui, |ui| {
            ui.horizontal(|ui| {
                if tab(ui, "Rijders", !self.roster.archive_results) {
                    self.roster.archive_results = false;
                }
                if tab(ui, "Uitslagen", self.roster.archive_results) {
                    self.roster.archive_results = true;
                }
                input(
                    ui,
                    &mut self.roster.archive_search,
                    "Zoek op naam, club of nummer",
                    280.,
                );
            });
            if !self.roster.archive_loaded {
                empty(
                    ui,
                    icon::ARCHIVE,
                    "Archief niet ingelezen",
                    "Kies Archief vernieuwen om de laatste gegevens op te halen.",
                );
                return;
            }
            let term = self.roster.archive_search.trim().to_lowercase();
            let height = (ui.ctx().content_rect().height() - 310.).max(240.);
            if self.roster.archive_results {
                let rows: Vec<_> = self
                    .view
                    .central_results
                    .iter()
                    .filter(|r| {
                        matches(
                            &term,
                            &[&r.event_name, &r.race_name, &r.relnr, &r.rider_name, &r.bib],
                        )
                    })
                    .collect();
                table(
                    ui,
                    "archive-results",
                    &[
                        ("Rang", 60.),
                        ("Been", 66.),
                        ("Naam", 165.),
                        ("Evenement", 170.),
                        ("Wedstrijd", 140.),
                        ("Ronden", 72.),
                        ("Tijd", 90.),
                        ("Status", 110.),
                    ],
                    rows.len(),
                    height,
                    false,
                    |i| {
                        let r = rows[i];
                        vec![
                            r.rank.map(|n| n.to_string()).unwrap_or_default(),
                            r.bib.clone(),
                            self.rider_name(&r.rider_name),
                            r.event_name.clone(),
                            r.race_name.clone(),
                            r.laps.to_string(),
                            r.time_ms.map(format_gap_ms).unwrap_or_default(),
                            r.status.clone(),
                        ]
                    },
                );
            } else {
                let rows: Vec<_> = self
                    .view
                    .central_riders
                    .iter()
                    .filter(|r| matches(&term, &[&r.name, &r.club, &r.relnr]))
                    .collect();
                let editable = self.view.loaded && self.view.phase == "idle";
                if editable {
                    ui.label(hint(
                        "Klik op een rijder om deze toe te voegen aan de startlijst.",
                    ));
                }
                let picked = table(
                    ui,
                    "archive",
                    &[("Relatienummer", 150.), ("Naam", 210.), ("Club", 190.)],
                    rows.len(),
                    height,
                    editable,
                    |i| {
                        let r = rows[i];
                        vec![r.relnr.clone(), self.rider_name(&r.name), r.club.clone()]
                    },
                );
                if let Some(i) = picked {
                    self.new_rider(Dialog::Pull, &rows[i].relnr.clone());
                }
            }
        });
    }
}
