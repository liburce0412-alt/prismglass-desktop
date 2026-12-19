//! One recognition generation at a time. Cancellation reaches the worker,
//! and replies from a canceled generation cannot become UI results.
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn request(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn requested(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub fn check(&self) -> io::Result<()> {
        if self.requested() {
            Err(io::Error::new(io::ErrorKind::Interrupted, "已取消识别"))
        } else {
            Ok(())
        }
    }

    /// The pipe can be blocked waiting for a child. A short bounded wait
    /// lets its owning worker close the job object without blocking the UI.
    pub fn wait<T>(&self, replies: &Receiver<T>, timeout: Duration) -> io::Result<T> {
        let start = Instant::now();
        loop {
            self.check()?;
            let remaining = timeout.saturating_sub(start.elapsed());
            match replies.recv_timeout(remaining.min(Duration::from_millis(25))) {
                Ok(answer) => {
                    self.check()?;
                    return Ok(answer);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.check()?;
                    return Err(io::Error::other("本机识别进程已退出"));
                }
                Err(RecvTimeoutError::Timeout) if start.elapsed() >= timeout => {
                    self.check()?;
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "本机识别超时"));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

pub enum Outcome<T> {
    Finished(T),
    Canceled,
    WorkerStopped,
}

pub struct RecognitionJob<T> {
    active: Option<(Cancel, Receiver<T>)>,
}

impl<T> Default for RecognitionJob<T> {
    fn default() -> Self {
        Self { active: None }
    }
}

impl<T> Drop for RecognitionJob<T> {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl<T> RecognitionJob<T> {
    pub fn cancel(&self) {
        if let Some((cancel, _)) = &self.active {
            cancel.request();
        }
    }

    pub fn busy(&self) -> bool {
        self.active.is_some()
    }

    pub fn canceling(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|(cancel, _)| cancel.requested())
    }

    pub fn poll(&mut self) -> Option<Outcome<T>> {
        let (cancel, receiver) = self.active.as_ref()?;
        let result = match receiver.try_recv() {
            Err(TryRecvError::Empty) => return None,
            result if cancel.requested() => {
                drop(result);
                Outcome::Canceled
            }
            Ok(value) => Outcome::Finished(value),
            Err(TryRecvError::Disconnected) => Outcome::WorkerStopped,
        };
        self.active = None;
        Some(result)
    }
}

impl<T: Send + 'static> RecognitionJob<T> {
    pub fn start(&mut self, run: impl FnOnce(Cancel) -> T + Send + 'static) -> io::Result<()> {
        if self.busy() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "上一次识别尚未结束",
            ));
        }
        let cancel = Cancel::default();
        let token = cancel.clone();
        let (send, receiver) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("PrismGlass local recognition".into())
            .spawn(move || {
                let _ = send.send(run(token));
            })?;
        self.active = Some((cancel, receiver));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll_finished<T>(job: &mut RecognitionJob<T>) -> Outcome<T> {
        let started = Instant::now();
        loop {
            if let Some(outcome) = job.poll() {
                return outcome;
            }
            assert!(started.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn cancellation_wakes_the_waiter_before_timeout_and_does_not_hide_a_later_valid_answer() {
        let mut job = RecognitionJob::default();
        let (started, ready) = mpsc::sync_channel(1);
        let (keep_open, blocked) = mpsc::sync_channel::<u32>(1);
        let (reported, finished) = mpsc::sync_channel(1);
        job.start(move |token| {
            started.send(()).unwrap();
            let result = token.wait(&blocked, Duration::from_secs(20));
            reported.send(result.map_err(|error| error.kind())).unwrap();
            "cancelled worker returned"
        })
        .unwrap();
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        job.cancel();
        assert!(job.busy() && job.canceling());
        assert!(job.start(|_| "should not start").is_err());
        assert_eq!(
            finished.recv_timeout(Duration::from_secs(5)).unwrap(),
            Err(io::ErrorKind::Interrupted)
        );
        assert!(matches!(poll_finished(&mut job), Outcome::Canceled));
        drop(keep_open);
        job.start(|token| {
            token.check().unwrap();
            "fixture reply"
        })
        .unwrap();
        assert!(matches!(
            poll_finished(&mut job),
            Outcome::Finished("fixture reply")
        ));
        assert!(!job.busy());
    }

    #[test]
    fn queued_success_cannot_escape_a_cancellation_or_drop() {
        let mut job = RecognitionJob::default();
        let (send, receive) = mpsc::sync_channel(1);
        send.send("old success").unwrap();
        job.active = Some((Cancel::default(), receive));
        job.cancel();
        assert!(matches!(job.poll(), Some(Outcome::Canceled)));

        let token = Cancel::default();
        let (_, pending) = mpsc::channel::<()>();
        let job = RecognitionJob {
            active: Some((token.clone(), pending)),
        };
        drop(job);
        assert_eq!(
            token.check().unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
    }
}
