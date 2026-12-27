use super::*;
use crate::{
    engine::{RaceEngine, RacePhase},
    models::{EventRecord, RaceRecord, RiderRecord, Sprint},
    timing::{IncomingPassing, PassingSourceKind},
};
use chrono::TimeDelta;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::time::timeout;

const EXAMPLE: &str = include_str!("../../bolt/sample-board.json");

fn race_view() -> (DeskView, DateTime<Utc>) {
    let doc = &serde_json::from_str::<Value>(EXAMPLE).unwrap()["snapshot"];
    let now: DateTime<Utc> = serde_json::from_value(doc["captured_at"].clone()).unwrap();
    let start = now - TimeDelta::seconds(64);
    let event = EventRecord {
        id: serde_json::from_value(doc["event_id"].clone()).unwrap(),
        name: doc["event_name"].as_str().unwrap().into(),
        event_date: Some(now.date_naive()),
        venue: "Testbaan".into(),
        created_at: start,
        synced_at: None,
    };
    let race = RaceRecord {
        id: serde_json::from_value(doc["race_id"].clone()).unwrap(),
        event_id: event.id,
        name: doc["race_name"].as_str().unwrap().into(),
        planned_laps: 40,
        lap_length_m: 400,
        start_at_finish: true,
        auto_finish: true,
        auto_finish_laps_behind: 1,
        auto_finish_max_interval_secs: 10,
        duplicate_window_ms: 2000,
        phase: RacePhase::Idle.as_str().into(),
        started_at: Some(start),
        finished_at: None,
        pause_times: vec![],
        next_finish_rank: 1,
    };
    let roster = ["17", "09", "unsigned"].map(|bib| RiderRecord {
        id: Uuid::new_v4(),
        event_id: event.id,
        relnr: format!("internal-{bib}"),
        bib: bib.into(),
        name: format!("Name {bib}"),
        club: "Private Club".into(),
        category: String::new(),
        transponder: Some(format!("chip-{bib}")),
        signed_on: bib != "unsigned",
        competition: true,
    });
    let mut engine = RaceEngine::from_records(&race, &roster, &[]);
    engine.begin(start).unwrap();
    engine.start(start).unwrap();
    let race = RaceRecord {
        phase: engine.phase.as_str().into(),
        ..race
    };
    let mut view = DeskView::default();
    for (bib, ms) in [
        ("17", 31600),
        ("09", 32000),
        ("17", 62000),
        ("09", 63000),
        ("unknown", 63500),
    ] {
        let passing = IncomingPassing {
            transponder: format!("chip-{bib}"),
            time: start + TimeDelta::milliseconds(ms),
            hits: 19,
            strength: 85,
            decoder: "device".into(),
            source: PassingSourceKind::Simulated,
        };
        let decision = engine.apply_passing(&passing);
        view.passings.push(crate::desk::PassingView {
            passed_at: passing.time,
            bib: bib.into(),
            transponder: passing.transponder,
            counted: decision.counted,
            lap: decision.lap_after,
            rider_id: decision.rider_id,
            ..Default::default()
        });
    }
    view.passings.reverse();
    view.loaded = true;
    view.race = Some(race);
    view.event = Some(event);
    view.stand = engine.stand();
    view.counters.kop = engine.counters().kop;
    view.counters.peloton = engine.counters().peloton;
    view.counters.ronden_te_gaan = engine.counters().ronden_te_gaan;
    view.race_riders = engine.riders;
    view.sprints.push(Sprint {
        round: 1,
        lap: 2,
        bibs: vec!["17".into(), "09".into()],
        at: now,
    });
    (view, now)
}

#[test]
fn desk_output_matches_bolt_and_drops_private_data() {
    let (view, now) = race_view();
    let snapshot = Snapshot::from_view(&view, false, now).unwrap();
    let expected = &serde_json::from_str::<Value>(EXAMPLE).unwrap()["snapshot"];
    assert_eq!(serde_json::to_value(snapshot).unwrap(), *expected);
    let named = serde_json::to_string(&Snapshot::from_view(&view, true, now)).unwrap();
    assert!(named.contains("Name 17"));
    for s in [
        "internal-",
        "chip-",
        "device",
        "unsigned",
        "Private Club",
        "unknown",
    ] {
        assert!(!named.contains(s));
    }
}

#[tokio::test]
async fn rejects_non_supabase_urls_and_privileged_keys_before_connecting() {
    for (url, key) in [
        ("http://example.supabase.co", "sb_publishable_test"),
        (
            "https://example.supabase.co.bad.invalid",
            "sb_publishable_test",
        ),
        ("https://example.supabase.co/path", "sb_publishable_test"),
        ("https://example.supabase.co", "sb_secret_test"),
    ] {
        assert!(matches!(
            Board::connect(url, key).await,
            Err(Error::Stop(_))
        ));
    }
}

