use super::*;
use crate::live::{self, Board, Publisher, Snapshot, Status, Venue};
use tokio::sync::oneshot;

fn venue_picker(ui: &mut Ui, id: &str, venues: &[Venue], selected: &mut Option<usize>) {
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width())
        .truncate()
        .selected_text(
            selected
                .and_then(|i| venues.get(i))
                .map_or("Selecteer baan…", |v| v.name.as_str()),
        )
        .show_ui(ui, |ui| {
            for (i, venue) in venues.iter().enumerate() {
                ui.selectable_value(
                    selected,
                    Some(i),
                    format!("{}  /{}", venue.name, venue.slug),
                );
            }
        });
}

pub(super) struct LiveControls {
    pub publisher: Option<Publisher>,
    board: Option<Board>,
    pending: Option<oneshot::Receiver<Result<Board, live::Error>>>,
    url: String,
    key: String,
    error: Option<String>,
    venue: Option<usize>,
    confirm: bool,
    names: bool,
}

impl Default for LiveControls {
    fn default() -> Self {
        Self {
            publisher: None,
            board: None,
            pending: None,
            url: std::env::var("SUPABASE_URL").unwrap_or_default(),
            key: std::env::var("SUPABASE_PUBLISHABLE_KEY").unwrap_or_default(),
            error: None,
            venue: None,
            confirm: false,
            names: false,
        }
    }
}

impl LiveControls {
    pub fn reset_race(&mut self) {
        self.venue = None;
        self.confirm = false;
        self.names = false;
        self.publisher = None;
        self.error = None;
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.publisher.is_some()
    }
    pub fn confirmed(&self) -> bool {
        self.publisher
            .as_ref()
            .is_some_and(|p| !p.hiding() && matches!(p.status(), Status::Confirmed { .. }))
    }

    pub fn badge(&self) -> (&'static str, Color32) {
        match &self.publisher {
            Some(p) => match p.status() {
                Status::Failed(_) => ("Fout", Color32::from_rgb(255, 147, 150)),
                Status::Reconnecting { .. } => ("Offline", Color32::from_rgb(255, 199, 100)),
                Status::Hidden => ("Verborgen", NAV_TEXT),
                _ if p.hiding() => ("Wissen…", NAV_TEXT),
                Status::Sending => ("Verzenden…", ICE),
                Status::Confirmed { .. } => ("Online", ICE),
            },
            None => ("Lokaal", NAV_TEXT),
        }
    }

