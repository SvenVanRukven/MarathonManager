use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use super::*;
use crate::update::{self, AvailableUpdate};

pub(super) enum UpdatePhase {
    Idle,
    Checking,
    Current,
    Available(AvailableUpdate),
    Downloading,
    Failed(String),
}

pub(super) struct UpdateControls {
    pub phase: UpdatePhase,
    inbox: Option<Receiver<UpdateMessage>>,
    pub close_after_launch: bool,
    quiet_failure: bool,
    announced: bool,
}

enum UpdateMessage {
    Checked(Result<Option<AvailableUpdate>, String>),
    Staged(Result<std::path::PathBuf, String>),
}

impl Default for UpdateControls {
    fn default() -> Self {
        Self {
            phase: UpdatePhase::Idle,
            inbox: None,
            close_after_launch: false,
            quiet_failure: false,
            announced: false,
        }
    }
}

impl UpdateControls {
    pub fn start_startup_check(&mut self) {
        if update::can_self_update() {
            self.begin_check(true);
        }
    }

    pub fn check(&mut self) {
        self.begin_check(false);
    }

    fn begin_check(&mut self, quiet: bool) {
        if matches!(self.phase, UpdatePhase::Checking | UpdatePhase::Downloading) {
            return;
        }
        self.quiet_failure = quiet;
        self.phase = UpdatePhase::Checking;
        let (tx, rx) = mpsc::channel();
        self.inbox = Some(rx);
        thread::spawn(move || {
            let result = block_on(update::check_for_update()).map_err(|error| error.to_string());
            let _ = tx.send(UpdateMessage::Checked(result));
        });
    }

    pub fn install(&mut self) {
        let UpdatePhase::Available(update) = &self.phase else {
            return;
        };
        let update = update.clone();
        self.phase = UpdatePhase::Downloading;
        let (tx, rx) = mpsc::channel();
        self.inbox = Some(rx);
        thread::spawn(move || {
            let result = block_on(update::stage_update(&update)).map_err(|error| error.to_string());
            let _ = tx.send(UpdateMessage::Staged(result));
        });
    }

    pub fn poll(&mut self) -> Option<String> {
        let Some(inbox) = &self.inbox else {
            return None;
        };
        match inbox.try_recv() {
            Ok(UpdateMessage::Checked(Ok(Some(update)))) => {
                self.inbox = None;
                self.phase = UpdatePhase::Available(update);
                self.quiet_failure = false;
                None
            }
            Ok(UpdateMessage::Checked(Ok(None))) => {
                self.inbox = None;
                self.phase = UpdatePhase::Current;
                None
            }
            Ok(UpdateMessage::Checked(Err(error))) => {
                self.inbox = None;
                let quiet = self.quiet_failure;
                self.quiet_failure = false;
                self.phase = UpdatePhase::Failed(error.clone());
                if quiet {
                    None
                } else {
                    Some(error)
                }
            }
            Ok(UpdateMessage::Staged(Ok(payload))) => {
                self.inbox = None;
                match update::launch_replacement(&payload) {
                    Ok(()) => {
                        self.close_after_launch = true;
                        None
                    }
                    Err(error) => {
                        let error = error.to_string();
                        self.phase = UpdatePhase::Failed(error.clone());
                        Some(error)
                    }
                }
            }
            Ok(UpdateMessage::Staged(Err(error))) => {
                self.inbox = None;
                self.phase = UpdatePhase::Failed(error.clone());
                Some(error)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.inbox = None;
                let error = "De updatecontrole is gestopt.".to_string();
                self.phase = UpdatePhase::Failed(error.clone());
                Some(error)
            }
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self.phase, UpdatePhase::Checking | UpdatePhase::Downloading)
            || self.close_after_launch
    }

    pub fn available_version(&self) -> Option<&str> {
        match &self.phase {
            UpdatePhase::Available(update) => Some(update.version.as_str()),
            _ => None,
        }
    }

    pub fn take_announcement(&mut self) -> Option<String> {
        if self.announced {
            return None;
        }
        let version = self.available_version()?.to_string();
        self.announced = true;
        Some(version)
    }

    pub fn sidebar_label(&self) -> String {
        match &self.phase {
            UpdatePhase::Checking => "Controleren…".into(),
            UpdatePhase::Downloading => "Downloaden…".into(),
            UpdatePhase::Available(update) => format!("Update {}", update.version),
            UpdatePhase::Current => "Bijgewerkt".into(),
            UpdatePhase::Failed(_) => "Update mislukt".into(),
            UpdatePhase::Idle => "Controleren op updates".into(),
        }
    }
}

fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("update runtime")
        .block_on(future)
}

impl DeskApp {
    pub(super) fn update_dialog(&mut self, ui: &mut Ui) {
        ui.label(bold("Update", 22.));
        ui.add_space(8.);
        match &self.updates.phase {
            UpdatePhase::Available(update) => {
                ui.label(format!(
                    "Versie {} is beschikbaar. Deze desk is {}.",
                    update.version,
                    update::current_version()
                ));
                if !update.notes.trim().is_empty() {
                    ui.add_space(6.);
                    ui.label(hint(update.notes.lines().next().unwrap_or("")));
                }
            }
            UpdatePhase::Downloading => {
                ui.label("De release wordt gedownload en gecontroleerd.");
            }
            UpdatePhase::Checking => {
                ui.label("GitHub wordt gecontroleerd op een nieuwere release.");
            }
            UpdatePhase::Current => {
                ui.label(format!(
                    "Deze desk is bijgewerkt tot versie {}.",
                    update::current_version()
                ));
            }
            UpdatePhase::Failed(error) => {
                ui.label(error);
            }
            UpdatePhase::Idle => {
                ui.label("Controleer GitHub op een nieuwere release.");
            }
        }
        if self.view.phase == "started" || self.timing.running() {
            ui.add_space(6.);
            ui.label(hint(
                "Sluit de wedstrijd en de tijdwaarneming voordat je bijwerkt.",
            ));
        } else if update::flatpak_install() {
            ui.add_space(6.);
            ui.label(hint(
                "De Flatpak wordt gedownload, gecontroleerd en geïnstalleerd. Een systeembreed geïnstalleerde desk vraagt om het beheerderswachtwoord. Daarna start de desk opnieuw.",
            ));
        } else if !update::can_self_update() {
            ui.add_space(6.);
            ui.label(hint(
                "Deze start komt uit de broncode. Werk bij met git, niet met de GitHub-release.",
            ));
        }
        ui.add_space(12.);
        ui.horizontal(|ui| {
            let can_install = matches!(self.updates.phase, UpdatePhase::Available(_))
                && self.view.phase != "started"
                && !self.timing.running()
                && update::can_self_update();
            if ui
                .add_enabled(can_install, action("Bijwerken en herstarten"))
                .clicked()
            {
                self.updates.install();
            }
            if ui.add(secondary("Opnieuw controleren")).clicked() {
                self.updates.check();
            }
            if ui.add(secondary("Sluiten")).clicked() {
                self.dialog = None;
            }
        });
    }
}
