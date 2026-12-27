use std::io::Write;
use std::path::PathBuf;

use super::*;
use crate::export::{klassement_tsv, results_tsv, Printout, Report};

pub(super) type ExportJob = tokio::task::JoinHandle<anyhow::Result<Option<PathBuf>>>;

impl DeskApp {
    pub(super) fn export_buttons(&mut self, ui: &mut Ui, report: Report) {
        if self.export_job.is_some() {
            ui.spinner();
            ui.label(hint("Bestand opslaan…"));
            return;
        }
        let pdf = ui
            .add(secondary(format!("{}  Uitvoer · PDF", icon::FILE_PDF)))
            .on_hover_text("Afdrukken of delen op A4. Zet Namen uit voor een lijst zonder namen.")
            .clicked();
        let tsv = ui
            .add(secondary("TSV"))
            .on_hover_text(
                "Voor Excel of LibreOffice Calc. Privébestand met namen, ook als Namen uit staat.",
            )
            .clicked();
        if !pdf && !tsv {
            return;
        }
        let data = if pdf {
            match Printout::capture(&self.view, report, self.show_names) {
                Ok(sheet) => Output::Pdf(sheet),
                Err(err) => return self.error(err),
            }
        } else {
            Output::Tsv(match report {
                Report::Participants => {
                    match self.desk.export_participants(&self.view.participants) {
                        Ok(text) => text,
                        Err(err) => return self.error(err),
                    }
                }
                Report::Results => results_tsv(&self.view),
                Report::Klassement => klassement_tsv(&self.view),
            })
        };
        // A modal save dialog must not stall the clock or stop draining a live feed.
        let ext = if pdf { "pdf" } else { "tsv" };
        let filename = format!("{}.{ext}", report.title().to_lowercase());
        self.export_job = Some(self.runtime.spawn(async move {
            let Some(file) = rfd::AsyncFileDialog::new()
                .set_file_name(filename)
                .add_filter(ext.to_uppercase(), &[ext])
                .save_file()
                .await
            else {
                return Ok(None);
            };
            let path = file.path().to_owned();
            tokio::task::spawn_blocking(move || data.save(path, ext).map(Some)).await?
        }));
    }

    pub(super) fn poll_export(&mut self) {
        if self
            .export_job
            .as_ref()
            .is_some_and(|job| job.is_finished())
        {
            let job = self.export_job.take().unwrap();
            match self.runtime.block_on(job) {
                Ok(Ok(Some(path))) => self.ok(format!("Opgeslagen in {}", path.display())),
                Ok(Ok(None)) => {}
                Ok(Err(error)) => self.error(error),
                Err(_) => self.error("Opslaan onderbroken."),
            }
        }
    }
}

enum Output {
    Pdf(Printout),
    Tsv(String),
}

impl Output {
    fn save(self, mut path: PathBuf, ext: &str) -> anyhow::Result<PathBuf> {
        let bytes = match self {
            Self::Pdf(sheet) => sheet.pdf()?,
            Self::Tsv(text) => text.into_bytes(),
        };
        // Linux pickers do not necessarily append the selected extension. Never
        // overwrite a different path than the one confirmed by the operator.
        if path.extension().is_none() {
            path.set_extension(ext);
            std::fs::File::create_new(&path)?.write_all(&bytes)?;
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            std::fs::write(&path, bytes)?;
        } else {
            anyhow::bail!("Gebruik de bestandsextensie .{ext}.");
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inferred_extension_never_overwrites_an_unconfirmed_path() {
        let path = std::env::temp_dir().join(format!("mm-{}", Uuid::new_v4()));
        let sheet = || Output::Tsv("Naam\tRonde\nZoë\t2\n".into());
        let saved = sheet().save(path.clone(), "tsv").unwrap();
        assert_eq!(saved, path.with_extension("tsv"));
        assert!(sheet().save(path.clone(), "tsv").is_err());
        assert!(sheet().save(path.with_extension("pdf"), "tsv").is_err());
        assert_eq!(
            std::fs::read_to_string(&saved).unwrap(),
            "Naam\tRonde\nZoë\t2\n"
        );
        std::fs::remove_file(saved).unwrap();
    }
}