    pub fn poll(&mut self) {
        let Some(rx) = &mut self.pending else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(board)) => self.board = Some(board),
            Ok(Err(err)) => self.error = Some(err.to_string()),
            Err(oneshot::error::TryRecvError::Empty) => return,
            Err(oneshot::error::TryRecvError::Closed) => {
                self.error = Some("Verzoek onderbroken. Verbind opnieuw.".into());
            }
        }
        self.pending = None;
    }

    fn load_venues(&mut self, runtime: &Runtime) {
        let (tx, rx) = oneshot::channel();
        self.error = None;
        self.venue = None;
        self.names = false;
        self.confirm = false;
        self.pending = Some(rx);
        if let Some(board) = self.board.take() {
            runtime.spawn(async move {
                let _ = tx.send(board.reload().await);
            });
            return;
        }
        let (url, key) = (self.url.clone(), self.key.clone());
        runtime.spawn(async move {
            let _ = tx.send(Board::connect(&url, &key).await);
        });
    }

    fn form(&mut self, ui: &mut Ui, runtime: &Runtime, view: &DeskView) -> Option<Dialog> {
        title(ui, icon::BROADCAST, "Supabase");
        if let Some(error) = &self.error {
            ui.colored_label(RED, error);
        }
        if let Some(p) = &self.publisher {
            ui.label(bold(format!("{}   /{}", p.venue.name, p.venue.slug), 16.));
            let mut hide = false;
            match p.status() {
                Status::Sending => {
                    ui.spinner();
                    ui.label("Wachten op bevestiging van Supabase…");
                }
                Status::Confirmed { revision, at } => {
                    let time = at.with_timezone(&Amsterdam).format("%H:%M:%S %Z");
                    pill(ui, format!("Bevestigd · versie {revision}"), GREEN, MINT);
                    ui.label(hint(format!("Laatst bevestigd om {time}")));
                    hide = !p.hiding();
                }
                Status::Reconnecting { delay } => {
                    ui.colored_label(
                        ORANGE,
                        format!("Offline · nieuwe poging over maximaal {delay} s."),
                    );
                    ui.label(hint(
                        "De tijd loopt lokaal door. Na herstel volgt de nieuwste stand.",
                    ));
                }
                Status::Failed(message) => {
                    ui.colored_label(RED, message);
                }
                Status::Hidden => {
                    ui.colored_label(GREEN, "Publicatie gewist op de server.");
                }
            }
            if p.hiding() && !matches!(p.status(), Status::Hidden | Status::Failed(_)) {
                ui.label("Wissen is nog niet bevestigd.");
            }
            if !matches!(p.status(), Status::Hidden) {
                ui.label(hint(if p.names {
                    "Publicatie met namen."
                } else {
                    "Alleen beennummers, zonder namen."
                }));
                if ui
                    .add(secondary(format!("{}  API-pad kopiëren", icon::COPY)))
                    .clicked()
                {
                    ui.ctx().copy_text(format!(
                        "{}/rest/v1/live_boards?venue_slug=eq.{}",
                        self.url.trim().trim_end_matches('/'),
                        p.venue.slug
                    ));
                }
                if hide && ui.add(secondary("Bord verbergen")).clicked() {
                    return Some(Dialog::Hide);
                }
                ui.label(hint(
                    "Stoppen beëindigt de verbinding. De laatst bevestigde stand blijft op de website staan.",
                ));
                if ui.add(secondary("Stoppen")).clicked() {
                    return Some(Dialog::StopPublishing);
                }
            } else if ui.button("Terug naar verbinden").clicked() {
                self.reset_race();
            }
        } else if self.pending.is_some() {
            ui.spinner();
            ui.label(hint("Banen ophalen…"));
        } else if let Some(board) = &self.board {
            ui.label(hint(
                "Kies de baan waarvan het openbare bord wordt vervangen.",
            ));
            let previous = self.venue;
            venue_picker(ui, "publish-venue", &board.venues, &mut self.venue);
            if self.venue != previous {
                self.confirm = false;
                self.names = false;
            }
            let Some(index) = self.venue else {
                ui.horizontal_wrapped(|ui| {
                    if ui.add(secondary("Banen opnieuw laden")).clicked() {
                        self.load_venues(runtime);
                    } else if ui.button("Andere verbinding").clicked() {
                        self.board = None;
                        self.reset_race();
                    }
                });
                return None;
            };
            let venue = &board.venues[index];
            if venue.allow_names {
                if ui
                    .checkbox(&mut self.names, "Ook namen publiceren")
                    .changed()
                {
                    self.confirm = false;
                }
            } else {
                ui.label(hint(
                    "Deze baan staat alleen beennummers toe. Namen blijven op de desk.",
                ));
            }
            if let (Some(e), Some(r)) = (&view.event, &view.race) {
                ui.label(bold(format!("{}  ·  {}", e.name, r.name), 14.));
                ui.label(hint(format!(
                    "Van {} naar /{} · vervangt het openbare bord van deze baan.",
                    e.venue, venue.slug
                )));
                ui.checkbox(&mut self.confirm, "Baan en publicatie gecontroleerd");
            } else {
                ui.label(hint("Laad eerst een evenement op de desk."));
            }
            if ui
                .add_enabled(self.confirm && view.loaded, action("Start publicatie"))
                .clicked()
            {
                self.confirm = false;
                let board = self.board.take().unwrap();
                match Publisher::start(runtime.handle(), board, index, self.names, view) {
                    Ok(p) => self.publisher = Some(p),
                    Err(error) => self.error = Some(error.to_string()),
                }
            } else {
                ui.horizontal_wrapped(|ui| {
                    if ui.add(secondary("Banen opnieuw laden")).clicked() {
                        self.load_venues(runtime);
                    } else if ui.button("Andere verbinding").clicked() {
                        self.board = None;
                        self.reset_race();
                    }
                });
            }
        } else {
            ui.label(hint(
                "Vul de project-URL en de publishable key in. De lokale timing werkt ook zonder verbinding.",
            ));
            ui.vertical(|ui| {
                field(ui, "Project-URL", &mut self.url, "https://….supabase.co");
                field(ui, "Publishable key", &mut self.key, "sb_publishable_…");
                if ui.add(action("Verbinden")).clicked() {
                    self.load_venues(runtime);
                }
            });
        }
        None
    }
}

