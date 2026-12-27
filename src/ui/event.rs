use super::*;
use crate::models::{NewEvent, NewRider, RaceRecord, RaceSettingsPatch};
use chrono::NaiveDate;

pub(super) struct EventForm {
    name: String,
    venue: String,
    date: String,
    race: String,
    laps: String,
}

impl Default for EventForm {
    fn default() -> Self {
        Self {
            name: String::new(),
            venue: String::new(),
            date: Utc::now()
                .with_timezone(&Amsterdam)
                .format("%d-%m-%Y")
                .to_string(),
            race: "Wedstrijd 1".into(),
            laps: "40".into(),
        }
    }
}

#[derive(Default)]
pub(super) struct Settings {
    name: String,
    laps: String,
    length: String,
    start_at_finish: bool,
    auto_finish: bool,
    behind: String,
    interval: String,
    minimum: String,
}

impl From<&RaceRecord> for Settings {
    fn from(race: &RaceRecord) -> Self {
        Self {
            name: race.name.clone(),
            laps: race.planned_laps.to_string(),
            length: race.lap_length_m.to_string(),
            start_at_finish: race.start_at_finish,
            auto_finish: race.auto_finish,
            behind: race.auto_finish_laps_behind.to_string(),
            interval: race.auto_finish_max_interval_secs.to_string(),
            minimum: race.duplicate_window_ms.to_string(),
        }
    }
}

impl Settings {
    fn patch(&self) -> Result<RaceSettingsPatch, &'static str> {
        let number =
            |value: &str| {
                value.trim().parse::<i32>().map(Some).map_err(|_| {
                    "Vul bij alle afstanden, ronden en intervallen een geheel getal in."
                })
            };
        Ok(RaceSettingsPatch {
            name: Some(self.name.trim().into()),
            planned_laps: number(&self.laps)?,
            lap_length_m: number(&self.length)?,
            start_at_finish: Some(self.start_at_finish),
            auto_finish: Some(self.auto_finish),
            auto_finish_laps_behind: number(&self.behind)?,
            auto_finish_max_interval_secs: number(&self.interval)?,
            duplicate_window_ms: number(&self.minimum)?,
        })
    }
}

impl DeskApp {
    fn new_event_button(&mut self, ui: &mut Ui) {
        if ui
            .add_enabled(
                self.can_switch(),
                action(format!("{}  Nieuw evenement", icon::PLUS)),
            )
            .on_disabled_hover_text("Pauzeer de wedstrijd en stop de decoder.")
            .clicked()
        {
            self.event_form = Default::default();
            self.open(Dialog::Event);
        }
    }

    pub(super) fn need_event(&mut self, ui: &mut Ui) {
        heading(
            ui,
            "Evenement kiezen",
            "Laad een lokale wedstrijd of maak een nieuw evenement.",
            |ui| {
                self.new_event_button(ui);
            },
        );
        self.event_list(ui);
    }

