//! Native race-day workspace. The UI renders a snapshot of the local desk.
//! The clock, network state and navigation do not trigger database reloads.
mod boards;
mod clock;
mod event;
mod output;
mod people;
mod publication;
mod race;
mod style;
mod timing;
mod track;
mod update;

use std::time::{Duration, Instant};

use chrono::Utc;
use chrono_tz::Europe::Amsterdam;
use eframe::egui::{
    self, vec2, Align, Align2, Color32, Frame, Layout, Margin, RichText, Stroke, Ui,
};
use egui_phosphor::regular as icon;
use tokio::runtime::Runtime;
use uuid::Uuid;

use crate::desk::{Desk, DeskError, DeskView};
use crate::engine::format_gap_ms;
pub use style::apply_theme;
use style::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Page {
    Home,
    Rink,
    People,
    Race,
    Results,
    Timing,
    Boards,
    Live,
    Archive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Dialog {
    Event,
    Race,
    Restart,
    Practice,
    Rider,
    Pull,
    Vantage,
    Delete(Uuid),
    Passing { rider: Uuid, id: i64, exclude: bool },
    Finish,
    Sprint,
    Log(i64),
    Update,
}

struct Notice {
    text: String,
    error: bool,
    since: Instant,
}

pub struct DeskApp {
    desk: Desk,
    view: DeskView,
    page: Page,
    dialog: Option<Dialog>,
    notice: Option<Notice>,
    event_choice: Option<Uuid>,
    event_form: event::EventForm,
    settings: event::Settings,
    roster: people::Roster,
    race: race::RaceControls,
    clock: clock::RaceClock,
    timing: timing::Timing,
    boards: boards::BoardControls,
    live: publication::LiveControls,
    export_job: Option<output::ExportJob>,
    updates: update::UpdateControls,
    show_names: bool,
    last_tick: Instant,
    // Drop the feeds before the runtime that owns their tasks.
    runtime: Runtime,
}

impl DeskApp {
    pub fn new(runtime: Runtime, desk: Desk) -> Self {
        let mut app = Self {
            desk,
            view: DeskView::default(),
            page: Page::Home,
            dialog: None,
            notice: None,
            event_choice: None,
            event_form: Default::default(),
            settings: Default::default(),
            roster: Default::default(),
            race: Default::default(),
            clock: Default::default(),
            timing: Default::default(),
            boards: Default::default(),
            live: Default::default(),
            export_job: None,
            updates: Default::default(),
            show_names: true,
            last_tick: Instant::now(),
            runtime,
        };
        app.refresh();
        app.updates.start_startup_check();
        app
    }

    fn refresh(&mut self) -> bool {
        let view = match self.runtime.block_on(self.desk.view()) {
            Ok(view) => view,
            Err(err) => {
                self.error(err);
                return false;
            }
        };
        let switched = self.view.race.as_ref().map(|r| r.id) != view.race.as_ref().map(|r| r.id);
        if switched {
            self.timing.disconnect();
            self.boards.disconnect();
            self.live.reset_race();
            self.roster.reset_race();
            self.race = Default::default();
            self.clock = Default::default();
            self.event_choice = view.event.as_ref().map(|e| e.id);
            if let Some(r) = &view.race {
                self.settings = event::Settings::from(r);
            }
        }
        if view.phase == "finished" && self.view.phase != "finished" {
            self.timing.disconnect();
        }
        if !view
            .race_riders
            .iter()
            .any(|r| Some(r.id) == self.race.rider && r.status.racing())
        {
            self.race.rider = view
                .race_riders
                .iter()
                .find(|r| r.status.racing())
                .map(|r| r.id);
        }
        self.view = view;
        if let Some(publisher) = &self.live.publisher {
            publisher.update(&self.view);
        }
        true
    }

    fn run(&mut self, action: impl AsyncFnOnce(&mut Desk) -> Result<(), DeskError>) -> bool {
        match self.runtime.block_on(action(&mut self.desk)) {
            Ok(()) => {
                self.notice = None;
                self.refresh()
            }
            Err(error) => {
                self.error(error);
                false
            }
        }
    }

    fn error(&mut self, error: impl ToString) {
        self.notice = Some(Notice {
            text: error.to_string(),
            error: true,
            since: Instant::now(),
        });
    }

    fn ok(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice {
            text: text.into(),
            error: false,
            since: Instant::now(),
        });
    }

    fn open(&mut self, dialog: Dialog) {
        self.notice = None;
        self.dialog = Some(dialog);
    }

    fn can_switch(&self) -> bool {
        // Switching stops Live Marathon publication and leaves the last
        // confirmed board on the site. A running clock still has to pause.
        self.view.phase != "started" && !self.timing.running()
    }

    fn prepare_switch(&mut self) -> bool {
        if !self.can_switch() {
            self.error("Leg de wedstrijd stil en stop de decoder vóór het wisselen.");
            return false;
        }
        self.live.publisher = None;
        true
    }

    fn load(&mut self, event: Uuid) {
        if !self.prepare_switch() {
            return;
        }
        if self.run(async move |d| d.load_event(event).await) {
            self.event_choice = Some(event);
            self.page = Page::Home;
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        egui::Panel::left("navigation")
            .exact_size(226.)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(NAVY)
                    .inner_margin(Margin::symmetric(14, 20)),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 5.;
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(34., 38.), egui::Sense::hover());
                    for (dx, dy, color) in [(0., 9., ICE), (10., 3., WHITE), (20., 0., BLUE)] {
                        let p = rect.left_bottom() + vec2(dx + 3., -6.);
                        ui.painter()
                            .line_segment([p, p + vec2(9., -25. + dy)], Stroke::new(6., color));
                    }
                    ui.label(
                        bold("MarathonManager", 16.)
                            .extra_letter_spacing(-0.6)
                            .color(WHITE),
                    );
                });
                let compact = ui.available_height() < 680.;
                for (group, items) in [
                    (
                        "WEDSTRIJDDAG",
                        &[
                            (Page::Home, icon::SQUARES_FOUR, "Overzicht"),
                            (Page::Rink, icon::PATH, "IJsbaan"),
                            (Page::People, icon::USERS_THREE, "Deelnemers"),
                            (Page::Race, icon::TIMER, "Wedstrijd"),
                            (Page::Results, icon::TROPHY, "Uitslag"),
                        ][..],
                    ),
                    (
                        "BEHEER",
                        &[
                            (Page::Timing, icon::PULSE, "Tijdwaarneming"),
                            (Page::Boards, icon::MONITOR, "Borden"),
                            (Page::Live, icon::BROADCAST, "Live Marathon"),
                            (Page::Archive, icon::ARCHIVE, "Archief"),
                        ][..],
                    ),
                ] {
                    ui.add_space(if compact { 14. } else { 24. });
                    ui.label(
                        eyebrow(format!("   {group}")).color(Color32::from_rgb(138, 162, 200)),
                    );
                    ui.add_space(5.);
                    for &(page, glyph, text) in items {
                        let selected = self.page == page;
                        let (rect, response) = ui.allocate_exact_size(
                            vec2(ui.available_width(), if compact { 37. } else { 42. }),
                            egui::Sense::click(),
                        );
                        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::Button, true, selected, text)
                        });
                        if selected || response.hovered() || response.has_focus() {
                            ui.painter().rect_filled(
                                rect,
                                8.,
                                if selected {
                                    BLUE
                                } else {
                                    Color32::from_rgb(35, 51, 80)
                                },
                            );
                        }
                        let fg = if selected { WHITE } else { NAV_TEXT };
                        ui.painter().text(
                            rect.left_center() + vec2(22., 0.),
                            Align2::CENTER_CENTER,
                            glyph,
                            icon_font(21.),
                            fg,
                        );
                        ui.painter().text(
                            rect.left_center() + vec2(46., 0.),
                            Align2::LEFT_CENTER,
                            text,
                            bold_font(14.5),
                            fg,
                        );
                        if response.clicked() {
                            self.page = page;
                            self.notice = None;
                        }
                    }
                }
                ui.add_space((ui.available_height() - 156.).max(8.));
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    ui.cursor().top(),
                    Stroke::new(1., Color32::from_white_alpha(35)),
                );
                ui.add_space(8.);
                let (live, live_color) = self.live.badge();
                for (name, status, color) in [
                    (
                        "Decoder",
                        self.timing.badge(),
                        if self.timing.connected() {
                            ICE
                        } else {
                            NAV_TEXT
                        },
                    ),
                    ("Publicatie", live.to_string(), live_color),
                ] {
                    sides(
                        ui,
                        |ui| {
                            ui.label(RichText::new(name).size(13.).color(NAV_TEXT));
                        },
                        |ui| {
                            ui.label(bold(status, 12.5).color(color));
                        },
                    );
                }
                ui.label(
                    RichText::new(format!(
                        "Lokale desk    /    v{}",
                        env!("CARGO_PKG_VERSION")
                    ))
                    .size(12.)
                    .color(NAV_TEXT),
                );
                let update_label = self.updates.sidebar_label();
                let update_color = if self.updates.available_version().is_some() {
                    ICE
                } else {
                    NAV_TEXT
                };
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(update_label).size(12.).color(update_color),
                        )
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE),
                    )
                    .clicked()
                {
                    self.open(Dialog::Update);
                    if matches!(self.updates.phase, update::UpdatePhase::Idle) {
                        self.updates.check();
                    }
                }
            });
    }

    fn header(&mut self, ui: &mut Ui) {
        egui::Panel::top("race-selector")
            .frame(
                Frame::new()
                    .fill(WHITE)
                    .inner_margin(Margin::symmetric(24, 14)),
            )
            .show(ui, |ui| {
                let can_switch = self.can_switch();
                let mut load_event = None;
                let mut load_race = None;
                sides(
                    ui,
                    |ui| {
                        let mut event = self.event_choice;
                        let name = self
                            .view
                            .events
                            .iter()
                            .find(|e| Some(e.id) == event)
                            .map(|e| e.name.as_str())
                            .unwrap_or("Kies evenement");
                        ui.add_enabled_ui(can_switch, |ui| {
                            egui::ComboBox::from_id_salt("event")
                                .width(210.)
                                .truncate()
                                .selected_text(name)
                                .show_ui(ui, |ui| {
                                    for e in &self.view.events {
                                        ui.selectable_value(
                                            &mut event,
                                            Some(e.id),
                                            format!(
                                                "{}  ·  {}  ·  {}",
                                                e.name,
                                                e.venue,
                                                e.created_at
                                                    .with_timezone(&Amsterdam)
                                                    .format("%d-%m %H:%M %Z")
                                            ),
                                        );
                                    }
                                });
                            self.event_choice = event;
                            if ui
                                .add_enabled(event.is_some(), egui::Button::new("Inlezen"))
                                .clicked()
                            {
                                load_event = event;
                            }
                        })
                        .response
                        .on_disabled_hover_text(
                            "Pauzeer de wedstrijd en stop de decoder om te wisselen.",
                        );
                        if let (Some(e), Some(r)) = (&self.view.event, &self.view.race) {
                            let event_id = e.id;
                            let mut race_id = r.id;
                            ui.add_enabled_ui(
                                can_switch && self.event_choice == Some(event_id),
                                |ui| {
                                    egui::ComboBox::from_id_salt("race")
                                        .width(160.)
                                        .truncate()
                                        .selected_text(&r.name)
                                        .show_ui(ui, |ui| {
                                            for race in &self.view.races {
                                                ui.selectable_value(
                                                    &mut race_id,
                                                    race.id,
                                                    &race.name,
                                                );
                                            }
                                        });
                                },
                            );
                            if race_id != r.id {
                                load_race = Some((event_id, race_id));
                            }
                        }
                    },
                    |ui| {
                        let clock = Utc::now()
                            .with_timezone(&Amsterdam)
                            .format("%H:%M:%S %Z")
                            .to_string();
                        ui.label(bold(clock, 13.).color(MUTED));
                        if self.view.loaded {
                            ui.separator();
                            let mut active = self.view.active;
                            if ui
                                .add_enabled(
                                    !self.timing.running(),
                                    egui::Checkbox::new(&mut active, bold("Actief", 13.)),
                                )
                                .on_hover_text("Sta doorkomsten toe bij deze wedstrijd")
                                .changed()
                            {
                                self.desk.set_active(active);
                                self.view.active = active;
                            }
                            phase(ui, &self.view.phase);
                            self.live.header_toggle(ui);
                        }
                    },
                );
                if let Some(id) = load_event {
                    self.load(id);
                } else if let Some((event_id, race_id)) = load_race {
                    if self.prepare_switch() {
                        self.run(async move |d| d.load_race(event_id, race_id).await);
                    }
                }
            });
    }

    fn banner(&mut self, ui: &mut Ui) {
        let Some(notice) = &self.notice else {
            return;
        };
        let mut dismiss = false;
        let fg = if notice.error { RED } else { GREEN };
        Frame::new()
            .fill(if notice.error {
                Color32::from_rgb(255, 234, 236)
            } else {
                MINT
            })
            .inner_margin(Margin::symmetric(12, 4))
            .corner_radius(7)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::containers::Sides::new().shrink_left().wrap().show(
                    ui,
                    |ui| {
                        ui.label(RichText::new(&notice.text).color(fg));
                    },
                    |ui| {
                        dismiss = ui.button(symbol(icon::X, 16., fg)).clicked();
                    },
                );
            });
        if dismiss {
            self.notice = None;
        }
    }

    fn modal(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog else {
            return;
        };
        let output = egui::Modal::new(egui::Id::unique(("desk-modal", dialog)))
            .frame(Frame::new().corner_radius(14).fill(WHITE).inner_margin(24))
            .backdrop_color(Color32::from_black_alpha(120))
            .show(ctx, |ui| {
                ui.set_width(if dialog == Dialog::Vantage {
                    560.
                } else {
                    450.
                });
                if self.notice.as_ref().is_some_and(|n| n.error) {
                    self.banner(ui);
                }
                match dialog {
                    Dialog::Event | Dialog::Race | Dialog::Practice | Dialog::Restart => {
                        self.event_dialog(ui, dialog)
                    }
                    Dialog::Rider | Dialog::Pull | Dialog::Delete(_) => {
                        self.rider_dialog(ui, dialog)
                    }
                    Dialog::Vantage => self.vantage_dialog(ui),
                    Dialog::Finish | Dialog::Sprint | Dialog::Log(_) => {
                        self.race_dialog(ui, dialog)
                    }
                    Dialog::Passing { rider, id, exclude } => {
                        self.passing_dialog(ui, rider, id, exclude)
                    }
                    Dialog::Update => self.update_dialog(ui),
                }
            });
        if output.should_close() {
            self.dialog = None;
            self.notice = None;
        }
    }
}

