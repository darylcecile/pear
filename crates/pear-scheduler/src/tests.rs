use super::*;
use crate::helper;
use pause::{DONE, FINISH_BLOCKING, PARK, YIELD};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::task::{Context, Waker};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

const LIMIT: Duration = Duration::from_secs(5);

#[test]
fn scheduler_early_wake_io_and_timer() {
    static EVENTS: OnceLock<Sender<(&str, i32)>> = OnceLock::new();
    static STREAMS: OnceLock<[UnixStream; 3]> = OnceLock::new();
    static START: OnceLock<Instant> = OnceLock::new();
    static STEP: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn reader(id: u64) -> i32 {
        let [quiet, input, _] = STREAMS.get().unwrap();
        match STEP.fetch_add(1, SeqCst) {
            0 => {
                pear_scheduler_wake(id);
                pear_scheduler_wake(id);
                PARK
            }
            1 => {
                let fds = [quiet.as_raw_fd(), input.as_raw_fd()];
                // SAFETY: The arrays and both nonblocking sockets live through the call.
                let ok = unsafe { pear_scheduler_wait(fds.as_ptr(), [1, 1].as_ptr(), 2, -1) };
                let _ = EVENTS.get().unwrap().send(("registered", ok));
                PARK
            }
            2 => {
                let mut input = input;
                let mut byte = [0];
                if input.read_exact(&mut byte).is_err() || byte != [42] {
                    return DONE;
                }
                let _ = START.set(Instant::now());
                // SAFETY: A timer-only wait borrows no arrays.
                let ok = unsafe { pear_scheduler_wait(std::ptr::null(), std::ptr::null(), 0, 10) };
                let _ = EVENTS.get().unwrap().send(("timer", ok));
                PARK
            }
            3 => {
                let fd = quiet.as_raw_fd();
                // SAFETY: The descriptor stays open through registration.
                let ok = unsafe { pear_scheduler_wait(&fd, &1, 1, -1) };
                let _ = EVENTS.get().unwrap().send(("waiting", ok));
                PARK
            }
            4 => YIELD,
            _ => DONE,
        }
    }

    extern "C" fn busy_writer(_: u64) -> i32 {
        static BUSY: OnceLock<Instant> = OnceLock::new();
        let start = BUSY.get_or_init(|| {
            let _ = (&STREAMS.get().unwrap()[2]).write_all(&[42]);
            Instant::now()
        });
        // Stay runnable until the other task processes both I/O and its timer.
        if STEP.load(SeqCst) >= 4 {
            return DONE;
        }
        if start.elapsed() >= LIMIT {
            let _ = EVENTS.get().unwrap().send(("reader starved", 0));
            return DONE;
        }
        YIELD
    }

    extern "C" fn finished(_: u64) {
        let _ = EVENTS.get().unwrap().send(("finished", 1));
    }

    let (quiet, _peer) = UnixStream::pair().unwrap();
    let (input, output) = UnixStream::pair().unwrap();
    quiet.set_nonblocking(true).unwrap();
    input.set_nonblocking(true).unwrap();
    output.set_nonblocking(true).unwrap();
    STREAMS.set([quiet, input, output]).unwrap();
    let (tx, rx) = mpsc::channel();
    EVENTS.set(tx).unwrap();
    let owner = pear_scheduler_acquire();
    let id = pear_scheduler_id();
    assert_eq!(
        pear_scheduler_start(owner, id, Some(reader), Some(finished)),
        1
    );
    assert_eq!(rx.recv_timeout(LIMIT).unwrap(), ("registered", 1));
    assert_eq!(
        pear_scheduler_start(
            owner,
            pear_scheduler_id(),
            Some(busy_writer),
            Some(finished)
        ),
        1
    );
    let mut finished = 0;
    while finished < 2 {
        let (event, status) = rx.recv_timeout(LIMIT).unwrap();
        assert_eq!(status, 1, "{event}");
        match event {
            "timer" => {}
            "waiting" => {
                assert!(START.get().unwrap().elapsed() >= Duration::from_millis(10));
                pear_scheduler_cancel(id);
            }
            "finished" => finished += 1,
            event => panic!("unexpected event: {event}"),
        }
    }
    pear_scheduler_shutdown(owner);
    assert_eq!(STEP.load(SeqCst), 6);
}

