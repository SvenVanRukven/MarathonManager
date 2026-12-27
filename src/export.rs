//! A4 desk printouts. Capture only the visible race data before the operator
//! chooses a file, so the desk can keep processing detections in the meantime.
use std::collections::HashMap;
use std::fmt::Write;

use anyhow::{ensure, Context, Result};
use krilla::{
    color::rgb,
    geom::{PathBuilder, Point, Rect},
    page::PageSettings,
    paint::Fill,
    surface::Surface,
    text::{Font, Tag, TextDirection},
    Document,
};

use crate::{deelnemers::ja_nee, desk::DeskView, engine::format_ms, live::average_kmh};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Report {
    Participants,
    Results,
    Klassement,
}

impl Report {
    pub fn title(self) -> &'static str {
        match self {
            Self::Participants => "Deelnemers",
            Self::Results => "Uitslag",
            Self::Klassement => "Klassement",
        }
    }

    // A4 landscape, in points. Columns fill the space between the margins.
    fn columns(self) -> &'static [(&'static str, f32)] {
        match self {
            Self::Participants => &[
                ("Been", 58.),
                ("Naam", 183.),
                ("Vereniging", 145.),
                ("Getekend", 73.),
                ("Comp.", 56.),
                ("Ronden", 61.),
                ("Tijd", 84.),
                ("Status", 118.),
            ],
            Self::Results => &[
                ("Rang", 48.),
                ("Been", 56.),
                ("Naam", 190.),
                ("Ronden", 60.),
                ("Tijd", 91.),
                ("km/u", 58.),
                ("Status", 99.),
                ("Kop", 90.),
                ("Int", 86.),
            ],
            Self::Klassement => &[
                ("Pos.", 48.),
                ("Been", 52.),
                ("Cat.", 70.),
                ("Naam", 168.),
                ("Ronden", 58.),
                ("Tijd", 88.),
                ("Status", 96.),
                ("Kop", 100.),
                ("Int", 98.),
            ],
        }
    }
}

pub fn klassement_tsv(view: &DeskView) -> String {
    let mut text =
        String::from("Positie\tBeennummer\tCategorie\tNaam\tRonden\tTijd\tStatus\tKop\tInt\n");
    if view.phase == "finished" && !view.results.is_empty() {
        for result in &view.results {
            let rider = view.riders.iter().find(|rider| rider.id == result.rider_id);
            let _ = writeln!(
                text,
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                result.rank.map(|n| n.to_string()).unwrap_or_default(),
                rider.map_or("", |rider| rider.bib.as_str()),
                rider.map_or("", |rider| rider.category.as_str()),
                rider.map_or("", |rider| rider.name.as_str()),
                result.laps,
                format_ms(result.time_ms),
                result.status,
                result.kop,
                result.interval
            );
        }
    } else {
        for row in &view.stand {
            let _ = writeln!(
                text,
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                row.nr,
                row.bib,
                row.category,
                row.name,
                row.laps,
                row.time,
                row.status,
                row.kop,
                row.interval
            );
        }
    }
    text
}

/// Keep the original spreadsheet column order for clubs that import this file.
pub fn results_tsv(view: &DeskView) -> String {
    let mut text = String::from("Rang\tBeennummer\tNaam\tRonden\tTijd\tStatus\tKop\tInt\n");
    for r in &view.results {
        let rider = view.riders.iter().find(|v| v.id == r.rider_id);
        let _ = writeln!(
            text,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            r.rank.map(|n| n.to_string()).unwrap_or_default(),
            rider.map_or("", |v| &v.bib),
            rider.map_or("", |v| &v.name),
            r.laps,
            format_ms(r.time_ms),
            r.status,
            r.kop,
            r.interval
        );
    }
    text
}

pub struct Printout {
    report: Report,
    event: String,
    race: String,
    details: String,
    rows: Vec<Vec<String>>,
}

