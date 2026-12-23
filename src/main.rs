use marathon_manager::db::Store;
use marathon_manager::desk::Desk;
use marathon_manager::ui::DeskApp;

fn main() -> anyhow::Result<()> {
    let local_url = std::env::var("LOCAL_DATABASE_URL").unwrap_or_else(|_| {
        "postgres://marathon:marathon@127.0.0.1:5432/marathon_local".to_string()
    });
    let central_url = std::env::var("CENTRAL_DATABASE_URL").unwrap_or_else(|_| {
        "postgres://marathon:marathon@127.0.0.1:5432/marathon_central".to_string()
    });

    let runtime = tokio::runtime::Runtime::new()?;
    let store = runtime.block_on(async {
        let store = Store::connect(&local_url, &central_url).await?;
        store.migrate().await?;
        Ok::<_, marathon_manager::db::StoreError>(store)
    })?;

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 920.0])
            .with_min_inner_size([1100.0, 720.0])
            .with_title("MarathonManager"),
        ..Default::default()
    };

    eframe::run_native(
        "MarathonManager",
        options,
        Box::new(move |cc| {
            let mut visuals = egui::Visuals::light();
            let field_stroke = egui::Stroke::new(1.0, egui::Color32::from_gray(90));
            visuals.extreme_bg_color = egui::Color32::WHITE;
            visuals.widgets.inactive.bg_fill = egui::Color32::WHITE;
            visuals.widgets.inactive.weak_bg_fill = egui::Color32::WHITE;
            visuals.widgets.inactive.bg_stroke = field_stroke;
            visuals.widgets.hovered.bg_stroke = field_stroke;
            visuals.widgets.active.bg_stroke = egui::Stroke::new(1.5, egui::Color32::from_rgb(30, 80, 140));
            cc.egui_ctx.set_visuals(visuals);
            cc.egui_ctx.all_styles_mut(|style| {
                style.text_styles.insert(
                    egui::TextStyle::Body,
                    egui::FontId::proportional(16.0),
                );
                style.text_styles.insert(
                    egui::TextStyle::Button,
                    egui::FontId::proportional(16.0),
                );
                style.text_styles.insert(
                    egui::TextStyle::Heading,
                    egui::FontId::proportional(22.0),
                );
                style.spacing.button_padding = egui::vec2(8.0, 4.0);
            });
            Ok(Box::new(DeskApp::new(runtime, Desk::new(store))))
        }),
    )
    .map_err(|err| anyhow::anyhow!("{err}"))?;
    Ok(())
}
