//! Reopening a device is transport recovery, never a new speech or
//! plugin request. Only a timed callback proves the new route is alive.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Normal,
    Lost,
    Waiting,
    Restored,
}

pub(super) struct Recovery {
    deadline: u64,
    failures: usize,
    next: u64,
}

impl Output {
    pub(crate) fn recovering(&self) -> bool {
        self.recovery.is_some()
    }

    /// One outstanding open at a time, even if the driver never returns.
    /// Let default-device changes settle before another attempt. No sleeps
    /// on the controller, and no synthetic advancement during the gap.
    pub(crate) fn route(&mut self, now: u64, needed: bool) -> Result<Route> {
        if !needed {
            self.recovery = None;
        }
        let expired = self.recovery.as_ref().is_some_and(|r| now >= r.deadline);
        if !expired && !self.running() && self.recovery.as_ref().is_some_and(|r| now < r.next) {
            return Ok(Route::Waiting);
        }
        // poll can acquire a device from the opener and retire it in the
        // same tick if its first callback failed. Every retired lease
        // invalidates the feeder, including that case.
        let epoch = self.controls.epoch(VOICE);
        // A replacement may have started between the last tick and the
        // deadline. Check that lease once more without starting a new open.
        match self.poll(now, needed && (!expired || self.running())) {
            Ok(()) if self.recovery.is_none() => Ok(Route::Normal),
            Ok(())
                if self
                    .device
                    .as_ref()
                    .is_some_and(|d| d.health.started.load(Acquire)) =>
            {
                self.recovery = None;
                Ok(Route::Restored)
            }
            status if expired => {
                self.recovery = None;
                status?;
                self.close();
                Err(Error::Invalid("Audio output did not recover in time"))
            }
            Ok(()) => Ok(Route::Waiting),
            Err(_) if !needed => Ok(Route::Normal),
            Err(e) => {
                const DELAYS_MS: [u64; 3] = [100, 350, 1000];
                let r = self.recovery.get_or_insert(Recovery {
                    deadline: now.saturating_add(5 * SECOND),
                    failures: 0,
                    next: now,
                });
                let Some(ms) = DELAYS_MS.get(r.failures) else {
                    self.recovery = None;
                    return Err(e);
                };
                r.next = now.saturating_add(ms * 1_000_000);
                r.failures += 1;
                Ok(if self.controls.epoch(VOICE) != epoch || r.failures == 1 {
                    Route::Lost
                } else {
                    Route::Waiting
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reopen_waits_for_actual_clock_and_the_old_callback_cannot_touch_the_new_lease() -> Result<()>
    {
        let mut out = Output::new(Gates::new(), Instant::now());
        let mut old = Fake::attach(&mut out, 48_000);
        old.write(&mut [0.; 960], 30_000_000);
        old.disconnect();
        assert_eq!(out.route(10_000_000, true)?, Route::Lost);
        assert!(out.device.is_none());
        assert_eq!(out.route(90_000_000, true)?, Route::Waiting);
        let mut new = Fake::attach(&mut out, 44_100);
        assert_eq!(out.route(140_000_000, true)?, Route::Waiting);
        new.1 = 150_000_000;
        new.write(&mut [0.; 882], 10_000_000);
        assert_eq!(out.route(new.1, true)?, Route::Restored);
        let epoch = out.controls.epoch(VOICE);
        let mut b = [1.; 960];
        old.write(&mut b, 0);
        assert!(b.iter().all(|&v| v == 0.));
        assert_eq!(out.controls.epoch(VOICE), epoch);
        assert_eq!(out.route(new.1, true)?, Route::Normal);
        Ok(())
    }
    #[test]
    fn a_faulted_first_callback_invalidates_the_feeder_again() -> Result<()> {
        let mut out = Output::new(Gates::new(), Instant::now());
        let mut first = Fake::attach(&mut out, 48_000);
        first.write(&mut [0.; 960], 0);
        let port = out.device.as_mut().unwrap().port(VOICE);
        let epoch = port.epoch();
        assert!(port.send([0.; 2], 0));
        first.disconnect();
        assert_eq!(out.route(0, true)?, Route::Lost);
        assert_eq!(out.retired_voice_queue(), Some((epoch, 1)));
        let (tx, rx) = mpsc::sync_channel(1);
        out.connecting = Some((100_000_000, rx));
        let (bad, _) = Device::build(48_000, 2, out.controls.clone(), 100_000_000);
        bad.health.fault.store(true, Release);
        tx.send(Ok(bad)).unwrap();
        assert_eq!(out.route(120_000_000, true)?, Route::Lost);
        assert_eq!(out.controls.epoch(VOICE), epoch + 2);
        let mut new = Fake::attach(&mut out, 44_100);
        new.1 = 500_000_000;
        new.write(&mut [0.; 882], 0);
        assert_eq!(out.route(new.1, true)?, Route::Restored);
        Ok(())
    }
    #[test]
    fn a_working_replacement_survives_a_tick_delayed_past_the_deadline() -> Result<()> {
        for in_opener in [false, true] {
            let mut out = Output::new(Gates::new(), Instant::now());
            assert_eq!(out.route(0, true)?, Route::Lost);
            let opened = 4_980_000_000;
            let (device, cb) = Device::build(48_000, 2, out.controls.clone(), opened);
            let mut driver = Fake(cb, 4_990_000_000);
            if in_opener {
                let (tx, rx) = mpsc::sync_channel(1);
                out.connecting = Some((opened, rx));
                tx.send(Ok(device)).unwrap();
            } else {
                out.device = Some(device);
                assert_eq!(out.route(opened, true)?, Route::Waiting);
            }
            let epoch = out.controls.epoch(VOICE);
            driver.write(&mut [0.; 960], 0);
            assert_eq!(out.route(5_010_000_000, true)?, Route::Restored);
            assert!(out.device.is_some() && !out.recovering());
            assert_eq!(out.controls.epoch(VOICE), epoch);
            assert_eq!(out.route(5_020_000_000, true)?, Route::Normal);
        }
        Ok(())
    }
    #[test]
    fn reopening_is_bounded_and_a_stop_cancels_the_retry() -> Result<()> {
        let mut out = Output::new(Gates::new(), Instant::now());
        assert_eq!(out.route(0, true)?, Route::Lost);
        assert_eq!(out.route(99_000_000, true)?, Route::Waiting);
        assert_eq!(out.route(100_000_000, true)?, Route::Waiting);
        assert_eq!(out.route(450_000_000, true)?, Route::Waiting);
        assert!(out.route(1_450_000_000, true).is_err());
        assert!(!out.recovering());
        assert_eq!(out.route(2 * SECOND, true)?, Route::Lost);
        assert_eq!(out.route(2 * SECOND, false)?, Route::Normal);
        assert!(!out.recovering());
        assert_eq!(out.route(3 * SECOND, true)?, Route::Lost);
        let (device, _cb) = Device::build(48_000, 2, out.controls.clone(), 7_990_000_000);
        out.device = Some(device);
        assert!(out.route(8 * SECOND, true).is_err());
        assert!(!out.recovering());
        assert!(out.device.is_none());
        Ok(())
    }
}
