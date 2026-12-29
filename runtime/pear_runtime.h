#ifndef PEAR_RUNTIME_H
#define PEAR_RUNTIME_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define PEAR_ABI_VERSION 1

typedef struct PearValue PearValue;
typedef struct PearContext PearContext;
typedef struct PearFrame PearFrame;
typedef struct PearTaskGroup PearTaskGroup;
typedef struct PearProviderScope PearProviderScope;

typedef enum PearTag {
    PEAR_UNIT, PEAR_BOOL, PEAR_INT, PEAR_NAT, PEAR_FLOAT, PEAR_STRING,
    PEAR_BYTES, PEAR_TUPLE, PEAR_LIST, PEAR_MAP, PEAR_SET, PEAR_OBJECT,
    PEAR_RESULT, PEAR_TASK, PEAR_RESOURCE, PEAR_FUNCTION,
    PEAR_JSON_CURSOR = 18 /* 16 and 17 are schema-only kinds. */
} PearTag;

/* Arguments are borrowed unless the registered signature marks one as take.
 * Functions return a new owner. A take argument belongs to the callee. */
typedef PearValue *(*PearFunction)(
    PearContext *context, size_t argc, PearValue *const *argv);
typedef PearFunction (*PearResolver)(
    PearContext *context, const char *name, void *userdata);
typedef void (*PearDestructor)(PearContext *context, PearValue *value);

typedef enum PearTypeKind {
    PEAR_TYPE_UNIT = PEAR_UNIT,
    PEAR_TYPE_BOOL = PEAR_BOOL,
    PEAR_TYPE_INT = PEAR_INT,
    PEAR_TYPE_NAT = PEAR_NAT,
    PEAR_TYPE_FLOAT = PEAR_FLOAT,
    PEAR_TYPE_STRING = PEAR_STRING,
    PEAR_TYPE_BYTES = PEAR_BYTES,
    PEAR_TYPE_TUPLE = PEAR_TUPLE,
    PEAR_TYPE_LIST = PEAR_LIST,
    PEAR_TYPE_MAP = PEAR_MAP,
    PEAR_TYPE_SET = PEAR_SET,
    PEAR_TYPE_OBJECT = PEAR_OBJECT,
    PEAR_TYPE_RESULT = PEAR_RESULT,
    PEAR_TYPE_TASK = PEAR_TASK,
    PEAR_TYPE_RESOURCE = PEAR_RESOURCE,
    PEAR_TYPE_FUNCTION = PEAR_FUNCTION,
    PEAR_TYPE_UNION = 16,
    PEAR_TYPE_REFINEMENT = 17,
    PEAR_TYPE_JSON_CURSOR = PEAR_JSON_CURSOR
} PearTypeKind;

/* Immutable checked call-site schema, alive through the complete call.
 * Children: primitives=0, list/set/refinement=1, map/result=2, tuple/object=count,
 * union=alternatives; a named union replays as its first match. Object
 * field_names align with children; name is canonical.
 * Refinement callbacks borrow one base value and return an owned Bool. */
typedef struct PearType {
    PearTypeKind kind;
    const char *name;
    size_t count;
    const struct PearType *const *children;
    const char *const *field_names;
    PearFunction refinement_check;
    PearDestructor destructor;
} PearType;

PearContext *pear_context_new(void);
/* Copies UTF-8 arguments (excluding the program name) for this context and
 * its child tasks. Invalid input sets a context failure before execution. */
PearContext *pear_context_new_with_args(size_t count, const char *const *args);
void pear_context_free(PearContext *context);
int pear_context_failed(const PearContext *context);
int pear_exit_code(const PearContext *context);
/* For a live context this buffer has a stable address until pear_context_free.
 * Compiled guards read its first byte: nonzero means pear_context_failed. */
const char *pear_context_error(const PearContext *context);
void pear_fail(PearContext *context, const char *message);
int pear_start_failure(void);
int pear_finish(PearContext *context, PearValue *owned_result, int *failed);
/* Output streams are context-local and inherited by child tasks. NULL uses the
 * standard stream. Owned files close after task joins and global destruction.
 * An open failure preserves both previous streams and records context failure. */
void pear_set_output(PearContext *context, const char *stdout_path, const char *stderr_path);
void pear_report_error(PearContext *context, const PearValue *borrowed_payload);
/* Record actual effect calls using version-1 Replay JSON. end is an idempotent
 * terminal finalizer, also without capture: after scopes join it drains globals
 * with recording active, then flushes/closes recording. Context stays inspectable
 * for destructor, serialization and save failures. No user code follows end. */