impl Printout {
    pub fn capture(view: &DeskView, report: Report, names: bool) -> Result<Self> {
        let event = view.event.as_ref().context("Laad eerst een evenement.")?;
        let race = view.race.as_ref().context("Laad eerst een wedstrijd.")?;
        ensure!(
            race.event_id == event.id,
            "Controleer het geladen evenement."
        );
        let name = |value: &str| {
            if names {
                value.to_owned()
            } else {
                "—".into()
            }
        };
        let rows = match report {
            Report::Participants => {
                let clubs: HashMap<_, _> = view
                    .riders
                    .iter()
                    .map(|r| (r.relnr.as_str(), r.club.as_str()))
                    .collect();
                view.participants
                    .iter()
                    .map(|r| {
                        vec![
                            r.bib.clone(),
                            name(&r.name),
                            name(clubs.get(r.relnr.as_str()).copied().unwrap_or("")),
                            ja_nee(r.signed_on).into(),
                            ja_nee(r.competition).into(),
                            r.laps.to_string(),
                            r.time.clone(),
                            r.status.clone(),
                        ]
                    })
                    .collect()
            }
            Report::Klassement => {
                let riders: HashMap<_, _> = view.riders.iter().map(|r| (r.id, r)).collect();
                if view.phase == "finished" && !view.results.is_empty() {
                    view.results
                        .iter()
                        .map(|result| {
                            let rider = riders.get(&result.rider_id);
                            vec![
                                result.rank.map(|n| n.to_string()).unwrap_or_default(),
                                rider.map(|r| r.bib.clone()).unwrap_or_default(),
                                rider.map(|r| r.category.clone()).unwrap_or_default(),
                                name(rider.map_or("", |r| r.name.as_str())),
                                result.laps.to_string(),
                                format_ms(result.time_ms),
                                result.status.clone(),
                                result.kop.clone(),
                                result.interval.clone(),
                            ]
                        })
                        .collect()
                } else {
                    view.stand
                        .iter()
                        .map(|row| {
                            vec![
                                row.nr.to_string(),
                                row.bib.clone(),
                                row.category.clone(),
                                name(&row.name),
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
            Report::Results => {
                ensure!(
                    view.phase == "finished",
                    "De uitslag is pas na de finish beschikbaar."
                );
                let riders: HashMap<_, _> = view.riders.iter().map(|r| (r.id, r)).collect();
                view.results
                    .iter()
                    .map(|r| {
                        let rider = riders.get(&r.rider_id);
                        vec![
                            r.rank.map(|n| n.to_string()).unwrap_or_default(),
                            rider.map(|v| v.bib.clone()).unwrap_or_default(),
                            name(rider.map_or("", |v| v.name.as_str())),
                            r.laps.to_string(),
                            format_ms(r.time_ms),
                            average_kmh(r.laps, race.lap_length_m, r.time_ms)
                                .map(|v| format!("{v:.1}"))
                                .unwrap_or_default(),
                            r.status.clone(),
                            r.kop.clone(),
                            r.interval.clone(),
                        ]
                    })
                    .collect()
            }
        };
        let date = event
            .event_date
            .map(|d| d.format("%d-%m-%Y").to_string())
            .unwrap_or_default();
        let distance = format!("{} ronden van {} m", race.planned_laps, race.lap_length_m);
        let klassement_note = if report == Report::Klassement {
            "Klassement van de desk, geen federatie-uitslag"
        } else {
            ""
        };
        let details = [
            event.venue.as_str(),
            &date,
            &distance,
            if names { "" } else { "Zonder namen" },
            klassement_note,
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("   ·   ");
        Ok(Self {
            report,
            event: event.name.clone(),
            race: race.name.clone(),
            details,
            rows,
        })
    }

    pub fn pdf(&self) -> Result<Vec<u8>> {
        const ROWS: usize = 19;
        let normal = Face::inter(450)?;
        let bold = Face::inter(680)?;
        let mut document = Document::new();
        let pages = self.rows.len().div_ceil(ROWS).max(1);
        for index in 0..pages {
            let mut page = document.start_page_with(PageSettings::from_wh(842., 595.).unwrap());
            let mut s = page.surface();
            fill(&mut s, [38, 85, 226]);
            rect(&mut s, 32., 26., 4., 14.);
            bold.text(&mut s, 43., 37., 11., 250., "MarathonManager");
            bold.text(&mut s, 671., 37., 11., 139., self.report.title());
            fill(&mut s, [16, 29, 54]);
            bold.text(
                &mut s,
                32.,
                66.,
                19.,
                778.,
                &format!("{}   /   {}", self.event, self.race),
            );
            normal.text(&mut s, 32., 86., 10., 778., &self.details);
            rect(&mut s, 32., 103., 778., 24.);
            fill(&mut s, [255, 255, 255]);
            let mut x = 32.;
            for &(label, width) in self.report.columns() {
                bold.text(&mut s, x + 6., 119., 9.5, width - 12., label);
                x += width;
            }
            let rows = self.rows.iter().skip(index * ROWS).take(ROWS);
            for (i, row) in rows.enumerate() {
                let y = 127. + i as f32 * 22.;
                if i % 2 == 1 {
                    fill(&mut s, [240, 244, 252]);
                    rect(&mut s, 32., y, 778., 22.);
                }
                fill(&mut s, [20, 36, 63]);
                let mut x = 32.;
                for (col, ((_, width), cell)) in self.report.columns().iter().zip(row).enumerate() {
                    let face = if col == 0 { &bold } else { &normal };
                    face.text(&mut s, x + 6., y + 14.5, 10., width - 12., cell);
                    x += width;
                }
            }
            if self.rows.is_empty() {
                fill(&mut s, [95, 113, 142]);
                normal.text(&mut s, 38., 149., 10., 762., "Geen rijders op deze lijst.");
            }
            fill(&mut s, [220, 227, 239]);
            rect(&mut s, 32., 551., 778., 1.);
            fill(&mut s, [79, 97, 126]);
            normal.text(
                &mut s,
                32.,
                568.,
                9.,
                580.,
                &format!(
                    "{}   ·   {} rijders   ·   Lokale wedstrijdadministratie",
                    self.report.title(),
                    self.rows.len()
                ),
            );
            normal.text(
                &mut s,
                707.,
                568.,
                9.,
                103.,
                &format!("Pagina {} van {pages}", index + 1),
            );
            s.finish();
            page.finish();
        }
        document.finish().context("PDF kon niet worden gemaakt.")
    }
}

fn fill(s: &mut Surface<'_>, [r, g, b]: [u8; 3]) {
    s.set_fill(Some(Fill {
        paint: rgb::Color::new(r, g, b).into(),
        ..Fill::default()
    }));
}

fn rect(s: &mut Surface<'_>, x: f32, y: f32, w: f32, h: f32) {
    let mut path = PathBuilder::new();
    path.push_rect(Rect::from_xywh(x, y, w, h).unwrap());
    s.draw_path(&path.finish().unwrap());
}

// Measure with the same bundled variable font that is embedded in the PDF.
// User-entered names and clubs must never run into times or adjacent columns.
struct Face {
    font: Font,
    metrics: ttf_parser::Face<'static>,
}

impl Face {
    fn inter(weight: u16) -> Result<Self> {
        let data = shadcn_egui_font_inter::FONT.face(weight).data;
        let font = Font::new_variable(data.into(), 0, &[(Tag::new(b"wght"), weight.into())])
            .context("Kan het PDF-lettertype niet laden.")?;
        let mut metrics = ttf_parser::Face::parse(data, 0).context("Ongeldig PDF-lettertype.")?;
        metrics.set_variation(ttf_parser::Tag::from_bytes(b"wght"), weight.into());
        Ok(Self { font, metrics })
    }

    fn fit(&self, value: &str, size: f32, width: f32) -> String {
        let advance = |ch| {
            self.metrics
                .glyph_index(ch)
                .and_then(|g| self.metrics.glyph_hor_advance(g))
                .map_or(size, |w| f32::from(w) * size / self.font.units_per_em())
        };
        let mut line = String::new();
        let mut used = 0.;
        for ch in value.chars() {
            let ch = if ch.is_control() { ' ' } else { ch };
            used += advance(ch);
            if used > width {
                used += advance('…') - advance(ch);
                while used > width {
                    let Some(last) = line.pop() else { break };
                    used -= advance(last);
                }
                line.push('…');
                break;
            }
            line.push(ch);
        }
        line
    }

    fn text(&self, s: &mut Surface<'_>, x: f32, y: f32, size: f32, width: f32, value: &str) {
        let text = self.fit(value, size, width);
        if !text.is_empty() {
            s.draw_text(
                Point::from_xy(x, y),
                self.font.clone(),
                size,
                &text,
                false,
                TextDirection::Auto,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_fits_the_embedded_font_and_preserves_accents() {
        let face = Face::inter(450).unwrap();
        assert_eq!(face.fit("Zoë\tMüller", 10., 171.), "Zoë Müller");
        let clipped = face.fit(&"Ĳsclub ".repeat(32), 10., 125.);
        assert!(clipped.ends_with('…'));
        assert_eq!(clipped, face.fit(&clipped, 10., 125.));
        for layout in [Report::Participants, Report::Results, Report::Klassement] {
            assert_eq!(layout.columns().iter().map(|c| c.1).sum::<f32>(), 778.);
        }
    }

    #[test]
    fn empty_and_multi_page_tables_render_without_an_installed_font() {
        let mut sheet = Printout {
            report: Report::Results,
            event: "Cup (A)".into(),
            race: "Dames — finale".into(),
            details: "Heerenveen · 40 ronden van 400 m".into(),
            rows: Vec::new(),
        };
        let blank = sheet.pdf().unwrap();
        assert!(blank.starts_with(b"%PDF-"));
        sheet.rows = (1..=40)
            .map(|n| vec![n.to_string(), format!("{n:02}"), "Zoë (A)".into()])
            .collect();
        let pdf = sheet.pdf().unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(pdf.trim_ascii_end().ends_with(b"%%EOF"));
        assert!(pdf.len() > blank.len());
    }
}
