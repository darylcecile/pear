#ifndef PEAR_TASK_H
#define PEAR_TASK_H

#include "pear_runtime.h"

#ifdef __cplusplus
extern "C" {
#endif

/* Private compiler ABI. Register the ordinary function and modes first.
 * A NULL resume marks a lazy entry: the resolver returns a registration
 * function for "$async:<name>". Unmarked entries are synchronous leaves.
 *
 * Each invocation gets zeroed, stable, maximally aligned storage. The first
 * resume consumes take parameters. On pending, preserve the continuation in
 * that storage and return 0. On completion (including cancellation), unwind
 * owners and return 1 with an owned result or NULL on context failure.
 * Optional release runs once before the runtime frees the storage. */
typedef int (*PearResume)(PearContext *, void *, size_t, PearValue *const *, PearValue **);
typedef void (*PearRelease)(PearContext *, void *);
void pear_register_async(PearContext *context, const char *name, size_t frame_size,
                         PearResume resume, PearRelease release);

/* As for spawn, but an Err remains an outcome until observed or group exit. */
PearValue *pear_async(PearContext *context, PearTaskGroup *group, const char *name,
                      size_t argc, PearValue *const *argv);
PearValue *pear_async_invoke(PearContext *context, PearTaskGroup *group, const PearValue *function,
                             size_t argc, PearValue *const *argv);

/* Poll again at the same site after returning pending. Do not re-evaluate
 * arguments. Keep names, schemas and loaned values valid through completion.
 * The runtime copies pointer arrays that must survive a pause. A child call
 * takes ownership on its first poll only. Child frames do not use C recursion. */
int pear_poll_call(PearContext *context, const char *name, size_t argc, PearValue *const *argv, PearValue **out);
int pear_poll_invoke(PearContext *context, const PearValue *function, size_t argc, PearValue *const *argv, PearValue **out);
int pear_poll_builtin(PearContext *context, const char *name, size_t argc, PearValue *const *argv, PearValue **out);
int pear_poll_effect_call(PearContext *context, const char *effect, const char *operation,
                          size_t argc, PearValue *const *argv, PearValue **out);
int pear_poll_effect_call_typed(PearContext *context, const char *effect, const char *operation,
                                size_t argc, PearValue *const *argv, const PearType *type, PearValue **out);
int pear_poll_effect_call_owned(PearContext *context, const char *effect, const char *operation,
                                size_t argc, PearValue *const *argv, const char *modes,
                                const PearType *type, PearValue **out);
int pear_poll_scope_leave(PearContext *context, PearTaskGroup *group, PearValue **out);
int pear_poll_await(PearContext *context, PearValue *handle, PearValue **out);
int pear_poll_await_take(PearContext *context, PearValue *handle, PearValue **out);
int pear_poll_drop(PearContext *context, PearValue *owned);
int pear_poll_frame_free(PearContext *context, PearFrame *frame);
int pear_poll_assign(PearContext *, PearValue *, const PearValue *);
int pear_poll_assign_owned(PearContext *, PearValue *, PearValue *);
int pear_poll_set_field(PearContext *, PearValue *, const char *, const PearValue *);
int pear_poll_set_field_owned(PearContext *, PearValue *, const char *, PearValue *);
int pear_poll_set_index(PearContext *, PearValue *, const PearValue *, const PearValue *);
int pear_poll_set_index_owned(PearContext *, PearValue *, const PearValue *, PearValue *);
struct PearScalar;
int pear_poll_set_index_at(PearContext *, PearValue *, const struct PearScalar *, PearValue *);
int pear_poll_global_set(PearContext *, const char *, PearValue *);
int pear_poll_end_provide(PearContext *, PearProviderScope *);
int pear_poll_scope_fail(PearContext *, PearTaskGroup *, PearValue *);
/* Return pending when this returns 0. No additional wait is necessary. */
int pear_budget(PearContext *context);

#ifdef __cplusplus
}
#endif
#endif