impl DeskApp {
    pub(super) fn live_page(&mut self, ui: &mut Ui) {
        heading(ui, "Live Marathon", &self.event_info(), |ui| {
            if ui
                .add_enabled(
                    self.view.loaded,
                    secondary(format!("{}  JSON kopiëren", icon::COPY)),
                )
                .on_hover_text("Exporteer de publieke gegevens zonder namen voor Bolt.new.")
                .clicked()
            {
                if let Some(snapshot) = Snapshot::from_view(&self.view, false, Utc::now()) {
                    match serde_json::to_string_pretty(&snapshot) {
                        Ok(data) => {
                            ui.ctx().copy_text(data);
                            self.ok("Publieke wedstrijdgegevens zonder namen gekopieerd als JSON.");
                        }
                        Err(err) => self.error(err),
                    }
                }
            }
        });
        let left_width = ui.available_width() - 352.;
        let compact = ui.ctx().content_rect().height() < 810.;
        split(ui, left_width, |left, right| {
            if self.view.loaded {
                card(left, |ui| {
                    sides(
                        ui,
                        |ui| title(ui, icon::TIMER, "Lokale stand"),
                        |ui| {
                            ui.label(bold(&self.view.clock, 25.).color(BLUE));
                        },
                    );
                    let c = &self.view.counters;
                    ui.horizontal_wrapped(|ui| {
                        for (name, value) in [
                            ("Kop · ronde", self.view.leader_lap()),
                            ("Peloton · ronde", c.peloton),
                            ("Totaal", c.totaal),
                            ("Te gaan", self.view.remaining_laps()),
                        ] {
                            pill(ui, format!("{name}    {value}"), BLUE, TINT);
                        }
                    });
                    self.stand_table(ui, if compact { 175. } else { 245. });
                });
                card(left, |ui| {
                    title(
                        ui,
                        icon::PULSE,
                        &format!("Laatste doorkomsten ({})", self.view.passings.len()),
                    );
                    self.passing_table(ui, if compact { 105. } else { 175. }, false);
                });
            } else {
                card(left, |ui| {
                    empty(
                        ui,
                        icon::BROADCAST,
                        "Geen lokale wedstrijd",
                        "Laad een evenement om de stand te bekijken of te delen.",
                    );
                    if ui.add(secondary("Naar overzicht")).clicked() {
                        self.page = Page::Home;
                    }
                });
            }
            card(right, |ui| {
                if let Some(dialog) = self.live.form(ui, &self.runtime, &self.view) {
                    self.open(dialog);
                }
                ui.separator();
                ui.label(hint("Transponders, relatienummers en privégegevens van de inschrijving blijven op de desk."));
            });
        });
    }

    pub(super) fn publication_dialog(&mut self, ui: &mut Ui, dialog: Dialog) {
        let clear = dialog == Dialog::Hide;
        if clear {
            ui.label(bold("Openbaar bord verbergen?", 21.));
            ui.label("De publieke stand van deze baan wordt gewist. De wedstrijd en alle lokale gegevens blijven behouden.");
        } else {
            ui.label(bold("Publicatie stoppen?", 21.));
            ui.label("Niet-bevestigde wijzigingen gaan niet mee. De laatste online stand blijft zichtbaar. Kies Bord verbergen om die te wissen.");
        }
        ui.horizontal(|ui| {
            if ui
                .add(
                    action(if clear {
                        "Verbergen"
                    } else {
                        "Stop bevestigen"
                    })
                    .fill(RED),
                )
                .clicked()
            {
                if clear {
                    if let Some(p) = &self.live.publisher {
                        p.hide();
                    }
                } else {
                    self.live.reset_race();
                }
                self.dialog = None;
            }
            if ui.add(secondary("Annuleren")).clicked() {
                ui.close();
            }
        });
    }
}
