//! Repeating timers on the core's clock.

#[derive(Debug)]
struct Entry<T> {
    due: f64,
    interval: f64,
    payload: T,
}

#[derive(Debug)]
pub struct Timers<T> {
    entries: Vec<Entry<T>>,
}

impl<T> Default for Timers<T> {
    fn default() -> Self {
        Timers { entries: Vec::new() }
    }
}

/// The shortest allowed interval, so a typo cannot spin the event loop.
pub const MIN_INTERVAL: f64 = 0.01;

impl<T: Clone> Timers<T> {
    /// Schedules `payload` every `interval` seconds, starting one interval from now.
    pub fn add(&mut self, now: f64, interval: f64, payload: T) {
        let interval = interval.max(MIN_INTERVAL);
        self.entries.push(Entry { due: now + interval, interval, payload });
    }

    pub fn next_deadline(&self) -> Option<f64> {
        self.entries.iter().map(|e| e.due).min_by(f64::total_cmp)
    }

    /// Everything due at `now`, in the order it was added, and schedules it again.
    pub fn due(&mut self, now: f64) -> Vec<T> {
        let fire = |e: &mut Entry<T>| {
            // Skip missed ticks (e.g. after sleep) instead of firing them all at once.
            e.due = (e.due + e.interval).max(now + e.interval * 0.5);
            e.payload.clone()
        };
        self.entries.iter_mut().filter(|e| e.due <= now).map(fire).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timers_repeat() {
        let mut t = Timers::default();
        assert_eq!(t.next_deadline(), None);
        t.add(0.0, 2.0, "slow");
        t.add(0.0, 1.0, "fast");
        assert_eq!(t.next_deadline(), Some(1.0));
        assert!(t.due(0.5).is_empty());
        assert_eq!(t.due(1.0), ["fast"]);
        assert_eq!(t.due(2.0), ["slow", "fast"]);
        // After a long gap a timer fires once, then continues from now.
        assert_eq!(t.due(10.0), ["slow", "fast"]);
        assert_eq!(t.next_deadline(), Some(10.5));
    }

    #[test]
    fn short_intervals_are_limited() {
        let mut t = Timers::default();
        t.add(0.0, -1.0, 1);
        assert_eq!(t.next_deadline(), Some(MIN_INTERVAL));
    }
}