#[test]
fn scheduler_retries_rejected_wait_and_writes_to_the_original_socket() {
    static OUTPUT: OnceLock<UnixStream> = OnceLock::new();
    static STEP: AtomicUsize = AtomicUsize::new(0);
    static EVENTS: OnceLock<Sender<(&str, i32)>> = OnceLock::new();

    extern "C" fn writer(_: u64) -> i32 {
        let mut output = OUTPUT.get().unwrap();
        let fd = output.as_raw_fd();
        let step = STEP.fetch_add(1, SeqCst);
        if step == 0 {
            // A malformed second entry must not consume this pause.
            for (fds, masks) in [([fd, -1], [1, 1]), ([fd, fd], [1, 0])] {
                // SAFETY: Both arrays remain readable through registration.
                let status = unsafe { pear_scheduler_wait(fds.as_ptr(), masks.as_ptr(), 2, -1) };
                let _ = EVENTS.get().unwrap().send(("malformed", status));
            }
        } else {
            let _ = output.write_all(&[step as u8]);
        }
        if step == 2 {
            return DONE;
        }
        let interest = [2, 3][step];
        // SAFETY: The nonblocking socket stays open through both registrations.
        let status = unsafe { pear_scheduler_wait(&fd, &interest, 1, -1) };
        let _ = EVENTS.get().unwrap().send(("registered", status));
        let duplicate = pear_scheduler_block(Some(finish));
        let _ = EVENTS.get().unwrap().send(("duplicate", duplicate));
        PARK
    }
    extern "C" fn finish(_: u64) {
        let _ = EVENTS.get().unwrap().send(("finished", 1));
    }

    let (mut input, output) = UnixStream::pair().unwrap();
    output.set_nonblocking(true).unwrap();
    input.set_read_timeout(Some(LIMIT)).unwrap();
    OUTPUT.set(output).unwrap();
    let (tx, rx) = mpsc::channel();
    EVENTS.set(tx).unwrap();
    let program = pear_scheduler_acquire();
    let id = pear_scheduler_id();
    assert_eq!(pear_scheduler_start(program, id, Some(writer), None), 0);
    assert_eq!(pear_scheduler_thread(program, id, None, Some(finish)), 0);
    assert_eq!(
        pear_scheduler_start(program, id, Some(writer), Some(finish)),
        1
    );
    for _ in 0..2 {
        assert_eq!(rx.recv_timeout(LIMIT).unwrap(), ("malformed", 0));
    }
    for _ in 0..2 {
        assert_eq!(rx.recv_timeout(LIMIT).unwrap(), ("registered", 1));
        assert_eq!(rx.recv_timeout(LIMIT).unwrap(), ("duplicate", 0));
    }
    assert_eq!(rx.recv_timeout(LIMIT).unwrap(), ("finished", 1));
    pear_scheduler_shutdown(program);
    let mut bytes = [0; 2];
    input.read_exact(&mut bytes).unwrap();
    assert_eq!(bytes, [1, 2]);
}

#[test]
fn scheduler_worker_configuration_and_independent_program_shutdown() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::process::Command;

    // The worker setting is read only at pool creation. Isolate the process
    // rather than changing the environment of concurrently running tests.
    const CASE: &str = "PEAR_SCHEDULER_WORKER_CASE";
    let Some(case) = std::env::var_os(CASE) else {
        for workers in [OsStr::new("0"), OsStr::from_bytes(b"\xff"), OsStr::new("1")] {
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap()])
                .env("PEAR_WORKERS", workers)
                .env(CASE, workers)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        }
        return;
    };
    let first = pear_scheduler_acquire();
    if case != "1" {
        assert_eq!(first, 0);
        return;
    }
    assert_ne!(first, 0);
    static EVENTS: OnceLock<Sender<u64>> = OnceLock::new();
    static PARKED: AtomicBool = AtomicBool::new(false);
    extern "C" fn resume(id: u64) -> i32 {
        if PARKED.swap(true, SeqCst) {
            return DONE;
        }
        let _ = EVENTS.get().unwrap().send(id);
        PARK
    }
    extern "C" fn finish(id: u64) {
        let _ = EVENTS.get().unwrap().send(id);
    }

    let (tx, rx) = mpsc::channel();
    EVENTS.set(tx).unwrap();
    let second = pear_scheduler_acquire();
    let id = pear_scheduler_id();
    assert_eq!(
        pear_scheduler_start(second, id, Some(resume), Some(finish)),
        1
    );
    assert_eq!(rx.recv_timeout(LIMIT).unwrap(), id);
    let close = std::thread::spawn(move || {
        pear_scheduler_shutdown(first);
        EVENTS.get().unwrap().send(first).unwrap();
    });
    assert_eq!(rx.recv_timeout(LIMIT).unwrap(), first);
    close.join().unwrap();
    pear_scheduler_shutdown(first);
    let next = pear_scheduler_id();
    assert_eq!(
        pear_scheduler_start(first, next, Some(resume), Some(finish)),
        0
    );
    pear_scheduler_wake(id);
    assert_eq!(rx.recv_timeout(LIMIT).unwrap(), id);
    pear_scheduler_shutdown(second);
    pear_scheduler_cancel(id);
    assert_eq!(
        pear_scheduler_start(second, next, Some(resume), Some(finish)),
        0
    );
    let reopened = pear_scheduler_acquire();
    assert_eq!(
        pear_scheduler_start(reopened, next, Some(resume), Some(finish)),
        1
    );
    pear_scheduler_shutdown(reopened);
    assert_eq!(rx.recv_timeout(LIMIT).unwrap(), next);
}

