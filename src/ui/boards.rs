use super::*;
use crate::boards::{Board, Profile, Status};
use serialport::{DataBits, FlowControl, Parity, StopBits};
use std::thread;

pub(super) struct BoardControls {
    score: Board,
    laps: Board,
    scan: Option<thread::JoinHandle<serialport::Result<Vec<serialport::SerialPortInfo>>>>,
    ports: Vec<String>,
    notice: String,
}

impl Default for BoardControls {
    fn default() -> Self {
        Self {
            score: Board::new(Profile::Stand),
            laps: Board::new(Profile::LapsCrLf),
            scan: None,
            ports: Vec::new(),
            notice: String::new(),
        }
    }
}

impl BoardControls {
    pub fn busy(&self) -> bool {
        self.scan.is_some() || self.score.busy() || self.laps.busy()
    }

    pub fn disconnect(&mut self) {
        self.score.disconnect();
        self.laps.disconnect();
    }

    pub fn tick(&mut self, view: &DeskView) {
        self.score.update(view, false);
        self.laps.update(view, false);
        if let Some(scan) = self.scan.take_if(|task| task.is_finished()) {
            self.ports.clear();
            self.notice = match scan.join() {
                Ok(Ok(ports)) => {
                    self.ports = ports.into_iter().map(|p| p.port_name).collect();
                    self.ports.sort();
                    self.ports.dedup();
                    if self.ports.is_empty() {
                        "Geen poorten gevonden. Vul eventueel zelf een apparaatpad in.".into()
                    } else {
                        String::new()
                    }
                }
                Ok(Err(e)) => format!("Kan de poorten niet ophalen: {e}"),
                Err(_) => "Zoeken naar poorten is onderbroken.".into(),
            };
        }
    }

    pub fn show(&mut self, ui: &mut Ui, view: &DeskView) {
        heading(
            ui,
            "Borden",
            "Kies per bord een eigen seriële poort. Na verbinding verstuurt de desk wijzigingen automatisch.",
            |ui| {
                if self.scan.is_some() {
                    ui.spinner();
                    ui.label(hint("Zoeken…"));
                } else if ui.add(secondary(format!("{}  Poorten zoeken", icon::ARROWS_CLOCKWISE))).clicked() {
                    match thread::Builder::new().name("poortlijst".into()).spawn(serialport::available_ports) {
                        Ok(task) => self.scan = Some(task),
                        Err(e) => self.notice = format!("Kan het zoeken niet starten: {e}"),
                    }
                }
            },
        );
        if !self.notice.is_empty() {
            ui.colored_label(ORANGE, &self.notice);
        }
        if !view.loaded {
            ui.label(hint(
                "Je kunt de poorten alvast instellen. Laad een wedstrijd om te verbinden.",
            ));
        }
        split(ui, (ui.available_width() - 16.) / 2., |left, right| {
            card(left, |ui| {
                self.score.panel(ui, view, &self.ports, &self.laps)
            });
            card(right, |ui| {
                self.laps.panel(ui, view, &self.ports, &self.score)
            });
        });
        ui.label(hint("De borden geven geen ontvangstbevestiging. Bij een wedstrijdwissel stoppen beide uitgangen. Het laatste beeld kan blijven staan."));
    }
}

const SCORE: &[(Profile, &str)] = &[
    (Profile::Stand, "MarathonManager · ASCII-stand (MM1)"),
    (Profile::DwdRuntime, "Tijdteam DWD Runtime · Anatec"),
];
const LAPS: &[(Profile, &str)] = &[
    (Profile::LapsCrLf, "Ronden te gaan · cijfers + CRLF"),
    (Profile::LapsCr, "Ronden te gaan · cijfers + CR"),
    (Profile::RaceclockRd, "Electro-Numerics RACECLOCK XL · rd"),
];

impl Board {
    fn panel(&mut self, ui: &mut Ui, view: &DeskView, ports: &[String], other: &Self) {
        let (glyph, label, profiles) = match self.profile {
            Profile::Stand | Profile::DwdRuntime => (icon::MONITOR, "Scorebord", SCORE),
            _ => (icon::FLAG_CHECKERED, "Rondebord", LAPS),
        };
        sides(
            ui,
            |ui| title(ui, glyph, label),
            |ui| match &self.status {
                Status::Off => pill(ui, "Uit", MUTED, BG),
                Status::Opening => pill(ui, "Verbinden…", BLUE, TINT),
                Status::Written { .. } => pill(ui, "Poort open", GREEN, MINT),
                Status::Failed(_) => pill(ui, "Fout", RED, Color32::from_rgb(255, 234, 236)),
            },
        );
        ui.add_enabled_ui(!self.busy(), |ui| {
            ui.spacing_mut().item_spacing.y = 7.;
            let before = self.profile;
            choice(ui, "Uitvoerprofiel", &mut self.profile, profiles);
            if self.profile != before {
                self.names = false;
            }
            ui.label(hint(match self.profile {
                Profile::Stand => "MM1 | fase | tijd | kop | peloton | te gaan. Daarna positie | beennr. | ronden | status en eventueel naam. Afsluiting: END. Elke regel eindigt met CRLF.",
                Profile::DwdRuntime => "Alleen wedstrijdtijd: 12 spaties, UU:MM:SS en CR. Geen stand.",
                Profile::LapsCr | Profile::LapsCrLf => "Resterende ronden volgens de wedstrijdteller. Na de finish: 0.",
                Profile::RaceclockRd => "Zet de klok zelf in modus ‘rd’. C wist de cijfers, daarna volgen de resterende ronden zonder regeleinde.",
            }));
            if self.profile == Profile::Stand {
                ui.horizontal_wrapped(|ui| {
                    ui.label(bold("Top", 13.).color(LABEL));
                    ui.add(egui::DragValue::new(&mut self.rows).range(1..=10));
                    ui.add_enabled(view.loaded, egui::Checkbox::new(&mut self.names, "Namen (met toestemming)"));
                });
            }
            self.port_fields(ui, ports);
        });

        let frame = self.frame(view);
        preview(ui, &frame);
        ui.horizontal_wrapped(|ui| {
            if self.busy() {
                if ui.add(secondary("Verbreken")).clicked() {
                    self.disconnect();
                }
                if ui
                    .add_enabled(
                        matches!(self.status, Status::Written { .. }),
                        action("Opnieuw verzenden"),
                    )
                    .clicked()
                {
                    self.update(view, true);
                }
            } else if ui
                .add_enabled(
                    frame.is_ok() && !self.device.trim().is_empty(),
                    action("Verbinden en verzenden"),
                )
                .clicked()
            {
                self.connect(view, other);
            }
        });
        match &self.status {
            Status::Failed(message) => {
                ui.colored_label(RED, message);
            }
            Status::Written { count, at } => {
                let time = at.with_timezone(&Amsterdam).format("%H:%M:%S %Z");
                ui.label(hint(format!(
                    "{count} keer naar de poort geschreven · laatst om {time}"
                )));
            }
            _ => {}
        }
    }

