use super::protocol::{parse_line, ParseError, MAX_LINE};
use super::*;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::Receiver;
use tokio::time::{sleep, timeout};

const WAIT: Duration = Duration::from_secs(3);

fn cfg(port: u16) -> DecoderConfig {
    DecoderConfig {
        host: "127.0.0.1".into(),
        port,
        ping_interval: Duration::from_millis(20),
        idle_timeout: Duration::from_secs(2),
        backoff_min: Duration::from_millis(50),
        ..Default::default()
    }
}

async fn next(rx: &mut Receiver<DecoderEvent>) -> DecoderEvent {
    timeout(WAIT, rx.recv())
        .await
        .expect("event timeout")
        .expect("client stopped")
}

async fn connected(rx: &mut Receiver<DecoderEvent>) {
    assert_eq!(next(rx).await, DecoderEvent::Connecting);
    assert_eq!(
        next(rx).await,
        DecoderEvent::Connected {
            decoder_id: "SIM1".into()
        }
    );
}

async fn line(socket: &mut BufReader<TcpStream>) -> String {
    let mut line = String::new();
    timeout(WAIT, socket.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    line
}

#[test]
fn protocol_round_trip_and_validation() {
    assert_eq!(DecoderConfig::default().port, 5601);
    let text = "PASSING;7;T001;30000;25;120;SIM1";
    let p = Passing::parse(text).unwrap();
    assert_eq!((p.id, p.time_ms), (7, 30_000));
    assert_eq!(p.to_line(), text);
    assert_eq!(parse_line(&format!("{text}\r\n")), Ok(Message::Passing(p)));
    assert_eq!(parse_line(""), Err(ParseError::Empty));
    assert!(matches!(parse_line("FOO"), Err(ParseError::Unknown(_))));
    for bad in [
        "HELLO;",
        "HELLO;A;B",
        "PONG;extra",
        "END;extra",
        "PASSING;x",
        "PASSING;1;;10;2;3;D",
        "PASSING;1;T;10;2;3;",
        "PASSING;1;T;-1;2;3;D",
        "PASSING;1;T;10;2;3;D;extra",
        "PASSING;1;T;10;4294967296;3;D",
    ] {
        assert!(parse_line(bad).is_err(), "{bad}");
    }
}

#[test]
fn scenario_is_deterministic_sorted_and_uses_race_time() {
    let all = Scenario::demo().generate();
    assert_eq!(all, Scenario::demo().generate());
    assert!(all
        .windows(2)
        .all(|p| p[0].time_ms <= p[1].time_ms && p[0].id + 1 == p[1].id));
    assert_eq!(all.iter().filter(|p| p.transponder == "T004").count(), 6);
    assert_eq!(all.iter().filter(|p| p.transponder == "T005").count(), 9);
    let laps = Scenario::new(42, 3)
        .rider(RiderSpec::new("T", 30_000).offset(100).miss(2))
        .generate();
    assert_eq!((laps[0].time_ms, laps[1].time_ms), (30_100, 90_100));
    let vantage = Scenario::from_chips(2, ["AB-12345", "AB-123456", "fr-46086"]).generate();
    assert_eq!(vantage.len(), 6);
    assert!(vantage.iter().any(|p| p.transponder == "AB-12345"));
    assert!(vantage.iter().any(|p| p.transponder == "AB-123456"));
    assert!(vantage.iter().any(|p| p.transponder == "fr-46086"));
    assert!(Passing::parse("PASSING;1;AB-123456;30000;20;90;SIM1").is_some());
}

#[tokio::test]
async fn raw_replay_live_stream_and_drop_close_active_clients() {
    let sim = SimDecoder {
        decoder_id: "LOCAL".into(),
        scenario: Some(Scenario::demo()),
        ..Default::default()
    }
    .start()
    .await
    .unwrap();
    assert!(sim.addr.ip().is_loopback());
    let mut a = BufReader::new(TcpStream::connect(sim.addr).await.unwrap());
    let mut b = BufReader::new(TcpStream::connect(sim.addr).await.unwrap());
    assert_eq!(line(&mut a).await, "HELLO;LOCAL\n");
    assert_eq!(line(&mut b).await, "HELLO;LOCAL\n");
    a.get_mut().write_all(b"PING\nGETALL\n").await.unwrap();
    assert_eq!(line(&mut a).await, "PONG\n");
    for p in sim.history() {
        assert_eq!(p.decoder, "LOCAL");
        assert_eq!(Passing::parse(&line(&mut a).await), Some(p));
    }
    assert_eq!(line(&mut a).await, "END\n");
    let live = sim.inject("T042", 12_345);
    for socket in [&mut a, &mut b] {
        assert_eq!(line(socket).await, live.to_line() + "\n");
    }
    drop(sim);
    assert_eq!(line(&mut a).await, "");
    assert_eq!(line(&mut b).await, "");
}

#[tokio::test]
async fn fetch_all_counts_only_new_passings_and_dedupes_live_data() {
    let sim = SimDecoder {
        scenario: Some(Scenario::demo()),
        ..Default::default()
    }
    .start()
    .await
    .unwrap();
    let (h, mut rx) = DecoderClient::spawn(cfg(sim.addr.port()));
    connected(&mut rx).await;
    h.fetch_all();
    for p in sim.history() {
        assert_eq!(next(&mut rx).await, DecoderEvent::Passing(p));
    }
    assert_eq!(
        next(&mut rx).await,
        DecoderEvent::ReplayComplete { count: 45 }
    );
    let live = sim.inject("T042", 1_000);
    assert_eq!(next(&mut rx).await, DecoderEvent::Passing(live));
    h.fetch_all();
    assert_eq!(
        next(&mut rx).await,
        DecoderEvent::ReplayComplete { count: 0 }
    );
    h.shutdown().await;
    assert!(rx.recv().await.is_none());
}

#[tokio::test]
async fn replays_after_reconnect_without_repeating_the_first_lap() {
    let server = |port, laps| SimDecoder {
        port,
        scenario: Some(Scenario::new(1, laps).rider(RiderSpec::new("T", 1000))),
        ..Default::default()
    };
    let sim = server(0, 1).start().await.unwrap();
    let port = sim.addr.port();
    let (h, mut rx) = DecoderClient::spawn(DecoderConfig {
        fetch_all_on_connect: true,
        ..cfg(port)
    });
    connected(&mut rx).await;
    assert!(matches!(next(&mut rx).await, DecoderEvent::Passing(p) if p.id == 1));
    assert_eq!(
        next(&mut rx).await,
        DecoderEvent::ReplayComplete { count: 1 }
    );
    sim.shutdown();
    assert!(matches!(
        next(&mut rx).await,
        DecoderEvent::Disconnected { .. }
    ));
    let _second = server(port, 2).start().await.unwrap();
    connected(&mut rx).await;
    assert!(matches!(next(&mut rx).await, DecoderEvent::Passing(p) if p.id == 2));
    assert_eq!(
        next(&mut rx).await,
        DecoderEvent::ReplayComplete { count: 1 }
    );
    h.shutdown().await;
}

#[tokio::test]
async fn waits_for_hello_preserves_partial_lines_and_stops_during_backoff() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (h, mut rx) = DecoderClient::spawn(DecoderConfig {
        backoff_min: Duration::from_secs(60),
        ..cfg(listener.local_addr().unwrap().port())
    });
    h.fetch_all();
    let (socket, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
    let mut socket = BufReader::new(socket);
    assert!(timeout(Duration::from_millis(80), socket.read_u8())
        .await
        .is_err());
    socket
        .get_mut()
        .write_all(b"HELLO;SIM1\nPASSING;1;T")
        .await
        .unwrap();
    connected(&mut rx).await;
    assert_eq!(line(&mut socket).await, "GETALL\n");
    assert_eq!(line(&mut socket).await, "PING\n");
    socket
        .get_mut()
        .write_all(b"001;99;3;4;SIM1\nEND\nBAD\n")
        .await
        .unwrap();
    assert!(matches!(next(&mut rx).await, DecoderEvent::Passing(p) if p.transponder == "T001"));
    assert_eq!(
        next(&mut rx).await,
        DecoderEvent::ReplayComplete { count: 1 }
    );
    assert_eq!(next(&mut rx).await, DecoderEvent::BadLine("BAD".into()));
    socket.get_mut().write_all(&[b'X'; MAX_LINE]).await.unwrap();
    assert!(matches!(
        next(&mut rx).await,
        DecoderEvent::Disconnected { .. }
    ));
    drop(h);
    assert!(timeout(WAIT, rx.recv()).await.unwrap().is_none());
}

#[tokio::test]
async fn timed_and_manual_passings_share_ids_without_scaling_race_time() {
    let sim = SimDecoder {
        speed: 1000.0,
        scenario: Some(Scenario::new(1, 1).rider(RiderSpec::new("T", 30_000))),
        ..Default::default()
    }
    .start()
    .await
    .unwrap();
    assert_eq!(sim.inject("M", 123).id, 1);
    let (h, mut rx) = DecoderClient::spawn(DecoderConfig {
        fetch_all_on_connect: true,
        ..cfg(sim.addr.port())
    });
    connected(&mut rx).await;
    let mut got = Vec::new();
    while got.len() < 2 {
        match next(&mut rx).await {
            DecoderEvent::Passing(p) => got.push((p.id, p.time_ms)),
            DecoderEvent::ReplayComplete { .. } => {}
            other => panic!("unexpected event: {other:?}"),
        }
    }
    got.sort_unstable();
    assert_eq!(got, [(1, 123), (2, 30_000)]);
    h.shutdown().await;
}

#[tokio::test]
async fn shutdown_interrupts_backpressure() {
    let sim = SimDecoder {
        scenario: Some(Scenario::new(1, 600).rider(RiderSpec::new("T", 1))),
        ..Default::default()
    }
    .start()
    .await
    .unwrap();
    let (h, rx) = DecoderClient::spawn(DecoderConfig {
        fetch_all_on_connect: true,
        ..cfg(sim.addr.port())
    });
    timeout(WAIT, async {
        while rx.capacity() > 0 {
            sleep(Duration::from_millis(1)).await;
        }
        h.shutdown().await;
    })
    .await
    .expect("blocked sender did not stop");
    assert!(rx.is_closed());
}

#[tokio::test]
async fn speed_change_keeps_race_time_and_reschedules_later_passings() {
    let sim = SimDecoder {
        speed: 10.0,
        scenario: Some(Scenario::new(1, 3).rider(RiderSpec::new("T", 2_000))),
        ..Default::default()
    }
    .start()
    .await
    .unwrap();
    assert_eq!(sim.speed(), Some(10.0));
    timeout(WAIT, async {
        while sim.history().is_empty() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("first passing");
    let before = sim.playback_ms().unwrap();
    sim.set_speed(1.0).unwrap();
    assert_eq!(sim.speed(), Some(1.0));
    let switched = sim.playback_ms().unwrap();
    assert!(switched >= before);
    assert!(switched - before < 80);
    sleep(Duration::from_millis(250)).await;
    let slowed = sim.playback_ms().unwrap();
    let advanced = slowed - switched;
    assert!(advanced > 80, "1× playback advanced {advanced} ms");
    assert!(advanced < 700, "1× playback advanced {advanced} ms");
    assert_eq!(sim.history().len(), 1);
    sim.set_speed(10.0).unwrap();
    timeout(WAIT, async {
        while sim.history().len() < 2 {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("second passing after speeding up");
    let times: Vec<_> = sim.history().iter().map(|p| p.time_ms).collect();
    assert_eq!(times[0], 2_000);
    assert!(times[1] >= 4_000);
    assert!(sim.set_speed(0.0).is_err());
    assert!(SimDecoder::default()
        .start()
        .await
        .unwrap()
        .set_speed(5.0)
        .is_err());
}

#[tokio::test]
async fn rejects_bad_configuration_and_unterminated_commands() {
    for speed in [-1.0, f64::NAN, f64::INFINITY, f64::MIN_POSITIVE] {
        let sim = SimDecoder {
            speed,
            scenario: Some(Scenario::demo()),
            ..Default::default()
        };
        assert!(sim.start().await.is_err());
    }
    let sim = SimDecoder::default().start().await.unwrap();
    let mut socket = BufReader::new(TcpStream::connect(sim.addr).await.unwrap());
    assert_eq!(line(&mut socket).await, "HELLO;SIM1\n");
    socket.get_mut().write_all(&[b'X'; MAX_LINE]).await.unwrap();
    assert_eq!(line(&mut socket).await, "");
}
