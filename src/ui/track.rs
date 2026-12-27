//! A finish loop measures crossings, not whereabouts. Only the markers move;
//! the leader, lap counts and groups always come from the desk standings.
use super::*;
use crate::engine::{EngineRider, StandRow};
use crate::models::RaceRecord;
use chrono::DateTime;
use eframe::egui::{FontId, Painter, Pos2, Rect, Sense};
use std::{collections::HashMap, f32::consts::PI};

const LEGEND: [(&str, Color32); 5] = [
    ("Vóór het peloton", ORANGE),
    ("Peloton", BLUE),
    ("Veld", GREEN),
    ("Geen rondetijd", MUTED),
    ("Schatting verlopen", RED),
];
const NO_TIME: usize = 3;
const EXPIRED: usize = 4;
const BADGE_SPACING: f32 = 84.;

enum Estimate {
    At(f32),
    Unmeasured,
    Expired,
}

fn estimate(rider: &EngineRider, race: &RaceRecord, elapsed: i64) -> Estimate {
    // last_passing_at can be a start measurement. elapsed_ms uses the
    // recounted lap_reached_at, independent of the recent passings window.
    let (Some(at), Some(lap)) = (rider.elapsed_ms(race), rider.last_lap_ms) else {
        return Estimate::Unmeasured;
    };
    if rider.laps <= 0 || rider.lap_reached_at.is_none() || lap <= 0 || !(0..=elapsed).contains(&at)
    {
        return Estimate::Unmeasured;
    }
    let age = elapsed - at;
    if age >= lap {
        Estimate::Expired
    } else {
        Estimate::At((age as f32 / lap as f32).min(1. - f32::EPSILON))
    }
}

fn group(row: &StandRow) -> usize {
    match row.group.as_str() {
        "Kop" => 0,
        "Peloton" => 1,
        _ => 2,
    }
}

#[derive(Default)]
struct Field<'a> {
    eligible: usize,
    leader: Option<&'a StandRow>,
    groups: [Vec<&'a StandRow>; LEGEND.len()],
    markers: Vec<(f32, &'a StandRow)>,
}

fn snapshot<'a>(view: &'a DeskView, race: &RaceRecord, now: DateTime<Utc>) -> Field<'a> {
    let riders: HashMap<_, _> = view
        .race_riders
        .iter()
        .filter(|r| r.signed_on && r.competition && r.status.racing())
        .map(|r| (r.id, r))
        .collect();
    let mut field = Field {
        eligible: riders.len(),
        markers: Vec::with_capacity(riders.len()),
        ..Default::default()
    };
    if !matches!(view.phase.as_str(), "started" | "paused") {
        return field;
    }
    // Even a legacy paused snapshot without a pause instant must not advance.
    let clock = if view.phase == "paused" {
        race.pause_times
            .last()
            .copied()
            .or(race.started_at)
            .unwrap_or(now)
    } else {
        now
    };
    let elapsed = view.displayed_elapsed_ms(clock);
    for row in &view.stand {
        let Some(rider) = riders.get(&row.rider_id) else {
            continue;
        };
        if rider.laps > 0 && rider.lap_reached_at.is_some() {
            field.leader.get_or_insert(row);
        }
        let index = match estimate(rider, race, elapsed) {
            Estimate::At(fraction) => {
                field.markers.push((fraction, row));
                group(row)
            }
            Estimate::Unmeasured => NO_TIME,
            Estimate::Expired => EXPIRED,
        };
        field.groups[index].push(row);
    }
    field
}

#[derive(Clone, Default)]
struct Pack<'a> {
    fraction: f32,
    rows: Vec<&'a StandRow>,
}

// Bins are slightly wider than the diagonal of a bib + count badge. Check
// neighbours across the finish too. The first rider (standings order) anchors
// the pack at their actual estimate, never snapped to the centre of a bin.
fn place<'a>(bins: &mut [Pack<'a>], fraction: f32, row: &'a StandRow) {
    let n = bins.len();
    let i = (fraction * n as f32) as usize % n;
    for j in [i, (i + 1) % n, (i + n - 1) % n] {
        let pack = &mut bins[j];
        let gap = (pack.fraction - fraction).abs();
        if !pack.rows.is_empty() && (i == j || gap.min(1. - gap) < 1. / n as f32) {
            pack.rows.push(row);
            return;
        }
    }
    bins[i].fraction = fraction;
    bins[i].rows.push(row);
}

