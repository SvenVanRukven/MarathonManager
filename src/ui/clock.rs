//! Wake the native window from the existing runtime, independently of input.
//! The ticker never increments the clock; missed frames cannot cost race time.
use super::*;
use tokio::{runtime::Handle, task::JoinHandle, time::MissedTickBehavior};

#[derive(Default)]
pub(super) struct RaceClock {
    pulse: Option<JoinHandle<()>>,
    anchor: Option<(Instant, i64)>,
    shown: i64,
}

impl RaceClock {
    pub fn animate(&mut self, ctx: &egui::Context, runtime: &Handle, active: bool) {
        if !active {
            self.stop();
        } else if self.pulse.is_none() {
            let ctx = ctx.clone();
            self.pulse = Some(runtime.spawn(async move {
                let mut frames = tokio::time::interval(Duration::from_nanos(1_000_000_000 / 60));
                frames.set_missed_tick_behavior(MissedTickBehavior::Skip);
                loop {
                    frames.tick().await;
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                }
            }));
        }
    }

    fn stop(&mut self) {
        if let Some(task) = self.pulse.take() {
            task.abort();
        }
    }

    pub fn draw(&mut self, view: &mut DeskView, playback_ms: Option<i64>) {
        let measured = view.elapsed_ms(Utc::now());
        let playback = playback_ms.and_then(|ms| {
            let race = view.race.as_ref()?;
            let at = race
                .started_at?
                .checked_add_signed(chrono::Duration::try_milliseconds(ms)?)?;
            Some(race.elapsed_ms(at))
        });
        let ms = self.sample(&view.phase, measured, playback, Instant::now());
        view.display_ms = Some(ms);
        view.clock = format_gap_ms(ms);
    }

    fn sample(&mut self, phase: &str, measured: i64, playback: Option<i64>, now: Instant) -> i64 {
        if phase != "started" {
            self.anchor = None;
            self.shown = if phase == "paused" {
                self.shown.max(measured)
            } else {
                measured
            };
            return self.shown;
        }
        // During an accelerated replay the latest committed mark may be far
        // ahead of the PC clock. Continue between marks, even after disconnect.
        let (at, base) = *self.anchor.get_or_insert((now, self.shown));
        let projected = base.saturating_add(now.duration_since(at).as_millis() as i64);
        let observed = measured.max(playback.unwrap_or(0));
        if observed > projected {
            self.anchor = Some((now, observed));
        }
        self.shown = observed.max(projected);
        self.shown
    }
}

impl Drop for RaceClock {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wakes_without_input_and_only_runs_one_ticker() {
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            focused: false,
            ..Default::default()
        };
        let (send, mut wake) = tokio::sync::mpsc::unbounded_channel();
        ctx.set_request_repaint_callback(move |info| {
            let _ = send.send((info.viewport_id, info.delay));
        });
        let mut clock = RaceClock::default();
        clock.animate(&ctx, &Handle::current(), true);
        let task = clock.pulse.as_ref().unwrap().id();
        for _ in 0..4 {
            // No pointer or keyboard events. Clear any initial egui redraw.
            let _ = ctx.run_logic(&raw, |_| {});
            let _ = ctx.run_logic(&raw, |_| {});
            while wake.try_recv().is_ok() {}
            let event = tokio::time::timeout(Duration::from_secs(1), wake.recv())
                .await
                .unwrap();
            assert_eq!(event, Some((egui::ViewportId::ROOT, Duration::ZERO)));
            clock.animate(&ctx, &Handle::current(), true);
            assert_eq!(clock.pulse.as_ref().unwrap().id(), task);
        }
        clock.animate(&ctx, &Handle::current(), false);
        assert!(clock.pulse.is_none());
    }

    #[test]
    fn smooth_between_marks_and_reset_to_exact_results() {
        let mut clock = RaceClock::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(clock.sample("started", 0, None, at(0)), 0);
        assert_eq!(clock.sample("started", 30000, Some(30100), at(3010)), 30100);
        assert_eq!(clock.sample("started", 30000, Some(30700), at(3070)), 30700);
        assert_eq!(clock.sample("started", 30000, None, at(3110)), 30740);
        assert_eq!(clock.sample("paused", 30000, None, at(3120)), 30740);
        assert_eq!(clock.sample("paused", 30000, None, at(6010)), 30740);
        assert_eq!(clock.sample("started", 30000, None, at(6020)), 30740);
        assert_eq!(clock.sample("started", 30000, None, at(6050)), 30770);
        assert_eq!(clock.sample("finished", 30000, None, at(6110)), 30000);
        assert_eq!(clock.sample("idle", 0, None, at(6200)), 0);
    }
}
