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
            .with_inner_size([1680.0, 960.0])
            .with_min_inner_size([1280.0, 760.0])
            .with_title("MarathonManager"),
        ..Default::default()
    };

    eframe::run_native(
        "MarathonManager",
        options,
        Box::new(move |cc| {
            marathon_manager::ui::apply_theme(&cc.egui_ctx);
            Ok(Box::new(DeskApp::new(runtime, Desk::new(store))))
        }),
    )
    .map_err(|err| anyhow::anyhow!("{err}"))?;
    Ok(())
}