struct Oval {
    area: Rect,
    radius: f32,
    half_straight: f32,
}

impl Oval {
    fn new(area: Rect) -> Self {
        let radius = (area.height() * 0.5 - 46.).min(area.width() * 0.22);
        let half_straight = area.width() * 0.5 - radius - 40.;
        Self {
            area,
            radius,
            half_straight,
        }
    }

    fn length(&self) -> f32 {
        4. * self.half_straight + 2. * PI * self.radius
    }

    // Constant distance per unit of race time on both straights and bends.
    // The second half is a 180° rotation of the first.
    fn point(&self, fraction: f32) -> Pos2 {
        let h = self.half_straight;
        let r = self.radius;
        let length = self.length();
        let distance = (1.55 * h + fraction * length) % length;
        let d = distance % (length * 0.5);
        let offset = if d < 2. * h {
            vec2(d - h, r)
        } else {
            let (sin, cos) = ((d - 2. * h) / r).sin_cos();
            vec2(h + r * sin, r * cos)
        };
        let side = if distance < length * 0.5 { 1. } else { -1. };
        self.area.center() + offset * side
    }

    fn draw(&self, p: &Painter) {
        let center = self.area.center();
        let r = self.radius;
        let path = Rect::from_center_size(center, vec2(2. * (self.half_straight + r), 2. * r));
        p.rect_filled(self.area, 11., NAVY);
        for (width, color) in [
            (52., Color32::from_white_alpha(28)),
            (44., ICE),
            (40., TINT),
            (1., BORDER),
        ] {
            p.rect_stroke(
                path,
                r.round() as u8,
                Stroke::new(width, color),
                egui::StrokeKind::Middle,
            );
        }
        for sign in [-1., 1.] {
            for dx in [-5., 5.] {
                let tip = center + vec2(dx - self.half_straight * 0.45, r) * sign;
                for dy in [-6., 6.] {
                    p.line_segment([tip, tip + vec2(-6. * sign, dy)], Stroke::new(2., MUTED));
                }
            }
        }
        let finish = self.point(0.);
        for i in 0..8 {
            for j in 0..2 {
                let corner = finish + vec2((j - 1) as f32 * 5., (i - 4) as f32 * 5.);
                let color = if (i + j) % 2 == 0 { NAVY } else { WHITE };
                p.rect_filled(Rect::from_min_size(corner, vec2(5., 5.)), 0., color);
            }
        }
        p.text(
            finish + vec2(0., 35.),
            Align2::CENTER_CENTER,
            "FINISH",
            bold_font(11.),
            WHITE,
        );
    }
}

fn label(row: &StandRow, show_names: bool) -> String {
    if show_names {
        format!("{}   {}", row.bib, row.name)
    } else {
        row.bib.clone()
    }
}

fn bibs(rows: &[&StandRow], limit: usize) -> String {
    let mut text = rows
        .iter()
        .take(limit)
        .map(|r| r.bib.as_str())
        .collect::<Vec<_>>()
        .join("  ·  ");
    if rows.len() > limit {
        text += " …";
    } else if rows.is_empty() {
        text.push('—');
    }
    text
}

fn line(p: &Painter, rect: Rect, text: String, font: FontId, color: Color32, align: Align2) {
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
    job.wrap.max_rows = 1;
    job.wrap.max_width = rect.width();
    job.wrap.break_anywhere = true;
    let galley = p.layout_job(job);
    p.galley(
        align.align_size_within_rect(galley.size(), rect).min,
        galley,
        color,
    );
}

fn details(hit: egui::Response, rows: &[&StandRow], show_names: bool) {
    hit.on_hover_ui(|ui| {
        ui.spacing_mut().item_spacing.y = 3.;
        for row in rows.iter().take(6) {
            ui.label(bold(label(row, show_names), 14.));
            let progress = format!("{}  ·  ronde {}", row.group, row.laps);
            ui.label(hint(if row.last_lap.is_empty() || row.time.is_empty() {
                progress
            } else {
                format!(
                    "{progress}  ·  laatste {}  ·  tijd +{}",
                    row.last_lap, row.time
                )
            }));
        }
        if rows.len() > 6 {
            let rest = &rows[6..];
            ui.label(hint(format!("Overig ({}): {}", rest.len(), bibs(rest, 40))));
        }
    });
}