    fn port_fields(&mut self, ui: &mut Ui, ports: &[String]) {
        ui.label(bold("Seriële poort", 13.).color(LABEL));
        ui.horizontal(|ui| {
            let width = ui.available_width() - if ports.is_empty() { 0. } else { 118. };
            let example = if cfg!(windows) {
                "COM3"
            } else {
                "/dev/ttyUSB0"
            };
            input(ui, &mut self.device, example, width);
            if !ports.is_empty() {
                egui::ComboBox::from_id_salt("poort")
                    .selected_text("Kiezen…")
                    .width(100.)
                    .show_ui(ui, |ui| {
                        for name in ports {
                            ui.selectable_value(&mut self.device, name.clone(), name);
                        }
                    });
            }
        });
        if let Some(baud) = self.profile.fixed_baud() {
            ui.label(bold(format!("{baud} baud   ·   8N1   ·   Geen handshake"), 13.).color(LABEL));
            return;
        }
        ui.columns(3, |c| {
            choice(
                &mut c[0],
                "Baud",
                &mut self.baud,
                &[
                    (1200, "1200"),
                    (2400, "2400"),
                    (4800, "4800"),
                    (9600, "9600"),
                    (19200, "19200"),
                    (38400, "38400"),
                    (57600, "57600"),
                    (115200, "115200"),
                ],
            );
            choice(
                &mut c[1],
                "Formaat",
                &mut self.framing,
                &[
                    ((DataBits::Eight, Parity::None, StopBits::One), "8N1"),
                    ((DataBits::Eight, Parity::None, StopBits::Two), "8N2"),
                    ((DataBits::Eight, Parity::Even, StopBits::One), "8E1"),
                    ((DataBits::Eight, Parity::Even, StopBits::Two), "8E2"),
                    ((DataBits::Eight, Parity::Odd, StopBits::One), "8O1"),
                    ((DataBits::Eight, Parity::Odd, StopBits::Two), "8O2"),
                    ((DataBits::Seven, Parity::None, StopBits::One), "7N1"),
                    ((DataBits::Seven, Parity::None, StopBits::Two), "7N2"),
                    ((DataBits::Seven, Parity::Even, StopBits::One), "7E1"),
                    ((DataBits::Seven, Parity::Even, StopBits::Two), "7E2"),
                    ((DataBits::Seven, Parity::Odd, StopBits::One), "7O1"),
                    ((DataBits::Seven, Parity::Odd, StopBits::Two), "7O2"),
                ],
            );
            choice(
                &mut c[2],
                "Handshake",
                &mut self.flow,
                &[
                    (FlowControl::None, "Geen"),
                    (FlowControl::Hardware, "RTS/CTS"),
                    (FlowControl::Software, "XON/XOFF"),
                ],
            );
        });
    }
}

fn preview(ui: &mut Ui, frame: &Result<String, &str>) {
    Frame::new()
        .fill(NAVY)
        .corner_radius(9)
        .inner_margin(13)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let text = match frame {
                Ok(text) => text,
                Err(note) => {
                    ui.label(hint(*note).color(NAV_TEXT));
                    return;
                }
            };
            ui.label(eyebrow(format!("VOORBEELD   /   {} BYTES", text.len())).color(NAV_TEXT));
            let escaped = text
                .replace('\\', "\\\\")
                .replace('\r', "\\r")
                .replace('\n', "\\n\n");
            let size = if text.lines().count() > 1 { 14. } else { 22. };
            egui::ScrollArea::both()
                .id_salt("voorbeeld")
                .auto_shrink([false, true])
                .max_height(128.)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(escaped.trim_end())
                            .monospace()
                            .size(size)
                            .color(ICE),
                    );
                });
        });
}

fn choice<T: Copy + PartialEq>(ui: &mut Ui, label: &str, value: &mut T, choices: &[(T, &str)]) {
    ui.label(bold(label, 13.).color(LABEL));
    let selected = choices
        .iter()
        .find(|(item, _)| item == value)
        .map_or("", |(_, text)| *text);
    egui::ComboBox::from_id_salt(label)
        .width(ui.available_width())
        .truncate()
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for &(item, text) in choices {
                ui.selectable_value(value, item, text);
            }
        });
}
