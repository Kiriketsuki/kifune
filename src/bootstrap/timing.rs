//! Step timing for the `up` stats line. It wraps the progress callback, so
//! the times match the progress lines that `up` prints.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use crate::events::StepTime;

/// The step name that a failed run passes last. It is not the failed step.
const ROLLBACK: &str = "rollback";

/// Records the start of each step and forwards the name to `inner`.
pub struct StepTimer<'a> {
    start: Instant,
    marks: RefCell<Vec<(String, Instant)>>,
    inner: &'a dyn Fn(&str),
}

impl<'a> StepTimer<'a> {
    pub fn new(inner: &'a dyn Fn(&str)) -> StepTimer<'a> {
        StepTimer {
            start: Instant::now(),
            marks: RefCell::new(Vec::new()),
            inner,
        }
    }

    /// Notes that `step` starts now, then calls the wrapped callback.
    pub fn mark(&self, step: &str) {
        self.marks
            .borrow_mut()
            .push((step.to_string(), Instant::now()));
        (self.inner)(step);
    }

    /// Returns the time since the timer started.
    pub fn total(&self) -> Duration {
        self.start.elapsed()
    }

    /// Returns the time of each step, in first-seen order. A step ends when
    /// the next one starts, and the last one ends now. A step name that
    /// repeats holds the sum of its runs.
    pub fn steps(&self) -> Vec<StepTime> {
        let end = Instant::now();
        let marks = self.marks.borrow();
        let spans = marks.iter().enumerate().map(|(i, (name, at))| {
            let next = marks.get(i + 1).map_or(end, |(_, t)| *t);
            (name.as_str(), next.saturating_duration_since(*at))
        });
        sum_by_name(spans)
    }

    /// Returns the last step before any rollback: the step that failed.
    pub fn last_step(&self) -> Option<String> {
        self.marks
            .borrow()
            .iter()
            .rev()
            .map(|(name, _)| name)
            .find(|name| name.as_str() != ROLLBACK)
            .cloned()
    }
}

fn sum_by_name<'a>(spans: impl Iterator<Item = (&'a str, Duration)>) -> Vec<StepTime> {
    spans.fold(Vec::new(), |acc: Vec<StepTime>, (name, d)| {
        let ms = millis(d);
        if acc.iter().any(|s| s.step == name) {
            acc.into_iter()
                .map(|s| {
                    if s.step == name {
                        StepTime { ms: s.ms + ms, ..s }
                    } else {
                        s
                    }
                })
                .collect()
        } else {
            acc.into_iter()
                .chain(std::iter::once(StepTime {
                    step: name.to_string(),
                    ms,
                }))
                .collect()
        }
    })
}

/// Converts to whole milliseconds. The cast saturates, and no step runs
/// for 584 million years.
pub fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_steps_sum_and_rollback_is_skipped() {
        let seen = RefCell::new(Vec::new());
        let inner = |s: &str| seen.borrow_mut().push(s.to_string());
        let t = StepTimer::new(&inner);
        for s in ["guard", "serve", "host", "serve", "rollback"] {
            t.mark(s);
        }
        let names: Vec<String> = t.steps().into_iter().map(|s| s.step).collect();
        assert_eq!(names, ["guard", "serve", "host", "rollback"]);
        assert_eq!(t.last_step().as_deref(), Some("serve"));
        assert_eq!(seen.borrow().len(), 5, "every mark reaches the callback");
    }
}