void pear_record_begin(PearContext *context, const char *path);
void pear_record_end(PearContext *context);
void pear_set_resolver(PearContext *context, PearResolver resolver, void *userdata);
void pear_register(PearContext *context, const char *name,
                   PearFunction function, const char *parameter_modes);
/* Mark after registration when a returned Result is data, not a failure. */
void pear_register_infallible(PearContext *context, const char *name);
PearValue *pear_call(PearContext *context, const char *name,
                     size_t argc, PearValue *const *argv);
/* A closure consumes its captures; invoke borrows them and prepends them to
 * the explicit arguments of the registered compiled function. */
PearValue *pear_function(PearContext *context, const char *name,
                         size_t capture_count, PearValue *const *owned_captures);
/* Snapshot copyable captures; loan noncopyable captures through the closure's
 * last use (and task join). Dropping the closure never drops loaned captures. */
PearValue *pear_function_borrowed(PearContext *context, const char *name,
                                 size_t capture_count, PearValue *const *borrowed_captures);
PearValue *pear_invoke(PearContext *context, const PearValue *function,
                       size_t argc, PearValue *const *argv);
int pear_function_infallible(PearContext *context, const PearValue *function);
/* Globals are owned by the context. set consumes an owner, get borrows its
 * stable cell, and take removes the binding and returns its owner. */
void pear_global_set(PearContext *context, const char *name, PearValue *owned_value);
/* Borrow slots preserve alias identity and never drop their targets. take
 * rejects a borrow slot. The checker ensures the owner outlives each alias. */
void pear_global_borrow(PearContext *context, const char *name, PearValue *borrowed);
PearValue *pear_global(PearContext *context, const char *name);
PearValue *pear_global_take(PearContext *context, const char *name);

/* Frames own only values explicitly tracked in them. They are deterministic
 * cleanup lists, not tracing collectors. take detaches before transfer. */
PearFrame *pear_frame_new(PearContext *context);
PearValue *pear_frame_track(PearFrame *frame, PearValue *owned);
PearValue *pear_frame_take(PearFrame *frame, PearValue *owned);
void pear_frame_free(PearFrame *frame);
PearValue *pear_clone(PearContext *context, const PearValue *value);
/* False for destructor-bearing/linear values, recursively through containers.
 * Deliberately shared runtime resources retain their documented copy policy. */
int pear_is_copyable(const PearValue *value);
void pear_drop(PearContext *context, PearValue *owned);
PearTag pear_tag(const PearValue *value);
/* Clone first, destroy the old payload, then replace it without changing the
 * destination address. A frozen destination is an error and stays unchanged. */
void pear_assign(PearContext *context, PearValue *destination, const PearValue *replacement);
/* _owned constructors/installers consume every supplied owner, also on error.
 * They move payload identity; callers detach values from their previous frames. */
void pear_assign_owned(PearContext *context, PearValue *destination, PearValue *owned_replacement);

PearValue *pear_unit(void);
PearValue *pear_bool(int value);
PearValue *pear_int(int64_t value);
PearValue *pear_nat(uint64_t value);
PearValue *pear_float(double value);
PearValue *pear_string(const char *data, size_t length);
PearValue *pear_bytes(const uint8_t *data, size_t length);
int pear_as_bool(PearContext *context, const PearValue *value);
int64_t pear_as_int(PearContext *context, const PearValue *value);
uint64_t pear_as_nat(PearContext *context, const PearValue *value);
double pear_as_float(PearContext *context, const PearValue *value);
const char *pear_as_string(PearContext *context, const PearValue *value, size_t *length);
size_t pear_length(PearContext *context, const PearValue *value);
int pear_equal(const PearValue *left, const PearValue *right);
PearValue *pear_unary(PearContext *context, const char *operator_name, const PearValue *value);
PearValue *pear_binary(PearContext *context, const char *operator_name,
                       const PearValue *left, const PearValue *right);

/* Container constructors clone borrowed items. get/index borrow until mutation
 * or destruction; codegen clones when it needs an independent owner. */
PearValue *pear_sequence(PearContext *context, PearTag tag, size_t count,
                         PearValue *const *items);
PearValue *pear_sequence_owned(PearContext *context, PearTag tag, size_t count,
                               PearValue *const *owned_items);
PearValue *pear_map(PearContext *context, size_t count,
                    PearValue *const *keys, PearValue *const *values);
PearValue *pear_map_owned(PearContext *context, size_t count,
                         PearValue *const *owned_keys, PearValue *const *owned_values);
const PearValue *pear_index(PearContext *context, const PearValue *value,
                            const PearValue *index);
PearValue *pear_index_take(PearContext *context, PearValue *container,
                           const PearValue *index);
void pear_set_index(PearContext *context, PearValue *value,
                    const PearValue *index, const PearValue *replacement);
