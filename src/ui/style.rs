use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, FontData, FontFamily, FontId, Frame, Layout, Margin,
    Rect, Response, RichText, Sense, Stroke, Ui,
};
use egui_phosphor::regular as icon;

pub const NAVY: Color32 = Color32::from_rgb(16, 29, 54);
pub const NAV_TEXT: Color32 = Color32::from_rgb(177, 194, 222);
pub const BLUE: Color32 = Color32::from_rgb(38, 85, 226);
pub const ICE: Color32 = Color32::from_rgb(106, 220, 255);
pub const TINT: Color32 = Color32::from_rgb(232, 239, 255);
pub const BG: Color32 = Color32::from_rgb(243, 246, 251);
pub const WHITE: Color32 = Color32::WHITE;
pub const LINE: Color32 = Color32::from_rgb(220, 227, 239);
pub const BORDER: Color32 = Color32::from_rgb(189, 202, 222);
pub const INK: Color32 = Color32::from_rgb(20, 36, 63);
pub const LABEL: Color32 = Color32::from_rgb(53, 72, 101);
pub const MUTED: Color32 = Color32::from_rgb(95, 113, 142);
pub const GREEN: Color32 = Color32::from_rgb(0, 118, 88);
pub const MINT: Color32 = Color32::from_rgb(226, 248, 239);
pub const RED: Color32 = Color32::from_rgb(181, 43, 61);
pub const ORANGE: Color32 = Color32::from_rgb(169, 85, 3);
pub const AMBER: Color32 = Color32::from_rgb(255, 242, 217);

pub fn apply_theme(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, weight) in [("Inter", 450), ("Inter SemiBold", 650)] {
        let face = shadcn_egui_font_inter::FONT.face(weight);
        let data = FontData::from_static(face.data).tweak(egui::FontTweak {
            coords: egui::epaint::text::VariationCoords::new([("wght", weight as f32)]),
            ..Default::default()
        });
        fonts.font_data.insert(name.to_owned(), data.into());
    }
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "Inter".into());
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    // Inter contains unrelated private-use glyphs. Choose the icon face
    // explicitly for pictograms instead of relying on fallback order.
    fonts
        .families
        .insert(FontFamily::Name("icons".into()), vec!["phosphor".into()]);
    let mut bold = fonts.families[&FontFamily::Proportional].clone();
    bold.insert(0, "Inter SemiBold".into());
    fonts.families.insert(FontFamily::Name("bold".into()), bold);
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|style| {
        let mut v = egui::Visuals::light();
        v.panel_fill = BG;
        v.window_fill = WHITE;
        v.extreme_bg_color = WHITE;
        v.faint_bg_color = BG;
        v.weak_text_color = Some(MUTED);
        v.selection.bg_fill = Color32::from_rgb(197, 217, 255);
        v.selection.stroke = Stroke::new(1.5, BLUE);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1., LINE);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1., INK);
        for (widget, fill, border) in [
            (&mut v.widgets.inactive, WHITE, BORDER),
            (&mut v.widgets.hovered, BG, BLUE),
            (&mut v.widgets.active, TINT, BLUE),
            (&mut v.widgets.open, TINT, BLUE),
        ] {
            widget.bg_stroke = Stroke::new(1., border);
            widget.fg_stroke = Stroke::new(1.5, INK);
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.expansion = 0.;
            widget.corner_radius = 7.into();
        }
        style.visuals = v;
        style.spacing.item_spacing = vec2(10., 10.);
        style.spacing.interact_size.y = 34.;
        style.spacing.button_padding = vec2(13., 8.);
        style.spacing.icon_width = 18.;
        style.spacing.icon_spacing = 7.;
        style.spacing.scroll = egui::style::ScrollStyle::solid();
        style.spacing.scroll.foreground_color = true;
        style
            .text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(14.));
        style
            .text_styles
            .insert(egui::TextStyle::Button, FontId::proportional(14.));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, bold_font(23.));
    });
}

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

pub fn symbol(glyph: &str, size: f32, color: Color32) -> RichText {
    RichText::new(glyph).font(icon_font(size)).color(color)
}