// A loopback HTTP peer for the PostgREST client, not an external project.
async fn request(
    listener: &TcpListener,
    path: &str,
    status: &str,
    reply: Value,
) -> (String, Value) {
    let (stream, _) = listener.accept().await.unwrap();
    let mut stream = BufReader::new(stream);
    let mut lines = String::new();
    while !lines.ends_with("\r\n\r\n") {
        assert_ne!(stream.read_line(&mut lines).await.unwrap(), 0);
    }
    assert!(lines.starts_with(path), "expected {path}");
    assert!(lines.contains("apikey: sb_publishable_test"));
    assert!(!lines.to_ascii_lowercase().contains("authorization:"));
    let length = lines
        .lines()
        .find_map(|l| l.strip_prefix("content-length: "))
        .map(|n| n.parse::<usize>().unwrap())
        .unwrap_or_default();
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.unwrap();
    let data = if length == 0 {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    let text = reply.to_string();
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{text}",
        text.len()
    );
    stream
        .get_mut()
        .write_all(response.as_bytes())
        .await
        .unwrap();
    (lines, data)
}

#[test]
fn event_venue_selects_the_registered_baan() {
    let venues = vec![
        Venue {
            slug: "hoorn".into(),
            name: "Hoorn".into(),
            allow_names: true,
            revision: 1,
        },
        Venue {
            slug: "testbaan".into(),
            name: "Testbaan".into(),
            allow_names: true,
            revision: 1,
        },
    ];
    assert_eq!(venue_index(&venues, " Hoorn ").unwrap(), 0);
    assert_eq!(venue_index(&venues, "testbaan").unwrap(), 1);
    assert!(venue_index(&venues, "Alkmaar")
        .unwrap_err()
        .contains("Alkmaar"));
    assert!(venue_index(&venues, "  ").is_err());
}

#[tokio::test]
async fn venue_lookup_uses_only_the_publishable_key() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let peer = tokio::spawn(async move {
        for (status, body) in [
            (
                "404 Not Found",
                json!({"code":"PGRST205", "message":"private server text"}),
            ),
            ("403 Forbidden", json!({"code":"42501"})),
            ("400 Bad Request", json!({"code":"42703"})),
            ("200 OK", json!([])),
            (
                "200 OK",
                json!([{"slug":"test","name":"Test","allow_names":false,"revision":0}]),
            ),
        ] {
            request(&listener, "GET /rest/v1/live_publish_venues?", status, body).await;
        }
    });
    timeout(Duration::from_secs(5), async {
        for expected in [
            "HTTP 404",
            "HTTP 403",
            "HTTP 400",
            "Geen baan geregistreerd",
        ] {
            let error = Board::connect(&url, "sb_publishable_test")
                .await
                .err()
                .unwrap()
                .to_string();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains("private server text"));
        }
        let board = Board::connect(&url, "sb_publishable_test").await.unwrap();
        assert_eq!(board.venues[0].slug, "test");
        peer.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn publish_retry_coalescing_and_confirmed_hide_need_no_login() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let peer = tokio::spawn(async move {
        request(
            &listener,
            "GET /rest/v1/live_publish_venues?",
            "200 OK",
            json!([{"slug":"testbaan","name":"Testbaan","allow_names":false,"revision":6}]),
        )
        .await;
        let rpc = "POST /rest/v1/rpc/publish_live_timing";
        let (_, body) = request(&listener, rpc, "503 Unavailable", json!({})).await;
        assert_eq!(body["p_expected"], 6);
        assert_eq!(body["p_venue"], "testbaan");
        assert!(body["p_snapshot"]["standings"][0]["name"].is_null());
        assert_eq!(request(&listener, rpc, "200 OK", json!(7)).await.1, body);
        let (_, next) = request(&listener, rpc, "200 OK", json!(8)).await;
        assert_eq!(next["p_expected"], 7);
        assert_eq!(next["p_snapshot"]["race_name"], "Latest");
        let (_, hidden) = request(&listener, rpc, "200 OK", json!(9)).await;
        assert_eq!(hidden["p_expected"], 8);
        assert!(hidden["p_snapshot"].is_null());
    });
    timeout(Duration::from_secs(7), async {
        let (mut view, _) = race_view();
        let board = Board::connect(&url, "sb_publishable_test").await.unwrap();
        let mut feed = Publisher::start(&Handle::current(), board, 0, true, &view).unwrap();
        feed.state
            .wait_for(|s| matches!(s, Status::Reconnecting { .. }))
            .await
            .unwrap();
        for name in ["Intermediate", "Latest"] {
            view.race.as_mut().unwrap().name = name.into();
            feed.update(&view);
        }
        view.race.as_mut().unwrap().id = Uuid::new_v4();
        view.race.as_mut().unwrap().name = "Different race".into();
        feed.update(&view);
        feed.state
            .wait_for(|s| matches!(s, Status::Confirmed { revision: 8, .. }))
            .await
            .unwrap();
        feed.hide();
        feed.state
            .wait_for(|s| matches!(s, Status::Hidden))
            .await
            .unwrap();
        peer.await.unwrap();
    })
    .await
    .unwrap();
}

#[test]
fn built_in_live_settings_unscramble_to_a_publishable_project() {
    let url = crate::live::project_url();
    let key = crate::live::publishable_key();
    assert!(url.starts_with("https://") && url.ends_with(".supabase.co"));
    assert!(key.starts_with("sb_publishable_"));
    assert!(!include_str!("mod.rs").contains(url));
    assert!(!include_str!("mod.rs").contains(key));
}
