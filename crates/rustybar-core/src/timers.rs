//! One-shot and repeating timers on the core's clock.

#[derive(Debug)]
struct Entry<T> {
    id: u64,
    due: f64,
    interval: Option<f64>,
    payload: T,
}

#[derive(Debug)]
pub struct Timers<T> {
    next_id: u64,
    entries: Vec<Entry<T>>,
}

impl<T> Default for Timers<T> {
    fn default() -> Self {
        Timers { next_id: 1, entries: Vec::new() }
    }
}

/// The shortest allowed repeat interval, so a typo cannot spin the event loop.
pub const MIN_INTERVAL: f64 = 0.01;

impl<T: Clone> Timers<T> {
    /// Schedules `payload` at `now + after`, repeating every `after` seconds if `repeat`.
    pub fn add(&mut self, now: f64, after: f64, repeat: bool, payload: T) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let interval = repeat.then_some(after.max(MIN_INTERVAL));
        self.entries.push(Entry { id, due: now + after.max(0.0), interval, payload });
        id
    }

    pub fn cancel(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() != before
    }

    pub fn next_deadline(&self) -> Option<f64> {
        self.entries.iter().map(|e| e.due).min_by(f64::total_cmp)
    }

    /// Pops everything due at `now`, in due order. Repeating timers are rescheduled.
    pub fn due(&mut self, now: f64) -> Vec<T> {
        let mut fired: Vec<(f64, u64, usize)> = Vec::new();
        for (i, e) in self.entries.iter_mut().enumerate() {
            if e.due <= now {
                fired.push((e.due, e.id, i));
                if let Some(interval) = e.interval {
                    // Skip missed ticks (e.g. after sleep) instead of firing them all at once.
                    e.due = (e.due + interval).max(now + interval * 0.5);
                }
            }
        }
        sort_fired(&mut fired);
        let payloads = fired.iter().map(|f| self.entries[f.2].payload.clone()).collect();
        self.entries.retain(|e| e.due > now || e.interval.is_some());
        payloads
    }
}

/// Orders fired timers by due time, then creation order. Not generic, so it is compiled once.
fn sort_fired(fired: &mut [(f64, u64, usize)]) {
    fired.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_shot_and_repeating() {
        let mut t = Timers::default();
        let once = t.add(0.0, 2.0, false, "once");
        t.add(0.0, 1.0, true, "tick");
        assert_eq!(t.next_deadline(), Some(1.0));
        assert!(t.due(0.5).is_empty());
        assert_eq!(t.due(1.0), vec!["tick"]);
        assert_eq!(t.due(2.0), vec!["once", "tick"]);
        assert!(!t.cancel(once));
        assert_eq!(t.next_deadline(), Some(3.0));
        // After a long gap a repeating timer fires once, then continues from now.
        assert_eq!(t.due(10.0), vec!["tick"]);
        assert_eq!(t.next_deadline(), Some(10.5));
    }

    #[test]
    fn cancel_and_clamping() {
        let mut t = Timers::default();
        let id = t.add(0.0, -1.0, true, 1);
        assert_eq!(t.next_deadline(), Some(0.0));
        assert_eq!(t.due(0.0), vec![1]);
        assert_eq!(t.next_deadline(), Some(MIN_INTERVAL));
        assert!(t.cancel(id));
        assert_eq!(t.next_deadline(), None);
    }
}