fn marker(p: &Painter, center: Pos2, rows: &[&StandRow], leader: bool) -> Rect {
    let first = rows[0];
    let color = LEGEND[group(first)].1;
    let bib_width = if first.bib.chars().count() <= 2 {
        28.
    } else {
        36.
    };
    let extra = if rows.len() > 1 { 32. } else { 0. };
    let badge = Rect::from_center_size(center, vec2(bib_width + extra, 26.));
    p.rect_filled(badge.expand(2.), 15., if leader { NAVY } else { WHITE });
    p.rect_filled(badge, 13., color);
    let bib = Rect::from_min_size(badge.min, vec2(bib_width, 26.));
    line(
        p,
        bib.shrink(2.),
        first.bib.clone(),
        bold_font(13.),
        WHITE,
        Align2::CENTER_CENTER,
    );
    if rows.len() > 1 {
        let count = Rect::from_min_max(bib.right_top(), badge.max).shrink(2.);
        p.rect_filled(count, 11., WHITE);
        line(
            p,
            count,
            format!("+{}", rows.len() - 1),
            bold_font(11.),
            color,
            Align2::CENTER_CENTER,
        );
    }
    badge.expand(3.)
}

fn legend(ui: &Ui, area: Rect, groups: &[Vec<&StandRow>; LEGEND.len()], show_names: bool) {
    let p = ui.painter();
    let h = area.height() / LEGEND.len() as f32;
    for (i, ((title, color), rows)) in LEGEND.into_iter().zip(groups).enumerate() {
        let rect = Rect::from_min_size(area.min + vec2(0., i as f32 * h), vec2(area.width(), h));
        if i > 0 {
            p.hline(rect.x_range(), rect.top(), Stroke::new(1., LINE));
        }
        let hit = ui.interact(rect, ui.scope_id().with(("baan-groep", i)), Sense::hover());
        if !rows.is_empty() {
            if hit.hovered() {
                p.rect_filled(rect.shrink(1.), 7., BG);
            }
            details(hit, rows, show_names);
        } else if i == 0 {
            hit.on_hover_text("Geen geschatte posities vóór de pelotonronde. De leider kan zelf in het peloton rijden.");
        }
        let dot = rect.left_center() + vec2(10., -10.);
        if i < NO_TIME {
            p.circle_filled(dot, 5., color);
        } else {
            p.circle_stroke(dot, 4., Stroke::new(2., color));
        }
        p.text(
            dot + vec2(13., 0.),
            Align2::LEFT_CENTER,
            title,
            bold_font(13.),
            INK,
        );
        p.text(
            rect.right_center() - vec2(5., 10.),
            Align2::RIGHT_CENTER,
            rows.len().to_string(),
            bold_font(14.),
            color,
        );
        let preview = Rect::from_min_size(dot + vec2(13., 10.), vec2(rect.width() - 28., 20.));
        line(
            p,
            preview,
            bibs(rows, 6),
            FontId::proportional(13.),
            MUTED,
            Align2::LEFT_CENTER,
        );
    }
}

pub(super) fn show(ui: &mut Ui, view: &DeskView, show_names: bool, height: f32) {
    let Some(race) = &view.race else {
        empty(
            ui,
            icon::PATH,
            "Geen wedstrijd geladen",
            "Kies eerst een wedstrijd.",
        );
        return;
    };
    let field = snapshot(view, race, Utc::now());
    let size = vec2(ui.available_width(), height.clamp(260., 400.));
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter().with_clip_rect(rect);
    let active = field.groups.iter().any(|rows| !rows.is_empty());
    let side = if active {
        (rect.width() * 0.25).clamp(202., 270.) + 16.
    } else {
        0.
    };
    let oval = Oval::new(Rect::from_min_max(rect.min, rect.max - vec2(side, 0.)));
    oval.draw(&p);

    if active {
        let mut bins = vec![Pack::default(); (oval.length() / BADGE_SPACING).max(1.) as usize];
        for &(fraction, row) in &field.markers {
            place(&mut bins, fraction, row);
        }
        for (i, pack) in bins
            .iter()
            .enumerate()
            .filter(|(_, pack)| !pack.rows.is_empty())
        {
            let first = field.leader.is_some_and(|r| r.nr == pack.rows[0].nr);
            let badge = marker(&p, oval.point(pack.fraction), &pack.rows, first);
            details(
                ui.interact(badge, response.id.with(i), Sense::hover()),
                &pack.rows,
                show_names,
            );
        }
        legend(
            ui,
            Rect::from_min_max(oval.area.right_top() + vec2(16., 0.), rect.max),
            &field.groups,
            show_names,
        );
    }

    infield(&p, &oval, view, race, &field, show_names);
}

