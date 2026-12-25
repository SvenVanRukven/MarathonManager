#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use marathon_manager::db::Store;
use marathon_manager::desk::Desk;
use marathon_manager::ui::DeskApp;

fn main() -> anyhow::Result<()> {
    if let Err(error) = run() {
        // A desktop launch may have no visible terminal. Do not include
        // connection strings, passwords or malformed .env lines in the UI.
        rfd::MessageDialog::new()
            .set_title("MarathonManager")
            .set_level(rfd::MessageLevel::Error)
            .set_description(if error.is::<marathon_manager::db::StoreError>() {
                "Kan de lokale database niet openen. Controleer of PostgreSQL actief is, LOCAL_DATABASE_URL klopt en het account de tabellen mag aanmaken."
            } else {
                "MarathonManager kan niet starten. Controleer het .env-bestand en de grafische omgeving."
            })
            .show();
        return Err(error);
    }
    Ok(())
}

fn run() -> anyhow::Result<()> {
    // Explicit environment variables take precedence over the local desk file.
    if let Err(error) = dotenvy::from_path(".env") {
        if !error.not_found() {
            anyhow::bail!("Kan .env niet lezen; controleer de syntaxis en toegangsrechten.");
        }
    }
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
            .with_inner_size([1480.0, 920.0])
            .with_min_inner_size([1120.0, 700.0])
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
