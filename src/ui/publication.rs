use super::*;
use crate::live::{
    self, project_url, publishable_key, venue_index, Board, Publisher, Snapshot, Status,
};

#[derive(Default)]
pub(super) struct LiveControls {
    pub publisher: Option<Publisher>,
    board: Option<Board>,
    pending: Option<tokio::sync::oneshot::Receiver<Result<Board, live::Error>>>,
    error: Option<String>,
    notice: Option<String>,
    wanted: bool,
}

impl LiveControls {
    pub fn reset_race(&mut self) {
        self.wanted = false;
        self.publisher = None;
        self.board = None;
        self.pending = None;
        self.error = None;
        self.notice = None;
    }

    pub fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    pub fn set_wanted(&mut self, on: bool) {
        self.wanted = on;
        self.error = None;
        self.notice = None;
        if !on {
            if let Some(publisher) = &self.publisher {
                if !publisher.hiding() {
                    publisher.hide();
                }
            } else {
                self.pending = None;
                self.board = None;
            }
        }
    }

    fn fail(&mut self, message: String) {
        self.wanted = false;
        self.error = Some(message.clone());
        self.notice = Some(message);
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.publisher.is_some() || self.wanted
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
            None if self.wanted => ("Verbinden…", ICE),
            None => ("Lokaal", NAV_TEXT),
        }
    }

    pub fn poll(&mut self, runtime: &Runtime, view: &DeskView) {
        if let Some(rx) = &mut self.pending {
            match rx.try_recv() {
                Ok(Ok(board)) => self.board = Some(board),
                Ok(Err(err)) => self.fail(err.to_string()),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => return,
                Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                    self.fail("Verzoek onderbroken. Zet live opnieuw aan.".into());
                }
            }
            self.pending = None;
        }

        if self.wanted && self.publisher.is_none() && self.pending.is_none() {
            if let Some(board) = self.board.take() {
                self.start(runtime, board, view);
            } else if self.error.is_none() {
                self.connect(runtime);
            }
        }

        if !self.wanted {
            if let Some(publisher) = &self.publisher {
                match publisher.status() {
                    Status::Hidden => {
                        self.publisher = None;
                        self.board = None;
                    }
                    Status::Failed(message) => {
                        self.fail(message);
                        self.publisher = None;
                    }
                    _ if !publisher.hiding() => publisher.hide(),
                    _ => {}
                }
            }
        } else if let Some(publisher) = &self.publisher {
            if let Status::Failed(message) = publisher.status() {
                self.fail(message);
                self.publisher = None;
            }
        }
    }

    fn connect(&mut self, runtime: &Runtime) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.error = None;
        self.pending = Some(rx);
        runtime.spawn(async move {
            let _ = tx.send(Board::connect(project_url(), publishable_key()).await);
        });
    }

    fn start(&mut self, runtime: &Runtime, board: Board, view: &DeskView) {
        let Some(event) = &view.event else {
            self.fail("Laad eerst een evenement.".into());
            return;
        };
        let index = match venue_index(&board.venues, &event.venue) {
            Ok(index) => index,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        if !board.venues[index].allow_names {
            self.fail(format!(
                "Baan {} staat geen namen toe. Zet namen aan voor deze baan voordat je live publiceert.",
                board.venues[index].name
            ));
            return;
        }
        match Publisher::start(runtime.handle(), board, index, true, view) {
            Ok(publisher) => self.publisher = Some(publisher),
            Err(error) => self.fail(error.to_string()),
        }
    }

    pub fn header_toggle(&mut self, ui: &mut Ui) {
        let mut on = self.wanted;
        if live_switch(ui, &mut on)
            .on_hover_text("Publiceer de baan van dit evenement")
            .changed()
        {
            self.set_wanted(on);
        }
    }

    fn form(&mut self, ui: &mut Ui, view: &DeskView) {
        title(ui, icon::BROADCAST, "Live");
        if let Some(error) = &self.error {
            ui.colored_label(RED, error);
        }
        if !view.loaded {
            ui.label(hint("Laad eerst een evenement."));
            return;
        }
        if let Some(event) = &view.event {
            ui.label(hint(format!("Baan van het evenement: {}", event.venue)));
        }
        if let Some(publisher) = &self.publisher {
            ui.label(bold(
                format!("{}   /{}", publisher.venue.name, publisher.venue.slug),
                16.,
            ));
            match publisher.status() {
                Status::Sending => {
                    ui.spinner();
                    ui.label("Wachten op bevestiging van Supabase…");
                }
                Status::Confirmed { revision, at } => {
                    let time = at.with_timezone(&Amsterdam).format("%H:%M:%S %Z");
                    pill(ui, format!("Bevestigd · versie {revision}"), GREEN, MINT);
                    ui.label(hint(format!("Laatst bevestigd om {time}")));
                }
                Status::Reconnecting { delay } => {
                    ui.colored_label(
                        ORANGE,
                        format!("Offline · nieuwe poging over maximaal {delay} s."),
                    );
                }
                Status::Failed(message) => {
                    ui.colored_label(RED, message);
                }
                Status::Hidden => {
                    ui.colored_label(GREEN, "Live staat uit.");
                }
            }
            ui.label(hint("Namen en beennummers gaan naar het publieke bord."));
        } else if self.wanted || self.pending.is_some() {
            ui.spinner();
            ui.label(hint("Verbinden met de baan van dit evenement…"));
        } else {
            ui.label(hint("Uit. De lokale stand blijft op de desk."));
        }
    }
}

fn live_switch(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(86., 22.), egui::Sense::click());
    let mut response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let track = if *on { GREEN } else { MUTED };
    let switch = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 16., rect.center().y),
        vec2(32., 18.),
    );
    ui.painter().rect_filled(switch, 9., track);
    let knob_x = if *on {
        switch.right() - 9.
    } else {
        switch.left() + 9.
    };
    ui.painter()
        .circle_filled(egui::pos2(knob_x, switch.center().y), 7., WHITE);
    ui.painter().text(
        egui::pos2(rect.left() + 38., rect.center().y),
        Align2::LEFT_CENTER,
        "Live",
        bold_font(13.),
        if *on { GREEN } else { MUTED },
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), *on, "Live")
    });
    response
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
                self.live.form(ui, &self.view);
                ui.separator();
                ui.label(hint("Transponders, relatienummers en privégegevens van de inschrijving blijven op de desk."));
            });
        });
    }
}
