// SPDX-License-Identifier: GPL-3.0-or-later

//! Keeps reports of progress rare: data comes in small pieces, thousands of them in a second.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

const INTERVAL: Duration = Duration::from_millis(100);

#[derive(Default)]
pub struct Pace(Mutex<Option<Instant>>);

impl Pace {
    /// Whether it is time for the next report.
    pub fn is_time(&self) -> bool {
        self.is_time_at(Instant::now())
    }

    fn is_time_at(&self, now: Instant) -> bool {
        let mut last = self.0.lock().unwrap();
        let is_time = last.is_none_or(|last| now.duration_since(last) >= INTERVAL);
        if is_time {
            *last = Some(now);
        }
        is_time
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_reports_in_a_second() {
        let (pace, start) = (Pace::default(), Instant::now());
        let reports = (0..1000).filter(|ms| pace.is_time_at(start + Duration::from_millis(*ms)));
        assert_eq!(reports.count(), 10);
    }
}
