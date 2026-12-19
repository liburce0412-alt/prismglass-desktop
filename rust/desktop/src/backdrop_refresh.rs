//! One worker slot per display. A timeout must retire stale imagery without
//! starting an unbounded series of threads if a shell provider is hung.
use std::{
    io,
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};

const INTERVAL: Duration = Duration::from_secs(2);
pub(crate) type Sample<K, V> = Result<Option<(K, V)>, String>;

#[derive(Debug, PartialEq)]
pub(crate) enum Update<V> {
    Apply(V),
    Clear,
}

pub(crate) struct Sampler<K, V> {
    current: Option<K>,
    pending: Option<(Receiver<Sample<K, V>>, Instant)>,
    due: Option<Instant>,
    last_error: Option<String>,
    requested: bool,
}

impl<K, V> Default for Sampler<K, V> {
    fn default() -> Self {
        Self {
            current: None,
            pending: None,
            due: None,
            last_error: None,
            requested: false,
        }
    }
}

impl<K: Clone, V> Sampler<K, V> {
    pub fn request(&mut self) {
        self.requested = true;
    }

    // GPU allocation/upload failed; retry decoding even if the file did not change.
    pub fn invalidate_key(&mut self) {
        self.current = None;
    }

    fn failed(&mut self, reason: String) -> Option<Update<V>> {
        let first = self.last_error.is_none();
        if self.last_error.as_ref() != Some(&reason) {
            eprintln!("Wallpaper refresh · using the display fallback · {reason}");
        }
        self.last_error = Some(reason);
        self.invalidate_key();
        first.then_some(Update::Clear)
    }

    pub fn poll(
        &mut self,
        now: Instant,
        start: impl FnOnce(Option<K>) -> io::Result<Receiver<Sample<K, V>>>,
    ) -> Option<Update<V>> {
        if let Some((receiver, deadline)) = self.pending.as_ref() {
            let result = match receiver.try_recv() {
                Ok(value) => value,
                Err(TryRecvError::Empty) if now < *deadline => return None,
                Err(TryRecvError::Empty) => {
                    // Keep the slot occupied: the worker can still recover and return.
                    // Repeated ticks while it is hung should do no work and log only once.
                    if self.last_error.is_none() {
                        return self.failed("Wallpaper refresh timed out".into());
                    }
                    return None;
                }
                Err(TryRecvError::Disconnected) => {
                    Err("Wallpaper refresh worker disconnected".into())
                }
            };
            self.pending = None;
            self.due = Some(now + INTERVAL);
            if !self.requested {
                return match result {
                    Ok(Some((key, value))) => {
                        self.last_error = None;
                        self.current = Some(key);
                        Some(Update::Apply(value))
                    }
                    Ok(None) => None,
                    Err(error) => self.failed(error),
                };
            }
            // A second refresh was requested while that worker was running. Do not
            // publish its sample; the next worker must resolve the current selection.
        }
        let due = *self.due.get_or_insert(now + INTERVAL);
        if self.requested || now >= due {
            self.due = Some(now + INTERVAL);
            let known = (!self.requested).then(|| self.current.clone()).flatten();
            self.requested = false;
            match start(known) {
                Ok(receiver) => self.pending = Some((receiver, now + INTERVAL)),
                Err(error) => return self.failed(error.to_string()),
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Sender, channel};

    fn no_worker(_: Option<i32>) -> io::Result<Receiver<Sample<i32, i32>>> {
        panic!("a busy or throttled sampler must not create another worker");
    }

    fn worker(
        sampler: &mut Sampler<i32, i32>,
        at: Instant,
        expected_key: Option<i32>,
    ) -> Sender<Sample<i32, i32>> {
        let (tx, rx) = channel();
        assert_eq!(
            sampler.poll(at, |key| {
                assert_eq!(key, expected_key);
                Ok(rx)
            }),
            None
        );
        tx
    }

    #[test]
    fn timeout_clears_stale_texture_without_spawning_workers_and_can_recover() {
        let t = Instant::now();
        let mut sampler = Sampler::default();
        sampler.request();
        let tx = worker(&mut sampler, t, None);
        assert_eq!(sampler.poll(t + INTERVAL / 2, no_worker), None);
        assert_eq!(sampler.poll(t + INTERVAL, no_worker), Some(Update::Clear));
        assert_eq!(sampler.poll(t + INTERVAL * 30, no_worker), None);
        tx.send(Ok(Some((7, 88)))).unwrap();
        assert_eq!(
            sampler.poll(t + INTERVAL * 31, no_worker),
            Some(Update::Apply(88))
        );
        let _tx = worker(&mut sampler, t + INTERVAL * 32, Some(7));
    }

    #[test]
    fn explicit_refresh_drops_obsolete_worker_and_failed_upload_can_retry_the_same_file() {
        let t = Instant::now();
        let mut sampler = Sampler::default();
        sampler.request();
        let tx = worker(&mut sampler, t, None);
        sampler.request();
        tx.send(Ok(Some((3, 42)))).unwrap();
        let tx2 = worker(&mut sampler, t, None);
        tx2.send(Ok(Some((5, 99)))).unwrap();
        assert_eq!(sampler.poll(t, no_worker), Some(Update::Apply(99)));
        sampler.invalidate_key();
        assert_eq!(sampler.poll(t + INTERVAL / 2, no_worker), None);
        let _tx = worker(&mut sampler, t + INTERVAL, None);
    }

    #[test]
    fn a_failed_or_disconnected_source_clears_once_and_retries_on_a_timer() {
        let t = Instant::now();
        let mut sampler = Sampler::default();
        sampler.request();
        assert_eq!(
            sampler.poll(t, |_| Err(io::Error::other("failed to spawn"))),
            Some(Update::Clear)
        );
        assert_eq!(sampler.poll(t, no_worker), None);
        let tx = worker(&mut sampler, t + INTERVAL, None);
        drop(tx);
        assert_eq!(sampler.poll(t + INTERVAL, no_worker), None);
        let tx = worker(&mut sampler, t + INTERVAL * 2, None);
        tx.send(Ok(Some((6, 10)))).unwrap();
        assert_eq!(
            sampler.poll(t + INTERVAL * 2, no_worker),
            Some(Update::Apply(10))
        );
    }
}