    pub(super) fn dashboard(&mut self, ui: &mut Ui) {
        heading(
            ui,
            "Overzicht",
            "Beheer je evenement, tijdwaarneming en live uitslagen.",
            |ui| {
                self.new_event_button(ui);
            },
        );
        let race = self.view.race.clone();
        let event = self.view.event.clone();
        let title_text = event
            .as_ref()
            .map(|e| e.name.as_str())
            .unwrap_or("Klaar voor de start?");
        let description = match (&event, &race) {
            (Some(e), Some(r)) => format!(
                "{}    /    {}    /    {} × {} m",
                e.venue, r.name, r.planned_laps, r.lap_length_m
            ),
            _ => "Laad een evenement of verken de desk met vijf oefenrijders.".into(),
        };
        let compact = ui.ctx().content_rect().height() < 810.;
        Frame::new()
            .fill(Color32::from_rgb(19, 43, 86))
            .inner_margin(Margin::symmetric(26, if compact { 12 } else { 24 }))
            .corner_radius(16)
            .show(ui, |ui| {
                let width = ui.available_width();
                let top = ui.next_widget_position();
                ui.set_width(width);
                let size = vec2((width * 0.38).min(460.), if compact { 130. } else { 150. });
                ui.set_min_height(size.y);
                let area = egui::Rect::from_min_size(top + vec2(width - size.x, 0.), size);
                let board = race.as_ref().map(|_| self.view.remaining_laps());
                rink_graphic(ui, area, board);
                ui.allocate_ui_with_layout(
                    vec2(width - size.x - 12., size.y),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = if compact { 4. } else { 8. };
                        ui.label(
                            eyebrow(if event.is_some() {
                                "HUIDIG EVENEMENT"
                            } else {
                                "WEDSTRIJDDESK"
                            })
                            .color(ICE),
                        );
                        ui.add(
                            egui::Label::new(
                                bold(title_text, 29.)
                                    .extra_letter_spacing(-0.7)
                                    .color(WHITE),
                            )
                            .truncate(),
                        );
                        ui.add(
                            egui::Label::new(RichText::new(description).size(14.).color(NAV_TEXT))
                                .truncate(),
                        );
                        ui.add_space(7.);
                        ui.horizontal(|ui| {
                            if race.is_some() {
                                if ui
                                    .add(action(format!("Naar wedstrijd   {}", icon::ARROW_RIGHT)))
                                    .clicked()
                                {
                                    self.page = Page::Race;
                                }
                                if ui.add(secondary("Deelnemers")).clicked() {
                                    self.page = Page::People;
                                }
                            } else if ui
                                .add(action(format!("{}  Oefenwedstrijd", icon::PLAY_CIRCLE)))
                                .clicked()
                            {
                                self.open(Dialog::Practice);
                            }
                        });
                    },
                );
            });
        if self.view.loaded && !compact {
            self.metrics(ui);
        }
        let left = ui.available_width() * 0.6;
        split(ui, left, |list, setup| {
            self.event_list(list);
            card(setup, |ui| {
                title(ui, icon::CHECKS, "Voorbereiding");
                let ready = self
                    .view
                    .riders
                    .iter()
                    .filter(|r| r.signed_on && r.competition)
                    .count();
                for (ok, label, info, page) in [
                    (
                        self.view.loaded,
                        "IJsbaan en afstand",
                        "Evenement en ronden",
                        Page::Rink,
                    ),
                    (
                        ready > 0,
                        "Startlijst",
                        "Rijders en transponders",
                        Page::People,
                    ),
                    (
                        self.view.active,
                        "Tijdwaarneming",
                        "Decoder of simulatie",
                        Page::Timing,
                    ),
                    (
                        self.live.confirmed(),
                        "Live Marathon",
                        "Optioneel · Supabase",
                        Page::Live,
                    ),
                ] {
                    sides(
                        ui,
                        |ui| {
                            let (glyph, color) = if ok {
                                (icon::CHECK_CIRCLE, GREEN)
                            } else {
                                (icon::CIRCLE, MUTED)
                            };
                            ui.label(symbol(glyph, 21., color));
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.;
                                ui.label(bold(label, 14.));
                                ui.label(hint(info));
                            });
                        },
                        |ui| {
                            if ui
                                .add(
                                    egui::Button::new(symbol(icon::CARET_RIGHT, 18., MUTED))
                                        .frame(false),
                                )
                                .on_hover_text(label)
                                .clicked()
                            {
                                self.page = page;
                            }
                        },
                    );
                }
            });
            if self.view.loaded {
                setup.add_space(4.);
                if setup
                    .add_enabled(
                        self.can_switch(),
                        secondary(format!("{}  Oefenwedstrijd", icon::PLAY_CIRCLE)),
                    )
                    .clicked()
                {
                    self.open(Dialog::Practice);
                }
            }
        });
    }

    fn event_list(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            sides(
                ui,
                |ui| title(ui, icon::CALENDAR_BLANK, "Evenementen"),
                |ui| {
                    if ui
                        .add(
                            egui::Button::new(symbol(icon::ARROWS_CLOCKWISE, 18., MUTED))
                                .frame(false),
                        )
                        .on_hover_text("Vernieuwen")
                        .clicked()
                    {
                        self.refresh();
                    }
                },
            );
            if self.view.events.is_empty() {
                empty(
                    ui,
                    icon::CALENDAR_PLUS,
                    "Nog geen evenementen",
                    "Maak je eerste evenement aan via Nieuw evenement.",
                );
                return;
            }
            let mut open = None;
            egui::ScrollArea::vertical()
                .max_height(370.)
                .id_salt("events")
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 8.;
                    for e in &self.view.events {
                        let current = self.view.event.as_ref().is_some_and(|v| v.id == e.id);
                        ui.separator();
                        sides(
                            ui,
                            |ui| {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 3.;
                                    ui.label(bold(&e.name, 15.));
                                    let date = e
                                        .event_date
                                        .map(|d| d.format("%d-%m-%Y").to_string())
                                        .unwrap_or_else(|| "Geen datum".into());
                                    ui.label(hint(format!(
                                        "{date}   ·   {}   ·   {}",
                                        e.venue,
                                        e.created_at.with_timezone(&Amsterdam).format("%H:%M %Z")
                                    )));
                                });
                            },
                            |ui| {
                                if current {
                                    pill(ui, "Geopend", GREEN, MINT);
                                } else if ui
                                    .add_enabled(self.can_switch(), egui::Button::new("Inlezen"))
                                    .clicked()
                                {
                                    open = Some(e.id);
                                }
                            },
                        );
                    }
                });
            if let Some(event) = open {
                self.load(event);
            }
        });
    }

    pub(super) fn event_dialog(&mut self, ui: &mut Ui, dialog: Dialog) {
        if dialog == Dialog::Practice {
            ui.label(bold("Oefenwedstrijd", 22.));
            ui.label("Maak een apart lokaal evenement met vijf fictieve deelnemers en tien ronden. De simulator is na de start beschikbaar bij Tijdwaarneming. Er wordt niets gepubliceerd.");
            ui.horizontal(|ui| {
                if ui.add(action("Oefenwedstrijd aanmaken")).clicked() && self.can_switch() {
                    let created = self.run(async |desk| {
                        desk.create_event(NewEvent {
                            name: format!(
                                "Oefenwedstrijd · {}",
                                Utc::now().with_timezone(&Amsterdam).format("%H:%M:%S %Z")
                            ),
                            venue: "Testbaan".into(),
                            event_date: Some(Utc::now().with_timezone(&Amsterdam).date_naive()),
                            planned_laps: 10,
                            race_name: "Oefenserie".into(),
                        })
                        .await?;
                        let scenario = crate::simulator::Scenario::demo();
                        for (i, r) in scenario.riders.iter().enumerate() {
                            desk.add_rider(NewRider {
                                relnr: format!("DEMO-{}", i + 1),
                                bib: (i + 1).to_string(),
                                name: ["Anna", "Bram", "Cas", "Daan", "Eva"][i].into(),
                                club: "Oefenteam".into(),
                                category: String::new(),
                                transponder: Some(r.transponder.clone()),
                                signed_on: true,
                                competition: true,
                            })
                            .await?;
                        }
                        desk.set_active(true);
                        desk.process_race().await
                    });
                    if created {
                        self.dialog = None;
                        self.page = Page::Race;
                        self.ok("Druk op Start en kies daarna de simulator bij Tijdwaarneming.");
                    }
                }
                if ui.add(secondary("Annuleren")).clicked() {
                    ui.close();
                }
            });
            return;
        }
        if dialog == Dialog::Restart {
            ui.label(bold("Evenement opnieuw starten?", 22.));
            ui.label("De uitslag van deze wedstrijd blijft bewaard. Er komt een nieuwe wedstrijd met dezelfde deelnemers en baaninstellingen.");
            ui.horizontal(|ui| {
                if ui.add(action("Opnieuw starten")).clicked()
                    && self.prepare_switch()
                    && self.run(async |d| d.restart_finished().await)
                {
                    self.dialog = None;
                    self.page = Page::Race;
                    self.ok("Nieuwe wedstrijd geladen. Controleer de startlijst en druk op Begin.");
                }
                if ui.add(secondary("Annuleren")).clicked() {
                    ui.close();
                }
            });
            return;
        }
        let create = dialog == Dialog::Event;
        ui.label(bold(
            if create {
                "Nieuw evenement"
            } else {
                "Nieuwe wedstrijd"
            },
            22.,
        ));
        let f = &mut self.event_form;
        if create {
            field(ui, "Evenement", &mut f.name, "Bijv. Wintercup");
            field(ui, "Baan", &mut f.venue, "Naam van de ijsbaan");
            field(ui, "Datum", &mut f.date, "DD-MM-JJJJ");
        } else {
            ui.label(hint(
                "De nieuwe wedstrijd deelt de deelnemerslijst van dit evenement.",
            ));
        }
        field(ui, "Wedstrijdnaam", &mut f.race, "Bijv. Dames · topdivisie");
        field(ui, "Aantal ronden", &mut f.laps, "40");
        ui.add_space(4.);
        ui.horizontal(|ui| {
            if ui
                .add(action(if create {
                    "Evenement aanmaken"
                } else {
                    "Wedstrijd toevoegen"
                }))
                .clicked()
                && self.prepare_switch()
            {
                let f = &self.event_form;
                let Ok(planned_laps) = f.laps.trim().parse::<i32>() else {
                    self.error("Vul een geheel aantal ronden in.");
                    return;
                };
                let race_name = f.race.trim().to_string();
                let saved = if create {
                    let Ok(date) = NaiveDate::parse_from_str(f.date.trim(), "%d-%m-%Y")
                        .or_else(|_| NaiveDate::parse_from_str(f.date.trim(), "%Y-%m-%d"))
                    else {
                        self.error("Vul een geldige datum in, bijvoorbeeld 25-12-2026.");
                        return;
                    };
                    if f.venue.trim().is_empty() {
                        self.error("Vul de naam van de ijsbaan in.");
                        return;
                    }
                    let input = NewEvent {
                        name: f.name.clone(),
                        venue: f.venue.clone(),
                        event_date: Some(date),
                        planned_laps,
                        race_name,
                    };
                    self.run(async move |d| d.create_event(input).await)
                } else {
                    self.run(async move |d| d.add_race(race_name, planned_laps).await)
                };
                if saved {
                    self.dialog = None;
                    self.page = if create { Page::People } else { Page::Rink };
                    self.ok("Wedstrijd geladen. Controleer de baaninstellingen vóór de start.");
                }
            }
            if ui.add(secondary("Annuleren")).clicked() {
                ui.close();
            }
        });
    }

    pub(super) fn rink(&mut self, ui: &mut Ui) {
        heading(
            ui,
            "IJsbaan",
            "Afstand, startlijn en automatische finish per wedstrijd.",
            |ui| {
                if ui
                    .add_enabled(
                        self.can_switch()
                            && matches!(self.view.phase.as_str(), "idle" | "finished"),
                        action(format!("{}  Nieuwe wedstrijd", icon::PLUS)),
                    )
                    .clicked()
                {
                    self.event_form = EventForm {
                        race: format!("Wedstrijd {}", self.view.races.len() + 1),
                        ..Default::default()
                    };
                    self.open(Dialog::Race);
                }
            },
        );
        let editable = self.view.phase == "idle";
        if self.view.phase == "finished" {
            ui.label(hint("Deze wedstrijd is gefinisht. Start het evenement opnieuw of maak een nieuw evenement."));
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(self.can_switch(), action("Opnieuw starten"))
                    .clicked()
                {
                    self.open(Dialog::Restart);
                }
                self.new_event_button(ui);
            });
            ui.add_space(8.);
        } else if !editable {
            ui.label(hint("De instellingen zijn vergrendeld na Begin. Maak een nieuwe wedstrijd voor een andere afstand."));
        }
        split(ui, ui.available_width() * 0.55, |left, right| {
            card(left, |ui| {
                title(ui, icon::SLIDERS_HORIZONTAL, "Instellingen");
                ui.add_enabled_ui(editable, |ui| {
                    let s = &mut self.settings;
                    field(ui, "Wedstrijdnaam", &mut s.name, "Wedstrijd");
                    ui.columns(2, |c| {
                        field(&mut c[0], "Ronden", &mut s.laps, "40");
                        field(&mut c[1], "Rondelengte (m)", &mut s.length, "400");
                    });
                    ui.checkbox(&mut s.start_at_finish, "Start bij finish");
                    if !s.start_at_finish {
                        ui.label(hint("De eerste doorkomst is een startmeting. De volgende telt als ronde één."));
                    }
                    field(
                        ui,
                        "Minimumtijd tussen doorkomsten (ms)",
                        &mut s.minimum,
                        "2000",
                    );
                    ui.separator();
                    ui.checkbox(&mut s.auto_finish, "Automatisch finishen");
                    ui.add_enabled_ui(s.auto_finish, |ui| {
                        ui.columns(2, |c| {
                            field(&mut c[0], "Ronden achterstand", &mut s.behind, "1");
                            field(&mut c[1], "Maximum interval (s)", &mut s.interval, "10");
                        });
                    });
                    if ui.add(action("Instellingen opslaan")).clicked() {
                        match self.settings.patch() {
                            Ok(patch) => {
                                if self.run(async move |d| d.update_settings(patch).await) {
                                    self.ok("Baaninstellingen opgeslagen.");
                                }
                            }
                            Err(err) => self.error(err),
                        }
                    }
                });
            });
            let event = self.view.event.as_ref().unwrap();
            let race = self.view.race.as_ref().unwrap();
            card(right, |ui| {
                title(ui, icon::MAP_PIN, &event.venue);
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 176.), egui::Sense::hover());
                ui.painter().rect_filled(rect, 11., NAVY);
                rink_graphic(ui, rect.shrink(13.), Some(race.planned_laps));
                ui.label(bold(
                    format!(
                        "{:.1} km",
                        f64::from(race.planned_laps) * f64::from(race.lap_length_m) / 1000.
                    ),
                    24.,
                ));
                ui.label(hint(format!(
                    "{} ronden van {} meter  ·  één finishlijn",
                    race.planned_laps, race.lap_length_m
                )));
                if race.auto_finish {
                    ui.label(hint(format!("Bij de eerste finish sluiten rijders met minstens {} ronde(n) achterstand. Overige rijders krijgen maximaal {} s zonder doorkomst.",
                        race.auto_finish_laps_behind, race.auto_finish_max_interval_secs)));
                }
                ui.separator();
                for r in &self.view.races {
                    sides(
                        ui,
                        |ui| {
                            ui.label(&r.name);
                        },
                        |ui| phase(ui, &r.phase),
                    );
                }
            });
        });
    }
}

