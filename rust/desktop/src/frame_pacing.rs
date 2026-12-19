use std::time::{Duration, Instant};

pub fn next_deadline(previous: Option<Instant>, now: Instant, period: Duration) -> Instant {
    let previous = previous.unwrap_or(now);
    let remainder = now.saturating_duration_since(previous).as_nanos() % period.as_nanos();
    now + period - Duration::from_nanos(remainder as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadlines_keep_each_display_on_its_own_period_and_skip_missed_frames() {
        let start = Instant::now();
        let slow = Duration::from_nanos(16_666_667);
        let fast = Duration::from_nanos(4_166_667);
        assert_eq!(next_deadline(None, start, slow), start + slow);
        assert_eq!(next_deadline(None, start, fast), start + fast);
        let late = start + Duration::from_millis(16);
        assert_eq!(
            next_deadline(Some(start + fast), late, fast),
            start + fast * 4
        );
        assert_eq!(next_deadline(Some(start), late, slow), start + slow);
    }
}
