use super::Passing;

#[derive(Clone, Debug)]
pub struct RiderSpec {
    pub transponder: String,
    pub lap_ms: u64,
    pub start_offset_ms: u64,
    pub jitter_ms: u64,
    pub drop_after_laps: Option<u32>,
    /// One-based laps that still take time but produce no passing.
    pub missed_laps: Vec<u32>,
}

impl RiderSpec {
    pub fn new(transponder: &str, lap_ms: u64) -> Self {
        Self {
            transponder: transponder.into(),
            lap_ms,
            start_offset_ms: 0,
            jitter_ms: 0,
            drop_after_laps: None,
            missed_laps: Vec::new(),
        }
    }

    pub fn jitter(mut self, ms: u64) -> Self {
        self.jitter_ms = ms;
        self
    }

    pub fn offset(mut self, ms: u64) -> Self {
        self.start_offset_ms = ms;
        self
    }

    pub fn drop_after(mut self, laps: u32) -> Self {
        self.drop_after_laps = Some(laps);
        self
    }

    pub fn miss(mut self, lap: u32) -> Self {
        self.missed_laps.push(lap);
        self
    }
}

#[derive(Clone, Debug)]
pub struct Scenario {
    pub seed: u64,
    pub laps: u32,
    pub decoder_id: String,
    pub riders: Vec<RiderSpec>,
}

impl Scenario {
    pub fn new(seed: u64, laps: u32) -> Self {
        Self {
            seed,
            laps,
            decoder_id: "SIM1".into(),
            riders: Vec::new(),
        }
    }

    pub fn rider(mut self, rider: RiderSpec) -> Self {
        self.riders.push(rider);
        self
    }

    pub fn demo() -> Self {
        Self::new(42, 10)
            .rider(RiderSpec::new("T001", 30_000).jitter(300))
            .rider(RiderSpec::new("T002", 30_100).jitter(300))
            .rider(RiderSpec::new("T003", 30_200).jitter(300))
            .rider(RiderSpec::new("T004", 33_000).jitter(500).drop_after(6))
            .rider(RiderSpec::new("T005", 31_000).jitter(400).miss(3))
    }

    /// One first chip per rider. Vantage labels such as `AB-12345` and `AB-123456` are kept as stored.
    pub fn from_chips(laps: u32, chips: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        let mut scenario = Self::new(42, laps);
        for (index, chip) in chips.into_iter().enumerate() {
            let chip = chip.as_ref().trim();
            if chip.is_empty() {
                continue;
            }
            scenario =
                scenario.rider(RiderSpec::new(chip, 30_000 + (index as u64 % 8) * 100).jitter(300));
        }
        scenario
    }

    /// Deterministic, in race-time order. The first crossing ends lap one.
    pub fn generate(&self) -> Vec<Passing> {
        let mut state = self.seed.wrapping_add(0x9E37_79B9);
        let mut next = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            state >> 33
        };
        let mut out = Vec::new();
        for rider in &self.riders {
            let mut time = rider.start_offset_ms;
            let range = i128::from(rider.jitter_ms);
            for lap in 1..=self.laps {
                let jitter = if range > 0 {
                    i128::from(next()) % (2 * range + 1) - range
                } else {
                    0
                };
                if rider.drop_after_laps.is_some_and(|n| lap > n) {
                    break;
                }
                let duration = (i128::from(rider.lap_ms) + jitter).max(1);
                time = (i128::from(time) + duration).min(i128::from(u64::MAX)) as u64;
                if rider.missed_laps.contains(&lap) {
                    continue;
                }
                out.push(Passing {
                    id: 0,
                    transponder: rider.transponder.clone(),
                    time_ms: time,
                    hits: 20 + (next() % 30) as u32,
                    strength: 80 + (next() % 100) as u32,
                    decoder: self.decoder_id.clone(),
                });
            }
        }
        out.sort_by(|a, b| (a.time_ms, &a.transponder).cmp(&(b.time_ms, &b.transponder)));
        for (i, p) in out.iter_mut().enumerate() {
            p.id = i as u64 + 1;
        }
        out
    }
}
