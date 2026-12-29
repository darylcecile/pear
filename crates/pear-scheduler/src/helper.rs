//! A synchronous destructor can wait for a child or lock owner that needs
//! a blocking helper. The waiting helper can lend its thread to that work.

use super::{Callback, blocking, fatal};
use std::cell::Cell;
use std::collections::VecDeque;
use std::future::poll_fn;
use std::pin::{Pin, pin};
use std::sync::{Condvar, Mutex};
use std::task::Poll;
use tokio::sync::{Semaphore, SemaphorePermit, oneshot};

pub(super) const STACK_BYTES: usize = 2 * 1024 * 1024;

tokio::task_local! {
    static CURRENT: Helper;
}

struct Helper {
    stack_origin: usize,
    claimed: Cell<Option<Job>>,
}

fn with_helper<T>(work: impl FnOnce() -> T) -> T {
    let mut root = 0_u8;
    let helper = Helper {
        stack_origin: std::ptr::from_mut(&mut root).addr(),
        claimed: Cell::new(None),
    };
    CURRENT.sync_scope(helper, work)
}

// Sample the native stack only on the helper that owns it. Leave half for the
// next callback and unwinding. Never refuse work after C has accepted a child.
pub(super) fn stack_available() -> bool {
    let mut here = 0_u8;
    let address = std::ptr::from_mut(&mut here).addr();
    CURRENT
        .try_with(|helper| helper.stack_origin.abs_diff(address) < STACK_BYTES / 2)
        .unwrap_or(true)
}

struct Job {
    id: u64,
    work: Callback,
    done: oneshot::Sender<()>,
}

struct Handoff {
    version: u64,
    jobs: VecDeque<Job>,
}

static HANDOFF: Mutex<Handoff> = Mutex::new(Handoff {
    version: 1,
    jobs: VecDeque::new(),
});
static CHANGED: Condvar = Condvar::new();

// C holds task_mutex here, so lock dependencies are stable. Claim the job
// under HANDOFF, but wait until C releases task_mutex before running it.
pub(super) fn prepare_wait(eligible: impl Fn(u64) -> bool) -> u64 {
    CURRENT
        .try_with(|helper| {
            let mut state = HANDOFF.lock().unwrap();
            // An unrelated sibling may need a lock held by this callback.
            if let Some(index) = state.jobs.iter().position(|job| eligible(job.id)) {
                helper.claimed.set(state.jobs.remove(index));
            }
            state.version
        })
        .unwrap_or(0)
}

pub(super) fn notify() {
    changed(&mut HANDOFF.lock().unwrap());
}

fn changed(state: &mut Handoff) {
    state.version = state.version.wrapping_add(1).max(1);
    CHANGED.notify_all();
}

pub(super) fn help(version: u64) {
    let Ok(claimed) = CURRENT.try_with(|helper| helper.claimed.take()) else {
        return;
    };
    if let Some(job) = claimed {
        (job.work)(job.id);
        let _ = job.done.send(());
    } else {
        let state = HANDOFF.lock().unwrap();
        drop(CHANGED.wait_while(state, |s| s.version == version).unwrap());
    }
}

pub(super) async fn run(helpers: &Semaphore, id: u64, work: Callback) {
    let permit = match helpers.try_acquire() {
        Ok(permit) => permit,
        Err(_) => {
            let Some(permit) = offer(helpers, id, work).await else {
                return;
            };
            permit
        }
    };
    blocking(permit, move || with_helper(|| work(id))).await;
}

async fn offer(helpers: &Semaphore, id: u64, work: Callback) -> Option<SemaphorePermit<'_>> {
    let (done, mut finished) = oneshot::channel();
    {
        let mut state = HANDOFF.lock().unwrap();
        state.jobs.push_back(Job { id, work, done });
        // An offer can arrive after prepare_wait but before the actual wait.
        changed(&mut state);
    }

    // No helper may be waiting for this job. Keep normal admission active.
    let mut acquire = pin!(helpers.acquire());
    let permit = poll_fn(|cx| {
        match Pin::new(&mut finished).poll(cx) {
            Poll::Ready(Ok(())) => return Poll::Ready(None),
            Poll::Ready(Err(_)) => fatal("lost nested helper job"),
            Poll::Pending => {}
        }
        acquire
            .as_mut()
            .poll(cx)
            .map(|result| Some(result.expect("live helper pool")))
    })
    .await?;

    // Only one of normal admission and a waiting helper may claim the job.
    {
        let mut state = HANDOFF.lock().unwrap();
        if let Some(index) = state.jobs.iter().position(|job| job.id == id) {
            state.jobs.remove(index);
            return Some(permit);
        }
    }
    drop(permit);
    if finished.await.is_err() {
        fatal("lost nested helper job");
    }
    None
}