fn button_label(text: String, color: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let mut start = 0;
    for (offset, c) in text
        .char_indices()
        .filter(|(_, c)| ('\u{e000}'..='\u{f8ff}').contains(c))
    {
        job.append(
            &text[start..offset],
            0.,
            egui::TextFormat::simple(bold_font(14.), color),
        );
        start = offset + c.len_utf8();
        job.append(
            &text[offset..start],
            0.,
            egui::TextFormat::simple(icon_font(17.), color),
        );
    }
    job.append(
        &text[start..],
        0.,
        egui::TextFormat::simple(bold_font(14.), color),
    );
    job
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(bold_font(size)).color(INK)
}

pub fn hint(text: impl Into<String>) -> RichText {
    RichText::new(text).size(13.).color(MUTED)
}

pub fn eyebrow(text: impl Into<String>) -> RichText {
    bold(text, 11.5).extra_letter_spacing(1.1).color(MUTED)
}

pub fn action(label: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(button_label(label.into(), WHITE))
        .min_size(vec2(0., 38.))
        .fill(BLUE)
        .stroke(Stroke::NONE)
}

pub fn secondary(label: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(button_label(label.into(), LABEL)).min_size(vec2(0., 38.))
}

pub fn tab(ui: &mut Ui, label: impl Into<String>, selected: bool) -> bool {
    ui.add(
        egui::Button::new(bold(label, 13.).color(if selected { BLUE } else { MUTED }))
            .fill(if selected { TINT } else { WHITE })
            .stroke(Stroke::NONE),
    )
    .clicked()
}

pub fn pill(ui: &mut Ui, text: impl Into<String>, fg: Color32, bg: Color32) {
    Frame::new()
        .inner_margin(Margin::symmetric(10, 5))
        .fill(bg)
        .corner_radius(6)
        .show(ui, |ui| ui.label(bold(text, 12.).color(fg)));
}

pub fn phase(ui: &mut Ui, key: &str) {
    let (text, fg, bg) = match key {
        "begun" => ("Startklaar", BLUE, TINT),
        "started" => ("In koers", GREEN, MINT),
        "paused" => ("Stilgelegd", ORANGE, AMBER),
        "finished" => ("Gefinisht", LABEL, LINE),
        _ => ("Voorbereiding", MUTED, BG),
    };
    pill(ui, text, fg, bg);
}

pub fn field(ui: &mut Ui, label: &str, value: &mut String, placeholder: &str) -> Response {
    ui.label(bold(label, 13.).color(LABEL));
    input(ui, value, placeholder, ui.available_width())
}

pub fn input(ui: &mut Ui, value: &mut String, placeholder: &str, width: f32) -> Response {
    ui.add(
        egui::TextEdit::singleline(value)
            .margin(Margin::symmetric(10, 9))
            .desired_width(width)
            .hint_text(placeholder),
    )
}

pub fn sides(ui: &mut Ui, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    egui::containers::Sides::new()
        .shrink_left()
        .truncate()
        .show(ui, left, right);
}

pub fn heading(ui: &mut Ui, label: &str, info: &str, actions: impl FnOnce(&mut Ui)) {
    sides(
        ui,
        |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                ui.label(bold(label, 27.).extra_letter_spacing(-0.6));
                ui.label(RichText::new(info).color(MUTED));
            });
        },
        actions,
    );
    ui.add_space(5.);
}

pub fn card<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(WHITE)
        .corner_radius(13)
        .stroke(Stroke::new(1., LINE))
        .inner_margin(18)
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 10.;
                content(ui)
            })
            .inner
        })
        .inner
}

pub fn title(ui: &mut Ui, glyph: &str, label: &str) {
    ui.horizontal(|ui| {
        ui.label(symbol(glyph, 20., BLUE));
        ui.label(bold(label, 17.));
    });
}

pub fn empty(ui: &mut Ui, glyph: &str, label: &str, note: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(18.);
        ui.label(symbol(glyph, 31., MUTED));
        ui.label(bold(label, 15.));
        ui.label(hint(note));
        ui.add_space(18.);
    });
}