/// An oval track, staggered lane markings and a finish stripe. No invented
/// telemetry: only the loaded desk's lap count appears inside the rink.
fn rink_graphic(ui: &Ui, rect: egui::Rect, laps: Option<i32>) {
    let paint = ui.painter().with_clip_rect(rect);
    let center = rect.center();
    let half_straight = (rect.width() - rect.height()) * 0.44;
    let radius = rect.height() * 0.46;
    for (inset, width, color) in [
        (0., 1., Color32::from_rgb(70, 105, 170)),
        (10., 14., Color32::from_rgb(43, 94, 194)),
        (10., 1., ICE),
        (20., 1., Color32::from_rgb(102, 146, 216)),
    ] {
        let r = radius - inset;
        let boundary = egui::Rect::from_center_size(center, vec2(2. * (half_straight + r), 2. * r));
        paint.rect_stroke(
            boundary,
            r as u8,
            Stroke::new(width, color),
            egui::StrokeKind::Middle,
        );
    }
    let line = center + vec2(half_straight * 0.52, radius - 10.);
    for i in 0..4 {
        for j in 0..2 {
            let color = if (i + j) % 2 == 0 { WHITE } else { NAVY };
            paint.rect_filled(
                egui::Rect::from_min_size(
                    line + vec2(j as f32 * 4., i as f32 * 4. - 8.),
                    vec2(4., 4.),
                ),
                0.,
                color,
            );
        }
    }
    let (value, detail) = match laps {
        Some(0) => ("0".into(), "RONDEN TE GAAN"),
        Some(laps) => (laps.to_string(), "RONDEN"),
        None => ("MM".into(), "MARATHON"),
    };
    paint.text(
        center - vec2(0., 9.),
        Align2::CENTER_CENTER,
        value,
        bold_font(34.),
        WHITE,
    );
    paint.text(
        center + vec2(0., 20.),
        Align2::CENTER_CENTER,
        detail,
        bold_font(11.),
        ICE,
    );
}
