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

fn load_settings(path: &std::path::Path) -> anyhow::Result<()> {
    if let Err(error) = dotenvy::from_path(path) {
        if !error.not_found() {
            anyhow::bail!(
                "Kan {} niet lezen; controleer de syntaxis en toegangsrechten.",
                path.display()
            );
        }
    }
    Ok(())
}

fn run() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--apply-update") {
        let pid = args
            .next()
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| anyhow::anyhow!("missing update process"))?;
        let payload = args
            .next()
            .ok_or_else(|| anyhow::anyhow!("missing update payload"))?;
        let install = args
            .next()
            .ok_or_else(|| anyhow::anyhow!("missing install folder"))?;
        marathon_manager::update::apply_update(
            pid,
            std::path::Path::new(&payload),
            std::path::Path::new(&install),
        )
        .map_err(|error| anyhow::anyhow!("{error}"))?;
        return Ok(());
    }
    // dotenvy does not replace existing values: environment > project .env >
    // per-user Linux installer profile > defaults for existing installations.
    load_settings(std::path::Path::new(".env"))?;
    #[cfg(target_os = "linux")]
    if let Some(config) = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config"))
        })
    {
        load_settings(&config.join("marathon-manager/postgres.env"))?;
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

    // Wayland ignores the window bitmap and looks up `<app id>.desktop`.
    // A 256 px icon is also too large for one X11 request, so the title bar uses 128 px.
    marathon_manager::desktop::register_linux_desktop();
    let icon =
        eframe::icon_data::from_png_bytes(include_bytes!("../assets/marathon-manager-128.png"))
            .map_err(|error| anyhow::anyhow!("Kan het programmapictogram niet laden: {error}"))?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1480.0, 920.0])
            .with_min_inner_size([1120.0, 700.0])
            .with_title(concat!("MarathonManager ", env!("CARGO_PKG_VERSION")))
            .with_app_id(marathon_manager::desktop::APP_ID)
            .with_icon(icon),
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
