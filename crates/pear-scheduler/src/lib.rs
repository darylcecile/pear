//! The native scheduler owns task IDs. Pear owns the frames and all values in them.
//! See `runtime/pear_scheduler.h` for the private ABI and its ownership contract.

mod abi;
mod helper;
mod pause;

use std::cell::Cell;
use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use tokio::runtime::{Builder, Runtime};
use tokio::sync::{Semaphore, SemaphorePermit, oneshot, watch};
use tokio::task;

type Resume = extern "C" fn(u64) -> i32;
type Callback = extern "C" fn(u64);

static POOL: Mutex<Option<Pool>> = Mutex::new(None);
static DRAINED: Condvar = Condvar::new();

fn fatal(message: &str) -> ! {
    let _ = writeln!(std::io::stderr(), "Pear scheduler: {message}");
    std::process::abort();
}

#[derive(Default)]
struct Owner {
    active: usize,
    closing: bool,
}

struct Pool {
    runtime: Runtime,
    owners: HashMap<u64, Owner>,
    tasks: HashMap<u64, watch::Sender<()>>,
    helpers: Arc<Semaphore>,
    joins: Arc<Semaphore>,
}

impl Pool {
    fn new() -> Option<Self> {
        let workers = match std::env::var("PEAR_WORKERS") {
            Ok(value) => value.parse::<std::num::NonZeroUsize>().ok()?.get(),
            Err(std::env::VarError::NotPresent) => {
                thread::available_parallelism().map_or(1, Into::into)
            }
            Err(_) => return None,
        };
        let helpers = workers.clamp(4, 32);
        let launched = AtomicUsize::new(0);
        let (ready, started) = mpsc::channel();
        // Keep one slot for joins even if every I/O helper is occupied.
        let runtime = Builder::new_multi_thread()
            .worker_threads(workers)
            .thread_stack_size(helper::STACK_BYTES)
            .max_blocking_threads(helpers + 1)
            .thread_name_fn(move || {
                if launched.fetch_add(1, Ordering::Relaxed) < workers {
                    "pear-worker".into()
                } else {
                    "pear-blocking".into()
                }
            })
            .on_thread_park(move || {
                thread_local! { static STARTED: Cell<bool> = const { Cell::new(false) }; }
                if !STARTED.replace(true) {
                    let _ = ready.send(());
                }
            })
            .enable_all()
            .build()
            .ok()?;
        // Tokio starts worker loops from its blocking queue. Before accepting
        // helper jobs, let every named worker claim its loop and reach idle.
        for _ in 0..workers {
            started.recv().ok()?;
        }
        Some(Self {
            runtime,
            owners: HashMap::new(),
            tasks: HashMap::new(),
            helpers: Arc::new(Semaphore::new(helpers)),
            joins: Arc::new(Semaphore::new(1)),
        })
    }
}

fn acquire() -> Option<u64> {
    let mut state = POOL.lock().unwrap();
    if state.is_none() {
        *state = Some(std::panic::catch_unwind(Pool::new).ok().flatten()?);
    }
    let owner = abi::pear_scheduler_id();
    state.as_mut()?.owners.insert(owner, Owner::default());
    Some(owner)
}

fn shutdown(owner: u64) {
    let mut state = POOL.lock().unwrap();
    let Some(entry) = state.as_mut().and_then(|pool| pool.owners.get_mut(&owner)) else {
        return;
    };
    entry.closing = true;
    let mut state = DRAINED
        .wait_while(state, |state| {
            state
                .as_ref()
                .and_then(|pool| pool.owners.get(&owner))
                .is_some_and(|entry| entry.active != 0)
        })
        .unwrap();
    if let Some(pool) = state.as_mut() {
        pool.owners.remove(&owner);
        if pool.owners.is_empty() {
            let pool = state.take();
            drop(state);
            drop(pool);
        }
    }
}

enum Entry {
    Task(Resume),
    Thread(Callback),
}

fn start(owner: u64, id: u64, entry: Entry, finish: Callback) -> Option<()> {
    let mut state = POOL.lock().unwrap();
    let pool = state.as_mut()?;
    let program = pool.owners.get_mut(&owner)?;
    if program.closing || id == 0 || pool.tasks.contains_key(&id) {
        return None;
    }
    let (signal, receiver) = watch::channel(());
    let helpers = pool.helpers.clone();
    match entry {
        Entry::Task(resume) => {
            pool.runtime.spawn(async move {
                pause::drive(id, resume, finish, receiver, &helpers).await;
                complete(owner, id);
            });
        }
        Entry::Thread(run) => {
            // Only an explicit OS-thread start takes this path. Wait asynchronously
            // for its return before admitting the actual join to a helper.
            let (returned, exit) = oneshot::channel();
            let thread = thread::Builder::new()
                .spawn(move || {
                    run(id);
                    let _ = returned.send(());
                })
                .ok()?;
            let joins = pool.joins.clone();
            pool.runtime.spawn(async move {
                let _ = exit.await;
                let permit = joins.acquire().await.expect("live join pool");
                blocking(permit, move || {
                    if thread.join().is_err() {
                        fatal("explicit thread failed");
                    }
                })
                .await;
                // A destructor must not hold the reserved join slot.
                helper::run(&helpers, id, finish).await;
                complete(owner, id);
            });
        }
    }
    program.active += 1;
    pool.tasks.insert(id, signal);
    Some(())
}

async fn blocking(_permit: SemaphorePermit<'_>, work: impl FnOnce() + Send + 'static) {
    // The C frame can still be in use. Neither cancellation nor an early
    // notification may bypass the join, even when admission took time.
    // Tokio can panic when the OS refuses to create the first helper. A
    // detached task panic would otherwise leave the whole program waiting.
    let job = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| task::spawn_blocking(work)))
        .unwrap_or_else(|_| fatal("cannot start a blocking helper"));
    if job.await.is_err() {
        fatal("blocking helper failed");
    }
}

fn wake(id: u64) {
    let state = POOL.lock().unwrap();
    if let Some(signal) = state.as_ref().and_then(|pool| pool.tasks.get(&id)) {
        let _ = signal.send(());
    }
}

fn complete(owner: u64, id: u64) {
    let mut state = POOL.lock().unwrap();
    let pool = state.as_mut().expect("live scheduler");
    pool.tasks.remove(&id);
    let program = pool.owners.get_mut(&owner).expect("live program");
    program.active -= 1;
    if program.closing && program.active == 0 {
        DRAINED.notify_all();
    }
}