void pear_set_index_owned(PearContext *context, PearValue *value,
                          const PearValue *index, PearValue *owned_replacement);
PearValue *pear_object(PearContext *context, const char *class_name,
                       size_t count, const char *const *names,
                       PearValue *const *values, PearDestructor destructor);
PearValue *pear_object_owned(PearContext *context, const char *class_name,
                             size_t count, const char *const *names,
                             PearValue *const *owned_values, PearDestructor destructor);
const char *pear_class_name(PearContext *context, const PearValue *value);
const PearValue *pear_field(PearContext *context, const PearValue *value, const char *name);
PearValue *pear_field_take(PearContext *context, PearValue *value, const char *name);
void pear_set_field(PearContext *context, PearValue *value,
                    const char *name, const PearValue *replacement);
void pear_set_field_owned(PearContext *context, PearValue *value,
                          const char *name, PearValue *owned_replacement);
void pear_freeze(PearValue *value);
PearValue *pear_with(PearContext *context, const PearValue *value,
                     size_t count, const char *const *names, PearValue *const *values);

/* Results consume payload. unwrap borrows it, including the Err payload. */
PearValue *pear_result(int ok, PearValue *owned_payload);
int pear_result_is_ok(PearContext *context, const PearValue *result);
const PearValue *pear_result_value(PearContext *context, const PearValue *result);
/* Detach the payload; the empty wrapper remains tracked and safe to drop.
 * A second extraction fails instead of manufacturing another owner. */
PearValue *pear_result_take(PearContext *context, PearValue *result);

/* Builtins are runtime operations, never user-program interpretation.
 * Names are canonical (for example std.maths.sqrt). Effect operations instead
 * use pear_effect_call(context, "std.files.Files", "read", argc, argv). */
PearValue *pear_builtin(PearContext *context, const char *name,
                        size_t argc, PearValue *const *argv);
PearProviderScope *pear_provide(PearContext *context, const char *effect,
                                const PearValue *provider);
void pear_end_provide(PearContext *context, PearProviderScope *scope);
PearValue *pear_effect_call(PearContext *context, const char *effect,
                            const char *operation, size_t argc, PearValue *const *argv);
/* Decode Replay against the full concrete checked T/Result schema before
 * returning. Validate live outcomes without cloning identity. Invalid/missing
 * schemas and mismatches fail context, release invalid owners, and return NULL.
 * No replay/recorder mutex may remain held during native predicate callbacks. */
PearValue *pear_effect_call_typed(PearContext *context, const char *effect,
                                  const char *operation, size_t argc,
                                  PearValue *const *argv, const PearType *result_type);
/* One mode per explicit argument. Consume each 't' even on Replay or failure. */
PearValue *pear_effect_call_owned(PearContext *context, const char *effect,
                                  const char *operation, size_t argc, PearValue *const *argv,
                                  const char *modes, const PearType *result_type);

/* Spawn copies provider context and copyable read-only arguments. Noncopyable
 * read arguments are loans through join. Mut captures must be disjoint;
 * take arguments transfer. leave always joins all tasks.
 * Cancellation is cooperative at runtime calls and compiler loop back-edges. */
PearTaskGroup *pear_scope_enter(PearContext *context);
PearValue *pear_spawn(PearContext *context, PearTaskGroup *group,
                      const char *function_name, size_t argc, PearValue *const *argv);
/* Copyable captures are snapshots; noncopyable ref captures are loans through
 * join. Explicit modes follow capture parameters in the compiled signature. */
PearValue *pear_spawn_invoke(PearContext *context, PearTaskGroup *group,
                             const PearValue *function, size_t argc,
                             PearValue *const *argv);
/* A callback can have fewer errors than its declared type. Mark the fresh
 * task before sharing it so await adds an outer Ok only when necessary. */
void pear_task_widen(PearContext *context, PearValue *task);
PearValue *pear_await(PearContext *context, PearValue *task);
/* Move an outcome once without consuming its task handle. pear_await may clone
 * copyable outcomes, but must also move a noncopyable outcome at most once. */
PearValue *pear_await_take(PearContext *context, PearValue *task);
/* Consume a full body Err result before joining. Under the group lock the first
 * recorded failure wins and requests cancellation. Retain payload identity,
 * never deep-clone it; later errors release once. No new task may run after
 * failure. scope_leave returns the recorded failure, ahead of pending errors. */
void pear_scope_fail(PearContext *context, PearTaskGroup *group, PearValue *owned_error_result);
PearValue *pear_scope_leave(PearContext *context, PearTaskGroup *group);
int pear_cancelled(PearContext *context);

#include "pear_task.h"

#ifdef __cplusplus
}
#endif
#endif
