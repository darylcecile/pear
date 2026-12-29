use super::{Callback, Resume, helper};
use std::cell::RefCell;
use std::future::poll_fn;
use std::os::fd::OwnedFd;
use std::pin::pin;
use std::task::Poll;
use std::time::Duration;
use tokio::io::{Interest, unix::AsyncFd};
use tokio::sync::{Semaphore, watch};
use tokio::time::{Instant, timeout_at};

pub(super) const DONE: i32 = 0;
pub(super) const YIELD: i32 = 1;
pub(super) const PARK: i32 = 2;
pub(super) const FINISH_BLOCKING: i32 = 3;

pub(super) enum Registration {
    Outside,
    Empty,
    Io(Wait),
    Blocking(Callback),
}

thread_local! {
    // This slot exists only during the synchronous C call. The future takes
    // its contents back before yielding, so it can resume on another worker.
    static NEXT: RefCell<Registration> = const { RefCell::new(Registration::Outside) };
}

pub(super) fn register(make: impl FnOnce() -> Option<Registration>) -> bool {
    NEXT.with_borrow_mut(|slot| {
        if !matches!(slot, Registration::Empty) {
            return false;
        }
        let Some(registration) = make() else {
            return false;
        };
        *slot = registration;
        true
    })
}

pub(super) struct Wait {
    pub(super) sockets: Vec<(AsyncFd<OwnedFd>, Interest)>,
    deadline: Option<Instant>,
}

impl Wait {
    pub(super) fn new(timeout_ms: i64) -> Option<Self> {
        let deadline = if timeout_ms < 0 {
            None
        } else {
            Some(Instant::now().checked_add(Duration::from_millis(timeout_ms as u64))?)
        };
        Some(Self {
            sockets: Vec::new(),
            deadline,
        })
    }

    async fn ready(self, signal: &mut watch::Receiver<()>) {
        let mut changed = pin!(signal.changed());
        // Poll a single future for all sources. The winner drops every other
        // registration before C can close, reuse, or register the descriptors.
        let ready = poll_fn(|cx| {
            if changed.as_mut().poll(cx).is_ready() {
                return Poll::Ready(());
            }
            for (socket, interest) in &self.sockets {
                if (interest.is_readable() && socket.poll_read_ready(cx).is_ready())
                    || (interest.is_writable() && socket.poll_write_ready(cx).is_ready())
                {
                    return Poll::Ready(());
                }
            }
            Poll::Pending
        });
        if let Some(deadline) = self.deadline {
            let _ = timeout_at(deadline, ready).await;
        } else {
            ready.await;
        }
    }
}

pub(super) async fn drive(
    id: u64,
    resume: Resume,
    finish: Callback,
    mut signal: watch::Receiver<()>,
    helpers: &Semaphore,
) {
    loop {
        NEXT.replace(Registration::Empty);
        let status = resume(id);
        let registration = NEXT.replace(Registration::Outside);
        match (status, registration) {
            (DONE, Registration::Empty) => return finish(id),
            (FINISH_BLOCKING, Registration::Empty) => {
                return helper::run(helpers, id, finish).await;
            }
            (YIELD, Registration::Empty) => {}
            (PARK, Registration::Empty) => {
                let _ = signal.changed().await;
            }
            (PARK, Registration::Io(wait)) => wait.ready(&mut signal).await,
            (PARK, Registration::Blocking(work)) => helper::run(helpers, id, work).await,
            _ => super::fatal("resume status does not match its wait registration"),
        }
        // Pear checks its budget frequently. Let Tokio batch ready work
        // instead of deferring each slice until the next I/O driver poll.
        tokio::task::consume_budget().await;
        // C rechecks the condition on resume. Wakeups from then until the
        // next park stay visible, even if they arrive inside the callback.
        signal.mark_unchanged();
    }
}