pub fn split(ui: &mut Ui, left_width: f32, content: impl FnOnce(&mut Ui, &mut Ui)) {
    let width = ui.available_width();
    let origin = ui.next_widget_position();
    let height = ui.available_height();
    let rect = |x, w| Rect::from_min_size(pos2(x, origin.y), vec2(w, height));
    let col = |id, rect| {
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min))
    };
    let mut left = ui.new_child(col("left", rect(origin.x, left_width)));
    let mut right = ui.new_child(col(
        "right",
        rect(origin.x + left_width + 16., width - left_width - 16.),
    ));
    content(&mut left, &mut right);
    ui.advance_cursor_after_rect(left.min_rect().union(right.min_rect()));
}

pub fn metric(ui: &mut Ui, label: &str, value: impl Into<String>, glyph: &str, color: Color32) {
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 3.;
        sides(
            ui,
            |ui| {
                ui.label(bold(label, 13.).color(MUTED));
            },
            |ui| {
                ui.label(symbol(glyph, 21., color));
            },
        );
        ui.label(bold(value, 29.).extra_letter_spacing(-0.6));
    });
}

/// A single horizontally scrolling surface keeps the heading and virtualized
/// body aligned. Allocate strings only for the rows currently on screen.
pub fn table(
    ui: &mut Ui,
    id: &str,
    headers: &[(&str, f32)],
    count: usize,
    height: f32,
    selectable: bool,
    row: impl Fn(usize) -> Vec<String>,
) -> Option<usize> {
    let mut clicked = None;
    let total: f32 = headers.iter().map(|(_, w)| w).sum();
    let row_height = 35.;
    let full_height = row_height * count as f32;
    let available = ui.available_width() - if full_height > height { 10. } else { 0. };
    let width = available.max(total);
    if total > available {
        ui.label(hint("Schuif horizontaal voor meer kolommen."));
    }
    let scale = width / total;
    let draw = |ui: &mut Ui, index: Option<usize>, labels: Vec<String>| {
        let active = selectable && index.is_some();
        let sense = if active {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(
            vec2(width, if index.is_none() { 32. } else { row_height }),
            sense,
        );
        let painter = ui.painter();
        if index.is_none() || (active && response.hovered()) {
            painter.rect_filled(rect, 5., if index.is_none() { BG } else { TINT });
        } else {
            painter.hline(rect.x_range(), rect.bottom(), Stroke::new(1., LINE));
        }
        let mut x = rect.min.x;
        let mut clipped = false;
        for ((_, w), value) in headers.iter().zip(&labels) {
            let cell = Rect::from_min_size(
                pos2(x + 9., rect.min.y),
                vec2(w * scale - 16., rect.height()),
            );
            let (font, fg) = if index.is_none() {
                (bold_font(12.), MUTED)
            } else if matches!(
                value.as_str(),
                "Kop" | "finish" | "Geteld" | "onderweg" | "ja"
            ) {
                (bold_font(13.), GREEN)
            } else if matches!(value.as_str(), "uitgevallen" | "achterstand" | "nee") {
                (bold_font(13.), ORANGE)
            } else if x == rect.min.x {
                (bold_font(13.5), BLUE)
            } else {
                (FontId::proportional(13.5), INK)
            };
            let text = painter.with_clip_rect(cell).text(
                cell.left_center(),
                Align2::LEFT_CENTER,
                value,
                font,
                fg,
            );
            clipped |= text.width() > cell.width();
            x += w * scale;
        }
        if clipped {
            response.clone().on_hover_text(labels.join("   ·   "));
        }
        if active {
            response
                .clone()
                .on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        response.clicked()
    };
    egui::ScrollArea::horizontal()
        .id_salt(id)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_width(width + if full_height > height { 10. } else { 0. });
            ui.spacing_mut().item_spacing.y = 0.;
            draw(ui, None, headers.iter().map(|h| h.0.to_string()).collect());
            egui::ScrollArea::vertical()
                .id_salt((id, "rows"))
                .min_scrolled_height(full_height.min(height))
                .max_height(height)
                .show_rows(ui, row_height, count, |ui, visible| {
                    for i in visible {
                        if draw(ui, Some(i), row(i)) {
                            clicked = Some(i);
                        }
                    }
                });
        });
    clicked
}

pub fn save_file(ui: &mut Ui, label: &str) -> bool {
    ui.add(secondary(format!("{}  {label}", icon::DOWNLOAD_SIMPLE)))
        .clicked()
}
