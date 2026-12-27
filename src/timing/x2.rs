//! The licensed MYLAPS SDK is used only by the operator's separately built
//! `marathon-x2` reader. A private pipe also lets a 64-bit desk use a 32-bit SDK.
use std::{path::PathBuf, process::Stdio};

use tokio::io::{AsyncBufRead, AsyncWriteExt};
use tokio::process::Command;

use super::*;

pub struct X2Source {
    pub reader: PathBuf,
    pub host: String,
    pub user: String,
    pub finish_loop: u32,
}

impl X2Source {
    pub fn connect(self, runtime: &Handle, password: String) -> Result<DecoderFeed, &'static str> {
        if !self.reader.is_absolute()
            || self.reader.file_name().and_then(|s| s.to_str()) != Some(reader_name())
        {
            return Err("Kies de zelf gebouwde marathon-x2-lezer uit de SDK-map.");
        }
        if !valid_host(&self.host) || self.finish_loop == 0 {
            return Err("Ongeldige X2-host of finishlus.");
        }
        if [&self.user, &password]
            .into_iter()
            .any(|s| s.is_empty() || s.len() > 255 || s.contains(['\n', '\r', '\0']))
        {
            return Err("Vul een geldige X2-gebruikersnaam en een wachtwoord in.");
        }
        Ok(DecoderFeed::spawn_commands(runtime, |tx, commands| {
            self.read(password, tx, commands)
        }))
    }

    async fn read(
        self,
        password: String,
        tx: mpsc::Sender<DecoderEvent>,
        mut commands: mpsc::Receiver<FeedCommand>,
    ) -> Result<(), String> {
        let mut command = Command::new(&self.reader);
        command
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .current_dir(self.reader.parent().unwrap())
            .env_clear();
        #[cfg(windows)]
        {
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
            if let Some(root) = std::env::var_os("SystemRoot") {
                command.env("SystemRoot", root);
            }
        }
        let mut child = command
            .spawn()
            .map_err(|_| "Kan de X2-lezer niet starten. Controleer bestand en SDK-installatie.")?;
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = Vec::new();
        timeout(Duration::from_secs(30), async {
            // Credentials go only to the selected local helper, not to the
            // command line, process environment, logs or race database.
            for value in [self.host, self.user, password, self.finish_loop.to_string()] {
                input
                    .write_all(value.as_bytes())
                    .await
                    .map_err(|_| "X2-lezer niet beschikbaar.")?;
                input
                    .write_all(b"\n")
                    .await
                    .map_err(|_| "X2-lezer niet beschikbaar.")?;
            }
            read_line(&mut output, &mut line).await?;
            let status =
                std::str::from_utf8(&line).map_err(|_| "Ongeldig antwoord van de X2-lezer.")?;
            let stamp = status
                .trim()
                .strip_prefix("X2-READY ")
                .ok_or("X2 niet gereed. Controleer server, account, tijdsynchronisatie en SDK.")?;
            let utc =
                DateTime::parse_from_rfc3339(stamp).map_err(|_| "Ongeldige X2-servertijd.")?;
            if (utc.to_utc() - Utc::now())
                .num_milliseconds()
                .unsigned_abs()
                > 5000
            {
                return Err("X2 en pc lopen meer dan 5 s uiteen. Controleer de klokken.");
            }
            Ok(())
        })
        .await
        .map_err(|_| "Time-out bij het aanmelden op de X2-server.")??;

        if tx.send(DecoderEvent::Connected).await.is_err() {
            return Ok(());
        }
        // Keep stdin reads uncancellable. A history request only writes RESEND.
        let writer = tokio::spawn(async move {
            while let Some(FeedCommand::History { seconds_before_now }) = commands.recv().await {
                if input
                    .write_all(format!("RESEND {seconds_before_now}\n").as_bytes())
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        let result = async {
            loop {
                read_line(&mut output, &mut line).await?;
                if let Some(crossing) = passing(&line, self.finish_loop)? {
                    if tx.send(DecoderEvent::Passing(crossing)).await.is_err() {
                        return Ok(());
                    }
                }
            }
        }
        .await;
        writer.abort();
        result
    }
}

fn reader_name() -> &'static str {
    if cfg!(windows) {
        "marathon-x2.exe"
    } else {
        "marathon-x2"
    }
}

async fn read_line(
    reader: &mut (impl AsyncBufRead + Unpin),
    line: &mut Vec<u8>,
) -> Result<(), &'static str> {
    line.clear();
    let len = reader
        .take(MAX_LINE_BYTES as u64 + 1)
        .read_until(b'\n', line)
        .await
        .map_err(|_| "Leesfout van de X2-lezer.")?;
    if len == 0 {
        return Err("X2-verbinding beëindigd. Controleer de SDK en verbind opnieuw.");
    }
    if len > MAX_LINE_BYTES || !line.ends_with(b"\n") {
        return Err("Onvolledig of te groot bericht van de X2-lezer.");
    }
    Ok(())
}