fn infield(
    p: &Painter,
    oval: &Oval,
    view: &DeskView,
    race: &RaceRecord,
    field: &Field<'_>,
    show_names: bool,
) {
    let paused = view.phase == "paused";
    let (tag, headline, note) = if view.phase == "finished" {
        (
            "FINISH",
            "Wedstrijd gefinisht".into(),
            "Bekijk de eindstand bij Uitslag.",
        )
    } else if field.eligible == 0 {
        (
            "BAANBEELD",
            "Geen rijders in koers".into(),
            "Controleer de startlijst bij Deelnemers.",
        )
    } else if !matches!(view.phase.as_str(), "started" | "paused") {
        (
            "VOOR DE START",
            format!("Startlijst  ·  {}", field.eligible),
            "Posities verschijnen na de eerste getelde ronde.",
        )
    } else {
        let tag = if paused {
            "STILGELEGD  ·  GESCHATTE POSITIES"
        } else {
            "GESCHATTE POSITIES"
        };
        let headline = field
            .leader
            .map(|r| format!("Leider  ·  {}", label(r, show_names)))
            .unwrap_or_else(|| "Wachten op een rondetijd".into());
        let note = if field.markers.is_empty() {
            "Geen actuele posities  ·  wacht op een getelde doorkomst"
        } else if field.groups[EXPIRED].is_empty() {
            "Eén finishlus  ·  schatting voor één rondetijd"
        } else {
            "Na één rondetijd zonder doorkomst vervalt de schatting."
        };
        (tag, headline, note)
    };
    let stats = format!(
        "Ronde {} van {}   ·   {} te gaan   ·   {} m",
        view.leader_lap(),
        race.planned_laps,
        view.remaining_laps(),
        race.lap_length_m
    );
    let gap = (oval.radius * 0.3).clamp(25., 35.);
    let center = oval.area.center();
    for (offset, text, font, color) in [
        (
            -1.5,
            tag.to_owned(),
            bold_font(12.),
            if paused { AMBER } else { ICE },
        ),
        (-0.5, headline, bold_font(gap * 0.8), WHITE),
        (0.5, stats, bold_font(14.), WHITE),
        (1.5, note.to_owned(), FontId::proportional(12.5), NAV_TEXT),
    ] {
        let area = Rect::from_center_size(
            center + vec2(0., offset * gap),
            vec2(oval.area.width() - 180., gap),
        );
        line(p, area, text, font, color, Align2::CENTER_CENTER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::{RaceEngine, RiderStatus},
        models::RiderRecord,
    };

    fn at(seconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(seconds, 0).unwrap()
    }

    fn replay() -> DeskView {
        let mut race = RaceRecord {
            id: Uuid::nil(),
            event_id: Uuid::nil(),
            name: "Test".into(),
            planned_laps: 40,
            lap_length_m: 400,
            start_at_finish: true,
            auto_finish: false,
            auto_finish_laps_behind: 1,
            auto_finish_max_interval_secs: 10,
            duplicate_window_ms: 2000,
            phase: "idle".into(),
            started_at: None,
            finished_at: None,
            pause_times: vec![],
            next_finish_rank: 1,
        };
        let rider = RiderRecord {
            id: Uuid::nil(),
            event_id: race.event_id,
            bib: "07".into(),
            name: "Testnaam".into(),
            relnr: "intern".into(),
            club: String::new(),
            category: String::new(),
            transponder: None,
            signed_on: true,
            competition: true,
        };
        let mut engine = RaceEngine::from_records(&race, &[rider], &[]);
        engine.begin(at(0)).unwrap();
        engine.start(at(0)).unwrap();
        engine.missed(Uuid::nil(), at(30)).unwrap();
        race.started_at = engine.started_at;
        race.phase = engine.phase.as_str().into();
        DeskView {
            phase: race.phase.clone(),
            race: Some(race),
            stand: engine.stand(),
            race_riders: engine.riders,
            ..Default::default()
        }
    }

    fn field(view: &DeskView, seconds: i64) -> Field<'_> {
        snapshot(view, view.race.as_ref().unwrap(), at(seconds))
    }

    #[test]
    fn replay_pause_resume_and_expiry_use_active_time_only() {
        let mut view = replay();
        assert_eq!(field(&view, 5).markers[0].0, 0.);
        view.phase = "paused".into();
        view.race.as_mut().unwrap().pause_times.push(at(45));
        assert_eq!(field(&view, 999).markers[0].0, 0.5);
        view.phase = "started".into();
        view.race.as_mut().unwrap().pause_times.push(at(145));
        assert_eq!(field(&view, 148).markers[0].0, 0.6);
        let expired = field(&view, 160);
        assert!(expired.markers.is_empty());
        assert_eq!(expired.groups[EXPIRED][0].laps, 1);
    }

    #[test]
    fn a_baseline_or_missing_lap_time_never_places_a_rider() {
        let mut view = replay();
        view.race_riders[0].last_passing_at = Some(at(40));
        assert_eq!(field(&view, 45).markers[0].0, 0.5);
        for invalid in [None, Some(0), Some(-1)] {
            view.race_riders[0].last_lap_ms = invalid;
            assert_eq!(field(&view, 35).groups[NO_TIME].len(), 1);
        }
        let rider = &mut view.race_riders[0];
        rider.last_lap_ms = Some(30_000);
        rider.lap_reached_at = None;
        rider.laps = 0;
        assert!(rider.last_passing_at.is_some());
        assert!(field(&view, 35).markers.is_empty());
    }

    #[test]
    fn only_active_competitors_appear_and_names_are_optional() {
        let mut view = replay();
        let row = field(&view, 35).leader.unwrap();
        assert_eq!(label(row, false), "07");
        assert_eq!(label(row, true), "07   Testnaam");
        view.race_riders[0].signed_on = false;
        assert_eq!(field(&view, 35).eligible, 0);
        view.race_riders[0].signed_on = true;
        view.race_riders[0].competition = false;
        assert_eq!(field(&view, 35).eligible, 0);
        view.race_riders[0].competition = true;
        view.race_riders[0].status = RiderStatus::Finish;
        assert!(field(&view, 35).markers.is_empty());
        view.race_riders[0].status = RiderStatus::Onderweg;
        view.phase = "finished".into();
        assert!(field(&view, 35).markers.is_empty());
    }

    #[test]
    fn packs_merge_across_the_stripe_without_snapping_or_overlapping() {
        let view = replay();
        let row = &view.stand[0];
        for size in [vec2(572., 260.), vec2(924., 400.)] {
            let oval = Oval::new(Rect::from_min_size(Pos2::ZERO, size));
            assert!(oval.point(0.).distance(oval.point(1.)) < 0.001);
            assert!(oval.point(0.01).x > oval.point(0.).x);
            let mut bins = vec![Pack::default(); (oval.length() / BADGE_SPACING) as usize];
            place(&mut bins, 0.99, row);
            place(&mut bins, 0.01, row);
            assert_eq!(bins.last().unwrap().fraction, 0.99);
            assert_eq!(bins.last().unwrap().rows.len(), 2);
            for i in 0..500 {
                place(&mut bins, i as f32 / 500., row);
            }
            assert_eq!(bins.iter().map(|b| b.rows.len()).sum::<usize>(), 502);
            let points: Vec<_> = bins
                .iter()
                .filter(|b| !b.rows.is_empty())
                .map(|b| oval.point(b.fraction))
                .collect();
            for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
                assert!(a.distance(*b) > 78.);
            }
        }
    }
}