#[test]
fn scheduler_cancellation_drains_work_before_finish() {
    static EVENTS: OnceLock<Sender<String>> = OnceLock::new();
    static RELEASE: OnceLock<Mutex<Receiver<()>>> = OnceLock::new();
    static STARTED: AtomicBool = AtomicBool::new(false);

    extern "C" fn work(_: u64) {
        let events = EVENTS.get().unwrap();
        let _ = events.send(std::thread::current().name().unwrap_or_default().into());
        if RELEASE
            .get()
            .unwrap()
            .lock()
            .unwrap()
            .recv_timeout(LIMIT)
            .is_ok()
        {
            let _ = events.send("released".into());
        }
    }

    extern "C" fn resume(id: u64) -> i32 {
        if STARTED.swap(true, SeqCst) {
            let name = std::thread::current().name().unwrap_or_default().to_owned();
            let _ = EVENTS.get().unwrap().send(name);
            return FINISH_BLOCKING;
        }
        let ok = pear_scheduler_block(Some(work));
        pear_scheduler_cancel(id);
        if ok == 1 { PARK } else { DONE }
    }

    extern "C" fn finish(_: u64) {
        let name = std::thread::current().name().unwrap_or_default().to_owned();
        let _ = EVENTS.get().unwrap().send(format!("finished on {name}"));
    }

    let (tx, rx) = mpsc::channel();
    EVENTS.set(tx).unwrap();
    let (release, gate) = mpsc::channel();
    RELEASE.set(Mutex::new(gate)).unwrap();
    let owner = pear_scheduler_acquire();
    let id = pear_scheduler_id();
    assert_eq!(
        pear_scheduler_start(owner, id, Some(resume), Some(finish)),
        1
    );
    assert_eq!(rx.recv_timeout(LIMIT).unwrap(), "pear-blocking");
    pear_scheduler_cancel(id);
    pear_scheduler_wake(id);
    assert_eq!(
        pear_scheduler_start(owner, id, Some(resume), Some(finish)),
        0
    );
    release.send(()).unwrap();
    pear_scheduler_shutdown(owner);
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        ["released", "pear-worker", "finished on pear-blocking"]
    );
}

