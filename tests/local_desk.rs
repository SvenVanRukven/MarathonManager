//! Run with `pg_virtualenv -t cargo test --test local_desk -- --ignored`.
//! Never read the application's database URLs. Each test uses fresh databases
//! in the throwaway local cluster, including for the archive.

use anyhow::{ensure, Result};
use chrono::{DateTime, Duration, TimeZone, Utc};
use marathon_manager::db::Store;
use marathon_manager::desk::Desk;
use marathon_manager::engine::RaceEngine;
use marathon_manager::models::{NewEvent, NewRider, PassingInput, RaceSettingsPatch, RiderPatch};
use serde_json::json;
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

async fn databases() -> Result<(String, String)> {
    let root = std::env::var("PG_CLUSTER_CONF_ROOT").unwrap_or_default();
    ensure!(root.contains("pg_virtualenv."), "use pg_virtualenv -t");
    let port: u16 = std::env::var("PGPORT")?.parse()?;
    let url = format!("postgres://127.0.0.1:{port}");
    let mut admin = PgConnection::connect(&format!("{url}/postgres")).await?;
    let id = Uuid::new_v4().simple();
    for prefix in ["desk", "archive"] {
        sqlx::query(&format!("CREATE DATABASE {prefix}_{id}"))
            .execute(&mut admin)
            .await?;
    }
    Ok((format!("{url}/desk_{id}"), format!("{url}/archive_{id}")))
}

fn event(laps: i32) -> NewEvent {
    NewEvent {
        name: "Test".into(),
        venue: "IJsbaan".into(),
        event_date: None,
        planned_laps: laps,
        race_name: "Serie 1".into(),
    }
}

fn rider(n: i32) -> NewRider {
    NewRider {
        relnr: format!("R{n}"),
        bib: n.to_string(),
        name: format!("Rijder {n}"),
        club: String::new(),
        category: String::new(),
        transponder: Some((1000 + n).to_string()),
        signed_on: true,
        competition: true,
    }
}

async fn desk(laps: i32, entries: i32) -> Result<Desk> {
    let (local, archive) = databases().await?;
    let store = Store::connect(&local, &archive).await?;
    store.migrate().await?;
    let mut desk = Desk::new(store);
    desk.create_event(event(laps)).await?;
    for n in 1..=entries {
        desk.add_rider(rider(n)).await?;
    }
    desk.set_active(true);
    Ok(desk)
}

fn passing(time: DateTime<Utc>) -> PassingInput {
    PassingInput {
        transponder: "1001".into(),
        time: Some(time),
        offset_ms: None,
        hits: 10,
        strength: 72,
        decoder: "bridge".into(),
    }
}

#[tokio::test]
#[ignore = "requires a disposable pg_virtualenv cluster"]
async fn spare_chips_late_passings_and_reversible_corrections_survive_reload() -> Result<()> {
    let mut desk = desk(10, 2).await?;
    let view = desk.view().await?;
    let rider = view.riders[0].id;
    let event = view.event.unwrap().id;
    let change = |s: &str| RiderPatch {
        transponder: Some(s.into()),
        ..Default::default()
    };
    desk.update_rider(rider, change("1001, spare")).await?;
    assert!(desk
        .update_rider(view.riders[1].id, change("spare"))
        .await
        .is_err());
    desk.store.migrate().await?;
    desk.load_event(event).await?;
    assert_eq!(
        desk.view().await?.riders[0].transponder.as_deref(),
        Some("1001, spare")
    );
    desk.begin().await?;
    desk.start().await?;
    let at = desk.view().await?.race.unwrap().started_at.unwrap();
    for (chip, seconds) in [("1001", 30), ("spare", 90), ("1001", 60), ("spare", 61)] {
        desk.decoder_passing(PassingInput {
            transponder: chip.into(),
            ..passing(at + Duration::seconds(seconds))
        })
        .await?;
    }
    let timed = desk.view().await?;
    let mark = timed
        .passings
        .iter()
        .find(|p| p.passed_at == at + Duration::seconds(60))
        .unwrap();
    assert_eq!(mark.lap, Some(2));
    assert_eq!(timed.passings[0].lap, Some(3));
    assert!(!timed.passings[1].counted);
    assert_eq!(timed.race_riders[0].last_lap_ms, Some(30_000));
    assert!(desk.set_excluded(rider, mark.id, true).await.is_err());
    desk.pause().await?;
    desk.set_excluded(rider, mark.id, true).await?;
    desk.load_event(event).await?;
    let excluded = desk.view().await?;
    assert_eq!(excluded.race_riders[0].laps, 2);
    assert_eq!(excluded.race_riders[0].last_lap_ms, Some(60_000));
    assert_eq!(excluded.passings[0].lap, Some(2));
    assert_eq!(excluded.passings.len(), 4);
    desk.set_excluded(rider, mark.id, false).await?;
    desk.load_event(event).await?;
    assert_eq!(desk.view().await?.race_riders[0].laps, 3);
    Ok(())
}

