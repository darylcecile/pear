use super::{Callback, Entry, Resume, pause};
use std::ffi::c_void;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{Interest, unix::AsyncFd};

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

// Only the library exports the C ABI. Keep the test harness's symbols
// distinct so LLVM can attribute calls when it reads both objects.
#[cfg_attr(not(test), unsafe(no_mangle))]
pub(super) extern "C" fn pear_scheduler_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    if id == 0 {
        super::fatal("task ID space exhausted");
    }
    id
}

#[cfg_attr(not(test), unsafe(no_mangle))]
extern "C" fn pear_scheduler_acquire() -> u64 {
    super::acquire().unwrap_or(0)
}

#[cfg_attr(not(test), unsafe(no_mangle))]
extern "C" fn pear_scheduler_shutdown(owner: u64) {
    super::shutdown(owner);
}

#[cfg_attr(not(test), unsafe(no_mangle))]
extern "C" fn pear_scheduler_start(
    owner: u64,
    id: u64,
    resume: Option<Resume>,
    finish: Option<Callback>,
) -> i32 {
    let (Some(resume), Some(finish)) = (resume, finish) else {
        return 0;
    };
    super::start(owner, id, Entry::Task(resume), finish)
        .is_some()
        .into()
}

#[cfg_attr(not(test), unsafe(no_mangle))]
extern "C" fn pear_scheduler_thread(
    owner: u64,
    id: u64,
    run: Option<Callback>,
    finish: Option<Callback>,
) -> i32 {
    let (Some(run), Some(finish)) = (run, finish) else {
        return 0;
    };
    super::start(owner, id, Entry::Thread(run), finish)
        .is_some()
        .into()
}

#[cfg_attr(not(test), unsafe(no_mangle))]
extern "C" fn pear_scheduler_wake(id: u64) {
    super::wake(id);
}

#[cfg_attr(not(test), unsafe(no_mangle))]
extern "C" fn pear_scheduler_cancel(id: u64) {
    // C records cancellation before notifying us. It must still run cleanup.
    super::wake(id);
}

#[cfg_attr(not(test), unsafe(no_mangle))]
extern "C" fn pear_scheduler_stack_available() -> i32 {
    super::helper::stack_available().into()
}

#[cfg_attr(not(test), unsafe(no_mangle))]
extern "C" fn pear_scheduler_prepare_wait(
    context: *mut c_void,
    eligible: Option<extern "C" fn(*mut c_void, u64) -> i32>,
) -> u64 {
    // The predicate and its context are borrowed only under C's task mutex.
    super::helper::prepare_wait(|id| eligible.is_some_and(|check| check(context, id) != 0))
}

#[cfg_attr(not(test), unsafe(no_mangle))]
extern "C" fn pear_scheduler_help(version: u64) {
    super::helper::help(version);
}

#[cfg_attr(not(test), unsafe(no_mangle))]
extern "C" fn pear_scheduler_notify() {
    super::helper::notify();
}

#[cfg_attr(not(test), unsafe(no_mangle))]
extern "C" fn pear_scheduler_block(work: Option<Callback>) -> i32 {
    work.is_some_and(|work| pause::register(|| Some(pause::Registration::Blocking(work))))
        .into()
}

fn socket(fd: BorrowedFd<'_>, mask: i32) -> Option<(AsyncFd<OwnedFd>, Interest)> {
    let interest = match mask {
        1 => Interest::READABLE,
        2 => Interest::WRITABLE,
        3 => Interest::READABLE | Interest::WRITABLE,
        _ => return None,
    };
    let owned = fd.try_clone_to_owned().ok()?;
    // SAFETY: The reactor owns its private duplicate until deregistration,
    // independent of when C closes or reuses the original descriptor.
    let socket = unsafe { AsyncFd::register_with_interest(owned, interest) }.ok()?;
    Some((socket, interest))
}

/// # Safety
/// C provides two readable arrays of `count` ints and keeps the descriptors
/// open through this call. Only C performs I/O, which must not block a worker.
#[cfg_attr(not(test), unsafe(no_mangle))]
unsafe extern "C" fn pear_scheduler_wait(
    fds: *const i32,
    events: *const i32,
    count: usize,
    timeout_ms: i64,
) -> i32 {
    pause::register(|| {
        let mut wait = pause::Wait::new(timeout_ms)?;
        if count != 0 {
            if fds.is_null() || events.is_null() || count > isize::MAX as usize / size_of::<i32>() {
                return None;
            }
            // SAFETY: Both arrays are borrowed only during this registration.
            let fds = unsafe { std::slice::from_raw_parts(fds, count) };
            let events = unsafe { std::slice::from_raw_parts(events, count) };
            for (&fd, &mask) in fds.iter().zip(events) {
                if fd < 0 {
                    return None;
                }
                // SAFETY: The C owner keeps fd open during duplication.
                let fd = unsafe { BorrowedFd::borrow_raw(fd) };
                wait.sockets.push(socket(fd, mask)?);
            }
        }
        Some(pause::Registration::Io(wait))
    })
    .into()
}
