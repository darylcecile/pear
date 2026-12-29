#ifndef PEAR_SCHEDULER_H
#define PEAR_SCHEDULER_H

#include <stdint.h>
#include <stddef.h>

/* The scheduler owns one task reference from successful start through finish.
 * IDs are unique across programs. Never pass a borrowed C address as an ID.
 * After group exit the owner calls shutdown outside scheduler callbacks.
 * It drains all callbacks before that program's code may be unloaded. */
uint64_t pear_scheduler_acquire(void);
uint64_t pear_scheduler_id(void);
void pear_scheduler_shutdown(uint64_t owner);
/* FINISH_BLOCKING moves final release of linear outcomes to a helper. */
enum { PEAR_DONE, PEAR_YIELD, PEAR_PARK, PEAR_FINISH_BLOCKING };
int pear_scheduler_start(uint64_t owner, uint64_t id, int (*resume)(uint64_t), void (*finish)(uint64_t));
/* Only for an explicit OS thread started by a lightweight task. The scheduler
 * runs finish after it joins the thread off the worker pool. */
int pear_scheduler_thread(uint64_t owner, uint64_t id, void (*run)(uint64_t), void (*finish)(uint64_t));
void pear_scheduler_wake(uint64_t id);
void pear_scheduler_cancel(uint64_t id);

/* Register during resume, then return PARK. One registration per pause.
 * Keep both arrays and nonblocking, open descriptors valid through the call.
 * The scheduler copies descriptors and masks (1 read, 2 write). A negative
 * timeout disables the timer. A successful block runs work exactly once,
 * even on cancellation, and never overlaps resume or finish for this ID. */
int pear_scheduler_wait(const int *fds, const int *events, size_t count, int64_t timeout_ms);
int pear_scheduler_block(void (*work)(uint64_t));

/* A synchronous callback can join children that need the same bounded
 * helpers. Prepare while holding the condition mutex. A nonzero ticket
 * lets this helper run pending work or wait for a change with the mutex
 * released. The scheduler borrows the predicate and context only during
 * prepare. Notify under the mutex before a waiter can miss a change. */
uint64_t pear_scheduler_prepare_wait(void *context, int (*eligible)(void *, uint64_t));
void pear_scheduler_help(uint64_t ticket);
void pear_scheduler_notify(void);
/* Refuse new work before a synchronous helper exhausts its stack. Never
 * stop serving jobs already admitted: their owners must still join them. */
int pear_scheduler_stack_available(void);

#endif