#[tokio::test]
#[ignore = "requires a disposable pg_virtualenv cluster"]
async fn finish_loop_resends_are_idempotent_without_losing_simultaneous_or_late_marks() -> Result<()>
{
    let mut desk = desk(10, 2).await?;
    desk.begin().await?;
    desk.start().await?;
    let race = desk.view().await?.race.unwrap();
    let start = race.started_at.unwrap();
    let mark = |chip: &str, seconds: i64| PassingInput {
        transponder: chip.into(),
        decoder: "X2:7".into(),
        ..passing(start + Duration::seconds(seconds))
    };
    for reading in [mark("1001", 60), mark("1002", 60), mark("1001", 30)] {
        desk.decoder_passing(reading).await?;
    }
    desk.load_event(race.event_id).await?;
    for reading in [mark("1001", 30), mark("1001", 60), mark("1002", 60)] {
        desk.decoder_passing(reading).await?;
    }
    let view = desk.view().await?;
    assert_eq!(view.passings.len(), 3);
    assert!(view
        .passings
        .iter()
        .all(|p| p.counted && p.source == "decoder"));
    assert_eq!(view.stand[0].laps, 2);
    assert_eq!(view.stand[1].laps, 1);
    assert_eq!(
        view.race_events
            .iter()
            .filter(|ev| ev.event_type == "Vertraagde doorkomst")
            .count(),
        1
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires a disposable pg_virtualenv cluster"]
async fn ubidium_ids_are_per_device_and_preserved_over_a_restart() -> Result<()> {
    let mut desk = desk(8, 1).await?;
    desk.begin().await?;
    desk.start().await?;
    let race = desk.view().await?.race.unwrap();
    let start = race.started_at.unwrap();
    let mark = |device: &str, seconds| PassingInput {
        decoder: device.into(),
        ..passing(start + Duration::seconds(seconds))
    };
    desk.decoder_reading(mark("U-11001", 30), Some(u64::MAX))
        .await?;
    desk.load_event(race.event_id).await?;
    desk.decoder_reading(mark("U-11001", 60), Some(u64::MAX))
        .await?;
    desk.decoder_reading(mark("U-11002", 60), Some(u64::MAX))
        .await?;
    let view = desk.view().await?;
    assert_eq!(view.passings.len(), 2);
    assert_eq!(view.stand[0].laps, 2);
    assert_eq!(view.passings[0].decoder, "U-11002");
    Ok(())
}

#[tokio::test]
#[ignore = "requires a disposable pg_virtualenv cluster"]
async fn simulator_ids_and_baseline_are_durable_even_across_new_connections() -> Result<()> {
    let mut desk = desk(10, 1).await?;
    desk.update_settings(RaceSettingsPatch {
        start_at_finish: Some(false),
        ..Default::default()
    })
    .await?;
    desk.begin().await?;
    desk.start().await?;
    let sample = |id, time_ms| marathon_manager::simulator::Passing {
        id,
        time_ms,
        transponder: "1001".into(),
        hits: 12,
        strength: 56,
        decoder: "SIM1".into(),
    };
    desk.simulator_passing(sample(1, 5_000)).await?;
    let first = desk.view().await?;
    assert_eq!(first.race_riders[0].laps, 0);
    assert_eq!(first.passings[0].reden, "startmeting");
    let event = first.event.unwrap().id;
    desk.load_event(event).await?;
    desk.simulator_passing(sample(2, 35_000)).await?;
    desk.load_event(event).await?;
    desk.simulator_passing(sample(1, 5_000)).await?;
    desk.simulator_passing(sample(2, 75_000)).await?;
    let view = desk.view().await?;
    assert_eq!(view.passings.len(), 2);
    assert_eq!(view.race_riders[0].laps, 1);
    assert_eq!(view.race_riders[0].fastest_lap_ms, Some(30_000));
    assert_eq!(
        view.race_riders[0].elapsed_ms(view.race.as_ref().unwrap()),
        Some(35_000)
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires a disposable pg_virtualenv cluster"]
async fn unavailable_or_invalid_archive_does_not_block_startup_or_timing() -> Result<()> {
    let (local, archive) = databases().await?;
    for url in [format!("{archive}_missing"), "bad URL".into()] {
        let store = Store::connect(&local, &url).await?;
        store.migrate().await?;
        let mut desk = Desk::new(store);
        assert!(!desk.tick_auto_finish().await?);
        assert!(desk.view().await?.central_riders.is_empty());
        assert!(desk.refresh_archive().await.is_err());
        desk.create_event(event(1)).await?;
        desk.add_rider(rider(1)).await?;
        desk.set_active(true);
        desk.process_race().await?;
        desk.start().await?;
        desk.simulate_passing("1001").await?;
        assert_eq!(desk.view().await?.results.len(), 1);
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires a disposable pg_virtualenv cluster"]
async fn replay_and_new_race_keep_previous_results_and_archive_is_explicit() -> Result<()> {
    let mut desk = desk(3, 3).await?;
    desk.begin().await?;
    desk.start().await?;
    desk.replay_log(serde_json::from_str(include_str!(
        "../samples/recorded-race.json"
    ))?)
    .await?;
    let first = desk.view().await?;
    let race = first.race.unwrap();
    assert_eq!(first.clock, "1:33.000");
    assert_eq!(first.results[0].time_ms, Some(93_000));
    assert_eq!(first.passings.len(), 9);
    assert_eq!(first.unknown_transponders[0].transponder, "9999");
    assert_eq!(
        first
            .race_events
            .iter()
            .filter(|e| e.event_type == "Auto finish")
            .count(),
        1
    );
    assert_eq!(desk.store.central.size(), 0);
    assert!(desk.begin().await.is_err());
    assert!(desk.store.clear_race_progress(race.id).await.is_err());
    assert_eq!(desk.sync().await?.results, 3);
    assert!(desk.view().await?.central_results.is_empty());
    desk.refresh_archive().await?;
    assert_eq!(desk.view().await?.central_results.len(), 3);

    assert!(desk.add_race(" serie 1 ".into(), 1).await.is_err());
    assert!(desk.add_race(" ".into(), 1).await.is_err());
    assert!(desk.add_race("Serie 2".into(), 0).await.is_err());
    desk.add_race(" Serie 2 ".into(), 1).await?;
    let second = desk.view().await?;
    assert_eq!(second.race.unwrap().name, "Serie 2");
    assert_eq!(second.riders.len(), 3);
    assert!(second.results.is_empty());
    assert!(second.event.unwrap().synced_at.is_none());
    let id = first.riders[0].id;
    assert!(desk.delete_rider(id).await.is_err());
    assert!(desk
        .update_rider(
            id,
            RiderPatch {
                bib: Some("8".into()),
                ..Default::default()
            }
        )
        .await
        .is_err());
    desk.add_rider(rider(4)).await?;
    desk.begin().await?;
    desk.start().await?;
    desk.finish().await?;
    assert_eq!(desk.sync().await?.results, 7);
    desk.refresh_archive().await?;
    desk.create_event(event(1)).await?;
    desk.pull_rider("R1", "11", None).await?;
    assert_eq!(desk.view().await?.riders[0].name, "Rijder 1");
    desk.store.central.close().await;
    assert!(desk.refresh_archive().await.is_err());
    desk.load_race(race.event_id, race.id).await?;
    let previous = desk.view().await?;
    assert_eq!(previous.riders.len(), 3);
    assert_eq!(previous.results[0].id, first.results[0].id);
    assert_eq!(previous.central_results.len(), 7);
    Ok(())
}

#[tokio::test]
#[ignore = "requires a disposable pg_virtualenv cluster"]
async fn finished_race_can_restart_without_erasing_the_result() -> Result<()> {
    let mut desk = desk(2, 2).await?;
    assert!(desk.restart_finished().await.is_err());
    desk.update_settings(RaceSettingsPatch {
        lap_length_m: Some(333),
        start_at_finish: Some(false),
        ..Default::default()
    })
    .await?;
    desk.begin().await?;
    desk.start().await?;
    desk.finish().await?;
    let finished = desk.view().await?;
    let finished_id = finished.race.as_ref().unwrap().id;
    let event_id = finished.event.as_ref().unwrap().id;
    assert_eq!(finished.results.len(), 2);
    assert!(desk.restart_finished().await.is_ok());
    let restarted = desk.view().await?;
    let race = restarted.race.as_ref().unwrap();
    assert_eq!(race.name, "Wedstrijd 2");
    assert_eq!(restarted.phase, "idle");
    assert_eq!(race.planned_laps, 2);
    assert_eq!(race.lap_length_m, 333);
    assert!(!race.start_at_finish);
    assert_eq!(restarted.riders.len(), 2);
    assert!(restarted.results.is_empty());
    desk.load_race(event_id, finished_id).await?;
    assert_eq!(desk.view().await?.results.len(), 2);
    Ok(())
}

#[tokio::test]
#[ignore = "requires a disposable pg_virtualenv cluster"]
async fn roster_settings_decoder_and_ordered_sprints_are_race_scoped() -> Result<()> {
    let mut desk = desk(3, 3).await?;
    let view = desk.view().await?;
    let race = view.race.unwrap();
    assert_eq!(race.lap_length_m, 400);
    let id = view.riders[0].id;
    desk.create_event(event(1)).await?;
    let other = desk.view().await?.event.unwrap();
    assert!(desk.update_rider(id, RiderPatch::default()).await.is_err());
    assert!(desk.delete_rider(id).await.is_err());
    assert!(desk.load_race(other.id, race.id).await.is_err());
    desk.load_race(race.event_id, race.id).await?;
    for invalid in [
        json!({"name":" "}),
        json!({"planned_laps":0}),
        json!({"lap_length_m":0}),
        json!({"auto_finish_laps_behind":0}),
        json!({"auto_finish_max_interval_secs":0}),
        json!({"duplicate_window_ms":-1}),
    ] {
        assert!(desk
            .update_settings(serde_json::from_value(invalid)?)
            .await
            .is_err());
    }
    desk.update_settings(RaceSettingsPatch {
        lap_length_m: Some(333),
        ..Default::default()
    })
    .await?;
    for invalid in [
        json!({"relnr":" "}),
        json!({"name":" "}),
        json!({"bib":" "}),
        json!({"transponder":"1002"}),
    ] {
        assert!(desk
            .update_rider(id, serde_json::from_value(invalid)?)
            .await
            .is_err());
    }
    desk.update_rider(
        id,
        RiderPatch {
            bib: Some(" A,1 ".into()),
            ..Default::default()
        },
    )
    .await?;
    desk.update_rider(
        view.riders[2].id,
        RiderPatch {
            signed_on: Some(false),
            ..Default::default()
        },
    )
    .await?;
    assert!(desk.record_sprint(vec!["2".into()]).await.is_err());
    desk.begin().await?;
    desk.start().await?;
    assert!(desk.delete_rider(id).await.is_err());
    let start = desk.view().await?.race.unwrap().started_at.unwrap();
    let input = passing(start + Duration::seconds(30));
    assert!(desk
        .decoder_passing(PassingInput {
            time: None,
            ..input.clone()
        })
        .await
        .is_err());
    assert!(desk
        .decoder_passing(PassingInput {
            offset_ms: Some(0),
            ..input.clone()
        })
        .await
        .is_err());
    desk.decoder_passing(input).await?;
    for invalid in [
        vec![],
        vec!["2", " 2 "],
        vec!["3"],
        vec!["99"],
        vec!["2"; 11],
    ] {
        assert!(desk
            .record_sprint(invalid.into_iter().map(str::to_owned).collect())
            .await
            .is_err());
    }
    desk.record_sprint(vec![" 2 ".into(), "A,1".into()]).await?;
    desk.finish_rider(id).await?;
    assert!(desk.record_sprint(vec!["A,1".into()]).await.is_err());
    desk.record_sprint(vec!["2".into()]).await?;
    desk.load_event(race.event_id).await?;
    let saved = desk.view().await?;
    assert_eq!(saved.race.unwrap().lap_length_m, 333);
    assert_eq!(saved.passings.len(), 1);
    assert_eq!(saved.passings[0].source, "decoder");
    assert_eq!(saved.sprints.len(), 2);
    assert_eq!(saved.sprints[0].lap, 1);
    assert_eq!(saved.sprints[0].bibs, ["2", "A,1"]);
    assert_eq!(saved.sprints[1].round, 2);
    Ok(())
}

#[tokio::test]
#[ignore = "requires a disposable pg_virtualenv cluster"]
async fn paused_reload_and_failed_finish_leave_both_clock_and_engine_intact() -> Result<()> {
    let mut desk = desk(2, 1).await?;
    let view = desk.view().await?;
    let race = view.race.unwrap();
    let mut engine = RaceEngine::from_records(&race, &view.riders, &[]);
    let t0 = Utc.with_ymd_and_hms(2020, 1, 1, 0, 0, 0).unwrap();
    engine.begin(t0)?;
    engine.start(t0)?;
    engine.pause_at(t0 + Duration::seconds(10))?;
    desk.store.save_engine(&engine).await?;
    desk.store.migrate().await?;
    desk.load_event(race.event_id).await?;
    assert_eq!(desk.view().await?.clock, "10.000");
    desk.start().await?;
    let resume = desk.view().await?.race.unwrap().pause_times[1];
    let lap = resume + Duration::seconds(20);
    desk.decoder_passing(passing(lap)).await?;
    desk.pause().await?;
    desk.load_event(race.event_id).await?;
    assert_eq!(desk.view().await?.clock, "30.000");
    desk.start().await?;
    assert_eq!(desk.view().await?.clock, "30.000");

    // Fail the last step of a counted passing. Retrying it must count exactly
    // once, including the finish, without needing to reload first.
    sqlx::query("ALTER TABLE results ADD CONSTRAINT reject_finish CHECK (false)")
        .execute(&desk.store.local)
        .await?;
    let finish = passing(lap + Duration::seconds(25));
    assert!(desk.decoder_passing(finish.clone()).await.is_err());
    let failed = desk.view().await?;
    assert_eq!(failed.phase, "started");
    assert_eq!(failed.race_riders[0].laps, 1);
    assert_eq!(failed.passings.len(), 1);
    assert!(failed.results.is_empty());
    sqlx::query("ALTER TABLE results DROP CONSTRAINT reject_finish")
        .execute(&desk.store.local)
        .await?;
    desk.decoder_passing(finish).await?;
    desk.load_event(race.event_id).await?;
    let saved = desk.view().await?;
    let race = saved.race.unwrap();
    assert_eq!(race.elapsed_ms(Utc::now()), 55_000);
    assert_eq!(saved.race_riders[0].elapsed_ms(&race), Some(55_000));
    assert_eq!(saved.race_riders[0].last_lap_ms, Some(25_000));
    assert_eq!(saved.results[0].time_ms, Some(55_000));
    assert_eq!(saved.passings.len(), 2);
    Ok(())
}

#[tokio::test]
#[ignore = "requires a disposable pg_virtualenv cluster"]
async fn timeout_poll_commits_exactly_once() -> Result<()> {
    let mut desk = desk(1, 2).await?;
    let view = desk.view().await?;
    let race = view.race.unwrap();
    let mut engine = RaceEngine::from_records(&race, &view.riders, &[]);
    let start = Utc::now() - Duration::minutes(2);
    engine.laps_behind = 2;
    engine.begin(start)?;
    engine.start(start)?;
    desk.store.save_engine(&engine).await?;
    desk.load_event(race.event_id).await?;
    assert!(!desk.tick_auto_finish().await?);
    desk.decoder_passing(passing(start + Duration::seconds(30)))
        .await?;
    assert!(desk.tick_auto_finish().await?);
    assert!(!desk.tick_auto_finish().await?);
    desk.load_event(race.event_id).await?;
    assert_eq!(desk.view().await?.results[1].status, "uitgevallen");
    Ok(())
}

#[tokio::test]
#[ignore = "requires a disposable pg_virtualenv cluster"]
async fn ordinary_passing_writes_only_changed_riders_and_view_keeps_old_unknowns() -> Result<()> {
    let mut desk = desk(3, 2).await?;
    desk.begin().await?;
    desk.start().await?;
    let view = desk.view().await?;
    let race = view.race.unwrap();
    let pool = desk.store.local.clone();
    let untouched_version = || {
        sqlx::query_scalar::<_, String>(
            "SELECT xmin::text FROM race_riders WHERE race_id = $1 AND rider_id = $2",
        )
        .bind(race.id)
        .bind(view.riders[1].id)
        .fetch_one(&pool)
    };
    let before = untouched_version().await?;
    desk.simulate_passing("unknown").await?;
    desk.simulate_passing("1001").await?;
    assert_eq!(untouched_version().await?, before);
    sqlx::query(
        "INSERT INTO passings (race_id, rider_id, transponder, passed_at, source)
         SELECT $1, $2, '1001', now() + n * interval '1 second', 'recorded'
         FROM generate_series(1, 201) AS n",
    )
    .bind(race.id)
    .bind(view.riders[0].id)
    .execute(&pool)
    .await?;
    let refreshed = desk.view().await?;
    assert_eq!(refreshed.passings.len(), 200);
    assert!(refreshed.passings.iter().all(|p| p.bib == "1"));
    assert_eq!(refreshed.unknown_transponders.len(), 1);
    assert_eq!(refreshed.unknown_chips[0].transponder, "unknown");
    assert_eq!(desk.store.list_passings(race.id).await?.len(), 203);
    Ok(())
}

#[tokio::test]
#[ignore = "requires a disposable pg_virtualenv cluster"]
async fn vantage_import_adds_new_riders_and_skips_existing_numbers() -> Result<()> {
    let mut desk = desk(10, 1).await?;
    let (added, skipped) = desk
        .import_riders(vec![
            rider(1),
            NewRider {
                relnr: "12345678".into(),
                bib: "12".into(),
                name: "Anna de Vries".into(),
                club: "IJC Test".into(),
                category: "Dames".into(),
                transponder: Some("AB-10001, AB-10002".into()),
                signed_on: true,
                competition: true,
            },
        ])
        .await?;
    assert_eq!((added, skipped), (1, 1));
    let view = desk.view().await?;
    assert_eq!(view.riders.len(), 2);
    let imported = view
        .riders
        .iter()
        .find(|rider| rider.relnr == "12345678")
        .unwrap();
    assert_eq!(imported.bib, "12");
    assert_eq!(imported.name, "Anna de Vries");
    assert_eq!(imported.transponder.as_deref(), Some("AB-10001, AB-10002"));
    Ok(())
}

#[tokio::test]
#[ignore = "requires a disposable pg_virtualenv cluster"]
async fn shared_bibs_premie_log_and_finish_ronde() -> Result<()> {
    let mut desk = desk(4, 0).await?;
    desk.add_rider(NewRider {
        relnr: "D1".into(),
        bib: "12".into(),
        name: "Anna".into(),
        club: String::new(),
        category: "Dames".into(),
        transponder: Some("2001".into()),
        signed_on: true,
        competition: true,
    })
    .await?;
    desk.add_rider(NewRider {
        relnr: "H1".into(),
        bib: "12".into(),
        name: "Bram".into(),
        club: String::new(),
        category: "Heren".into(),
        transponder: Some("2002".into()),
        signed_on: true,
        competition: true,
    })
    .await?;
    let (added, skipped) = desk
        .import_riders(vec![NewRider {
            relnr: "H2".into(),
            bib: "12".into(),
            name: "Cas".into(),
            club: String::new(),
            category: "Heren".into(),
            transponder: Some("2003".into()),
            signed_on: true,
            competition: true,
        }])
        .await?;
    assert_eq!((added, skipped), (0, 1));
    desk.process_race().await?;
    desk.start().await?;
    let ambiguous = desk.record_sprint(vec!["12".into()]).await;
    assert!(ambiguous.is_err());
    desk.record_sprint(vec!["12/Dames".into()]).await?;
    desk.premie(3).await?;
    let view = desk.view().await?;
    let premie = view
        .race_events
        .iter()
        .find(|event| event.event_type == "Premie")
        .unwrap();
    desk.update_log(premie.id, "aantal 2").await?;
    let sprint = view
        .race_events
        .iter()
        .find(|event| event.event_type == "Sprint")
        .unwrap();
    desk.delete_log(sprint.id).await?;
    let after = desk.view().await?;
    assert!(after.sprints.is_empty());
    assert!(after
        .race_events
        .iter()
        .any(|event| event.event_type == "Premie" && event.note == "aantal 2"));
    desk.simulate_passing("2001").await?;
    desk.finish_ronde(1).await?;
    let finished = desk.view().await?;
    let anna = finished
        .race_riders
        .iter()
        .find(|rider| rider.relnr == "D1")
        .unwrap();
    let bram = finished
        .race_riders
        .iter()
        .find(|rider| rider.relnr == "H1")
        .unwrap();
    assert!(!anna.status.racing());
    assert!(bram.status.racing());
    Ok(())
}