#[test]
fn scheduler_joins_explicit_thread_before_finish() {
    static EXITED: AtomicBool = AtomicBool::new(false);
    static JOINED: OnceLock<Sender<(u64, bool)>> = OnceLock::new();
    static SECOND: OnceLock<(Sender<u64>, Mutex<Receiver<u64>>)> = OnceLock::new();
    struct Exit;
    impl Drop for Exit {
        fn drop(&mut self) {
            EXITED.store(true, SeqCst);
        }
    }
    thread_local! { static EXIT: Exit = const { Exit }; }
    extern "C" fn run(_: u64) {
        EXIT.with(|_| ());
    }
    extern "C" fn finish(id: u64) {
        let helper = std::thread::current().name() == Some("pear-blocking");
        let joined = JOINED.get().unwrap();
        let _ = joined.send((id, EXITED.load(SeqCst) && helper));
        // A destructor can wait for another thread. It must not keep the join slot.
        if let Ok(next) = SECOND.get().unwrap().1.lock().unwrap().recv_timeout(LIMIT) {
            let _ = joined.send((next, true));
        }
    }
    extern "C" fn release(id: u64) {
        let _ = SECOND.get().unwrap().0.send(id);
    }
    let (tx, rx) = mpsc::channel();
    JOINED.set(tx).unwrap();
    let (tx, gate) = mpsc::channel();
    SECOND.set((tx, Mutex::new(gate))).unwrap();
    let owner = pear_scheduler_acquire();
    let first = pear_scheduler_id();
    let second = pear_scheduler_id();
    assert_eq!(
        pear_scheduler_thread(owner, first, Some(run), Some(finish)),
        1
    );
    assert_eq!(rx.recv_timeout(LIMIT).unwrap(), (first, true));
    assert_eq!(
        pear_scheduler_thread(owner, second, Some(run), Some(release)),
        1
    );
    pear_scheduler_shutdown(owner);
    assert_eq!(rx.try_recv().unwrap(), (second, true));
}

#[test]
fn scheduler_admission_during_handoff_waits_for_the_callback() {
    static START: OnceLock<Sender<(u64, i32)>> = OnceLock::new();
    static RELEASE: OnceLock<Mutex<Receiver<()>>> = OnceLock::new();
    const SIBLING: u64 = u64::MAX;
    const OWNER: u64 = SIBLING - 1;
    const CHILD: u64 = OWNER - 1;

    extern "C" fn work(id: u64) {
        if id == OWNER {
            let ticket = pear_scheduler_prepare_wait(std::ptr::null_mut(), Some(child));
            pear_scheduler_help(ticket);
        }
        let _ = START
            .get()
            .unwrap()
            .send((id, pear_scheduler_stack_available()));
        if id == OWNER {
            let _ = RELEASE.get().unwrap().lock().unwrap().recv_timeout(LIMIT);
        }
    }
    extern "C" fn needed(_: *mut c_void, id: u64) -> i32 {
        (id == OWNER).into()
    }
    extern "C" fn child(_: *mut c_void, id: u64) -> i32 {
        (id == CHILD).into()
    }
    extern "C" fn resume(_: u64) -> i32 {
        FINISH_BLOCKING
    }
    extern "C" fn waiter(_: u64) {
        // A completion can arrive after the predicate check but before parking.
        let ticket = pear_scheduler_prepare_wait(std::ptr::null_mut(), None);
        pear_scheduler_notify();
        pear_scheduler_help(ticket);
        let ticket = pear_scheduler_prepare_wait(std::ptr::null_mut(), Some(needed));
        pear_scheduler_help(ticket);
    }

    let (tx, started) = mpsc::channel();
    START.set(tx).unwrap();
    let (release, rx) = mpsc::channel();
    RELEASE.set(Mutex::new(rx)).unwrap();
    let helpers = Semaphore::new(0);
    let mut sibling = pin!(helper::run(&helpers, SIBLING, work));
    let mut owner = pin!(helper::run(&helpers, OWNER, work));
    let mut child_job = pin!(helper::run(&helpers, CHILD, work));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(sibling.as_mut().poll(&mut cx).is_pending());
    assert!(owner.as_mut().poll(&mut cx).is_pending());
    assert!(child_job.as_mut().poll(&mut cx).is_pending());
    let program = pear_scheduler_acquire();
    let id = pear_scheduler_id();
    assert_eq!(
        pear_scheduler_start(program, id, Some(resume), Some(waiter)),
        1
    );
    assert_eq!(started.recv_timeout(LIMIT).unwrap(), (CHILD, 1));
    assert_eq!(started.recv_timeout(LIMIT).unwrap(), (OWNER, 1));
    assert!(child_job.as_mut().poll(&mut cx).is_ready());

    // Normal admission races the handoff. Only the unrelated sibling can run.
    helpers.add_permits(2);
    assert!(owner.as_mut().poll(&mut cx).is_pending());
    assert!(helpers.try_acquire().is_ok());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(sibling);
    assert_eq!(started.recv_timeout(LIMIT).unwrap(), (SIBLING, 1));
    release.send(()).unwrap();
    pear_scheduler_shutdown(program);
    assert!(owner.as_mut().poll(&mut cx).is_ready());
}
