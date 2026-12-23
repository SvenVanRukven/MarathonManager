use std::net::SocketAddr;
use std::sync::Arc;

use marathon_manager::api::{app, AppState};
use marathon_manager::db::Store;
use tokio::sync::Mutex;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("marathon_manager=info".parse()?))
        .init();

    let local_url = std::env::var("LOCAL_DATABASE_URL").unwrap_or_else(|_| {
        "postgres://marathon:marathon@127.0.0.1:5432/marathon_local".to_string()
    });
    let central_url = std::env::var("CENTRAL_DATABASE_URL").unwrap_or_else(|_| {
        "postgres://marathon:marathon@127.0.0.1:5432/marathon_central".to_string()
    });
    let bind = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".to_string());

    let store = Store::connect(&local_url, &central_url).await?;
    store.migrate().await?;

    let state = AppState {
        store,
        desk: Arc::new(Mutex::new(None)),
    };

    let addr: SocketAddr = bind.parse()?;
    tracing::info!("MarathonManager race desk on http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app(state)).await?;
    Ok(())
}
