use super::*;
use crate::live::{self, Operator, OperatorAssignment, Publisher, Snapshot, Status, Venue};
use tokio::sync::oneshot;

enum SessionUpdate {
    Login(Result<Operator, live::Error>),
    Operators(Operator, OperatorList),
}

struct OperatorList {
    notice: Option<String>,
    rows: Result<Vec<OperatorAssignment>, live::Error>,
}

#[derive(Default)]
struct OperatorPanel {
    list: Option<OperatorList>,
    email: String,
    venue: Option<usize>,
    removing: Option<usize>,
    all_venues: bool,
}

enum OperatorAction {
    Refresh,
    Assign { email: String, venue: String },
    Remove { user: Uuid, venue: Option<String> },
}

impl OperatorAction {
    async fn apply(self, operator: &mut Operator) -> Result<Option<String>, live::Error> {
        let notice = match self {
            Self::Refresh => return Ok(None),
            Self::Assign { email, venue } => {
                if operator.assign_operator(&email, &venue).await? {
                    "Baan toegewezen.".into()
                } else {
                    "Deze operator heeft al toegang tot deze baan.".into()
                }
            }
            Self::Remove { user, venue } => {
                match operator.remove_operator(user, venue.as_deref()).await? {
                    0 => "Deze toegang was al ingetrokken.".into(),
                    1 => "Eén toewijzing verwijderd.".into(),
                    n => format!("{n} toewijzingen verwijderd."),
                }
            }
        };
        Ok(Some(notice))
    }
}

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
    operator: Option<Operator>,
    pending: Option<oneshot::Receiver<SessionUpdate>>,
    operators: Option<OperatorPanel>,
    url: String,
    key: String,
    email: String,
    password: String,
    error: Option<String>,
    venue: Option<usize>,
    confirm: bool,
    names: bool,
}

