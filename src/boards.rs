//! Opt-in, one-way serial displays. The desk's own ASCII format is:
//! `MM1|phase|HH:MM:SS|kop|peloton|remaining`, followed by up to 10 lines of
//! `position|bib|laps|status[|name]`, then `END`. Every line ends in CRLF.
//! Bibs (16 characters) and optional names (32) use `?` for non-printable,
//! non-ASCII and separator characters. No other rider fields go on the wire.
//! Plain lap boards receive decimal remaining laps and CR or CRLF.
//!
//! Two specific alternatives, not generic vendor protocols:
//! - [Tijdteam §§4–5](https://www.tijdteam.nl/tijdteam/insite/downloads/ard105.pdf):
//!   Anatec DWD Runtime only, 2400 8N1, 12 spaces + `HH:MM:SS` + CR.
//! - [Electro-Numerics RACECLOCK XL §4.1](https://raceclock.com/wp-content/uploads/2018/05/Raceclock_XL_Owners_Manual.pdf):
//!   `rd` mode, 9600 8N1, `C` followed by lap digits only.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io;
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serialport::{ClearBuffer, DataBits, FlowControl, Parity, SerialPort, StopBits};
use tokio::sync::watch;
use uuid::Uuid;

use crate::desk::DeskView;
use crate::engine::RacePhase;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Profile {
    Stand,
    DwdRuntime,
    LapsCr,
    LapsCrLf,
    RaceclockRd,
}