fn passing(line: &[u8], finish_loop: u32) -> Result<Option<PassingInput>, &'static str> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Crossing {
        loop_id: u32,
        transponder: u32,
        time: DateTime<Utc>,
    }
    let p: Crossing = serde_json::from_slice(line).map_err(|_| "Ongeldige X2-meting.")?;
    if p.loop_id != finish_loop {
        return Ok(None);
    }
    if p.transponder == 0 {
        return Err("Ongeldige X2-transponder.");
    }
    Ok(Some(PassingInput {
        transponder: p.transponder.to_string(),
        time: Some(p.time),
        offset_ms: None,
        hits: 0,
        strength: 0,
        decoder: format!("X2:{finish_loop}"),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_configured_x2_finish_loop_can_count() {
        let record = br#"{"time":"2026-12-25T14:00:00.123456Z","loop_id":7,"transponder":1001}"#;
        assert!(passing(record, 8).unwrap().is_none());
        let p = passing(record, 7).unwrap().unwrap();
        assert_eq!(p.time.unwrap().timestamp_subsec_micros(), 123456);
        assert_eq!(p.transponder, "1001");
        assert_eq!(p.decoder, "X2:7");
        assert!(passing(
            br#"{"time":"2026-12-25T14:00:00","loop_id":7,"transponder":1001}"#,
            7
        )
        .is_err());
    }

    #[tokio::test]
    async fn never_interpret_an_incomplete_or_unbounded_record_as_a_crossing() {
        let mut line = Vec::new();
        assert!(read_line(&mut &b"partial"[..], &mut line).await.is_err());
        assert!(read_line(&mut &[b'a'; MAX_LINE_BYTES + 5][..], &mut line)
            .await
            .is_err());
        assert_eq!(line.len(), MAX_LINE_BYTES + 1);
    }

    // Exercise both sides of the real process boundary, without credentials,
    // a vendor library or even a network connection. This is not an ABI test.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn local_reader_requires_a_synced_login_before_forwarding_finish_crossings() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let reader = dir.join(reader_name());
        let cxx = std::env::var_os("CXX").unwrap_or_else(|| "g++".into());
        let compiled = std::process::Command::new(cxx)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "-std=c++17",
                "-DMM_READER_TEST",
                "-Itests/x2",
                "adapters/x2/reader.cpp",
                "-o",
            ])
            .arg(&reader)
            .status()
            .unwrap();
        assert!(compiled.success());
        let open = |user: &str, password: &str| {
            X2Source {
                reader: reader.clone(),
                host: "fixture.invalid".into(),
                user: user.into(),
                finish_loop: 7,
            }
            .connect(&Handle::current(), password.into())
        };
        assert!(open("operator", "first\nsecond").is_err());
        timeout(Duration::from_secs(5), async {
            for (user, pw) in [("operator", "wrong"), ("slow-clock", "test-only")] {
                let mut denied = open(user, pw).unwrap();
                let Some(DecoderEvent::Closed(reason)) = denied.events.recv().await else {
                    panic!("failed login must not appear connected")
                };
                assert!(!reason.contains(pw));
            }
            let mut feed = open("operator", "test-only").unwrap();
            assert!(matches!(
                feed.events.recv().await,
                Some(DecoderEvent::Connected)
            ));
            let Some(DecoderEvent::Passing(p)) = feed.events.recv().await else {
                panic!("missing finish crossing")
            };
            assert_eq!(p.transponder, "1001");
            assert_eq!(p.time.unwrap().timestamp_subsec_micros(), 123456);
            assert!(matches!(
                feed.events.recv().await,
                Some(DecoderEvent::Closed(_))
            ));
        })
        .await
        .unwrap();
        std::fs::remove_file(reader).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
