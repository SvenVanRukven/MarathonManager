//! cargo run --example decoder_sim -- [port] [speed]

use anyhow::{ensure, Context, Result};
use marathon_manager::simulator::{DecoderConfig, Scenario, SimDecoder};
use std::{env, io};

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let port = args
        .next()
        .map(|s| s.parse())
        .transpose()
        .context("expected a port number")?
        .unwrap_or(DecoderConfig::default().port);
    let speed = args
        .next()
        .map(|s| s.parse())
        .transpose()
        .context("expected a playback speed")?
        .unwrap_or(0.0);
    ensure!(args.next().is_none(), "usage: decoder_sim [port] [speed]");

    let sim = SimDecoder {
        port,
        speed,
        scenario: Some(Scenario::demo()),
        ..Default::default()
    }
    .start()
    .await?;
    println!("Simulator listening on {}", sim.addr);
    if speed == 0.0 {
        println!(
            "{} passings preloaded; request GETALL to replay.",
            sim.history().len()
        );
    } else {
        println!("Streaming the demo at {speed}× speed.");
    }
    println!("Press Enter or Ctrl+C to stop.");
    if tokio::task::spawn_blocking(|| io::stdin().read_line(&mut String::new())).await?? == 0 {
        // A launcher may have no stdin. Keep serving until terminated.
        std::future::pending::<()>().await;
    }
    sim.shutdown();
    Ok(())
}