impl eframe::App for DeskApp {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let running = self.view.phase == "started";
        // A running race must paint the next frame immediately. The previous
        // 40 ms timer and background ticker still stalled until the pointer
        // moved, so every millisecond clock froze between input events.
        if running {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(if self.timing.running() {
                40
            } else if self.live.busy()
                || self.boards.busy()
                || self.export_job.is_some()
                || self.updates.busy()
            {
                200
            } else {
                1000
            }));
        }
        self.clock
            .animate(ctx, self.runtime.handle(), window_redraw(frame), running);
        if self
            .notice
            .as_ref()
            .is_some_and(|m| !m.error && m.since.elapsed() > Duration::from_secs(5))
        {
            self.notice = None;
        }
        self.poll_export();
        if let Some(error) = self.updates.poll() {
            if self.dialog != Some(Dialog::Update) {
                self.error(error);
            }
        } else if self.dialog.is_none() && self.notice.is_none() && self.view.phase != "started" {
            if let Some(version) = self.updates.take_announcement() {
                self.ok(format!("Versie {version} is beschikbaar."));
            }
        }
        if self.updates.close_after_launch {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.live.poll(&self.runtime, &self.view);
        if let Some(error) = self.live.take_notice() {
            self.error(error);
        }
        self.drain_timing();
        if running && self.last_tick.elapsed() >= Duration::from_millis(250) {
            self.last_tick = Instant::now();
            match self.runtime.block_on(self.desk.tick_auto_finish()) {
                Ok(true) => {
                    self.refresh();
                }
                Ok(false) => {}
                Err(error) => self.error(error),
            }
        }
        if self.view.loaded {
            self.clock.draw(&mut self.view, self.timing.playback_ms());
        }
        self.boards.tick(&self.view);
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.sidebar(ui);
        self.header(ui);
        if self.dialog.is_none() && self.notice.is_some() {
            egui::Panel::bottom("messages")
                .frame(Frame::new().fill(BG).inner_margin(Margin::symmetric(20, 8)))
                .show(ui, |ui| self.banner(ui));
        }
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(if ui.available_height() < 740. { 16 } else { 24 }),
            )
            .show(ui, |ui| {
                // The race controls appear after Start. Adding a scrollbar
                // must not move the pause/finish buttons under the pointer.
                let inner_scroll = ui.spacing().scroll;
                if self.page == Page::Race {
                    ui.spacing_mut().scroll = egui::style::ScrollStyle::floating();
                }
                egui::ScrollArea::vertical()
                    .id_salt(("page", self.page))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().scroll = inner_scroll;
                        ui.spacing_mut().item_spacing.y = 14.;
                        if !self.view.loaded
                            && !matches!(
                                self.page,
                                Page::Home
                                    | Page::Archive
                                    | Page::Timing
                                    | Page::Boards
                                    | Page::Live
                            )
                        {
                            self.need_event(ui);
                            return;
                        }
                        match self.page {
                            Page::Home => self.dashboard(ui),
                            Page::Rink => self.rink(ui),
                            Page::People => self.people(ui),
                            Page::Race => self.race_page(ui),
                            Page::Results => self.results(ui),
                            Page::Timing => self.timing_page(ui),
                            Page::Boards => self.boards.show(ui, &self.view),
                            Page::Live => self.live_page(ui),
                            Page::Archive => self.archive(ui),
                        }
                    });
            });
        self.modal(ui.ctx());
        // Re-evaluate after Start, pause or resume in this very frame, on
        // every page that can show the race clock or the moving rink.
        self.clock.animate(
            ui.ctx(),
            self.runtime.handle(),
            window_redraw(frame),
            self.view.phase == "started",
        );
    }
}

fn window_redraw(frame: &eframe::Frame) -> Option<clock::WindowRedraw> {
    frame
        .winit_window()
        .cloned()
        .map(|window| std::sync::Arc::new(move || window.request_redraw()) as clock::WindowRedraw)
}