impl Profile {
    pub fn fixed_baud(self) -> Option<u32> {
        match self {
            Self::DwdRuntime => Some(2400),
            Self::RaceclockRd => Some(9600),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Status {
    Off,
    Opening,
    Written { count: u64, at: DateTime<Utc> },
    Failed(String),
}

pub(crate) struct Board {
    pub device: String,
    pub baud: u32,
    pub framing: (DataBits, Parity, StopBits),
    pub flow: FlowControl,
    pub profile: Profile,
    pub names: bool,
    pub rows: usize,
    pub status: Status,
    link: Option<Link>,
}

impl Board {
    pub fn new(profile: Profile) -> Self {
        Self {
            device: String::new(),
            baud: 9600,
            framing: (DataBits::Eight, Parity::None, StopBits::One),
            flow: FlowControl::None,
            profile,
            names: false,
            rows: 5,
            status: Status::Off,
            link: None,
        }
    }

    pub fn frame(&self, view: &DeskView) -> Result<String, &'static str> {
        if !view.loaded || view.race.is_none() {
            return Err("Laad een wedstrijd om de uitvoer te bekijken.");
        }
        let left = view.remaining_laps().max(0);
        match self.profile {
            Profile::LapsCr => return Ok(format!("{left}\r")),
            Profile::LapsCrLf => return Ok(format!("{left}\r\n")),
            Profile::RaceclockRd => return Ok(format!("C{left}")),
            Profile::Stand | Profile::DwdRuntime => {}
        }

        let seconds = view.displayed_elapsed_ms(Utc::now()) / 1000;
        let hours = seconds / 3600;
        let clock = format!("{hours:02}:{:02}:{:02}", seconds / 60 % 60, seconds % 60);
        if self.profile == Profile::DwdRuntime {
            if hours > 99 {
                return Err("De wedstrijdtijd past niet op het DWD-bord (max. 99:59:59).");
            }
            return Ok(format!("            {clock}\r"));
        }

        let mut text = format!(
            "MM1|{}|{clock}|{}|{}|{left}\r\n",
            RacePhase::parse(&view.phase).as_str(),
            view.leader_lap(),
            view.counters.peloton
        );
        let eligible: HashMap<_, _> = view
            .race_riders
            .iter()
            .filter(|r| r.signed_on && r.competition)
            .map(|r| (r.id, r))
            .collect();
        for (index, rider) in view
            .stand
            .iter()
            .filter_map(|row| eligible.get(&row.rider_id))
            .take(self.rows.clamp(1, 10))
            .enumerate()
        {
            let _ = write!(
                text,
                "{}|{}|{}|{}",
                index + 1,
                field(&rider.bib, 16),
                rider.laps,
                rider.status.as_str()
            );
            if self.names {
                text.push('|');
                text.push_str(&field(&rider.name, 32));
            }
            text.push_str("\r\n");
        }
        text.push_str("END\r\n");
        Ok(text)
    }

    pub fn busy(&self) -> bool {
        self.link.is_some()
    }

    pub fn connect(&mut self, view: &DeskView, other: &Board) {
        if self.busy() {
            return;
        }
        let Some(race) = &view.race else {
            self.status = Status::Failed("Laad eerst een wedstrijd.".into());
            return;
        };
        if other.busy() && other.device.trim().eq_ignore_ascii_case(self.device.trim()) {
            self.status =
                Status::Failed("Deze poort is al in gebruik door het andere bord.".into());
            return;
        }
        let first = match self.frame(view) {
            Ok(text) => text,
            Err(e) => {
                self.status = Status::Failed(e.into());
                return;
            }
        };
        match Link::start(self, race.id, first) {
            Ok(link) => {
                self.link = Some(link);
                self.status = Status::Opening;
            }
            Err(e) => self.status = Status::Failed(format!("Kan de uitvoer niet starten: {e}")),
        }
    }

    pub fn disconnect(&mut self) {
        if let Some(link) = self.link.take() {
            drop(link.frames);
            link.worker.unpark();
        }
        self.names = false;
        self.status = Status::Off;
    }

    pub fn update(&mut self, view: &DeskView, repeat: bool) {
        let Some(link) = &self.link else { return };
        if !view.loaded || view.race.as_ref().map(|r| r.id) != Some(link.race) {
            self.disconnect();
            return;
        }
        let closed = link.state.is_closed();
        self.status = link.state.borrow().clone();
        if closed && !matches!(self.status, Status::Failed(_)) {
            self.status = Status::Failed("De seriële uitvoer is gestopt.".into());
        }
        if matches!(self.status, Status::Failed(_)) {
            self.link = None;
            self.names = false;
            return;
        }
        let text = match self.frame(view) {
            Ok(text) => text,
            Err(e) => {
                self.disconnect();
                self.status = Status::Failed(e.into());
                return;
            }
        };
        if link.frames.send_if_modified(|pending| {
            if !repeat && pending.0 == text {
                return false;
            }
            *pending = (text, repeat);
            true
        }) {
            link.worker.unpark();
        }
    }
}

fn field(value: &str, limit: usize) -> String {
    value
        .chars()
        .take(limit)
        .map(|c| {
            if matches!(c, ' '..='~') && c != '|' {
                c
            } else {
                '?'
            }
        })
        .collect()
}

#[cfg(windows)]
use self::com_device as device;

#[cfg(any(windows, test))]
fn com_device(input: &str) -> Result<String, String> {
    let name = input.to_ascii_uppercase();
    if name.strip_prefix("COM").is_some_and(|n| {
        !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<u16>().is_ok()
    }) {
        Ok(name)
    } else {
        Err("Kies een seriële COM-poort, bijvoorbeeld COM3.".into())
    }
}

#[cfg(unix)]
fn device(input: &str) -> Result<String, String> {
    use std::os::unix::fs::FileTypeExt;

    // Resolve e.g. /dev/serial/by-id before checking the device node. The
    // exclusive serialport open also checks the actual handle with termios.
    let path = std::fs::canonicalize(input).map_err(|e| format!("Poort niet gevonden: {e}"))?;
    let name = path.to_str().ok_or("Ongeldig apparaatpad.")?;
    let serial = [
        "/dev/ttyUSB",
        "/dev/ttyACM",
        "/dev/ttyS",
        "/dev/ttyAMA",
        "/dev/rfcomm",
        "/dev/pts/",
    ]
    .iter()
    .any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    }) || name.starts_with("/dev/cu.")
        || name.starts_with("/dev/tty.");
    if !serial
        || !path
            .metadata()
            .is_ok_and(|m| m.file_type().is_char_device())
    {
        return Err("Kies een seriële poort, geen bestand of ander apparaat.".into());
    }
    Ok(name.to_owned())
}

// Each connection owns one blocking writer. Both directions use single-slot
// watches; neither an unplugged board nor a slow port can grow a queue.
struct Link {
    race: Uuid,
    frames: watch::Sender<(String, bool)>,
    state: watch::Receiver<Status>,
    worker: thread::Thread,
}

impl Link {
    fn start(board: &Board, race: Uuid, first: String) -> io::Result<Self> {
        let fixed = board.profile.fixed_baud();
        let baud = fixed.unwrap_or(board.baud);
        let mut builder = serialport::new("", baud).timeout(Duration::from_millis(750));
        if fixed.is_none() {
            let (bits, parity, stop) = board.framing;
            builder = builder
                .data_bits(bits)
                .parity(parity)
                .stop_bits(stop)
                .flow_control(board.flow);
        }
        let path = board.device.trim().to_owned();
        let (frames, mut input) = watch::channel((first, false));
        input.mark_changed();
        let (status, state) = watch::channel(Status::Opening);
        let worker = thread::Builder::new()
            .name("serieel-bord".into())
            .spawn(move || {
                let result = device(&path).and_then(|name| {
                    if input.is_closed() {
                        return Ok(());
                    }
                    let mut port = builder.path(name).open().map_err(|e| {
                        format!("Kan de poort niet openen (bezet of geen toegang): {e}")
                    })?;
                    let result = write_frames(&mut *port, baud, input, &status);
                    let _ = port.clear(ClearBuffer::Output);
                    result.map_err(|e| {
                        format!("Verbinding verbroken. Controleer de poort en verbind opnieuw: {e}")
                    })
                });
                if let Err(message) = result {
                    status.send_replace(Status::Failed(message));
                }
            })?;
        Ok(Self {
            race,
            frames,
            state,
            worker: worker.thread().clone(),
        })
    }
}