impl Default for LiveControls {
    fn default() -> Self {
        Self {
            publisher: None,
            operator: None,
            pending: None,
            operators: None,
            url: std::env::var("SUPABASE_URL").unwrap_or_default(),
            key: std::env::var("SUPABASE_PUBLISHABLE_KEY").unwrap_or_default(),
            email: String::new(),
            password: String::new(),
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
            Ok(SessionUpdate::Login(Ok(operator))) => self.operator = Some(operator),
            Ok(SessionUpdate::Login(Err(err))) => self.error = Some(err.to_string()),
            Ok(SessionUpdate::Operators(operator, list)) => {
                self.operator = Some(operator);
                if let Some(panel) = &mut self.operators {
                    panel.list = Some(list);
                }
            }
            Err(oneshot::error::TryRecvError::Empty) => return,
            Err(oneshot::error::TryRecvError::Closed) => {
                self.operators = None;
                self.error = Some("Verzoek onderbroken. Meld je opnieuw aan.".into());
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
        if let Some(operator) = self.operator.take() {
            runtime.spawn(async move {
                let _ = tx.send(SessionUpdate::Login(operator.reload_venues().await));
            });
            return;
        }
        let (url, key, email) = (self.url.clone(), self.key.clone(), self.email.clone());
        let password = std::mem::take(&mut self.password);
        runtime.spawn(async move {
            let result = Operator::login(&url, &key, &email, &password).await;
            let _ = tx.send(SessionUpdate::Login(result));
        });
    }

    fn manage(&mut self, runtime: &Runtime, action: OperatorAction) {
        // Move the sole session into the task and always return it, including
        // any refreshed tokens, even if the operation or the next read fails.
        let Some(mut operator) = self.operator.take() else {
            return;
        };
        let panel = self.operators.get_or_insert_default();
        panel.removing = None;
        panel.list = None;
        let (tx, rx) = oneshot::channel();
        self.pending = Some(rx);
        runtime.spawn(async move {
            let (notice, rows) = match action.apply(&mut operator).await {
                Ok(notice) => (notice, operator.list_operators().await),
                Err(error) => (None, Err(error)),
            };
            let _ = tx.send(SessionUpdate::Operators(
                operator,
                OperatorList { notice, rows },
            ));
        });
    }

    fn session_actions(&mut self, ui: &mut Ui, runtime: &Runtime) {
        ui.horizontal_wrapped(|ui| {
            if ui.add(secondary("Banen opnieuw laden")).clicked() {
                self.load_venues(runtime);
            } else if ui.button("Afmelden").clicked() {
                self.operator = None;
                self.reset_race();
            }
        });
    }

    fn form(&mut self, ui: &mut Ui, runtime: &Runtime, view: &DeskView) -> Option<Dialog> {
        title(ui, icon::BROADCAST, "Supabase");
        if self.operator.is_some() || self.publisher.is_some() {
            ui.label(hint(format!("Aangemeld als {}", self.email.trim())));
        }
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
                ui.label(hint("Stoppen beëindigt de verbinding. De laatst bevestigde stand blijft op de website staan."));
                if ui.add(secondary("Stoppen en afmelden")).clicked() {
                    return Some(Dialog::StopPublishing);
                }
            } else if ui.button("Terug naar aanmelden").clicked() {
                self.reset_race();
            }
        } else if self.pending.is_some() {
            ui.spinner();
            ui.label(hint("Baanrechten ophalen…"));
        } else if let Some(operator) = &self.operator {
            if operator.is_superadmin() {
                let open = ui.horizontal_wrapped(|ui| {
                    pill(ui, "Superadmin", BLUE, TINT);
                    ui.add(secondary("Operators beheren")).clicked()
                });
                if open.inner {
                    self.manage(runtime, OperatorAction::Refresh);
                    return None;
                }
            }
            let venues = match &operator.venues {
                Ok(venues) => venues,
                Err(error) => {
                    ui.colored_label(ORANGE, error.to_string());
                    ui.label(hint("Zie docs/live-timing.md voor de projectcontrole. Er is niets gepubliceerd."));
                    self.session_actions(ui, runtime);
                    return None;
                }
            };
            ui.label(hint("Kies expliciet de baan waarvoor je bevoegd bent."));
            let previous = self.venue;
            venue_picker(ui, "authorized-venue", venues, &mut self.venue);
            if self.venue != previous {
                self.confirm = false;
                self.names = false;
            }
            let Some(index) = self.venue else {
                self.session_actions(ui, runtime);
                return None;
            };
            let venue = &venues[index];
            if venue.allow_names {
                if ui
                    .checkbox(&mut self.names, "Ook namen publiceren")
                    .changed()
                {
                    self.confirm = false;
                }
            } else {
                ui.label(hint(
                    "De baanbeheerder staat alleen beennummers toe. Namen blijven op de desk.",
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
                let account = self.operator.take().unwrap();
                match Publisher::start(runtime.handle(), account, index, self.names, view) {
                    Ok(p) => self.publisher = Some(p),
                    Err(error) => self.error = Some(error.to_string()),
                }
            } else {
                self.session_actions(ui, runtime);
            }
        } else {
            ui.label(hint(
                "Aanmelden als baanoperator. De lokale timing werkt ook zonder verbinding.",
            ));
            ui.vertical(|ui| {
                field(ui, "Project-URL", &mut self.url, "https://….supabase.co");
                field(ui, "Publishable key", &mut self.key, "sb_publishable_…");
                field(ui, "E-mailadres", &mut self.email, "Baanoperator");
                ui.label(bold("Wachtwoord", 13.).color(LABEL));
                ui.add(
                    egui::TextEdit::singleline(&mut self.password)
                        .password(true)
                        .margin(Margin::symmetric(10, 9))
                        .desired_width(ui.available_width()),
                );
                if ui.add(action("Aanmelden")).clicked() {
                    self.load_venues(runtime);
                }
            });
        }
        None
    }
}

impl OperatorPanel {
    fn assignment_row(ui: &mut Ui, row: &OperatorAssignment) -> bool {
        let mut revoke = false;
        sides(
            ui,
            |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.;
                    ui.add(egui::Label::new(bold(&row.email, 14.)).truncate());
                    let venue = format!("{}  /{}", row.venue_name, row.venue_slug);
                    ui.add(egui::Label::new(hint(venue)).truncate());
                });
            },
            |ui| revoke = ui.add(secondary("Intrekken…")).clicked(),
        );
        revoke
    }

    fn show(&mut self, ui: &mut Ui, operator: &Operator) -> Option<OperatorAction> {
        let list = self.list.as_ref()?;
        if let Some(row) = self.removing.and_then(|i| list.rows.as_ref().ok()?.get(i)) {
            return card(ui, |ui| {
                ui.label(bold("Operatortoegang intrekken?", 21.));
                ui.label(bold(&row.email, 16.));
                ui.label(format!("Baan: {}  /{}", row.venue_name, row.venue_slug));
                ui.checkbox(
                    &mut self.all_venues,
                    "Ook de toegang tot alle andere banen intrekken",
                );
                ui.label(hint(
                    "Alleen de toewijzingen worden verwijderd. Het account blijft bestaan.",
                ));
                ui.horizontal(|ui| {
                    let label = if self.all_venues {
                        "Toegang tot alle banen intrekken"
                    } else {
                        "Toegang tot deze baan intrekken"
                    };
                    if ui.add(action(label).fill(RED)).clicked() {
                        return Some(OperatorAction::Remove {
                            user: row.user_id,
                            venue: (!self.all_venues).then(|| row.venue_slug.clone()),
                        });
                    }
                    if ui.add(secondary("Annuleren")).clicked() {
                        self.removing = None;
                    }
                    None
                })
                .inner
            });
        }

        let mut next = None;
        split(ui, ui.available_width() - 352., |left, right| {
            card(left, |ui| {
                sides(
                    ui,
                    |ui| title(ui, icon::USERS_THREE, "Toewijzingen"),
                    |ui| {
                        if ui.add(secondary("Vernieuwen")).clicked() {
                            next = Some(OperatorAction::Refresh);
                        }
                    },
                );
                if let Some(notice) = &list.notice {
                    ui.colored_label(GREEN, notice);
                }
                let rows = match &list.rows {
                    Err(error) => {
                        ui.colored_label(RED, error.to_string());
                        return;
                    }
                    Ok(rows) if rows.is_empty() => {
                        ui.label(hint("Er zijn nog geen banen toegewezen."));
                        return;
                    }
                    Ok(rows) => rows,
                };
                egui::ScrollArea::vertical()
                    .id_salt("operator-assignments")
                    .max_height((ui.ctx().content_rect().height() - 300.).max(210.))
                    .show_rows(ui, 38., rows.len(), |ui, visible| {
                        for i in visible {
                            if Self::assignment_row(ui, &rows[i]) {
                                self.removing = Some(i);
                                self.all_venues = false;
                            }
                        }
                    });
            });
            card(right, |ui| {
                title(ui, icon::PLUS, "Baan toewijzen");
                ui.label(hint("De operator moet al een geregistreerd account met een bevestigd e-mailadres hebben."));
                let Ok(venues) = &operator.venues else {
                    ui.colored_label(
                        ORANGE,
                        "Ga terug naar Live Marathon en laad de banen opnieuw.",
                    );
                    return;
                };
                field(
                    ui,
                    "E-mailadres",
                    &mut self.email,
                    "E-mailadres van de operator",
                );
                ui.label(bold("Baan", 13.).color(LABEL));
                venue_picker(ui, "operator-venue", venues, &mut self.venue);
                let selected = self.venue.and_then(|i| venues.get(i));
                if ui
                    .add_enabled(
                        selected.is_some() && !self.email.trim().is_empty(),
                        action("Baan toewijzen"),
                    )
                    .clicked()
                {
                    next = selected.map(|v| OperatorAction::Assign {
                        email: self.email.clone(),
                        venue: v.slug.clone(),
                    });
                }
            });
        });
        next
    }
}

impl DeskApp {
    pub(super) fn live_page(&mut self, ui: &mut Ui) {
        if let Some(panel) = &mut self.live.operators {
            let mut back = false;
            heading(
                ui,
                "Operators beheren",
                &format!("Live Marathon · {}", self.live.email.trim()),
                |ui| {
                    back = ui
                        .add_enabled(
                            self.live.pending.is_none(),
                            secondary("Terug naar Live Marathon"),
                        )
                        .clicked();
                },
            );
            if back {
                self.live.operators = None;
            } else if let Some(operator) = &self.live.operator {
                if let Some(action) = panel.show(ui, operator) {
                    self.live.manage(&self.runtime, action);
                }
            } else {
                ui.spinner();
                ui.label(hint("Toewijzingen bijwerken…"));
            }
            return;
        }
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