fn write_frames(
    port: &mut dyn SerialPort,
    baud: u32,
    mut input: watch::Receiver<(String, bool)>,
    status: &watch::Sender<Status>,
) -> io::Result<()> {
    let mut count = 0;
    let mut last = String::new();
    let mut deadline = Instant::now() + Duration::from_secs(2);
    'connected: while let Ok(changed) = input.has_changed() {
        // Check even when idle to catch unplugging without sending test bytes.
        // Do not queue another frame behind one still draining in the driver.
        if port.bytes_to_write()? > 0 {
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "De poort verstuurt geen gegevens.",
                ));
            }
            thread::park_timeout(Duration::from_millis(40));
            continue;
        }
        if changed {
            let (text, repeat) = input.borrow_and_update().clone();
            if repeat || text != last {
                for bytes in text.as_bytes().chunks(32) {
                    if input.is_closed() {
                        break 'connected;
                    }
                    port.write_all(bytes)?;
                }
                // Allow up to 12 bits per character, plus driver latency.
                deadline = Instant::now()
                    + Duration::from_secs_f64(2.0 + 12.0 * text.len() as f64 / f64::from(baud));
                last = text;
                count += 1;
                status.send_replace(Status::Written {
                    count,
                    at: Utc::now(),
                });
            }
        }
        thread::park_timeout(Duration::from_millis(250));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::CountersView;
    use crate::engine::{RaceEngine, RiderStatus};
    use crate::models::{RaceRecord, RiderRecord};
    use chrono::TimeDelta;

    fn paused() -> DeskView {
        let start = DateTime::UNIX_EPOCH;
        let mut race = RaceRecord {
            id: Uuid::new_v4(),
            event_id: Uuid::new_v4(),
            name: "Oefenwedstrijd".into(),
            planned_laps: 20,
            lap_length_m: 400,
            start_at_finish: true,
            auto_finish: false,
            auto_finish_laps_behind: 1,
            auto_finish_max_interval_secs: 10,
            duplicate_window_ms: 2000,
            phase: "idle".into(),
            started_at: Some(start),
            finished_at: None,
            pause_times: vec![start + TimeDelta::milliseconds(3_723_987)],
            next_finish_rank: 1,
        };
        let roster = ["B|2", "unsigned", "guest", "41"].map(|bib| RiderRecord {
            id: Uuid::new_v4(),
            event_id: race.event_id,
            relnr: "private-id".into(),
            bib: bib.into(),
            name: if bib == "41" { "Zoë|A\r\nB" } else { "Naam" }.into(),
            club: "private-club".into(),
            category: String::new(),
            transponder: Some("private-chip".into()),
            signed_on: bib != "unsigned",
            competition: bib != "guest",
        });
        let mut engine = RaceEngine::from_records(&race, &roster, &[]);
        for (rider, laps) in engine.riders.iter_mut().zip([6, 9, 8, 7]) {
            rider.laps = laps;
            rider.status = RiderStatus::Onderweg;
        }
        race.phase = "paused".into();
        DeskView {
            loaded: true,
            phase: race.phase.clone(),
            race: Some(race),
            stand: engine.stand(),
            race_riders: engine.riders,
            counters: CountersView {
                kop: 7,
                peloton: 6,
                totaal: 2,
                ronden_te_gaan: 13,
            },
            ..Default::default()
        }
    }

    #[test]
    fn mm1_preserves_stand_order_filters_before_ranking_and_limits_public_fields() {
        let view = paused();
        let mut board = Board::new(Profile::Stand);
        assert!(board.frame(&DeskView::default()).is_err());
        assert_eq!(
            board.frame(&view).unwrap(),
            "MM1|paused|01:02:03|7|6|13\r\n1|41|7|onderweg\r\n2|B?2|6|onderweg\r\nEND\r\n"
        );
        board.names = true;
        board.rows = 1;
        assert_eq!(
            board.frame(&view).unwrap(),
            "MM1|paused|01:02:03|7|6|13\r\n1|41|7|onderweg|Zo??A??B\r\nEND\r\n"
        );
        board.disconnect();
        assert!(!board.names);
    }

    #[test]
    fn exact_lap_and_runtime_frames_including_finish() {
        let mut view = paused();
        let runtime = Board::new(Profile::DwdRuntime);
        assert_eq!(runtime.profile.fixed_baud(), Some(2400));
        assert_eq!(Profile::RaceclockRd.fixed_baud(), Some(9600));
        assert_eq!(runtime.frame(&view).unwrap(), "            01:02:03\r");
        for (profile, before, after) in [
            (Profile::LapsCr, "13\r", "0\r"),
            (Profile::LapsCrLf, "13\r\n", "0\r\n"),
            (Profile::RaceclockRd, "C13", "C0"),
        ] {
            let board = Board::new(profile);
            view.phase = "paused".into();
            assert_eq!(board.frame(&view).unwrap(), before);
            view.phase = "finished".into();
            assert_eq!(board.frame(&view).unwrap(), after);
        }
    }

    #[test]
    fn only_serial_device_names_are_accepted() {
        assert_eq!(com_device("com12").unwrap(), "COM12");
        for invalid in ["COM", "COM0", "COM1.txt", "COM1\0", "LPT1", r"C:\data.txt"] {
            assert!(com_device(invalid).is_err());
        }
        #[cfg(unix)]
        for invalid in [
            "/dev/null",
            "/dev/tty",
            "/dev/pts/ptmx",
            concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
        ] {
            assert!(device(invalid).is_err());
        }
    }

    #[cfg(target_os = "linux")]
    fn expect(port: &mut serialport::TTYPort, expected: &[u8]) {
        use std::io::Read;

        port.set_timeout(Duration::from_secs(2)).unwrap();
        let mut actual = vec![0; expected.len()];
        port.read_exact(&mut actual).unwrap();
        assert_eq!(actual, expected);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn device_profiles_override_custom_serial_settings_on_the_port() {
        for (profile, baud, expected) in [
            (Profile::DwdRuntime, 2400, "            01:02:03\r"),
            (Profile::RaceclockRd, 9600, "C13"),
        ] {
            let (mut wire, port) = serialport::TTYPort::pair().unwrap();
            let mut board = Board::new(profile);
            board.device = port.name().unwrap();
            board.baud = 115200;
            board.framing = (DataBits::Seven, Parity::Even, StopBits::Two);
            board.flow = FlowControl::Hardware;
            board.connect(&paused(), &Board::new(Profile::Stand));
            expect(&mut wire, expected.as_bytes());
            assert_eq!(port.baud_rate().unwrap(), baud);
            assert_eq!(port.data_bits().unwrap(), DataBits::Eight);
            assert_eq!(port.parity().unwrap(), Parity::None);
            assert_eq!(port.stop_bits().unwrap(), StopBits::One);
            assert_eq!(port.flow_control().unwrap(), FlowControl::None);
            board.disconnect();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn serial_outputs_are_independent_coalesce_and_stop_on_unplug_or_race_switch() {
        use serialport::TTYPort;
        use std::io::Read;

        fn quiet(port: &mut TTYPort) {
            port.set_timeout(Duration::from_millis(60)).unwrap();
            assert_eq!(
                port.read(&mut [0]).unwrap_err().kind(),
                io::ErrorKind::TimedOut
            );
        }

        let mut view = paused();
        let (mut score_wire, score_port) = TTYPort::pair().unwrap();
        let (mut lap_wire, lap_port) = TTYPort::pair().unwrap();
        let mut score = Board::new(Profile::Stand);
        let mut laps = Board::new(Profile::LapsCrLf);
        score.device = score_port.name().unwrap();
        score.connect(&view, &laps);
        expect(&mut score_wire, score.frame(&view).unwrap().as_bytes());

        laps.device = score.device.clone();
        laps.connect(&view, &score);
        assert!(!laps.busy() && matches!(laps.status, Status::Failed(_)));
        laps.device = lap_port.name().unwrap();
        laps.connect(&view, &score);
        expect(&mut lap_wire, b"13\r\n");
        for _ in 0..20 {
            laps.update(&view, false);
        }
        quiet(&mut lap_wire);
        view.counters.ronden_te_gaan = 9;
        laps.update(&view, false);
        expect(&mut lap_wire, b"9\r\n");
        laps.update(&view, true);
        expect(&mut lap_wire, b"9\r\n");

        drop(lap_wire);
        let until = Instant::now() + Duration::from_secs(2);
        while laps.busy() && Instant::now() < until {
            laps.update(&view, false);
            thread::park_timeout(Duration::from_millis(5));
        }
        assert!(!laps.busy() && matches!(laps.status, Status::Failed(_)));
        assert!(score.busy());
        view.race.as_mut().unwrap().id = Uuid::new_v4();
        score.update(&view, true);
        score.update(&view, false);
        assert!(!score.busy());
        quiet(&mut score_wire);
    }
}
