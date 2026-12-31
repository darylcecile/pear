#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#define _POSIX_C_SOURCE 200809L
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif
#ifndef _DEFAULT_SOURCE
#define _DEFAULT_SOURCE
#endif
#include "pear_runtime.h"
#include "pear_scalar.h"
#if defined(PEAR_ASYNC)
#include "pear_scheduler.h"
#if defined(__wasm__)
#include <wasi/api.h>
#endif
#endif
#include <errno.h>
#include <float.h>
#include <inttypes.h>
#include <limits.h>
#include <math.h>
#include <stdatomic.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#if defined(__APPLE__)
#include <sys/random.h>
#endif

#if !defined(__wasm__)
#include "pear_native.h"
#include <dlfcn.h>
#include <arpa/inet.h>
#include <curl/curl.h>
#include <dirent.h>
#include <netdb.h>
#include <openssl/crypto.h>
#include <openssl/evp.h>
#include <openssl/hmac.h>
#include <openssl/rand.h>
#include <poll.h>
#include <pthread.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <termios.h>
typedef pthread_mutex_t Mutex;
typedef pthread_cond_t Cond;
static void mutex_init(Mutex *m) { pthread_mutex_init(m, NULL); }
static void mutex_lock(Mutex *m) { pthread_mutex_lock(m); }
static void mutex_unlock(Mutex *m) { pthread_mutex_unlock(m); }
static void mutex_free(Mutex *m) { pthread_mutex_destroy(m); }
#else
typedef unsigned Mutex;
typedef unsigned Cond;
static void mutex_init(Mutex *m) { *m = 0; }
static void mutex_lock(Mutex *m) { (void)m; }
static void mutex_unlock(Mutex *m) { (void)m; }
static void mutex_free(Mutex *m) { (void)m; }
#endif

#ifdef PEAR_DESKTOP
#include "desktop/window.h"
#endif

typedef struct Resource Resource;
typedef struct Task Task;
typedef struct Call Call;
typedef struct Waiter Waiter;
/* A compiled program links only the builtin families it can name. See lower/reach.rs. */
enum {
    FAMILY_CLI = 1 << 0, FAMILY_NATIVE = 1 << 1, FAMILY_PROCESS = 1 << 2, FAMILY_TERMINAL = 1 << 3, FAMILY_FILES = 1 << 4,
    FAMILY_UNICODE = 1 << 5, FAMILY_SECRET = 1 << 6, FAMILY_ENV = 1 << 7, FAMILY_BUILDER = 1 << 8, FAMILY_JSON = 1 << 9,
    FAMILY_STREAM = 1 << 10, FAMILY_STRING = 1 << 11, FAMILY_CONVERT = 1 << 12, FAMILY_MATHS = 1 << 13, FAMILY_DATA = 1 << 14,
    FAMILY_REGEX = 1 << 15, FAMILY_TEMPORAL = 1 << 16, FAMILY_NET = 1 << 17, FAMILY_CRYPTO = 1 << 18, FAMILY_CONCURRENCY = 1 << 19,
    FAMILY_DATA_REMOVE = 1 << 20
};
#ifndef PEAR_FAMILIES
#define PEAR_FAMILIES (~0)
#endif
#define USES(family) ((PEAR_FAMILIES) & FAMILY_##family)

typedef struct Entry Entry;
typedef struct Shared Shared;
typedef struct Global Global;

/* Shared by every clone of a String or Bytes value. The bytes never change
   once a second value can reach them. */
typedef struct Text {
    atomic_size_t references;
    _Atomic(PearValue *) characters;
    char bytes[];
} Text;
/* Open-addressed positions for the keys of a larger map. A stored position is
   one too high, so that zero means an empty slot. */
typedef struct Slot { uint32_t hash, position; } Slot;
typedef struct Index { size_t mask; Slot slots[]; } Index;
/* Class and field names, shared by every clone of an object. */
typedef struct Shape {
    atomic_size_t references;
    char *name;
    char *names[];
} Shape;

struct PearValue {
    atomic_size_t references;
    PearTag tag;
    unsigned frozen;
    union {
        int boolean;
        int64_t integer;
        uint64_t natural;
        double floating;
        /* storage is NULL for static text of at most one byte, and for the
           characters pear_index lends out, whose bytes are in scalar. */
        struct { char *bytes; size_t size, count; Text *storage; char scalar[8]; unsigned partial; } text;
        struct { PearValue **items, **keys; size_t count, capacity; Index *index; } sequence;
        struct {
            char *name;
            char **names;
            PearValue **fields;
            size_t count;
            PearDestructor destructor;
            Shared *owner_shared;
        } object;
        struct { int ok; PearValue *value; } result;
        struct { uint64_t identity, generation; size_t node; } cursor;
        struct { char *name; PearValue **captures; unsigned char *borrowed; size_t count; } function;
        Resource *resource;
        Task *task;
    } as;
};
typedef struct {
    PearValue value;
    PearValue *fields[];
} Object;
struct Entry {
    char *name, *modes;
    PearFunction function;
    int resolving, infallible;
#if defined(PEAR_ASYNC)
    size_t frame_size;
    PearResume resume;
    PearRelease release;
    int lazy_resume;
#endif
    Entry *next, *chain;
};
enum { ENTRY_BUCKETS = 512 };
struct Global { char *name; PearValue *value; int borrowed; Global *next; };
struct Shared {
    atomic_size_t references;
#if defined(PEAR_ASYNC) && !defined(__wasm__)
    uint64_t scheduler;
#endif
    Mutex mutex;
    /* Stream writes may block. They must not stall the globals or resolver. */
    Mutex output_mutex, recording_mutex;
    atomic_int recording_active;
    Cond resolved;
    Entry *entries, *entry_buckets[ENTRY_BUCKETS];
    Global *globals;
    PearValue **arguments;
    size_t argument_count;
    PearResolver resolver;
    void *resolver_data;
    FILE *output, *errors;
    FILE *recording;
    size_t recorded_calls;
    char recording_error[160];
#ifdef PEAR_DESKTOP
    PearWindow *deferred_windows;
#endif
#ifdef PEAR_UI
    struct UiWindow *deferred_ui, *painter;
    int ui_busy;
#endif
#if defined(PEAR_DESKTOP) || defined(PEAR_UI)
    pthread_t main_thread;
#endif
};
struct PearProviderScope {
    char *effect;
    PearValue *provider;
    PearProviderScope *previous;
};
#if !defined(__wasm__)
enum { NATIVE_NAME_SIZE = 64 };
typedef struct NativeLibrary {
    char name[NATIVE_NAME_SIZE];
    void *handle;
    PearNativeCall *call;
    struct NativeLibrary *next;
} NativeLibrary;
#endif
struct PearContext {
    Shared *shared;
    char error[512];
    PearProviderScope *providers;
    PearTaskGroup *groups;
    PearTaskGroup *parent_group;
    Resource *locks;
#if defined(PEAR_ASYNC)
    Task *task;
    Call *call;
    void *wait_data;
#endif
    PearContext *batch_parent;
    atomic_int *batch_cancel;
    unsigned batch_isolated;
    unsigned explicit_copy;
    unsigned cleanup_depth;
    unsigned cancellation_fault;
    int primary;
    int exit_code;
    char *input;
    size_t input_start, input_end, input_capacity;
    PearFrame *spare_frame;
#if !defined(__wasm__)
    NativeLibrary *libraries;
#if defined(PEAR_ASYNC)
    PearContext *wait_next;
#endif
#endif
};
struct PearFrame {
    PearContext *context;
    PearValue **values;
    size_t count, capacity;
    PearValue *local[8];
};
enum ResourceKind { RESOURCE_BATCH_POOL, RESOURCE_REPLAY, RESOURCE_ITERATOR, RESOURCE_LOCK, RESOURCE_SOCKET, RESOURCE_REGEX, RESOURCE_WINDOW,
    RESOURCE_PACKED_INTS, RESOURCE_PACKED_NATS,
    RESOURCE_SECRET, RESOURCE_STDOUT_WRITER, RESOURCE_BUILDER, RESOURCE_READER, RESOURCE_WRITER, RESOURCE_DOCUMENT, RESOURCE_JSON_PARSER,
#ifdef PEAR_UI
    RESOURCE_UI,
#endif
};
struct Resource {
    atomic_size_t references;
    enum ResourceKind kind;
    Mutex mutex;
    PearValue *value;
    size_t position;
    unsigned char *used;
    struct Regex *regex;
    void *state;
#ifdef PEAR_DESKTOP
    PearWindow *window;
    Shared *window_owner;
#endif
    int descriptor, listening;
    PearContext *lock_owner;
    Waiter *waiters, *last_waiter;
    Resource *next_lock;
};
struct Waiter {
    PearContext *context;
    Waiter *next;
};
struct Task {
    atomic_size_t references;
    PearTaskGroup *group;
    PearContext *context;
    const char *function;
    PearValue **arguments;
    char *modes;
    size_t count;
    PearValue *outcome;
    int lightweight, done, infallible, widen;
    Task *next, **link;
    uint64_t sequence;
#if defined(PEAR_ASYNC)
    Waiter waiter, *waiters;
    uint64_t deadline;
    int budget, yielding;
#if defined(PEAR_TEST_HOOKS) && !defined(__wasm__)
    Task *gate_next;
    int gate;
#endif
#if defined(__wasm__)
    Task *ready_next;
    size_t timer_slot;
    int queued;
#else
    uint64_t id;
    Task *chain;
    atomic_int running;
    void (*work)(PearContext *);
#endif
#endif
#if !defined(__wasm__)
    pthread_t thread;
    int started;
#endif
};
struct PearTaskGroup {
    PearContext *owner;
    PearTaskGroup *previous;
    atomic_int cancelled;
    Task *tasks, *unobserved;
    Task *finished;
    PearValue *discarded;
    uint64_t discarded_sequence;
    size_t active;
    uint64_t sequence;
    int waiting, cleanup;
    PearValue *failure;
    char fatal[512];
};

static int secret_equal(const Resource *a, const Resource *b);
static const char *secret_label(const Resource *resource, size_t *size);
static void std_resource_drop(Resource *resource);
static void batch_pool_drop(Resource *resource);

static char *copy_string(const char *data, size_t n) {
    if (n == SIZE_MAX || (!data && n)) return NULL;
    char *copy = malloc(n + 1);
    if (copy) { if (n) memcpy(copy, data, n); copy[n] = 0; }
    return copy;
}
static void *allocate(PearContext *c, size_t n, size_t size) {
    if (size && n > SIZE_MAX / size) { pear_fail(c, "allocation size overflow"); return NULL; }
    void *p = calloc(n ? n : 1, size ? size : 1);
    if (!p) pear_fail(c, "out of memory");
    return p;
}
static void value_init(PearValue *v, PearTag tag) {
    memset(v, 0, sizeof(*v)); atomic_init(&v->references, 1); v->tag = tag;
}
static PearValue *value_new(PearTag tag) {
    PearValue *v = malloc(sizeof(*v));
    if (v) value_init(v, tag);
    return v;
}
static int require(PearContext *c, const PearValue *v, PearTag tag) {
    if (v && v->tag == tag) return 1;
    pear_fail(c, "runtime type mismatch");
    return 0;
}
static int mutable(PearContext *c, const PearValue *v) {
    if (v && !v->frozen) return 1;
    pear_fail(c, "cannot mutate a frozen or missing value");
    return 0;
}
static int is_sequence(PearTag tag) { return tag == PEAR_TUPLE || tag == PEAR_LIST || tag == PEAR_SET; }
static size_t utf8_width(const unsigned char *s, size_t remaining) {
    if (!remaining) return 0;
    unsigned a = s[0];
    if (a < 0x80) return 1;
    size_t n = a >= 0xc2 && a <= 0xdf ? 2 : a >= 0xe0 && a <= 0xef ? 3 : a >= 0xf0 && a <= 0xf4 ? 4 : 0;
    if (!n || n > remaining) return 0;
    for (size_t i = 1; i < n; ++i) if ((s[i] & 0xc0) != 0x80) return 0;
    if ((a == 0xe0 && s[1] < 0xa0) || (a == 0xed && s[1] >= 0xa0) ||
        (a == 0xf0 && s[1] < 0x90) || (a == 0xf4 && s[1] >= 0x90)) return 0;
    return n;
}
static int utf8_count(const char *s, size_t n, size_t *count) {
    size_t continuation = 0;
    *count = 0;
    if (!s && n) return 0;
    for (size_t i = 0; i < n;) {
        uint64_t word;
        if (n - i >= sizeof(word)) {
            memcpy(&word, s + i, sizeof(word));
            if (!(word & UINT64_C(0x8080808080808080))) { i += sizeof(word); continue; }
        }
        size_t width = utf8_width((const unsigned char *)s + i, n - i);
        if (!width) return 0;
        i += width; continuation += width - 1;
    }
    *count = n - continuation;
    return 1;
}
/* Only for text that is already known to be valid UTF-8. */
static size_t utf8_scalars(const char *s, size_t n) {
    size_t count = 0;
    for (size_t i = 0; i < n; ++i) count += ((unsigned char)s[i] & 0xc0) != 0x80;
    return count;
}
static int release(atomic_size_t *references) {
    /* Nobody can add a reference to a value with one owner, so that owner needs no atomic update. */
    if (atomic_load_explicit(references, memory_order_acquire) == 1) return 1;
    return atomic_fetch_sub(references, 1) == 1;
}
static void resource_drop(PearContext *c, Resource *resource);
static void task_drop(PearContext *c, Task *task);
static void release_locks(PearContext *c);
static void scheduler_shutdown(PearContext *c) {
#if defined(PEAR_ASYNC) && !defined(__wasm__)
    if (c->primary && c->shared->scheduler) {
        pear_scheduler_shutdown(c->shared->scheduler);
        c->shared->scheduler = 0;
    }
#else
    (void)c;
#endif
}
static PearValue *error_value(PearContext *c, const char *type, const char *message);
static void record_close(PearContext *c);
static void globals_drop(PearContext *c) {
    Shared *s = c->shared;
    while (s->globals) {
        Global *g = s->globals; s->globals = g->next;
        if (!g->borrowed) pear_drop(c, g->value);
        free(g->name); free(g);
    }
}
static PearValue *error_result(PearContext *c, const char *type, const char *message) {
    PearValue *error = error_value(c, type, message), *result = error ? pear_result(0, error) : NULL;
    if (!result) pear_fail(c, "out of memory");
    return result;
}

PearValue *pear_unit(void) { return value_new(PEAR_UNIT); }
PearValue *pear_bool(int n) { PearValue *v = value_new(PEAR_BOOL); if (v) v->as.boolean = !!n; return v; }
PearValue *pear_int(int64_t n) { PearValue *v = value_new(PEAR_INT); if (v) v->as.integer = n; return v; }
PearValue *pear_nat(uint64_t n) { PearValue *v = value_new(PEAR_NAT); if (v) v->as.natural = n; return v; }
PearValue *pear_float(double n) { PearValue *v = value_new(PEAR_FLOAT); if (v) v->as.floating = n; return v; }
#define BYTES_4(M, n) M(n) M((n) + 1) M((n) + 2) M((n) + 3)
#define BYTES_16(M, n) BYTES_4(M, n) BYTES_4(M, (n) + 4) BYTES_4(M, (n) + 8) BYTES_4(M, (n) + 12)
#define BYTES_64(M, n) BYTES_16(M, n) BYTES_16(M, (n) + 16) BYTES_16(M, (n) + 32) BYTES_16(M, (n) + 48)
#define BYTES_128(M, n) BYTES_64(M, n) BYTES_64(M, (n) + 64)
#define BYTE_TEXT(n) {(char)(n), 0},
#define BYTE_NAT(n) {.references = 1, .tag = PEAR_NAT, .frozen = 1, .as.natural = (n)},
#define BYTE_CHARACTER(n) {.references = 1, .tag = PEAR_STRING, .frozen = 1, \
    .as.text = {.bytes = (char *)byte_text[n], .size = 1, .count = 1}},
static const char byte_text[256][2] = {BYTES_128(BYTE_TEXT, 0) BYTES_128(BYTE_TEXT, 128)};
/* pear_index lends these out. They stay frozen and keep their first reference. */
static PearValue byte_nats[256] = {BYTES_128(BYTE_NAT, 0) BYTES_128(BYTE_NAT, 128)};
static PearValue ascii_characters[128] = {BYTES_128(BYTE_CHARACTER, 0)};

/* The caller must fill all size bytes before it shares the value. */
static PearValue *text_new(PearTag tag, size_t size, size_t count) {
    if (size >= SIZE_MAX - sizeof(Text)) return NULL;
    PearValue *v = value_new(tag);
    Text *storage = v ? malloc(sizeof(Text) + size + 1) : NULL;
    if (!storage) { free(v); return NULL; }
    atomic_init(&storage->references, 1); atomic_init(&storage->characters, NULL);
    storage->bytes[size] = 0;
    v->as.text.bytes = storage->bytes; v->as.text.storage = storage;
    v->as.text.size = size; v->as.text.count = count;
    return v;
}
static PearValue *text_copy(PearTag tag, const char *data, size_t size, size_t count) {
    PearValue *v = size > 1 ? text_new(tag, size, count) : value_new(tag);
    if (!v) return NULL;
    if (size > 1) { memcpy(v->as.text.bytes, data, size); return v; }
    v->as.text.bytes = (char *)byte_text[size ? (unsigned char)*data : 0];
    v->as.text.size = size; v->as.text.count = count;
    return v;
}
static PearValue *text_share(PearTag tag, const PearValue *from, size_t count) {
    Text *storage = from->as.text.storage;
    /* A String needs its own NUL terminator and character cache for this exact range. */
    if (!storage || (tag == PEAR_STRING && from->as.text.partial))
        return text_copy(tag, from->as.text.bytes, from->as.text.size, count);
    PearValue *v = value_new(tag);
    if (!v) return NULL;
    atomic_fetch_add_explicit(&storage->references, 1, memory_order_relaxed);
    v->as.text.bytes = from->as.text.bytes; v->as.text.storage = storage;
    v->as.text.partial = from->as.text.partial;
    v->as.text.size = from->as.text.size; v->as.text.count = count;
    return v;
}
/* Both ends must be character boundaries. */
static PearValue *text_slice(const PearValue *from, size_t begin, size_t size) {
    if (size == from->as.text.size) return text_share(PEAR_STRING, from, from->as.text.count);
    const char *data = from->as.text.bytes + begin;
    return text_copy(PEAR_STRING, data, size, from->as.text.size == from->as.text.count ? size : utf8_scalars(data, size));
}
static void text_drop(Text *storage) {
    if (!storage || !release(&storage->references)) return;
    free(atomic_load_explicit(&storage->characters, memory_order_relaxed)); free(storage);
}
static const PearValue *text_character(PearContext *c, const PearValue *v, size_t i) {
    if (v->tag == PEAR_BYTES) return &byte_nats[(unsigned char)v->as.text.bytes[i]];
    if (v->as.text.size == v->as.text.count) return &ascii_characters[(unsigned char)v->as.text.bytes[i]];
    Text *storage = v->as.text.storage;
    if (!storage) return v;
    PearValue *characters = atomic_load_explicit(&storage->characters, memory_order_acquire);
    if (characters) return characters + i;
    PearValue *fresh = allocate(c, v->as.text.count, sizeof(*fresh));
    if (!fresh) return NULL;
    const char *s = v->as.text.bytes, *end = s + v->as.text.size;
    for (PearValue *next = fresh; s < end; ++next) {
        size_t width = utf8_width((const unsigned char *)s, (size_t)(end - s));
        atomic_init(&next->references, 1); next->tag = PEAR_STRING; next->frozen = 1;
        memcpy(next->as.text.scalar, s, width); s += width;
        next->as.text.bytes = next->as.text.scalar; next->as.text.size = width; next->as.text.count = 1;
    }
    if (atomic_compare_exchange_strong(&storage->characters, &characters, fresh)) return fresh + i;
    free(fresh); return characters + i;
}
PearValue *pear_bytes(const uint8_t *data, size_t length) {
    return !data && length ? NULL : text_copy(PEAR_BYTES, (const char *)data, length, length);
}
PearValue *pear_string(const char *data, size_t length) {
    size_t count;
    return utf8_count(data, length, &count) ? text_copy(PEAR_STRING, data, length, count) : NULL;
}
PearTag pear_tag(const PearValue *v) { return v ? v->tag : PEAR_UNIT; }
int pear_as_bool(PearContext *c, const PearValue *v) { return require(c, v, PEAR_BOOL) ? v->as.boolean : 0; }
int64_t pear_as_int(PearContext *c, const PearValue *v) {
    if (v && v->tag == PEAR_NAT && v->as.natural <= INT64_MAX) return (int64_t)v->as.natural;
    return require(c, v, PEAR_INT) ? v->as.integer : 0;
}
uint64_t pear_as_nat(PearContext *c, const PearValue *v) {
    if (v && v->tag == PEAR_INT && v->as.integer >= 0) return (uint64_t)v->as.integer;
    return require(c, v, PEAR_NAT) ? v->as.natural : 0;
}
double pear_as_float(PearContext *c, const PearValue *v) {
    if (v && v->tag == PEAR_INT) return (double)v->as.integer;
    if (v && v->tag == PEAR_NAT) return (double)v->as.natural;
    return require(c, v, PEAR_FLOAT) ? v->as.floating : 0;
}
const char *pear_as_string(PearContext *c, const PearValue *v, size_t *length) {
    if (!require(c, v, PEAR_STRING)) { if (length) *length = 0; return ""; }
    if (length) *length = v->as.text.size;
    return v->as.text.bytes;
}
size_t pear_length(PearContext *c, const PearValue *v) {
    if (v && (v->tag == PEAR_STRING || v->tag == PEAR_BYTES)) return v->as.text.count;
    if (v && (is_sequence(v->tag) || v->tag == PEAR_MAP)) return v->as.sequence.count;
    pear_fail(c, "value has no length");
    return 0;
}

void pear_fail(PearContext *c, const char *message) {
    if (c && !c->error[0]) {
        c->cancellation_fault = message && !strcmp(message, "task cancelled") && pear_cancelled(c);
        snprintf(c->error, sizeof(c->error), "%s", message ? message : "runtime failure");
    }
}
int pear_context_failed(const PearContext *c) { return c && c->error[0]; }
int pear_exit_code(const PearContext *c) { return c->exit_code; }
const char *pear_context_error(const PearContext *c) { return c ? c->error : "missing context"; }
PearContext *pear_context_new(void) {
    PearContext *c = calloc(1, sizeof(*c));
    if (!c) return NULL;
    c->shared = calloc(1, sizeof(*c->shared));
    if (!c->shared) { free(c); return NULL; }
    atomic_init(&c->shared->references, 1);
    c->primary = 1;
#if defined(PEAR_DESKTOP) || defined(PEAR_UI)
    c->shared->main_thread = pthread_self();
#endif
    c->shared->output = stdout; c->shared->errors = stderr;
    mutex_init(&c->shared->mutex);
    mutex_init(&c->shared->output_mutex);
    mutex_init(&c->shared->recording_mutex);
    atomic_init(&c->shared->recording_active, 0);
#if !defined(__wasm__)
    pthread_cond_init(&c->shared->resolved, NULL);
#endif
    return c;
}
PearContext *pear_context_new_with_args(size_t count, const char *const *args) {
    PearContext *c = pear_context_new();
    if (!c || !count) return c;
    Shared *s = c->shared;
    s->arguments = allocate(c, count, sizeof(PearValue *));
    if (!s->arguments) return c;
    for (size_t i = 0; i < count; ++i) {
        if (!args || !args[i]) { pear_fail(c, "missing program argument"); break; }
        size_t n = strlen(args[i]);
        PearValue *arg = pear_string(args[i], n);
        if (!arg) {
            size_t scalars;
            pear_fail(c, utf8_count(args[i], n, &scalars) ? "out of memory" : "program arguments must use UTF-8");
            break;
        }
        s->arguments[s->argument_count++] = arg;
    }
    return c;
}
#ifdef PEAR_DESKTOP
static void release_windows(Shared *s) {
    mutex_lock(&s->mutex);
    PearWindow *pending = s->deferred_windows;
    s->deferred_windows = NULL;
    mutex_unlock(&s->mutex);
    while (pending) {
        PearWindow *next = pending->next;
        pear_window_free(pending);
        pending = next;
    }
}
#endif
#ifdef PEAR_UI
static void ui_release_pending(PearContext *c);
static void ui_release(PearContext *c, Resource *r);
#endif
void pear_context_free(PearContext *c) {
    if (!c) return;
    while (c->groups) pear_drop(c, pear_scope_leave(c, c->groups));
    release_locks(c);
    scheduler_shutdown(c);
    while (c->providers) pear_end_provide(c, c->providers);
    Shared *s = c->shared;
    if (c->primary) { globals_drop(c); record_close(c); }
#ifdef PEAR_UI
    if (c->primary) ui_release_pending(c);
#endif
#ifdef PEAR_DESKTOP
    if (c->primary) release_windows(s);
#endif
    if (atomic_fetch_sub(&s->references, 1) == 1) {
        globals_drop(c);
        record_close(c);
        for (size_t i = 0; i < s->argument_count; ++i) pear_drop(c, s->arguments[i]);
        free(s->arguments);
        while (s->entries) {
            Entry *e = s->entries; s->entries = e->next;
            free(e->name); free(e->modes); free(e);
        }
        if (s->output != stdout) fclose(s->output);
        if (s->errors != stderr) fclose(s->errors);
#if !defined(__wasm__)
        pthread_cond_destroy(&s->resolved);
#endif
        mutex_free(&s->output_mutex);
        mutex_free(&s->recording_mutex);
        mutex_free(&s->mutex); free(s);
    }
    free(c->input);
    free(c->spare_frame);
#if !defined(__wasm__)
    while (c->libraries) {
        NativeLibrary *library = c->libraries;
        c->libraries = library->next;
        dlclose(library->handle);
        free(library);
    }
#endif
    free(c);
}
PearFrame *pear_frame_new(PearContext *c) {
    PearFrame *f = c ? c->spare_frame : NULL;
    if (f) c->spare_frame = NULL;
    else f = malloc(sizeof(*f));
    if (!f) { pear_fail(c, "out of memory"); return NULL; }
    f->context = c; f->values = f->local; f->count = 0; f->capacity = sizeof(f->local) / sizeof(*f->local);
    return f;
}
PearValue *pear_frame_track(PearFrame *f, PearValue *owned) {
    if (!f || !owned) { if (f) pear_fail(f->context, "missing owned value"); return owned; }
    for (size_t i = 0; i < f->count; ++i) if (f->values[i] == owned) return owned;
    if (f->count == f->capacity) {
        size_t capacity = f->capacity * 2;
        if (capacity < f->capacity || capacity > SIZE_MAX / sizeof(*f->values)) {
            pear_fail(f->context, "frame size overflow"); pear_drop(f->context, owned); return NULL;
        }
        PearValue **values = realloc(f->values == f->local ? NULL : f->values, capacity * sizeof(*values));
        if (!values) { pear_fail(f->context, "out of memory"); pear_drop(f->context, owned); return NULL; }
        if (f->values == f->local) memcpy(values, f->local, sizeof(f->local));
        f->values = values; f->capacity = capacity;
    }
    f->values[f->count++] = owned;
    return owned;
}
PearValue *pear_frame_take(PearFrame *f, PearValue *owned) {
    if (f) for (size_t i = f->count; i; --i) if (f->values[i - 1] == owned) {
        /* Keep reverse cleanup order without accumulating a hole per loop iteration. */
        if (i < f->count) memmove(f->values + i - 1, f->values + i, (f->count - i) * sizeof(*f->values));
        --f->count;
        return owned;
    }
    return owned;
}
void pear_frame_free(PearFrame *f) {
    if (!f) return;
    while (f->count) pear_drop(f->context, f->values[--f->count]);
    if (f->values != f->local) free(f->values);
    /* Only recycle empty metadata, never owners or an oversized spill array. */
    if (f->context && !f->context->spare_frame) f->context->spare_frame = f;
    else free(f);
}
static void shape_drop(Shape *shape) { if (shape && release(&shape->references)) free(shape); }
static Shape *shape_of(const PearValue *v) {
    char **names = v->as.object.names;
    return names ? (Shape *)((char *)names - offsetof(Shape, names)) : NULL;
}
/* Assignment moves the header into a stable cell, but not the field array. */
static void *object_storage(const PearValue *v) {
    return (char *)v->as.object.fields - offsetof(Object, fields);
}
static void drop_payload(PearContext *c, PearValue *v, const PearValue *cell) {
    switch (v->tag) {
        case PEAR_STRING: case PEAR_BYTES:
            text_drop(v->as.text.storage); break;
        case PEAR_TUPLE: case PEAR_LIST: case PEAR_SET: case PEAR_MAP:
            for (size_t i = 0; i < v->as.sequence.count; ++i) {
                pear_drop(c, v->as.sequence.items[i]);
                if (v->as.sequence.keys) pear_drop(c, v->as.sequence.keys[i]);
            }
            free(v->as.sequence.items); free(v->as.sequence.keys); free(v->as.sequence.index); break;
        case PEAR_OBJECT:
            if (v->as.object.destructor) {
                atomic_store(&v->references, 0);
                PearContext fallback = {0};
                PearContext *cleanup = c;
                if (!cleanup && v->as.object.owner_shared) { fallback.shared = v->as.object.owner_shared; cleanup = &fallback; }
                char saved[512] = {0};
                unsigned saved_cancellation = cleanup ? cleanup->cancellation_fault : 0;
                if (cleanup) { memcpy(saved, cleanup->error, sizeof(saved)); cleanup->error[0] = 0; ++cleanup->cleanup_depth; }
                v->as.object.destructor(cleanup, v);
                free(fallback.spare_frame);
                if (cleanup) {
                    --cleanup->cleanup_depth;
                    if (saved[0]) { memcpy(cleanup->error, saved, sizeof(saved)); cleanup->cancellation_fault = saved_cancellation; }
                }
            }
            for (size_t i = 0; i < v->as.object.count; ++i) pear_drop(c, v->as.object.fields[i]);
            shape_drop(shape_of(v));
            if (object_storage(v) != cell) free(object_storage(v));
            break;
        case PEAR_RESULT: pear_drop(c, v->as.result.value); break;
        case PEAR_FUNCTION:
            for (size_t i = 0; i < v->as.function.count; ++i)
                if (!v->as.function.borrowed || !v->as.function.borrowed[i]) pear_drop(c, v->as.function.captures[i]);
            free(v->as.function.captures); free(v->as.function.borrowed); free(v->as.function.name); break;
        case PEAR_RESOURCE: resource_drop(c, v->as.resource); break;
        case PEAR_TASK: task_drop(c, v->as.task); break;
        default: break;
    }
}
void pear_drop(PearContext *c, PearValue *v) {
    if (!v || !release(&v->references)) return;
    drop_payload(c, v, v);
    free(v);
}
/* Map keys can come from untrusted input, so the index uses SipHash-1-3 with a
   key chosen for this process. Without entropy, maps keep scanning. */
static uint64_t hash_key[2];
static int hash_ready;
static void hash_seed(void) { hash_ready = !getentropy(hash_key, sizeof(hash_key)); }
static int hash_available(void) {
#if defined(__wasm__)
    static int seeded;
    if (!seeded) { seeded = 1; hash_seed(); }
#else
    static pthread_once_t seeded = PTHREAD_ONCE_INIT;
    pthread_once(&seeded, hash_seed);
#endif
    return hash_ready;
}
static uint64_t rotate(uint64_t n, unsigned by) { return n << by | n >> (64 - by); }
static void hash_round(uint64_t s[4]) {
    s[0] += s[1]; s[1] = rotate(s[1], 13) ^ s[0]; s[0] = rotate(s[0], 32);
    s[2] += s[3]; s[3] = rotate(s[3], 16) ^ s[2];
    s[0] += s[3]; s[3] = rotate(s[3], 21) ^ s[0];
    s[2] += s[1]; s[1] = rotate(s[1], 17) ^ s[2]; s[2] = rotate(s[2], 32);
}
static void hash_word(uint64_t s[4], uint64_t word) { s[3] ^= word; hash_round(s); s[0] ^= word; }
static void hash_text(uint64_t s[4], const char *bytes, size_t n) {
    uint64_t word;
    hash_word(s, n);
    for (; n >= sizeof(word); bytes += sizeof(word), n -= sizeof(word)) { memcpy(&word, bytes, sizeof(word)); hash_word(s, word); }
    if (n) { word = 0; memcpy(&word, bytes, n); hash_word(s, word); }
}
#ifdef PEAR_UI
static PearValue *signal_version(const PearValue *v) {
    if (v->tag != PEAR_OBJECT || v->as.object.count != 2 || strcmp(v->as.object.name, "std.ui.Signal") ||
        strcmp(v->as.object.names[1], "version")) return NULL;
    PearValue *version = v->as.object.fields[1];
    if (!version || version->tag != PEAR_NAT || !version->as.natural) return NULL;
    return version;
}
#endif
/* Values that pear_equal treats as equal must feed the same words. */
static void hash_value(uint64_t s[4], const PearValue *v) {
    if (!v) { hash_word(s, UINT64_MAX); return; }
    if (v->tag == PEAR_INT || v->tag == PEAR_NAT || v->tag == PEAR_FLOAT) {
        enum { WHOLE, NEGATIVE, FRACTION } kind = WHOLE;
        uint64_t word;
        if (v->tag == PEAR_NAT) word = v->as.natural;
        else if (v->tag == PEAR_INT) { word = (uint64_t)v->as.integer; if (v->as.integer < 0) kind = NEGATIVE; }
        else {
            double n = v->as.floating;
            if (n >= 0 && n < 0x1p64 && n == floor(n)) word = (uint64_t)n;
            else if (n < 0 && n >= -0x1p63 && n == floor(n)) { word = (uint64_t)(int64_t)n; kind = NEGATIVE; }
            else { memcpy(&word, &n, sizeof(word)); kind = FRACTION; }
        }
        hash_word(s, PEAR_INT); hash_word(s, kind); hash_word(s, word); return;
    }
    hash_word(s, v->tag);
    switch (v->tag) {
        case PEAR_BOOL: hash_word(s, (uint64_t)v->as.boolean); break;
        case PEAR_STRING: case PEAR_BYTES: hash_text(s, v->as.text.bytes, v->as.text.size); break;
        case PEAR_LIST: case PEAR_TUPLE:
            hash_word(s, v->as.sequence.count);
            for (size_t i = 0; i < v->as.sequence.count; ++i) hash_value(s, v->as.sequence.items[i]);
            break;
        /* Equality ignores the order of these. */
        case PEAR_SET: case PEAR_MAP: hash_word(s, v->as.sequence.count); break;
        case PEAR_OBJECT:
            hash_text(s, v->as.object.name, strlen(v->as.object.name));
#ifdef PEAR_UI
            if (signal_version(v)) { hash_word(s, v->as.object.fields[1]->as.natural); break; }
#endif
            for (size_t i = 0; i < v->as.object.count; ++i) hash_value(s, v->as.object.fields[i]);
            break;
        case PEAR_RESULT: hash_word(s, (uint64_t)v->as.result.ok); hash_value(s, v->as.result.value); break;
        case PEAR_JSON_CURSOR:
            hash_word(s, v->as.cursor.identity); hash_word(s, v->as.cursor.generation);
            hash_word(s, v->as.cursor.node); break;
        default: break;
    }
}
static uint32_t value_hash(const PearValue *v) {
    uint64_t s[4] = {hash_key[0] ^ UINT64_C(0x736f6d6570736575), hash_key[1] ^ UINT64_C(0x646f72616e646f6d),
                     hash_key[0] ^ UINT64_C(0x6c7967656e657261), hash_key[1] ^ UINT64_C(0x7465646279746573)};
    hash_value(s, v);
    s[2] ^= 0xff; hash_round(s); hash_round(s); hash_round(s);
    uint64_t hash = s[0] ^ s[1] ^ s[2] ^ s[3];
    return (uint32_t)(hash ^ hash >> 32);
}
enum { SCAN_LIMIT = 8 };
static size_t index_size(size_t mask) { return sizeof(Index) + (mask + 1) * sizeof(Slot); }
static Index *index_new(size_t capacity) {
    size_t slots = SCAN_LIMIT * 2;
    while (slots - slots / 4 < capacity) {
        if (slots > SIZE_MAX / 4 / sizeof(Slot)) return NULL;
        slots *= 2;
    }
    Index *index = calloc(1, index_size(slots - 1));
    if (index) index->mask = slots - 1;
    return index;
}
static void index_add(Index *index, uint32_t hash, size_t position) {
    size_t i = hash & index->mask;
    while (index->slots[i].position) i = (i + 1) & index->mask;
    index->slots[i].hash = hash; index->slots[i].position = (uint32_t)position + 1;
}
/* Sets hash only when there is an index. */
static size_t find(const Index *index, PearValue *const *items, size_t count, const PearValue *key, uint32_t *hash) {
    if (!index) {
        for (size_t i = 0; i < count; ++i) if (pear_equal(items[i], key)) return i;
        return SIZE_MAX;
    }
    *hash = value_hash(key);
    for (size_t i = *hash & index->mask; index->slots[i].position; i = (i + 1) & index->mask)
        if (index->slots[i].hash == *hash && pear_equal(items[index->slots[i].position - 1], key)) return index->slots[i].position - 1;
    return SIZE_MAX;
}
static size_t map_locate(const PearValue *v, const PearValue *key, uint32_t *hash) {
    return find(v->as.sequence.index, v->as.sequence.keys, v->as.sequence.count, key, hash);
}
static size_t map_find(const PearValue *v, const PearValue *key) { uint32_t hash = 0; return map_locate(v, key, &hash); }
/* A map has an index exactly when its capacity is above SCAN_LIMIT and hashing
   is available. Lookups never build one, so threads can share a map to read. */
static int reserve(PearContext *c, PearValue *v, size_t capacity) {
    if (capacity <= v->as.sequence.capacity) return 1;
    if (capacity > SIZE_MAX / sizeof(PearValue *)) { pear_fail(c, "container too large"); return 0; }
    PearValue **items = realloc(v->as.sequence.items, capacity * sizeof(*items));
    if (!items) { pear_fail(c, "out of memory"); return 0; }
    v->as.sequence.items = items;
    if (v->tag == PEAR_MAP) {
        PearValue **keys = realloc(v->as.sequence.keys, capacity * sizeof(*keys));
        if (!keys) { pear_fail(c, "out of memory"); return 0; }
        v->as.sequence.keys = keys;
        if (capacity > SCAN_LIMIT && hash_available()) {
            Index *old = v->as.sequence.index, *index = capacity < UINT32_MAX ? index_new(capacity) : NULL;
            if (!index) { pear_fail(c, "out of memory"); return 0; }
            if (old) {
                for (size_t i = 0; i <= old->mask; ++i)
                    if (old->slots[i].position) index_add(index, old->slots[i].hash, old->slots[i].position - 1);
            } else for (size_t i = 0; i < v->as.sequence.count; ++i) index_add(index, value_hash(keys[i]), i);
            free(old); v->as.sequence.index = index;
        }
    }
    v->as.sequence.capacity = capacity; return 1;
}
static int reserve_one(PearContext *c, PearValue *v) {
    size_t capacity = v->as.sequence.capacity;
    return v->as.sequence.count < capacity || reserve(c, v, !capacity ? 4 : capacity > SIZE_MAX / 2 ? SIZE_MAX : capacity * 2);
}
/* Takes key and item. The key must be absent, with the hash map_locate gave for it. */
static int map_append_owned(PearContext *c, PearValue *v, PearValue *key, PearValue *item, uint32_t hash) {
    int hashed = v->as.sequence.index != NULL;
    if (!key || !item || !reserve_one(c, v)) { pear_drop(c, key); pear_drop(c, item); return 0; }
    size_t count = v->as.sequence.count;
    if (v->as.sequence.index) index_add(v->as.sequence.index, hashed ? hash : value_hash(key), count);
    v->as.sequence.keys[count] = key; v->as.sequence.items[count] = item; ++v->as.sequence.count; return 1;
}
/* Set members can change in place, so their index lasts for one construction only. */
static Index *set_index(PearTag tag, size_t count) {
    return tag == PEAR_SET && count > SCAN_LIMIT && count < UINT32_MAX && hash_available() ? index_new(count) : NULL;
}
static int set_repeats(Index *seen, const PearValue *v, const PearValue *item) {
    uint32_t hash = 0;
    if (find(seen, v->as.sequence.items, v->as.sequence.count, item, &hash) != SIZE_MAX) return 1;
    if (seen) index_add(seen, hash, v->as.sequence.count);
    return 0;
}
static PearValue *clone_value(PearContext *c, const PearValue *v, unsigned frozen);
static PearValue *clone_sequence(PearContext *c, PearTag tag, size_t count, PearValue *const *items, unsigned frozen) {
    PearValue *v = value_new(tag);
    if (!v) { pear_fail(c, "out of memory"); return NULL; }
    if (!reserve(c, v, count)) { pear_drop(c, v); return NULL; }
    Index *seen = set_index(tag, count);
    for (size_t i = 0; i < count; ++i) {
        if (tag == PEAR_SET && set_repeats(seen, v, items[i])) continue;
        PearValue *item = clone_value(c, items[i], frozen);
        if (!item) { free(seen); pear_drop(c, v); return NULL; }
        v->as.sequence.items[v->as.sequence.count++] = item;
    }
    free(seen); return v;
}
PearValue *pear_sequence(PearContext *c, PearTag tag, size_t count, PearValue *const *items) {
    if (!is_sequence(tag) || (count && !items)) { pear_fail(c, "invalid sequence"); return NULL; }
    return clone_sequence(c, tag, count, items, 0);
}
PearValue *pear_map(PearContext *c, size_t count, PearValue *const *keys, PearValue *const *values) {
    if (count && (!keys || !values)) { pear_fail(c, "invalid map"); return NULL; }
    PearValue *v = value_new(PEAR_MAP);
    if (!v) { pear_fail(c, "out of memory"); return NULL; }
    if (!reserve(c, v, count)) { pear_drop(c, v); return NULL; }
    for (size_t i = 0; i < count; ++i) {
        uint32_t hash = 0;
        size_t index = map_locate(v, keys[i], &hash);
        PearValue *item = pear_clone(c, values[i]);
        if (!item) { pear_drop(c, v); return NULL; }
        if (index != SIZE_MAX) { pear_drop(c, v->as.sequence.items[index]); v->as.sequence.items[index] = item; }
        else if (!map_append_owned(c, v, pear_clone(c, keys[i]), item, hash)) { pear_drop(c, v); return NULL; }
    }
    return v;
}
static Shape *shape_new(const char *name, size_t count, const char *const *names) {
    size_t size;
    if (__builtin_mul_overflow(count, sizeof(char *), &size) || __builtin_add_overflow(size, sizeof(Shape) + strlen(name) + 1, &size)) return NULL;
    for (size_t i = 0; i < count; ++i) if (__builtin_add_overflow(size, strlen(names[i]) + 1, &size)) return NULL;
    Shape *shape = malloc(size);
    if (!shape) return NULL;
    atomic_init(&shape->references, 1);
    char *text = (char *)(shape->names + count);
    size_t n = strlen(name) + 1;
    shape->name = memcpy(text, name, n); text += n;
    for (size_t i = 0; i < count; ++i) { n = strlen(names[i]) + 1; shape->names[i] = memcpy(text, names[i], n); text += n; }
    return shape;
}
/* Takes shape. The caller fills the fields and counts each one it stores. */
static PearValue *object_new(PearContext *c, Shape *shape, size_t count) {
    Object *object = NULL;
    if (shape && count <= (SIZE_MAX - sizeof(Object)) / sizeof(PearValue *))
        object = malloc(sizeof(Object) + count * sizeof(PearValue *));
    if (!object) { shape_drop(shape); pear_fail(c, "out of memory"); return NULL; }
    PearValue *v = &object->value;
    value_init(v, PEAR_OBJECT);
    v->as.object.name = shape->name; v->as.object.names = shape->names;
    v->as.object.fields = object->fields;
    return v;
}
static PearValue *clone_fields(PearContext *c, PearValue *v, size_t count, PearValue *const *values,
                               PearDestructor destructor, unsigned frozen) {
    if (!v) return NULL;
    for (size_t i = 0; i < count; ++i) {
        PearValue *field = clone_value(c, values[i], frozen);
        if (!field) { pear_drop(c, v); return NULL; }
        v->as.object.fields[v->as.object.count++] = field;
    }
    /* Last, so that a partial copy never runs the destructor. */
    v->as.object.destructor = destructor; v->as.object.owner_shared = c ? c->shared : NULL;
    return v;
}
PearValue *pear_object(PearContext *c, const char *name, size_t count, const char *const *names,
                       PearValue *const *values, PearDestructor destructor) {
    if (!name || (count && (!names || !values))) { pear_fail(c, "invalid object"); return NULL; }
    return clone_fields(c, object_new(c, shape_new(name, count, names), count), count, values, destructor, 0);
}
PearValue *pear_sequence_owned(PearContext *c, PearTag tag, size_t count, PearValue *const *items) {
    PearValue *v = NULL;
    if (is_sequence(tag) && (!count || items)) v = value_new(tag);
    else pear_fail(c, "invalid sequence");
    if (!v || !reserve(c, v, count)) {
        if (items) for (size_t i = 0; i < count; ++i) pear_drop(c, items[i]);
        pear_drop(c, v); pear_fail(c, "cannot allocate owned sequence"); return NULL;
    }
    Index *seen = set_index(tag, count);
    for (size_t i = 0; i < count; ++i) {
        if (tag == PEAR_SET && set_repeats(seen, v, items[i])) pear_drop(c, items[i]);
        else v->as.sequence.items[v->as.sequence.count++] = items[i];
    }
    free(seen); return v;
}
PearValue *pear_map_owned(PearContext *c, size_t count, PearValue *const *keys, PearValue *const *values) {
    PearValue *v = (!count || (keys && values)) ? value_new(PEAR_MAP) : NULL;
    if (!v || !reserve(c, v, count)) {
        for (size_t i = 0; i < count; ++i) { if (keys) pear_drop(c, keys[i]); if (values) pear_drop(c, values[i]); }
        pear_drop(c, v); pear_fail(c, "cannot allocate owned map"); return NULL;
    }
    for (size_t i = 0; i < count; ++i) {
        uint32_t hash = 0;
        size_t index = map_locate(v, keys[i], &hash);
        if (index == SIZE_MAX) {
            index = v->as.sequence.count++;
            if (v->as.sequence.index) index_add(v->as.sequence.index, hash, index);
            v->as.sequence.keys[index] = keys[i]; v->as.sequence.items[index] = values[i];
        } else {
            pear_drop(c, keys[i]); pear_drop(c, v->as.sequence.items[index]); v->as.sequence.items[index] = values[i];
        }
    }
    return v;
}
PearValue *pear_object_owned(PearContext *c, const char *name, size_t count, const char *const *names,
                             PearValue *const *values, PearDestructor destructor) {
    PearValue *v = name && (!count || (names && values)) ? object_new(c, shape_new(name, count, names), count) : NULL;
    if (!v) {
        if (values) for (size_t i = 0; i < count; ++i) pear_drop(c, values[i]);
        pear_fail(c, "cannot allocate owned object"); return NULL;
    }
    if (count) memcpy(v->as.object.fields, values, count * sizeof(*values));
    v->as.object.count = count;
    v->as.object.destructor = destructor; v->as.object.owner_shared = c ? c->shared : NULL; return v;
}
PearValue *pear_result(int ok, PearValue *payload) {
    PearValue *v = value_new(PEAR_RESULT);
    if (!v) { pear_drop(NULL, payload); return NULL; }
    v->as.result.ok = !!ok; v->as.result.value = payload;
    return v;
}
int pear_result_is_ok(PearContext *c, const PearValue *v) { return require(c, v, PEAR_RESULT) && v->as.result.ok; }
const PearValue *pear_result_value(PearContext *c, const PearValue *v) {
    return require(c, v, PEAR_RESULT) ? v->as.result.value : NULL;
}
static PearValue *retain_value(PearValue *v) {
    if (v) atomic_fetch_add(&v->references, 1);
    return v;
}
/* Whether the value itself, rather than something inside it, has one owner. */
static int linear(const PearValue *v) {
    if (v->tag == PEAR_OBJECT) return v->as.object.destructor != NULL;
    return v->tag == PEAR_RESOURCE && v->as.resource->kind != RESOURCE_REPLAY && v->as.resource->kind != RESOURCE_LOCK &&
        v->as.resource->kind != RESOURCE_SECRET;
}
static int noncopyable(const PearValue *v) {
    if (!v) return 0;
    if (linear(v)) return 1;
    if (v->tag == PEAR_OBJECT) for (size_t i = 0; i < v->as.object.count; ++i)
        if (noncopyable(v->as.object.fields[i])) return 1;
    if (is_sequence(v->tag) || v->tag == PEAR_MAP) for (size_t i = 0; i < v->as.sequence.count; ++i)
        if (noncopyable(v->as.sequence.items[i]) || (v->as.sequence.keys && noncopyable(v->as.sequence.keys[i]))) return 1;
    if (v->tag == PEAR_RESULT) return noncopyable(v->as.result.value);
    if (v->tag == PEAR_FUNCTION) for (size_t i = 0; i < v->as.function.count; ++i)
        if (noncopyable(v->as.function.captures[i])) return 1;
    return 0;
}
int pear_is_copyable(const PearValue *value) { return !noncopyable(value); }
PearValue *pear_result_take(PearContext *c, PearValue *result) {
    if (!require(c, result, PEAR_RESULT)) return NULL;
    PearValue *value = result->as.result.value;
    if (!value) { pear_fail(c, "result payload has already moved"); return NULL; }
    result->as.result.value = NULL;
    return value;
}
static PearValue *clone_map(PearContext *c, const PearValue *v, unsigned frozen) {
    PearValue *copy = value_new(PEAR_MAP);
    if (!copy) { pear_fail(c, "out of memory"); return NULL; }
    /* Keys never change in place, so they are still distinct and their hashes still hold. */
    const Index *index = v->as.sequence.index;
    if (index) {
        size_t size = index_size(index->mask), capacity = v->as.sequence.capacity;
        copy->as.sequence.index = malloc(size);
        copy->as.sequence.items = malloc(capacity * sizeof(PearValue *));
        copy->as.sequence.keys = malloc(capacity * sizeof(PearValue *));
        if (!copy->as.sequence.index || !copy->as.sequence.items || !copy->as.sequence.keys) {
            pear_drop(c, copy); pear_fail(c, "out of memory"); return NULL;
        }
        memcpy(copy->as.sequence.index, index, size); copy->as.sequence.capacity = capacity;
    } else if (!reserve(c, copy, v->as.sequence.count)) { pear_drop(c, copy); return NULL; }
    for (size_t i = 0; i < v->as.sequence.count; ++i) {
        PearValue *key = clone_value(c, v->as.sequence.keys[i], frozen);
        PearValue *item = key ? clone_value(c, v->as.sequence.items[i], frozen) : NULL;
        if (!item) { pear_drop(c, key); pear_drop(c, copy); return NULL; }
        copy->as.sequence.keys[i] = key; copy->as.sequence.items[i] = item; ++copy->as.sequence.count;
    }
    return copy;
}
/* Checks ownership and copies in one pass. Reaching a linear value drops the
   partial copy, so no linear value is ever duplicated. */
static PearValue *clone_value(PearContext *c, const PearValue *v, unsigned frozen) {
    if (!v) { pear_fail(c, "cannot clone missing value"); return NULL; }
    if ((!c || !c->explicit_copy) && linear(v)) {
        pear_fail(c, "linear value requires ownership transfer"); return NULL;
    }
    PearValue *copy = NULL;
    frozen |= v->frozen;
    switch (v->tag) {
        case PEAR_UNIT: case PEAR_BOOL: case PEAR_INT: case PEAR_NAT: case PEAR_FLOAT: case PEAR_JSON_CURSOR:
            copy = value_new(v->tag);
            if (copy) copy->as = v->as;
            break;
        case PEAR_STRING: case PEAR_BYTES: copy = text_share(v->tag, v, v->as.text.count); break;
        case PEAR_TUPLE: case PEAR_LIST: case PEAR_SET:
            copy = clone_sequence(c, v->tag, v->as.sequence.count, v->as.sequence.items, frozen); break;
        case PEAR_MAP: copy = clone_map(c, v, frozen); break;
        case PEAR_OBJECT: {
            Shape *shape = shape_of(v);
            atomic_fetch_add_explicit(&shape->references, 1, memory_order_relaxed);
            copy = clone_fields(c, object_new(c, shape, v->as.object.count), v->as.object.count, v->as.object.fields,
                                v->as.object.destructor, frozen); break;
        }
        case PEAR_RESULT: {
            PearValue *payload = clone_value(c, v->as.result.value, frozen);
            copy = payload ? pear_result(v->as.result.ok, payload) : NULL; break;
        }
        case PEAR_RESOURCE:
            copy = value_new(PEAR_RESOURCE);
            if (copy) { copy->as.resource = v->as.resource; atomic_fetch_add(&copy->as.resource->references, 1); }
            break;
        case PEAR_TASK:
            copy = value_new(PEAR_TASK);
            if (copy) { copy->as.task = v->as.task; atomic_fetch_add(&copy->as.task->references, 1); }
            break;
        case PEAR_FUNCTION: {
            PearValue **captures = allocate(c, v->as.function.count, sizeof(PearValue *));
            if (!captures) return NULL;
            for (size_t i = 0; i < v->as.function.count; ++i) {
                captures[i] = clone_value(c, v->as.function.captures[i], frozen);
                if (!captures[i]) {
                    for (size_t j = 0; j < i; ++j) pear_drop(c, captures[j]);
                    free(captures); return NULL;
                }
            }
            copy = pear_function(c, v->as.function.name, v->as.function.count, captures);
            free(captures); break;
        }
    }
    if (!copy) pear_fail(c, "out of memory");
    else copy->frozen = frozen;
    return copy;
}
PearValue *pear_clone(PearContext *c, const PearValue *v) { return clone_value(c, v, 0); }
void pear_freeze(PearValue *v) {
    if (!v) return;
    /* Lent characters are already frozen, and other threads may be reading them. */
    if (!v->frozen) v->frozen = 1;
    if (is_sequence(v->tag) || v->tag == PEAR_MAP) for (size_t i = 0; i < v->as.sequence.count; ++i) {
        pear_freeze(v->as.sequence.items[i]);
        if (v->as.sequence.keys) pear_freeze(v->as.sequence.keys[i]);
    }
    if (v->tag == PEAR_OBJECT) for (size_t i = 0; i < v->as.object.count; ++i) pear_freeze(v->as.object.fields[i]);
    if (v->tag == PEAR_RESULT) pear_freeze(v->as.result.value);
    if (v->tag == PEAR_FUNCTION) for (size_t i = 0; i < v->as.function.count; ++i) pear_freeze(v->as.function.captures[i]);
}
static void thaw(PearValue *v) {
    if (!v) return;
    v->frozen = 0;
    if (is_sequence(v->tag) || v->tag == PEAR_MAP) for (size_t i = 0; i < v->as.sequence.count; ++i) {
        thaw(v->as.sequence.items[i]); if (v->as.sequence.keys) thaw(v->as.sequence.keys[i]);
    }
    if (v->tag == PEAR_OBJECT) for (size_t i = 0; i < v->as.object.count; ++i) thaw(v->as.object.fields[i]);
    if (v->tag == PEAR_RESULT) thaw(v->as.result.value);
}
const char *pear_class_name(PearContext *c, const PearValue *v) {
    return require(c, v, PEAR_OBJECT) ? v->as.object.name : "";
}
const PearValue *pear_field(PearContext *c, const PearValue *v, const char *name) {
    if (!require(c, v, PEAR_OBJECT)) return NULL;
    for (size_t i = 0; i < v->as.object.count; ++i) if (!strcmp(v->as.object.names[i], name)) return v->as.object.fields[i];
    pear_fail(c, "object field does not exist"); return NULL;
}
PearValue *pear_field_take(PearContext *c, PearValue *v, const char *name) {
    if (!require(c, v, PEAR_OBJECT) || !mutable(c, v)) return NULL;
    for (size_t i = 0; i < v->as.object.count; ++i) if (!strcmp(v->as.object.names[i], name)) {
        PearValue *unit = pear_unit();
        if (!unit) { pear_fail(c, "out of memory"); return NULL; }
        PearValue *owned = v->as.object.fields[i]; v->as.object.fields[i] = unit; return owned;
    }
    pear_fail(c, "object field does not exist"); return NULL;
}
void pear_set_field(PearContext *c, PearValue *v, const char *name, const PearValue *replacement) {
    if (!require(c, v, PEAR_OBJECT) || !mutable(c, v)) return;
    for (size_t i = 0; i < v->as.object.count; ++i) if (!strcmp(v->as.object.names[i], name)) {
        PearValue *copy = pear_clone(c, replacement);
        if (copy) { pear_drop(c, v->as.object.fields[i]); v->as.object.fields[i] = copy; }
        return;
    }
    pear_fail(c, "object field does not exist");
}
void pear_set_field_owned(PearContext *c, PearValue *v, const char *name, PearValue *owned) {
    if (require(c, v, PEAR_OBJECT) && mutable(c, v)) {
        for (size_t i = 0; i < v->as.object.count; ++i) if (!strcmp(v->as.object.names[i], name)) {
            if (v->as.object.fields[i] != owned) { pear_drop(c, v->as.object.fields[i]); v->as.object.fields[i] = owned; }
            return;
        }
        pear_fail(c, "object field does not exist");
    }
    pear_drop(c, owned);
}
static int independent_fields(const PearValue *v) {
    if (!v) return 1;
    if (v->tag == PEAR_RESOURCE) return v->as.resource->kind == RESOURCE_SECRET;
    if (v->tag == PEAR_TASK) return 0;
    if (v->tag == PEAR_OBJECT) for (size_t i = 0; i < v->as.object.count; ++i)
        if (!independent_fields(v->as.object.fields[i])) return 0;
    if (is_sequence(v->tag) || v->tag == PEAR_MAP) for (size_t i = 0; i < v->as.sequence.count; ++i)
        if (!independent_fields(v->as.sequence.items[i]) || (v->as.sequence.keys && !independent_fields(v->as.sequence.keys[i]))) return 0;
    if (v->tag == PEAR_RESULT) return independent_fields(v->as.result.value);
    if (v->tag == PEAR_FUNCTION) for (size_t i = 0; i < v->as.function.count; ++i)
        if (!independent_fields(v->as.function.captures[i])) return 0;
    return 1;
}
PearValue *pear_with(PearContext *c, const PearValue *v, size_t count, const char *const *names, PearValue *const *values) {
    if (!require(c, v, PEAR_OBJECT)) return NULL;
    int independent = independent_fields(v);
    for (size_t i = 0; i < count; ++i) if (!independent_fields(values[i])) independent = 0;
    if (!independent) { pear_fail(c, "with cannot duplicate a linear resource field"); return NULL; }
    ++c->explicit_copy;
    PearValue *copy = pear_clone(c, v);
    thaw(copy);
    for (size_t i = 0; copy && i < count; ++i) pear_set_field(c, copy, names[i], values[i]);
    --c->explicit_copy;
    if (pear_context_failed(c)) { pear_drop(c, copy); return NULL; }
    return copy;
}
static void assign_payload(PearContext *c, PearValue *destination, PearValue *owned) {
    /* Keep the incoming allocation if its tail holds the new fields. */
    int keep_storage = owned->tag == PEAR_OBJECT && object_storage(owned) == owned;
    size_t references = atomic_load(&destination->references);
    PearValue old = *destination; *destination = *owned; *owned = old;
    atomic_store(&destination->references, references); atomic_store(&owned->references, 1);
    drop_payload(c, owned, destination);
    if (!keep_storage) free(owned);
}
void pear_assign(PearContext *c, PearValue *destination, const PearValue *replacement) {
    if (!mutable(c, destination)) return;
    PearValue *copy = pear_clone(c, replacement);
    if (copy) assign_payload(c, destination, copy);
}
void pear_assign_owned(PearContext *c, PearValue *destination, PearValue *owned) {
    if (destination == owned) return;
    if (!mutable(c, destination) || !owned) { pear_drop(c, owned); return; }
    assign_payload(c, destination, owned);
}
static int numeric_index(PearContext *c, const PearValue *index, size_t count, size_t *out) {
    uint64_t n = pear_as_nat(c, index);
    if (pear_context_failed(c)) return 0;
    if (n >= count) { pear_fail(c, "index out of bounds"); return 0; }
    *out = (size_t)n; return 1;
}
const PearValue *pear_index(PearContext *c, const PearValue *v, const PearValue *index) {
    if (!v) { pear_fail(c, "cannot index missing value"); return NULL; }
    if (v->tag == PEAR_MAP) {
        size_t i = map_find(v, index);
        if (i != SIZE_MAX) return v->as.sequence.items[i];
        pear_fail(c, "map key does not exist"); return NULL;
    }
    size_t i;
    if (is_sequence(v->tag)) return numeric_index(c, index, v->as.sequence.count, &i) ? v->as.sequence.items[i] : NULL;
    if (v->tag == PEAR_STRING || v->tag == PEAR_BYTES) {
        if (!numeric_index(c, index, v->as.text.count, &i)) return NULL;
        return text_character(c, v, i);
    }
    pear_fail(c, "value is not indexable"); return NULL;
}
void pear_set_index(PearContext *c, PearValue *v, const PearValue *index, const PearValue *replacement) {
    if (!mutable(c, v)) return;
    if (v->tag != PEAR_MAP && !is_sequence(v->tag)) { pear_fail(c, "value is not a mutable container"); return; }
    size_t i;
    uint32_t hash = 0;
    if (v->tag == PEAR_MAP) i = map_locate(v, index, &hash);
    else if (!numeric_index(c, index, v->as.sequence.count, &i)) return;
    PearValue *copy = pear_clone(c, replacement);
    if (!copy) return;
    if (i == SIZE_MAX) map_append_owned(c, v, pear_clone(c, index), copy, hash);
    else {
        if (v->tag == PEAR_SET) for (size_t j = 0; j < v->as.sequence.count; ++j)
            if (j != i && pear_equal(copy, v->as.sequence.items[j])) {
                pear_drop(c, copy); pear_fail(c, "set replacement duplicates a member"); return;
            }
        pear_drop(c, v->as.sequence.items[i]); v->as.sequence.items[i] = copy;
    }
}
void pear_set_index_owned(PearContext *c, PearValue *v, const PearValue *index, PearValue *owned) {
    if (!mutable(c, v)) { pear_drop(c, owned); return; }
    size_t i = SIZE_MAX;
    uint32_t hash = 0;
    if (v->tag == PEAR_MAP) i = map_locate(v, index, &hash);
    else if (is_sequence(v->tag)) {
        if (!numeric_index(c, index, v->as.sequence.count, &i)) { pear_drop(c, owned); return; }
    } else { pear_fail(c, "value is not a mutable container"); pear_drop(c, owned); return; }
    if (i == SIZE_MAX) { map_append_owned(c, v, pear_clone(c, index), owned, hash); return; }
    if (v->tag == PEAR_SET) for (size_t j = 0; j < v->as.sequence.count; ++j)
        if (j != i && pear_equal(owned, v->as.sequence.items[j])) {
            pear_drop(c, owned); pear_fail(c, "set replacement duplicates a member"); return;
        }
    if (v->as.sequence.items[i] != owned) { pear_drop(c, v->as.sequence.items[i]); v->as.sequence.items[i] = owned; }
}
PearValue *pear_index_take(PearContext *c, PearValue *v, const PearValue *index) {
    if (!mutable(c, v)) return NULL;
    size_t i = SIZE_MAX;
    if (v->tag == PEAR_MAP) i = map_find(v, index);
    else if (is_sequence(v->tag)) {
        if (!numeric_index(c, index, v->as.sequence.count, &i)) return NULL;
    } else { pear_fail(c, "value is not an owned container"); return NULL; }
    if (i == SIZE_MAX) { pear_fail(c, "map key does not exist"); return NULL; }
    PearValue *unit = pear_unit();
    if (!unit) { pear_fail(c, "out of memory"); return NULL; }
    PearValue *owned = v->as.sequence.items[i]; v->as.sequence.items[i] = unit; return owned;
}
static PearValue *error_value(PearContext *c, const char *type, const char *message) {
    const char *names[] = {"message"};
    PearValue *text = pear_string(message, strlen(message));
    PearValue *error = pear_object(c, type, 1, names, &text, NULL);
    pear_drop(c, text); return error;
}
static int is_number(const PearValue *v) { return v && (v->tag == PEAR_INT || v->tag == PEAR_NAT || v->tag == PEAR_FLOAT); }
/* On Apple Silicon, even long double cannot represent every 64-bit integer.
   Compare the whole part first and only convert back to resolve a fraction. */
static int compare_float(double x, const PearValue *other) {
    double y;
    if (other->tag == PEAR_FLOAT) {
        y = other->as.floating;
    } else if (other->tag == PEAR_INT) {
        if (x < -0x1p63) return -1;
        if (x >= 0x1p63) return 1;
        int64_t whole = (int64_t)x;
        if (whole != other->as.integer) return whole < other->as.integer ? -1 : 1;
        y = (double)whole;
    } else {
        if (x < 0) return -1;
        if (x >= 0x1p64) return 1;
        uint64_t whole = (uint64_t)x;
        if (whole != other->as.natural) return whole < other->as.natural ? -1 : 1;
        y = (double)whole;
    }
    return (x > y) - (x < y);
}
static int compare(const PearValue *a, const PearValue *b, int *valid) {
    *valid = 1;
    if (is_number(a) && is_number(b)) {
        if (a->tag != PEAR_FLOAT && b->tag != PEAR_FLOAT) {
            if (a->tag == PEAR_INT && a->as.integer < 0)
                return b->tag == PEAR_NAT ? -1 : (a->as.integer > b->as.integer) - (a->as.integer < b->as.integer);
            if (b->tag == PEAR_INT && b->as.integer < 0) return 1;
            uint64_t x = a->tag == PEAR_INT ? (uint64_t)a->as.integer : a->as.natural;
            uint64_t y = b->tag == PEAR_INT ? (uint64_t)b->as.integer : b->as.natural;
            return (x > y) - (x < y);
        }
        if ((a->tag == PEAR_FLOAT && isnan(a->as.floating)) ||
            (b->tag == PEAR_FLOAT && isnan(b->as.floating))) { *valid = 0; return 0; }
        return a->tag == PEAR_FLOAT ? compare_float(a->as.floating, b) : -compare_float(b->as.floating, a);
    }
    if (a && b && a->tag == b->tag && (a->tag == PEAR_STRING || a->tag == PEAR_BYTES)) {
        size_t n = a->as.text.size < b->as.text.size ? a->as.text.size : b->as.text.size;
        int cmp = memcmp(a->as.text.bytes, b->as.text.bytes, n);
        return cmp ? (cmp > 0 ? 1 : -1) : (a->as.text.size > b->as.text.size) - (a->as.text.size < b->as.text.size);
    }
    *valid = 0; return 0;
}
int pear_equal(const PearValue *a, const PearValue *b) {
    if (!a || !b) return a == b;
    if (is_number(a) && is_number(b)) { int valid; int cmp = compare(a, b, &valid); return valid && cmp == 0; }
    if (a->tag != b->tag) return 0;
    switch (a->tag) {
        case PEAR_UNIT: return 1;
        case PEAR_BOOL: return a->as.boolean == b->as.boolean;
        case PEAR_STRING: case PEAR_BYTES:
            return a->as.text.size == b->as.text.size && (a->as.text.bytes == b->as.text.bytes ||
                !memcmp(a->as.text.bytes, b->as.text.bytes, a->as.text.size));
        case PEAR_MAP:
            if (a->as.sequence.count != b->as.sequence.count) return 0;
            for (size_t i = 0; i < a->as.sequence.count; ++i) {
                size_t j = map_find(b, a->as.sequence.keys[i]);
                if (j == SIZE_MAX || !pear_equal(a->as.sequence.items[i], b->as.sequence.items[j])) return 0;
            }
            return 1;
        case PEAR_SET:
            if (a->as.sequence.count != b->as.sequence.count) return 0;
            for (size_t i = 0; i < a->as.sequence.count; ++i) {
                int found = 0;
                for (size_t j = 0; j < b->as.sequence.count; ++j) if (pear_equal(a->as.sequence.items[i], b->as.sequence.items[j])) found = 1;
                if (!found) return 0;
            }
            return 1;
        case PEAR_LIST: case PEAR_TUPLE:
            if (a->as.sequence.count != b->as.sequence.count) return 0;
            for (size_t i = 0; i < a->as.sequence.count; ++i) if (!pear_equal(a->as.sequence.items[i], b->as.sequence.items[i])) return 0;
            return 1;
        case PEAR_OBJECT:
            if (strcmp(a->as.object.name, b->as.object.name) || a->as.object.count != b->as.object.count) return 0;
#ifdef PEAR_UI
            if (signal_version(a) && signal_version(b))
                return a->as.object.fields[1]->as.natural == b->as.object.fields[1]->as.natural;
#endif
            for (size_t i = 0; i < a->as.object.count; ++i)
                if (strcmp(a->as.object.names[i], b->as.object.names[i]) || !pear_equal(a->as.object.fields[i], b->as.object.fields[i])) return 0;
            return 1;
        case PEAR_RESULT: return a->as.result.ok == b->as.result.ok && pear_equal(a->as.result.value, b->as.result.value);
        case PEAR_JSON_CURSOR:
            return a->as.cursor.identity == b->as.cursor.identity &&
                a->as.cursor.generation == b->as.cursor.generation && a->as.cursor.node == b->as.cursor.node;
        case PEAR_RESOURCE:
            if (a->as.resource->kind == RESOURCE_SECRET && b->as.resource->kind == RESOURCE_SECRET)
                return secret_equal(a->as.resource, b->as.resource);
            return a->as.resource == b->as.resource;
        case PEAR_TASK: return a->as.task == b->as.task;
        case PEAR_FUNCTION: return a == b;
        default: return 0;
    }
}
static PearValue *arithmetic_error(PearContext *c) { pear_fail(c, "arithmetic overflow, zero divisor, or invalid numeric operation"); return NULL; }
static int is_scalar(int tag) { return tag >= PEAR_UNIT && tag <= PEAR_FLOAT; }
PearScalar pear_unbox(PearContext *c, const PearValue *v) {
    PearScalar r = pear_no_scalar();
    if (!v || !is_scalar((int)v->tag)) { pear_fail(c, "runtime type mismatch"); return r; }
    r.tag = (int32_t)v->tag; r.frozen = v->frozen;
    if (v->tag == PEAR_BOOL) r.as.natural = v->as.boolean != 0;
    else if (v->tag != PEAR_UNIT) r.as.natural = v->as.natural;
    return r;
}
PearScalar pear_unbox_owned(PearContext *c, PearValue *owned) {
    PearScalar r = pear_unbox(c, owned);
    pear_drop(c, owned);
    return r;
}
static void scalar_fill(PearValue *v, PearScalar n) {
    v->tag = (PearTag)n.tag; v->frozen = n.frozen;
    if (n.tag == PEAR_BOOL) v->as.boolean = n.as.natural != 0;
    else if (n.tag != PEAR_UNIT) v->as.natural = n.as.natural;
}
PearValue *pear_box(PearScalar n) {
    if (!is_scalar(n.tag)) return NULL;
    PearValue *v = value_new((PearTag)n.tag);
    if (v) scalar_fill(v, n);
    return v;
}
PearValue *pear_box_fields(PearContext *c, const char *class_name, size_t count,
                           const char *const *names, const PearScalar *fields, int frozen) {
    if (!class_name || (count && (!names || !fields))) { pear_fail(c, "invalid object"); return NULL; }
    PearValue *v = object_new(c, shape_new(class_name, count, names), count);
    if (!v) return NULL;
    for (size_t i = 0; i < count; ++i) {
        PearValue *field = pear_box(fields[i]);
        if (!field) {
            const char *message = is_scalar(fields[i].tag) ? "out of memory" : "runtime type mismatch";
            pear_drop(c, v);
            pear_fail(c, message);
            return NULL;
        }
        v->as.object.fields[v->as.object.count++] = field;
    }
    if (frozen) pear_freeze(v);
    return v;
}
int pear_unbox_fields(PearContext *c, const PearValue *v, const char *class_name,
                      size_t count, const char *const *names, PearScalar *fields) {
    if (!v || v->tag != PEAR_OBJECT || v->as.object.destructor || v->as.object.count != count ||
        !class_name || strcmp(v->as.object.name, class_name) || (count && (!names || !fields))) {
        pear_fail(c, "runtime type mismatch"); return 0;
    }
    for (size_t i = 0; i < count; ++i) {
        fields[i] = pear_unbox(c, pear_field_at(c, v, i, names[i]));
        if (fields[i].tag == PEAR_NO_SCALAR) return 0;
    }
    return v->frozen;
}
int pear_is_text(const PearValue *v, const char *data, size_t length) {
    return v && v->tag == PEAR_STRING && v->as.text.size == length && !memcmp(v->as.text.bytes, data, length);
}
int pear_is_scalar(const PearValue *v, PearScalar n) {
    if (!v || !is_scalar(n.tag)) return 0;
    PearValue other = {0};
    scalar_fill(&other, n);
    return pear_equal(v, &other);
}
static PearScalar arithmetic_failure(PearContext *c) { arithmetic_error(c); return pear_no_scalar(); }
PearScalar pear_negate(PearContext *c, PearScalar n) {
    if (n.tag == PEAR_FLOAT) return pear_scalar_float(-n.as.floating);
    if (n.tag == PEAR_NAT) {
        if (n.as.natural > (uint64_t)INT64_MAX + 1) return arithmetic_failure(c);
        return pear_scalar_int(n.as.natural == (uint64_t)INT64_MAX + 1 ? INT64_MIN : -(int64_t)n.as.natural);
    }
    if (n.tag != PEAR_INT || n.as.integer == INT64_MIN) return arithmetic_failure(c);
    return pear_scalar_int(-n.as.integer);
}
PearValue *pear_unary(PearContext *c, const char *op, const PearValue *v) {
    if (!strcmp(op, "not") || !strcmp(op, "!")) return pear_bool(!pear_as_bool(c, v));
    if (!strcmp(op, "+") && is_number(v)) return pear_clone(c, v);
    if (!strcmp(op, "-") && is_number(v)) return pear_box(pear_negate(c, pear_unbox(c, v)));
    return arithmetic_error(c);
}
/* The text a value adds to a string. A Secret adds only its redacted label. */
static int serialize(const PearValue *v, const char **text, size_t *size, size_t *count) {
    if (v->tag == PEAR_STRING) { *text = v->as.text.bytes; *size = v->as.text.size; *count = v->as.text.count; return 1; }
    if (v->tag != PEAR_RESOURCE || v->as.resource->kind != RESOURCE_SECRET) return 0;
    *text = secret_label(v->as.resource, size);
    *count = utf8_scalars(*text, *size);
    return 1;
}
static const char *text_find(const PearValue *source, const PearValue *needle) {
    /* Darwin's memmem returns NULL for an empty needle. Pear matches at byte zero. */
    if (!needle->as.text.size) return source->as.text.bytes;
    return memmem(source->as.text.bytes, source->as.text.size, needle->as.text.bytes, needle->as.text.size);
}
PearScalar pear_test(PearContext *c, PearOperator op, const PearValue *a, const PearValue *b) {
    if (op == PEAR_EQUAL) return pear_scalar_bool(pear_equal(a, b));
    if (op == PEAR_NOT_EQUAL) return pear_scalar_bool(!pear_equal(a, b));
    if (op == PEAR_IN) {
        if (b && b->tag == PEAR_STRING) {
            if (!require(c, a, PEAR_STRING)) return pear_no_scalar();
            return pear_scalar_bool(text_find(b, a) != NULL);
        }
        if (b && b->tag == PEAR_MAP) return pear_scalar_bool(map_find(b, a) != SIZE_MAX);
        if (b && is_sequence(b->tag)) {
            for (size_t i = 0; i < b->as.sequence.count; ++i) if (pear_equal(a, b->as.sequence.items[i])) return pear_scalar_bool(1);
            return pear_scalar_bool(0);
        }
        pear_fail(c, "membership requires a container"); return pear_no_scalar();
    }
    int valid; int cmp = compare(a, b, &valid);
    if (!valid) { pear_fail(c, "values are not ordered"); return pear_no_scalar(); }
    return pear_scalar_bool(op == PEAR_LESS ? cmp < 0 : op == PEAR_LESS_EQUAL ? cmp <= 0 : op == PEAR_GREATER ? cmp > 0 : cmp >= 0);
}
static double scalar_float(PearScalar n) {
    return n.tag == PEAR_FLOAT ? n.as.floating : n.tag == PEAR_INT ? (double)n.as.integer : (double)n.as.natural;
}
PearScalar pear_operate_scalar(PearContext *c, PearOperator op, PearScalar a, PearScalar b) {
    if (!is_scalar(a.tag) || !is_scalar(b.tag)) { pear_fail(c, "runtime type mismatch"); return pear_no_scalar(); }
    if (op >= PEAR_EQUAL && op <= PEAR_IN) {
        PearValue left = {0}, right = {0};
        scalar_fill(&left, a); scalar_fill(&right, b);
        return pear_test(c, op, &left, &right);
    }
    if (op > PEAR_POWER || a.tag < PEAR_INT || b.tag < PEAR_INT) return arithmetic_failure(c);
    if (a.tag == PEAR_FLOAT || b.tag == PEAR_FLOAT) {
        double x = scalar_float(a), y = scalar_float(b), r;
        if (op == PEAR_ADD) r = x + y;
        else if (op == PEAR_SUBTRACT) r = x - y;
        else if (op == PEAR_MULTIPLY) r = x * y;
        else if (op == PEAR_DIVIDE && y != 0) r = x / y;
        else if (op == PEAR_REMAINDER && y != 0) r = fmod(x, y);
        else if (op == PEAR_POWER) r = pow(x, y);
        else return arithmetic_failure(c);
        return isfinite(r) ? pear_scalar_float(r) : arithmetic_failure(c);
    }
    if (a.tag == PEAR_NAT && b.tag == PEAR_NAT) {
        uint64_t x = a.as.natural, y = b.as.natural, r = 0;
        int overflow = 0;
        if (op == PEAR_ADD) overflow = __builtin_add_overflow(x, y, &r);
        else if (op == PEAR_SUBTRACT) overflow = __builtin_sub_overflow(x, y, &r);
        else if (op == PEAR_MULTIPLY) overflow = __builtin_mul_overflow(x, y, &r);
        else if (op == PEAR_DIVIDE && y) r = x / y;
        else if (op == PEAR_REMAINDER && y) r = x % y;
        else if (op == PEAR_POWER) {
            r = 1;
            while (y && !overflow) {
                if (y & 1) overflow = __builtin_mul_overflow(r, x, &r);
                y >>= 1;
                if (y && !overflow) overflow = __builtin_mul_overflow(x, x, &x);
            }
        } else return arithmetic_failure(c);
        return overflow ? arithmetic_failure(c) : pear_scalar_nat(r);
    }
    if (!pear_signed_pair(a, b)) { pear_fail(c, "runtime type mismatch"); return pear_no_scalar(); }
    int64_t x = a.as.integer, y = b.as.integer, r = 0;
    int overflow = 0;
    if (op == PEAR_ADD) overflow = __builtin_add_overflow(x, y, &r);
    else if (op == PEAR_SUBTRACT) overflow = __builtin_sub_overflow(x, y, &r);
    else if (op == PEAR_MULTIPLY) overflow = __builtin_mul_overflow(x, y, &r);
    else if ((op == PEAR_DIVIDE || op == PEAR_REMAINDER) && y && !(x == INT64_MIN && y == -1))
        r = op == PEAR_DIVIDE ? x / y : x % y;
    else if (op == PEAR_POWER && y >= 0) {
        r = 1;
        while (y && !overflow) {
            if (y & 1) overflow = __builtin_mul_overflow(r, x, &r);
            y >>= 1;
            if (y && !overflow) overflow = __builtin_mul_overflow(x, x, &x);
        }
    } else return arithmetic_failure(c);
    return overflow ? arithmetic_failure(c) : pear_scalar_int(r);
}
static PearOperator operator_named(const char *name) {
    static const char *const names[] = {"+", "-", "*", "/", "%", "**", "==", "!=", "<", "<=", ">", ">=", "in", "and", "or", "implies"};
    for (size_t i = 0; i < sizeof(names) / sizeof(*names); ++i) if (!strcmp(name, names[i])) return (PearOperator)i;
    return PEAR_NO_OPERATOR;
}
PearValue *pear_operate(PearContext *c, PearOperator op, const PearValue *a, const PearValue *b) {
    if (op >= PEAR_EQUAL && op <= PEAR_IN) {
        PearScalar result = pear_test(c, op, a, b);
        PearValue *v = pear_box(result);
        if (!v) pear_fail(c, "out of memory");
        return v;
    }
    if (op >= PEAR_AND && op <= PEAR_IMPLIES) {
        int x = pear_as_bool(c, a), y = pear_as_bool(c, b);
        return pear_bool(op == PEAR_AND ? x && y : op == PEAR_OR ? x || y : !x || y);
    }
    const char *left, *right;
    size_t left_size, right_size, left_count, right_count;
    if (op == PEAR_ADD && a && b && (a->tag == PEAR_STRING || b->tag == PEAR_STRING) &&
        serialize(a, &left, &left_size, &left_count) && serialize(b, &right, &right_size, &right_count)) {
        if (left_size > SIZE_MAX - right_size - 1) return arithmetic_error(c);
        PearValue *v = text_new(PEAR_STRING, left_size + right_size, left_count + right_count);
        if (!v) { pear_fail(c, "out of memory"); return NULL; }
        memcpy(v->as.text.bytes, left, left_size); memcpy(v->as.text.bytes + left_size, right, right_size); return v;
    }
    if (!is_number(a) || !is_number(b)) return arithmetic_error(c);
    return pear_box(pear_operate_scalar(c, op, pear_unbox(c, a), pear_unbox(c, b)));
}
PearValue *pear_binary(PearContext *c, const char *op, const PearValue *a, const PearValue *b) {
    return pear_operate(c, operator_named(op), a, b);
}
const PearValue *pear_index_at(PearContext *c, const PearValue *v, PearScalar index) {
    PearValue key = {0};
    if (is_scalar(index.tag)) scalar_fill(&key, index);
    return pear_index(c, v, is_scalar(index.tag) ? &key : NULL);
}
void pear_set_index_at(PearContext *c, PearValue *v, PearScalar index, PearValue *owned) {
    PearValue key = {0};
    if (is_scalar(index.tag)) scalar_fill(&key, index);
    pear_set_index_owned(c, v, is_scalar(index.tag) ? &key : NULL, owned);
}
PearValue *pear_index_take_at(PearContext *c, PearValue *v, PearScalar index) {
    PearValue key = {0};
    if (is_scalar(index.tag)) scalar_fill(&key, index);
    return pear_index_take(c, v, is_scalar(index.tag) ? &key : NULL);
}
PearScalar pear_byte_at(PearContext *c, const PearValue *v, PearScalar index) {
    if (v && v->tag == PEAR_BYTES && (index.tag == PEAR_NAT || (index.tag == PEAR_INT && index.as.integer >= 0)) &&
        index.as.natural < v->as.text.size) return pear_byte(c, v, (size_t)index.as.natural);
    return pear_unbox(c, pear_index_at(c, v, index));
}
const PearValue *pear_field_at(PearContext *c, const PearValue *v, size_t position, const char *name) {
    if (v && v->tag == PEAR_OBJECT && position < v->as.object.count && !strcmp(v->as.object.names[position], name))
        return v->as.object.fields[position];
    return pear_field(c, v, name);
}
const PearValue *pear_item(PearContext *c, const PearValue *v, size_t position) {
    if (v && (is_sequence(v->tag) || v->tag == PEAR_MAP) && position < v->as.sequence.count) return v->as.sequence.items[position];
    pear_fail(c, "index out of bounds"); return NULL;
}
const PearValue *pear_item_key(PearContext *c, const PearValue *v, size_t position) {
    if (v && v->tag == PEAR_MAP && position < v->as.sequence.count) return v->as.sequence.keys[position];
    pear_fail(c, "index out of bounds"); return NULL;
}
PearScalar pear_byte(PearContext *c, const PearValue *v, size_t position) {
    if (v && v->tag == PEAR_BYTES && position < v->as.text.size) {
        PearScalar r = pear_scalar_nat((unsigned char)v->as.text.bytes[position]);
        r.frozen = 1; return r;
    }
    pear_fail(c, "index out of bounds"); return pear_no_scalar();
}
size_t pear_text_size(PearContext *c, const PearValue *v) { return require(c, v, PEAR_STRING) ? v->as.text.size : 0; }
PearValue *pear_character(PearContext *c, const PearValue *v, size_t *offset) {
    if (!v || v->tag != PEAR_STRING || *offset >= v->as.text.size) { pear_fail(c, "index out of bounds"); return NULL; }
    const char *text = v->as.text.bytes + *offset;
    size_t width = utf8_width((const unsigned char *)text, v->as.text.size - *offset);
    PearValue *character = pear_string(text, width);
    if (!character) { pear_fail(c, "out of memory"); return NULL; }
    pear_freeze(character); *offset += width; return character;
}
PearValue *pear_share(PearContext *c, const PearValue *v) {
    if (!v) { pear_fail(c, "cannot clone missing value"); return NULL; }
    return retain_value((PearValue *)v);
}
int pear_ready(PearContext *c) {
    if (pear_cancelled(c)) pear_fail(c, "task cancelled");
    return !c->error[0];
}

void pear_global_set(PearContext *c, const char *name, PearValue *owned) {
    if (c->batch_isolated) {
        pear_drop(c, owned);
        pear_fail(c, "batch callbacks cannot access globals");
        return;
    }
    Shared *s = c->shared;
    mutex_lock(&s->mutex);
    Global *g = s->globals;
    while (g && strcmp(g->name, name)) g = g->next;
    PearValue *old = NULL;
    if (g) { if (!g->borrowed) old = g->value; g->value = owned; g->borrowed = 0; }
    else {
        g = allocate(c, 1, sizeof(*g));
        if (g) {
            g->name = copy_string(name, strlen(name)); g->value = owned;
            if (!g->name) { free(g); g = NULL; }
            else { g->next = s->globals; s->globals = g; }
        }
        if (!g) { pear_fail(c, "out of memory"); old = owned; }
    }
    mutex_unlock(&s->mutex);
    if (old != owned || !g) pear_drop(c, old);
}
void pear_global_borrow(PearContext *c, const char *name, PearValue *borrowed) {
    if (c->batch_isolated) { pear_fail(c, "batch callbacks cannot access globals"); return; }
    if (!borrowed) { pear_fail(c, "cannot bind a missing borrow"); return; }
    Shared *s = c->shared;
    mutex_lock(&s->mutex);
    Global *g = s->globals;
    while (g && strcmp(g->name, name)) g = g->next;
    PearValue *old = NULL;
    if (g && !g->borrowed && g->value == borrowed) {
        mutex_unlock(&s->mutex); pear_fail(c, "cannot replace an owner by its own borrow"); return;
    }
    if (!g) {
        g = allocate(c, 1, sizeof(*g));
        if (g) {
            g->name = copy_string(name, strlen(name));
            if (!g->name) { free(g); g = NULL; }
            else { g->next = s->globals; s->globals = g; }
        }
    } else if (!g->borrowed) old = g->value;
    if (g) { g->value = borrowed; g->borrowed = 1; }
    else pear_fail(c, "out of memory");
    mutex_unlock(&s->mutex); pear_drop(c, old);
}
static PearValue *global_get(PearContext *c, const char *name, int take) {
    if (c->batch_isolated) { pear_fail(c, "batch callbacks cannot access globals"); return NULL; }
    Shared *s = c->shared;
    mutex_lock(&s->mutex);
    Global **link = &s->globals;
    while (*link && strcmp((*link)->name, name)) link = &(*link)->next;
    Global *g = *link; PearValue *value = g ? g->value : NULL;
    if (take && g && g->borrowed) {
        mutex_unlock(&s->mutex); pear_fail(c, "cannot take ownership of a borrowed global"); return NULL;
    }
    if (take && g) { *link = g->next; free(g->name); free(g); }
    mutex_unlock(&s->mutex);
    if (!value) pear_fail(c, "global does not exist or was moved");
    return value;
}
PearValue *pear_global(PearContext *c, const char *name) { return global_get(c, name, 0); }
PearValue *pear_global_take(PearContext *c, const char *name) { return global_get(c, name, 1); }
static size_t entry_bucket(const char *name) {
    uint32_t hash = 2166136261u;
    for (; *name; ++name) hash = (hash ^ (unsigned char)*name) * 16777619u;
    return hash % ENTRY_BUCKETS;
}
static Entry *entry_find(Shared *s, const char *name) {
    for (Entry *e = s->entry_buckets[entry_bucket(name)]; e; e = e->chain) if (!strcmp(e->name, name)) return e;
    return NULL;
}
void pear_set_resolver(PearContext *c, PearResolver resolver, void *data) {
    mutex_lock(&c->shared->mutex); c->shared->resolver = resolver; c->shared->resolver_data = data; mutex_unlock(&c->shared->mutex);
}
void pear_set_output(PearContext *c, const char *output_path, const char *error_path) {
    FILE *output = output_path ? fopen(output_path, "wb") : stdout;
    if (!output) { pear_fail(c, "cannot open output file"); return; }
    FILE *errors = error_path ? fopen(error_path, "wb") : stderr;
    if (!errors) {
        if (output != stdout) fclose(output);
        pear_fail(c, "cannot open error file"); return;
    }
    Shared *s = c->shared;
    mutex_lock(&s->output_mutex);
    FILE *old_output = s->output, *old_errors = s->errors;
    s->output = output; s->errors = errors;
    if (old_output != stdout) fclose(old_output);
    if (old_errors != stderr) fclose(old_errors);
    mutex_unlock(&s->output_mutex);
}
void pear_record_begin(PearContext *c, const char *path) {
    if (!path) { pear_fail(c, "recording path is required"); return; }
#if defined(__wasm__)
    pear_fail(c, "capability unavailable: WebAssembly recording filesystem");
#else
    size_t n = strlen(path);
    if (n > SIZE_MAX - 6) { pear_fail(c, "recording path is too long"); return; }
    char *full = allocate(c, n + 6, 1);
    if (!full) return;
    memcpy(full, path, n);
    if (n < 5 || strcmp(path + n - 5, ".json")) memcpy(full + n, ".json", 6);
    Shared *s = c->shared;
    mutex_lock(&s->recording_mutex);
    if (s->recording) { mutex_unlock(&s->recording_mutex); free(full); pear_fail(c, "recording is already active"); return; }
    FILE *file = fopen(full, "wb"); free(full);
    if (!file) { mutex_unlock(&s->recording_mutex); pear_fail(c, "cannot open recording file"); return; }
    if (fputs("{\"version\":1,\"calls\":[", file) == EOF) {
        fclose(file); mutex_unlock(&s->recording_mutex); pear_fail(c, "cannot write recording header"); return;
    }
    s->recording = file; s->recorded_calls = 0; s->recording_error[0] = 0;
    atomic_store(&s->recording_active, 1);
    mutex_unlock(&s->recording_mutex);
#endif
}
static void record_close(PearContext *c) {
    Shared *s = c->shared;
    mutex_lock(&s->recording_mutex);
    if (s->recording) {
        atomic_store(&s->recording_active, 0);
        int failed = fputs("]}\n", s->recording) == EOF;
        if (fclose(s->recording)) failed = 1;
        s->recording = NULL;
        if (failed && !s->recording_error[0]) snprintf(s->recording_error, sizeof(s->recording_error), "cannot save recording");
    }
    if (s->recording_error[0]) pear_fail(c, s->recording_error);
    mutex_unlock(&s->recording_mutex);
}
void pear_record_end(PearContext *c) {
    if (c->groups) { pear_fail(c, "join task scopes before ending recording"); return; }
    scheduler_shutdown(c);
    globals_drop(c);
    record_close(c);
}
int pear_start_failure(void) {
    fputs("cannot allocate runtime context\n", stderr);
    return 1;
}
int pear_finish(PearContext *c, PearValue *out, int *failed) {
    int reported = pear_tag(out) == PEAR_RESULT && !pear_result_is_ok(c, out);
    int status = reported;
    if (reported) pear_report_error(c, pear_result_value(c, out));
    pear_drop(c, out);
    pear_record_end(c);
    if (pear_context_failed(c)) {
        const char *message = pear_context_error(c);
        if (!reported || strcmp(message, "task cancelled")) {
            PearValue *error = pear_string(message, strlen(message));
            pear_report_error(c, error);
            pear_drop(c, error);
        }
        status = 1;
    }
    if (failed) *failed = status;
    if (!status) status = pear_exit_code(c);
    pear_context_free(c);
    return status;
}
void pear_register(PearContext *c, const char *name, PearFunction function, const char *modes) {
    if (!name || !modes) { pear_fail(c, "invalid function registration"); return; }
    Shared *s = c->shared;
    char *copy = copy_string(modes, strlen(modes));
    if (!copy) { pear_fail(c, "out of memory"); return; }
    mutex_lock(&s->mutex);
    Entry *e = entry_find(s, name);
    if (!e) {
        e = allocate(c, 1, sizeof(*e));
        if (e) {
            e->name = copy_string(name, strlen(name));
            if (!e->name) { free(e); e = NULL; }
            else {
                Entry **bucket = &s->entry_buckets[entry_bucket(name)];
                e->next = s->entries; s->entries = e; e->chain = *bucket; *bucket = e;
            }
        }
    }
    if (e) { free(e->modes); e->modes = copy; if (function) e->function = function; }
    else { free(copy); pear_fail(c, "out of memory"); }
    mutex_unlock(&s->mutex);
}
void pear_register_infallible(PearContext *c, const char *name) {
    if (!name) { pear_fail(c, "invalid function registration"); return; }
    mutex_lock(&c->shared->mutex);
    Entry *entry = entry_find(c->shared, name);
    if (entry) entry->infallible = 1;
    else pear_fail(c, "register parameter modes before marking a function infallible");
    mutex_unlock(&c->shared->mutex);
}
int pear_function_infallible(PearContext *c, const PearValue *function) {
    if (!require(c, function, PEAR_FUNCTION)) return 0;
    mutex_lock(&c->shared->mutex);
    Entry *entry = entry_find(c->shared, function->as.function.name);
    int infallible = entry && entry->infallible;
    mutex_unlock(&c->shared->mutex);
    return infallible;
}
/* modes receives a copy because another task may register the name again. */
static PearFunction resolve_counted(PearContext *c, const char *name, char **modes, size_t *count) {
    Shared *s = c->shared;
    mutex_lock(&s->mutex);
    Entry *e = entry_find(s, name);
    if (!e) {
        mutex_unlock(&s->mutex);
        pear_register(c, name, NULL, "");
        mutex_lock(&s->mutex); e = entry_find(s, name);
    }
    if (!e) { mutex_unlock(&s->mutex); return NULL; }
#if !defined(__wasm__)
    while (e->resolving) pthread_cond_wait(&s->resolved, &s->mutex);
#endif
    if (!e->function && s->resolver) {
        e->resolving = 1;
        PearResolver resolver = s->resolver; void *data = s->resolver_data;
        mutex_unlock(&s->mutex);
        PearFunction function = resolver(c, name, data);
        mutex_lock(&s->mutex);
        if (function) e->function = function;
        e->resolving = 0;
#if !defined(__wasm__)
        pthread_cond_broadcast(&s->resolved);
#endif
    }
    PearFunction function = e->function;
    if (modes) *modes = copy_string(e->modes, strlen(e->modes));
    if (count) *count = strlen(e->modes);
    mutex_unlock(&s->mutex);
    return function;
}
#if !defined(__wasm__)
static PearFunction resolve(PearContext *c, const char *name, char **modes) { return resolve_counted(c, name, modes, NULL); }
#endif
void *pear_resolve_direct(PearContext *c, const char *name) {
    static const char prefix[] = "$direct:";
    Shared *s = c->shared;
    mutex_lock(&s->mutex);
    PearResolver resolver = s->resolver; void *data = s->resolver_data;
    mutex_unlock(&s->mutex);
    size_t n = strlen(name);
    char *entry = resolver ? allocate(c, n + sizeof(prefix), 1) : NULL;
    PearFunction function = NULL;
    if (entry) {
        memcpy(entry, prefix, sizeof(prefix) - 1); memcpy(entry + sizeof(prefix) - 1, name, n);
        function = resolver(c, entry, data);
        free(entry);
    }
    if (!function) pear_fail(c, "compiled function is not available");
    void *address = NULL;
    memcpy(&address, &function, sizeof(address));
    return address;
}
PearValue *pear_call(PearContext *c, const char *name, size_t argc, PearValue *const *argv) {
    size_t expected = 0;
    PearFunction function = resolve_counted(c, name, NULL, &expected);
    if (pear_ready(c)) {
        if (!function) return pear_builtin(c, name, argc, argv);
        if (expected == argc) return function(c, argc, argv);
        pear_fail(c, "function argument count mismatch");
    }
    Shared *s = c->shared;
    mutex_lock(&s->mutex);
    Entry *e = entry_find(s, name);
    char *modes = e ? copy_string(e->modes, strlen(e->modes)) : NULL;
    mutex_unlock(&s->mutex);
    for (size_t i = 0; modes && i < argc && modes[i]; ++i) if (modes[i] == 't') pear_drop(c, argv[i]);
    free(modes); return NULL;
}
PearValue *pear_function(PearContext *c, const char *name, size_t count, PearValue *const *captures) {
    PearValue *v = value_new(PEAR_FUNCTION);
    if (v) {
        v->as.function.name = copy_string(name, strlen(name));
        v->as.function.captures = allocate(c, count, sizeof(PearValue *));
        if (v->as.function.name && v->as.function.captures) {
            if (count) memcpy(v->as.function.captures, captures, count * sizeof(PearValue *));
            v->as.function.count = count; return v;
        }
        pear_drop(c, v);
    }
    for (size_t i = 0; i < count; ++i) pear_drop(c, captures[i]);
    pear_fail(c, "out of memory"); return NULL;
}
PearValue *pear_function_borrowed(PearContext *c, const char *name, size_t count, PearValue *const *captures) {
    PearValue *v = value_new(PEAR_FUNCTION);
    if (!v) { pear_fail(c, "out of memory"); return NULL; }
    v->as.function.name = copy_string(name, strlen(name));
    v->as.function.captures = allocate(c, count, sizeof(PearValue *));
    v->as.function.borrowed = allocate(c, count, 1);
    if (!v->as.function.name || !v->as.function.captures || !v->as.function.borrowed) {
        pear_drop(c, v); pear_fail(c, "cannot allocate closure"); return NULL;
    }
    for (size_t i = 0; i < count; ++i) {
        int loan = noncopyable(captures[i]);
        v->as.function.captures[i] = loan ? captures[i] : pear_clone(c, captures[i]);
        v->as.function.borrowed[i] = (unsigned char)loan; ++v->as.function.count;
        if (!v->as.function.captures[i]) { pear_drop(c, v); return NULL; }
    }
    return v;
}
PearValue *pear_invoke(PearContext *c, const PearValue *function, size_t count, PearValue *const *argv) {
    if (!require(c, function, PEAR_FUNCTION)) return NULL;
    size_t captures = function->as.function.count;
    if (count > SIZE_MAX - captures) { pear_fail(c, "argument size overflow"); return NULL; }
    PearValue **arguments = allocate(c, count + captures, sizeof(PearValue *));
    if (!arguments) return NULL;
    if (captures) memcpy(arguments, function->as.function.captures, captures * sizeof(PearValue *));
    if (count) memcpy(arguments + captures, argv, count * sizeof(PearValue *));
    PearValue *result = pear_call(c, function->as.function.name, count + captures, arguments);
    free(arguments); return result;
}

static PearValue *resource_value(PearContext *c, enum ResourceKind kind) {
    PearValue *v = value_new(PEAR_RESOURCE);
    Resource *r = allocate(c, 1, sizeof(*r));
    if (!v || !r) { free(v); free(r); pear_fail(c, "out of memory"); return NULL; }
    atomic_init(&r->references, 1); mutex_init(&r->mutex); r->kind = kind; r->descriptor = -1;
    v->as.resource = r; return v;
}
static void packed_drop(void *state);
static void resource_drop(PearContext *c, Resource *r) {
    if (!r || atomic_fetch_sub(&r->references, 1) != 1) return;
#ifdef PEAR_UI
    if (r->kind == RESOURCE_UI) ui_release(c, r);
#endif
    if (r->kind == RESOURCE_BATCH_POOL) batch_pool_drop(r);
#if !defined(__wasm__)
    if (r->kind == RESOURCE_SOCKET && r->descriptor >= 0) close(r->descriptor);
#endif
#ifdef PEAR_DESKTOP
    if (r->kind == RESOURCE_WINDOW && r->window) {
        // Result allocation failure can drop the payload without a context.
        Shared *s = r->window_owner;
        if (pthread_equal(pthread_self(), s->main_thread)) pear_window_free(r->window);
        else {
            // A task can receive ownership, but only the main thread can release native views.
            mutex_lock(&s->mutex);
            r->window->next = s->deferred_windows;
            s->deferred_windows = r->window;
            mutex_unlock(&s->mutex);
        }
    }
#endif
    if (r->kind == RESOURCE_PACKED_INTS || r->kind == RESOURCE_PACKED_NATS) packed_drop(r->state);
    else std_resource_drop(r);
    pear_drop(c, r->value); free(r->used); free(r->regex); mutex_free(&r->mutex); free(r);
}
static Resource *get_resource(PearContext *c, const PearValue *v, enum ResourceKind kind) {
    if (!require(c, v, PEAR_RESOURCE)) return NULL;
    if (v->as.resource->kind != kind) { pear_fail(c, "resource type mismatch"); return NULL; }
    return v->as.resource;
}
static const char *c_string(PearContext *c, const PearValue *v) {
    size_t n = 0;
    const char *s = pear_as_string(c, v, &n);
    if (memchr(s, 0, n)) { pear_fail(c, "OS strings must not contain NUL"); return NULL; }
    return pear_context_failed(c) ? NULL : s;
}
/* The caller frees the bytes. NULL with no error text means pear_fail has the reason. */
static char *read_bytes(PearContext *c, const char *path, size_t *size, const char **error) {
    *size = 0; *error = NULL;
    FILE *file = fopen(path, "rb");
    if (!file) { *error = strerror(errno); return NULL; }
    size_t capacity = 4096;
    char *data = allocate(c, capacity, 1);
    if (!data) { fclose(file); return NULL; }
    for (;;) {
        *size += fread(data + *size, 1, capacity - *size, file);
        if (ferror(file)) { int code = errno; fclose(file); free(data); *error = strerror(code); return NULL; }
        if (feof(file)) break;
        if (capacity > SIZE_MAX / 2) { fclose(file); free(data); *error = "file is too large"; return NULL; }
        capacity *= 2;
        char *next = realloc(data, capacity);
        if (!next) { fclose(file); free(data); pear_fail(c, "out of memory"); return NULL; }
        data = next;
    }
    fclose(file);
    return data;
}
#if !defined(__wasm__)
static PearValue *read_file(PearContext *c, const char *path, const char *error_type) {
    size_t size;
    const char *error;
    char *data = read_bytes(c, path, &size, &error);
    if (!data) return error ? error_result(c, error_type, error) : NULL;
    PearValue *text = pear_string(data, size); free(data);
    return text ? pear_result(1, text) : error_result(c, error_type, "file is not valid UTF-8");
}
#endif

/* Replay has a bounded JSON reader. It accepts JSON data, never source code. */
typedef struct Json { PearContext *context; const char *p, *end; unsigned depth; int invalid; } Json;
static void json_space(Json *j) { while (j->p < j->end && (*j->p == ' ' || *j->p == '\n' || *j->p == '\r' || *j->p == '\t')) ++j->p; }
static PearValue *json_value(Json *j);
static int hex_digit(unsigned char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}
static unsigned json_hex(Json *j) {
    unsigned n = 0;
    for (int i = 0; i < 4; ++i) {
        if (j->p == j->end || hex_digit((unsigned char)*j->p) < 0) { j->invalid = 1; return 0; }
        n = (n << 4) | (unsigned)hex_digit((unsigned char)*j->p++);
    }
    return n;
}
static size_t utf8_encode(char *text, unsigned code) {
    if (code < 0x80) { text[0] = (char)code; return 1; }
    size_t size = code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
    for (size_t i = size; --i; code >>= 6) text[i] = (char)(0x80 | (code & 63));
    text[0] = (char)((0xf00 >> size) | code);
    return size;
}
/* Running out of memory is a failure, not invalid JSON. */
static PearValue *json_made(Json *j, PearValue *v) {
    if (!v) pear_fail(j->context, "out of memory");
    return v;
}
/* Start after the opening quote. Escapes never expand beyond their source length. */
static size_t json_decode_string(Json *j, char *text) {
    size_t n = 0;
    int closed = 0;
    while (j->p < j->end && !j->invalid) {
        unsigned char c = (unsigned char)*j->p++;
        if (c == '"') { closed = 1; break; }
        if (c < 0x20) { j->invalid = 1; break; }
        if (c != '\\') { text[n++] = (char)c; continue; }
        if (j->p == j->end) { j->invalid = 1; break; }
        c = (unsigned char)*j->p++;
        switch (c) {
            case '"': case '\\': case '/': text[n++] = (char)c; break;
            case 'b': text[n++] = '\b'; break;
            case 'f': text[n++] = '\f'; break;
            case 'n': text[n++] = '\n'; break;
            case 'r': text[n++] = '\r'; break;
            case 't': text[n++] = '\t'; break;
            case 'u': {
                unsigned code = json_hex(j);
                if (code >= 0xd800 && code <= 0xdbff) {
                    if (j->end - j->p < 6 || j->p[0] != '\\' || j->p[1] != 'u') { j->invalid = 1; break; }
                    j->p += 2; unsigned low = json_hex(j);
                    if (low < 0xdc00 || low > 0xdfff) { j->invalid = 1; break; }
                    code = 0x10000 + ((code - 0xd800) << 10) + low - 0xdc00;
                } else if (code >= 0xdc00 && code <= 0xdfff) { j->invalid = 1; break; }
                n += utf8_encode(text + n, code);
                break;
            }
            default: j->invalid = 1; break;
        }
    }
    if (!closed) j->invalid = 1;
    return n;
}
static PearValue *json_string(Json *j) {
    if (j->p == j->end || *j->p++ != '"') { j->invalid = 1; return NULL; }
    /* Text without escapes is copied in one step. */
    const char *close = j->p;
    while (close < j->end && *close != '"' && *close != '\\' && (unsigned char)*close >= 0x20) ++close;
    if (close < j->end && *close == '"') {
        size_t n = (size_t)(close - j->p), scalars;
        const char *text = j->p;
        j->p = close + 1;
        if (utf8_count(text, n, &scalars)) return json_made(j, text_copy(PEAR_STRING, text, n, scalars));
        j->invalid = 1; return NULL;
    }
    while (close < j->end && *close != '"') close += *close == '\\' && j->end - close > 1 ? 2 : 1;
    char *text = allocate(j->context, (size_t)(close - j->p) + 1, 1);
    if (!text) { j->invalid = 1; return NULL; }
    size_t n = json_decode_string(j, text), scalars;
    PearValue *v = !j->invalid ? pear_string(text, n) : NULL;
    if (!v) {
        if (!j->invalid && utf8_count(text, n, &scalars)) pear_fail(j->context, "out of memory");
        j->invalid = 1;
    }
    free(text); return v;
}
static int append_owned(PearContext *c, PearValue *list, PearValue *item) {
    if (!item) { pear_fail(c, "out of memory"); return 0; }
    if (!reserve_one(c, list)) { pear_drop(c, item); return 0; }
    list->as.sequence.items[list->as.sequence.count++] = item; return 1;
}
/* The JSON scanner has already checked the sign and decimal digits. */
static PearValue *json_integer(Json *j, const char *digits) {
    int negative = *digits == '-';
    if (negative) ++digits;
    uint64_t limit = negative ? (uint64_t)INT64_MAX + 1 : UINT64_MAX;
    uint64_t value = 0;
    while (digits < j->p) {
        unsigned digit = *digits++ - '0';
        if (value > (limit - digit) / 10) return NULL;
        value = value * 10 + digit;
    }
    if (negative) {
        int64_t integer = value == limit ? INT64_MIN : -(int64_t)value;
        return json_made(j, pear_int(integer));
    }
    return json_made(j, value <= INT64_MAX ? pear_int((int64_t)value) : pear_nat(value));
}
static PearValue *json_value(Json *j) {
    json_space(j);
    if (j->p == j->end || ++j->depth > 128) { j->invalid = 1; return NULL; }
    PearValue *v = NULL;
    if (*j->p == '"') v = json_string(j);
    else if (*j->p == '[' || *j->p == '{') {
        int map = *j->p++ == '{'; char end = map ? '}' : ']';
        v = json_made(j, map ? pear_map(j->context, 0, NULL, NULL) : pear_sequence(j->context, PEAR_LIST, 0, NULL));
        json_space(j);
        if (j->p < j->end && *j->p == end) ++j->p;
        else while (v && !j->invalid) {
            PearValue *key = NULL;
            if (map) {
                json_space(j); key = json_string(j); json_space(j);
                if (j->p == j->end || *j->p++ != ':') j->invalid = 1;
            }
            PearValue *item = j->invalid ? NULL : json_value(j);
            if (!item) j->invalid = 1;
            else if (map) {
                uint32_t hash = 0;
                if (map_locate(v, key, &hash) != SIZE_MAX) { pear_drop(j->context, item); j->invalid = 1; }
                else { if (!map_append_owned(j->context, v, key, item, hash)) j->invalid = 1; key = NULL; }
            } else if (!append_owned(j->context, v, item)) j->invalid = 1;
            pear_drop(j->context, key);
            json_space(j);
            if (j->p == j->end) { j->invalid = 1; break; }
            if (*j->p == end) { ++j->p; break; }
            if (*j->p++ != ',') j->invalid = 1;
        }
    } else if (j->end - j->p >= 4 && !memcmp(j->p, "true", 4)) { j->p += 4; v = json_made(j, pear_bool(1)); }
    else if (j->end - j->p >= 5 && !memcmp(j->p, "false", 5)) { j->p += 5; v = json_made(j, pear_bool(0)); }
    else if (j->end - j->p >= 4 && !memcmp(j->p, "null", 4)) { j->p += 4; v = json_made(j, pear_unit()); }
    else {
        const char *start = j->p;
        if (j->p < j->end && *j->p == '-') ++j->p;
        if (j->p == j->end || *j->p < '0' || *j->p > '9') j->invalid = 1;
        else if (*j->p == '0') ++j->p;
        else while (j->p < j->end && *j->p >= '0' && *j->p <= '9') ++j->p;
        int floating = 0;
        if (j->p < j->end && *j->p == '.') {
            floating = 1; ++j->p;
            if (j->p == j->end || *j->p < '0' || *j->p > '9') j->invalid = 1;
            while (j->p < j->end && *j->p >= '0' && *j->p <= '9') ++j->p;
        }
        if (j->p < j->end && (*j->p == 'e' || *j->p == 'E')) {
            floating = 1; ++j->p;
            if (j->p < j->end && (*j->p == '+' || *j->p == '-')) ++j->p;
            if (j->p == j->end || *j->p < '0' || *j->p > '9') j->invalid = 1;
            while (j->p < j->end && *j->p >= '0' && *j->p <= '9') ++j->p;
        }
        if (!j->invalid && !floating) v = json_integer(j, start);
        else if (!j->invalid) {
            char *number = copy_string(start, (size_t)(j->p - start));
            if (!number) { pear_fail(j->context, "out of memory"); j->invalid = 1; }
            else {
                errno = 0;
                double n = strtod(number, NULL);
                if (isfinite(n)) v = json_made(j, pear_float(n));
                free(number);
            }
        }
    }
    --j->depth;
    if (!v || j->invalid) { pear_drop(j->context, v); j->invalid = 1; return NULL; }
    return v;
}
static const PearValue *member(const PearValue *map, const char *name) {
    if (!map || map->tag != PEAR_MAP) return NULL;
    for (size_t i = 0; i < map->as.sequence.count; ++i) {
        const PearValue *key = map->as.sequence.keys[i];
        if (key->tag == PEAR_STRING && key->as.text.size == strlen(name) && !memcmp(key->as.text.bytes, name, strlen(name)))
            return map->as.sequence.items[i];
    }
    return NULL;
}
static int text_equal(const PearValue *v, const char *text) {
    return v && v->tag == PEAR_STRING && strlen(text) == v->as.text.size && !memcmp(text, v->as.text.bytes, v->as.text.size);
}
static const PearValue *typed_field(const PearValue *v, const char *name, int replay) {
    if (replay) {
        const PearValue *fields = member(v, "fields");
        return fields ? member(fields, name) : !strcmp(name, "message") ? member(v, "message") : NULL;
    }
    for (size_t i = 0; i < v->as.object.count; ++i)
        if (!strcmp(v->as.object.names[i], name)) return v->as.object.fields[i];
    return NULL;
}
static PearValue *typed_decode(PearContext *, const PearValue *, const PearType *, unsigned, int);
static int typed_accepts(PearContext *c, const PearValue *v, const PearType *t, int replay, unsigned depth) {
    if (!v || !t || depth > 128 || (t->count && !t->children)) return 0;
    if (t->kind == PEAR_TYPE_UNION) {
        size_t matches = 0;
        for (size_t i = 0; i < t->count; ++i) matches += typed_accepts(c, v, t->children[i], replay, depth + 1);
        return replay && !t->name ? matches == 1 : matches != 0;
    }
    if (t->kind == PEAR_TYPE_REFINEMENT) {
        if (t->count != 1 || !t->refinement_check || !typed_accepts(c, v, t->children[0], replay, depth + 1)) return 0;
        PearValue *base = replay ? typed_decode(c, v, t->children[0], depth + 1, 0) : retain_value((PearValue *)v);
        PearValue *checked = base ? t->refinement_check(c, 1, &base) : NULL;
        int valid = checked && checked->tag == PEAR_BOOL && checked->as.boolean && !pear_context_failed(c);
        pear_drop(c, checked); pear_drop(c, base); return valid;
    }
    if (t->kind == PEAR_TYPE_INT) return v->tag == PEAR_INT || (replay && v->tag == PEAR_NAT && v->as.natural <= INT64_MAX);
    if (t->kind == PEAR_TYPE_NAT) return v->tag == PEAR_NAT || (replay && v->tag == PEAR_INT && v->as.integer >= 0);
    if (t->kind == PEAR_TYPE_FLOAT) return (v->tag == PEAR_FLOAT && isfinite(v->as.floating)) || (replay && (v->tag == PEAR_INT || v->tag == PEAR_NAT));
    if (t->kind <= PEAR_TYPE_STRING) return v->tag == (PearTag)t->kind;
    if (t->kind == PEAR_TYPE_BYTES) {
        if (!replay) return v->tag == PEAR_BYTES;
        const PearValue *bytes = member(v, "$bytes");
        if (!bytes || bytes->tag != PEAR_LIST || v->as.sequence.count != 1) return 0;
        for (size_t i = 0; i < bytes->as.sequence.count; ++i) {
            const PearValue *byte = bytes->as.sequence.items[i];
            if (byte->tag != PEAR_INT || byte->as.integer < 0 || byte->as.integer > 255) return 0;
        }
        return 1;
    }
    if (t->kind == PEAR_TYPE_RESULT) {
        if (t->count != 2) return 0;
        const PearValue *ok = replay ? member(v, "Ok") : v->tag == PEAR_RESULT && v->as.result.ok ? v->as.result.value : NULL;
        const PearValue *err = replay ? member(v, "Err") : v->tag == PEAR_RESULT && !v->as.result.ok ? v->as.result.value : NULL;
        if (replay && (v->tag != PEAR_MAP || v->as.sequence.count != 1)) return 0;
        return ok ? typed_accepts(c, ok, t->children[0], replay, depth + 1) :
            err && typed_accepts(c, err, t->children[1], replay, depth + 1);
    }
    if (t->kind == PEAR_TYPE_OBJECT) {
        if (!t->name || (t->count && !t->field_names)) return 0;
        if (replay) {
            const PearValue *fields = member(v, "fields");
            if (!text_equal(member(v, "type"), t->name) || v->as.sequence.count != 2) return 0;
            if (fields ? fields->tag != PEAR_MAP || fields->as.sequence.count != t->count :
                t->count != 1 || strcmp(t->field_names[0], "message")) return 0;
        } else if (v->tag != PEAR_OBJECT || strcmp(v->as.object.name, t->name) || v->as.object.count != t->count) return 0;
        for (size_t i = 0; i < t->count; ++i)
            if (!typed_accepts(c, typed_field(v, t->field_names[i], replay), t->children[i], replay, depth + 1)) return 0;
        return 1;
    }
    if (t->kind == PEAR_TYPE_MAP) {
        if (t->count != 2 || v->tag != PEAR_MAP) return 0;
        const PearValue *pairs = replay && v->as.sequence.count == 1 ? member(v, "$map") : NULL;
        if (pairs && pairs->tag != PEAR_LIST) return 0;
        size_t count = pairs ? pairs->as.sequence.count : v->as.sequence.count;
        for (size_t i = 0; i < count; ++i) {
            const PearValue *pair = pairs ? pairs->as.sequence.items[i] : NULL;
            if (pair && (pair->tag != PEAR_LIST || pair->as.sequence.count != 2)) return 0;
            const PearValue *key = pair ? pair->as.sequence.items[0] : v->as.sequence.keys[i];
            const PearValue *item = pair ? pair->as.sequence.items[1] : v->as.sequence.items[i];
            if (!typed_accepts(c, key, t->children[0], replay, depth + 1) ||
                !typed_accepts(c, item, t->children[1], replay, depth + 1)) return 0;
            if (pairs) for (size_t j = 0; j < i; ++j)
                if (pear_equal(key, pairs->as.sequence.items[j]->as.sequence.items[0])) return 0;
        }
        return 1;
    }
    if (t->kind == PEAR_TYPE_LIST || t->kind == PEAR_TYPE_SET || t->kind == PEAR_TYPE_TUPLE) {
        if (v->tag != (replay ? PEAR_LIST : (PearTag)t->kind) ||
            (t->kind == PEAR_TYPE_TUPLE ? t->count != v->as.sequence.count : t->count != 1)) return 0;
        for (size_t i = 0; i < v->as.sequence.count; ++i)
            if (!typed_accepts(c, v->as.sequence.items[i], t->children[t->kind == PEAR_TYPE_TUPLE ? i : 0], replay, depth + 1)) return 0;
        return 1;
    }
    if (replay || v->tag != (PearTag)t->kind) return 0;
    if (t->kind == PEAR_TYPE_RESOURCE) {
        if (!t->name) return 0;
        switch (v->as.resource->kind) {
            case RESOURCE_BATCH_POOL: return !strcmp(t->name, "std.concurrency.Pool");
            case RESOURCE_REPLAY: return !strcmp(t->name, "Replay");
            case RESOURCE_ITERATOR: return !strcmp(t->name, "std.data.Iterator");
            case RESOURCE_PACKED_INTS: return !strcmp(t->name, "std.data.PackedInts");
            case RESOURCE_PACKED_NATS: return !strcmp(t->name, "std.data.PackedNats");
            case RESOURCE_LOCK: return !strcmp(t->name, "std.concurrency.Lock");
            case RESOURCE_SOCKET: return !strcmp(t->name, "std.net.Socket");
            case RESOURCE_WINDOW: return !strcmp(t->name, "std.desktop.Window");
#ifdef PEAR_UI
            case RESOURCE_UI: return !strcmp(t->name, "std.ui.Ui");
#endif
            case RESOURCE_REGEX: return !strcmp(t->name, "std.regex.Regex");
            case RESOURCE_SECRET: return !strcmp(t->name, "std.secret.Secret");
            case RESOURCE_STDOUT_WRITER: return !strcmp(t->name, "std.stream.StdoutWriter");
            case RESOURCE_BUILDER: return !strcmp(t->name, "std.builder.Builder");
            case RESOURCE_READER: return !strcmp(t->name, "std.stream.Reader");
            case RESOURCE_WRITER: return !strcmp(t->name, "std.stream.Writer");
            case RESOURCE_DOCUMENT: return !strcmp(t->name, "std.json.Document");
            case RESOURCE_JSON_PARSER: return !strcmp(t->name, "std.json.Parser");
        }
    }
    return t->kind == PEAR_TYPE_FUNCTION || t->kind == PEAR_TYPE_TASK || t->kind == PEAR_TYPE_JSON_CURSOR;
}
/* Shape validation precedes construction. No destructor is attached to an
 * unvalidated object; refinement probes never attach user destructors. */
static PearValue *typed_decode(PearContext *c, const PearValue *v, const PearType *t, unsigned depth, int destructors) {
    if (depth > 128) { pear_fail(c, "Replay value exceeds maximum depth"); return NULL; }
    if (t->kind == PEAR_TYPE_REFINEMENT) return typed_decode(c, v, t->children[0], depth + 1, destructors);
    if (t->kind == PEAR_TYPE_UNION) {
        for (size_t i = 0; i < t->count; ++i)
            if (typed_accepts(c, v, t->children[i], 1, depth + 1)) return typed_decode(c, v, t->children[i], depth + 1, destructors);
        return NULL;
    }
    if (t->kind == PEAR_TYPE_INT) return pear_int(pear_as_int(c, v));
    if (t->kind == PEAR_TYPE_NAT) return pear_nat(pear_as_nat(c, v));
    if (t->kind == PEAR_TYPE_FLOAT) return pear_float(pear_as_float(c, v));
    if (t->kind <= PEAR_TYPE_STRING) return pear_clone(c, v);
    if (t->kind == PEAR_TYPE_BYTES) {
        const PearValue *bytes = member(v, "$bytes");
        size_t count = bytes->as.sequence.count;
        uint8_t *data = allocate(c, count, 1);
        if (!data) return NULL;
        for (size_t i = 0; i < count; ++i) data[i] = (uint8_t)bytes->as.sequence.items[i]->as.integer;
        PearValue *result = pear_bytes(data, count); free(data); return result;
    }
    if (t->kind == PEAR_TYPE_RESULT) {
        const PearValue *ok = member(v, "Ok");
        PearValue *payload = typed_decode(c, ok ? ok : member(v, "Err"), t->children[ok ? 0 : 1], depth + 1, destructors);
        return payload ? pear_result(ok != NULL, payload) : NULL;
    }
    const PearValue *pairs = t->kind == PEAR_TYPE_MAP && v->as.sequence.count == 1 ? member(v, "$map") : NULL;
    size_t count = t->kind == PEAR_TYPE_OBJECT ? t->count : pairs ? pairs->as.sequence.count : v->as.sequence.count;
    PearValue **items = allocate(c, count, sizeof(PearValue *));
    PearValue **keys = t->kind == PEAR_TYPE_MAP ? allocate(c, count, sizeof(PearValue *)) : NULL;
    if (!items || (t->kind == PEAR_TYPE_MAP && !keys)) { free(items); free(keys); return NULL; }
    for (size_t i = 0; i < count; ++i) {
        const PearValue *raw = t->kind == PEAR_TYPE_OBJECT ? typed_field(v, t->field_names[i], 1) :
            pairs ? pairs->as.sequence.items[i]->as.sequence.items[1] : v->as.sequence.items[i];
        const PearType *child = t->children[t->kind == PEAR_TYPE_OBJECT || t->kind == PEAR_TYPE_TUPLE ? i : t->kind == PEAR_TYPE_MAP ? 1 : 0];
        items[i] = typed_decode(c, raw, child, depth + 1, destructors);
        if (keys) keys[i] = typed_decode(c, pairs ? pairs->as.sequence.items[i]->as.sequence.items[0] :
            v->as.sequence.keys[i], t->children[0], depth + 1, destructors);
        if (!items[i] || (keys && !keys[i])) {
            for (size_t j = 0; j <= i; ++j) { pear_drop(c, items[j]); if (keys) pear_drop(c, keys[j]); }
            free(items); free(keys); return NULL;
        }
    }
    PearValue *result = t->kind == PEAR_TYPE_OBJECT ?
        pear_object_owned(c, t->name, count, t->field_names, items, destructors ? t->destructor : NULL) :
        t->kind == PEAR_TYPE_MAP ? pear_map_owned(c, count, keys, items) : pear_sequence_owned(c, (PearTag)t->kind, count, items);
    free(items); free(keys); return result;
}
static PearValue *json_projection(PearContext *c, const PearValue *v, unsigned depth) {
    if (!v || depth > 120) { pear_fail(c, "recording value exceeds maximum depth"); return NULL; }
    if (v->tag <= PEAR_STRING) {
        if (v->tag != PEAR_FLOAT || isfinite(v->as.floating)) return pear_clone(c, v);
    } else if (v->tag == PEAR_RESULT || v->tag == PEAR_OBJECT || v->tag == PEAR_BYTES) {
        PearValue *keys[2] = {NULL, NULL}, *values[2] = {NULL, NULL};
        size_t count = v->tag == PEAR_OBJECT ? 2 : 1;
        keys[0] = pear_string(v->tag == PEAR_RESULT ? v->as.result.ok ? "Ok" : "Err" : v->tag == PEAR_OBJECT ? "type" : "$bytes",
            v->tag == PEAR_RESULT ? v->as.result.ok ? 2 : 3 : v->tag == PEAR_OBJECT ? 4 : 6);
        if (v->tag == PEAR_RESULT) values[0] = json_projection(c, v->as.result.value, depth + 1);
        else if (v->tag == PEAR_OBJECT) {
            values[0] = pear_string(v->as.object.name, strlen(v->as.object.name)); keys[1] = pear_string("fields", 6);
            values[1] = pear_map(c, 0, NULL, NULL);
            for (size_t i = 0; values[1] && i < v->as.object.count; ++i) {
                PearValue *key = pear_string(v->as.object.names[i], strlen(v->as.object.names[i]));
                PearValue *item = json_projection(c, v->as.object.fields[i], depth + 2);
                if (key && item) pear_set_index(c, values[1], key, item);
                else pear_fail(c, "cannot project object field");
                pear_drop(c, key); pear_drop(c, item);
            }
        } else {
            values[0] = pear_sequence(c, PEAR_LIST, 0, NULL);
            for (size_t i = 0; values[0] && i < v->as.text.size; ++i) {
                PearValue *byte = pear_int((unsigned char)v->as.text.bytes[i]);
                if (!byte || !append_owned(c, values[0], byte)) { pear_fail(c, "cannot project bytes"); break; }
            }
        }
        for (size_t i = 0; i < count; ++i) if (!keys[i] || !values[i]) pear_fail(c, "cannot project recording value");
        if (!pear_context_failed(c)) return pear_map_owned(c, count, keys, values);
        for (size_t i = 0; i < count; ++i) { pear_drop(c, keys[i]); pear_drop(c, values[i]); }
        return NULL;
    } else if (is_sequence(v->tag) || v->tag == PEAR_MAP) {
        int string_keys = v->tag == PEAR_MAP;
        for (size_t i = 0; string_keys && i < v->as.sequence.count; ++i) string_keys = v->as.sequence.keys[i]->tag == PEAR_STRING;
        if (string_keys && v->as.sequence.count == 1 && text_equal(v->as.sequence.keys[0], "$map")) string_keys = 0;
        PearValue *result = string_keys ? pear_map(c, 0, NULL, NULL) : pear_sequence(c, PEAR_LIST, 0, NULL);
        for (size_t i = 0; result && i < v->as.sequence.count; ++i) {
            unsigned child_depth = depth + (v->tag == PEAR_MAP && !string_keys ? 3 : 1);
            PearValue *item = json_projection(c, v->as.sequence.items[i], child_depth);
            if (!item) { pear_drop(c, result); return NULL; }
            if (string_keys) { pear_set_index(c, result, v->as.sequence.keys[i], item); pear_drop(c, item); }
            else {
                if (v->tag == PEAR_MAP) {
                    PearValue *key = json_projection(c, v->as.sequence.keys[i], child_depth);
                    if (!key) { pear_drop(c, item); pear_drop(c, result); return NULL; }
                    item = pear_sequence_owned(c, PEAR_LIST, 2, (PearValue *[]){key, item});
                }
                if (!item || !append_owned(c, result, item)) { pear_drop(c, result); return NULL; }
            }
        }
        if (v->tag == PEAR_MAP && !string_keys && result) {
            PearValue *key = pear_string("$map", 4);
            if (!key) { pear_drop(c, result); return NULL; }
            result = pear_map_owned(c, 1, &key, &result);
        }
        return result;
    }
    pear_fail(c, "recording cannot serialize this effect argument or result"); return NULL;
}
static PearValue *replay_open(PearContext *c, const PearValue *path_value) {
    const char *path = c_string(c, path_value);
    if (!path) return NULL;
    size_t n = strlen(path);
    char *full = allocate(c, n + 6, 1);
    if (!full) return NULL;
    memcpy(full, path, n);
    if (n < 5 || strcmp(path + n - 5, ".json")) memcpy(full + n, ".json", 6);
    size_t size, scalars;
    const char *error;
    char *data = read_bytes(c, full, &size, &error); free(full);
    if (!data && !error) return NULL;
    if (!data || !utf8_count(data, size, &scalars)) { free(data); pear_fail(c, "cannot read Replay recording"); return NULL; }
    Json json = {c, data, data + size, 0, 0};
    PearValue *document = json_value(&json); json_space(&json);
    const PearValue *version = member(document, "version"), *calls = member(document, "calls");
    if (json.invalid || json.p != json.end || !version || version->tag != PEAR_INT || version->as.integer != 1 ||
        !calls || calls->tag != PEAR_LIST) {
        pear_drop(c, document); free(data); pear_fail(c, "invalid Replay version 1 recording"); return NULL;
    }
    for (size_t i = 0; i < calls->as.sequence.count; ++i) {
        const PearValue *call = calls->as.sequence.items[i], *args = member(call, "arguments");
        const PearValue *effect = member(call, "effect"), *operation = member(call, "operation"), *result = member(call, "result");
        const PearValue *ok = member(result, "Ok"), *err = member(result, "Err");
        if (!effect || effect->tag != PEAR_STRING || !operation || operation->tag != PEAR_STRING ||
            !args || args->tag != PEAR_LIST || !result || result->tag != PEAR_MAP || result->as.sequence.count != 1 || (!ok && !err)) {
            pear_drop(c, document); free(data); pear_fail(c, "invalid Replay call"); return NULL;
        }
    }
    PearValue *v = resource_value(c, RESOURCE_REPLAY);
    if (v) {
        v->as.resource->value = retain_value((PearValue *)calls);
        v->as.resource->used = allocate(c, calls->as.sequence.count, 1);
        if (!v->as.resource->used) { pear_drop(c, v); v = NULL; }
    }
    pear_drop(c, document); free(data); return v;
}
PearProviderScope *pear_provide(PearContext *c, const char *effect, const PearValue *provider) {
    PearProviderScope *scope = allocate(c, 1, sizeof(*scope));
    if (!scope) return NULL;
    scope->effect = copy_string(effect, strlen(effect)); scope->provider = pear_clone(c, provider);
    if (!scope->effect || !scope->provider) {
        free(scope->effect); pear_drop(c, scope->provider); free(scope); return NULL;
    }
    scope->previous = c->providers; c->providers = scope; return scope;
}
void pear_end_provide(PearContext *c, PearProviderScope *scope) {
    if (!scope) return;
    if (c->providers != scope) { pear_fail(c, "provider scopes must end in reverse order"); return; }
    c->providers = scope->previous;
    free(scope->effect); pear_drop(c, scope->provider); free(scope);
}
static PearValue *files_call(PearContext *c, const char *operation, size_t count, PearValue *const *args);
static int replay_argument_equal(const PearValue *raw, const PearValue *v, unsigned depth) {
    if (!raw || !v || depth > 128) return 0;
    if (v->tag <= PEAR_STRING) return pear_equal(raw, v);
    if (v->tag == PEAR_BYTES) {
        const PearValue *bytes = member(raw, "$bytes");
        if (!bytes || bytes->tag != PEAR_LIST || raw->as.sequence.count != 1 || bytes->as.sequence.count != v->as.text.size) return 0;
        for (size_t i = 0; i < v->as.text.size; ++i)
            if (bytes->as.sequence.items[i]->tag != PEAR_INT || bytes->as.sequence.items[i]->as.integer != (unsigned char)v->as.text.bytes[i]) return 0;
        return 1;
    }
    if (v->tag == PEAR_RESULT)
        return raw->tag == PEAR_MAP && raw->as.sequence.count == 1 &&
            replay_argument_equal(member(raw, v->as.result.ok ? "Ok" : "Err"), v->as.result.value, depth + 1);
    if (v->tag == PEAR_OBJECT) {
        const PearValue *fields = member(raw, "fields");
        if (!text_equal(member(raw, "type"), v->as.object.name) || raw->as.sequence.count != 2 ||
            !fields || fields->tag != PEAR_MAP || fields->as.sequence.count != v->as.object.count) return 0;
        for (size_t i = 0; i < v->as.object.count; ++i)
            if (!replay_argument_equal(member(fields, v->as.object.names[i]), v->as.object.fields[i], depth + 1)) return 0;
        return 1;
    }
    if (is_sequence(v->tag)) {
        if (raw->tag != PEAR_LIST || raw->as.sequence.count != v->as.sequence.count) return 0;
        for (size_t i = 0; i < v->as.sequence.count; ++i) {
            if (v->tag != PEAR_SET) {
                if (!replay_argument_equal(raw->as.sequence.items[i], v->as.sequence.items[i], depth + 1)) return 0;
            } else {
                int found = 0;
                for (size_t j = 0; j < raw->as.sequence.count; ++j)
                    if (replay_argument_equal(raw->as.sequence.items[j], v->as.sequence.items[i], depth + 1)) found = 1;
                if (!found) return 0;
            }
        }
        return 1;
    }
    if (v->tag != PEAR_MAP || raw->tag != PEAR_MAP) return 0;
    const PearValue *pairs = raw->as.sequence.count == 1 ? member(raw, "$map") : NULL;
    if (pairs && pairs->tag != PEAR_LIST) return 0;
    size_t count = pairs ? pairs->as.sequence.count : raw->as.sequence.count;
    if (count != v->as.sequence.count) return 0;
    for (size_t i = 0; i < count; ++i) {
        int found = 0;
        for (size_t j = 0; j < count; ++j) {
            const PearValue *pair = pairs ? pairs->as.sequence.items[j] : NULL;
            if (pair && (pair->tag != PEAR_LIST || pair->as.sequence.count != 2)) return 0;
            const PearValue *key = pair ? pair->as.sequence.items[0] : raw->as.sequence.keys[j];
            const PearValue *item = pair ? pair->as.sequence.items[1] : raw->as.sequence.items[j];
            if (replay_argument_equal(key, v->as.sequence.keys[i], depth + 1) &&
                replay_argument_equal(item, v->as.sequence.items[i], depth + 1)) found = 1;
        }
        if (!found) return 0;
    }
    return 1;
}
static PearValue *effect_provider(PearContext *c, const char *effect) {
    for (PearProviderScope *scope = c->providers; scope; scope = scope->previous)
        if (!strcmp(effect, scope->effect)) return scope->provider;
    return NULL;
}
static size_t effect_arg_count(PearContext *c, size_t count, const char *modes, const PearType *type) {
    if (!type) pear_fail(c, "effect requires a concrete result type");
    if (!modes) return count;
    size_t length = strlen(modes);
    if (length != count) pear_fail(c, "effect argument count mismatch");
    return length < count ? length : count;
}
static char *provider_method_args(PearContext *c, PearValue *provider, const char *operation, size_t count,
                                  PearValue *const *args, const char *modes, PearValue ***arguments) {
    size_t n = strlen(provider->as.object.name) + strlen(operation) + 2;
    char *name = allocate(c, n, 1);
    *arguments = allocate(c, count + 1, sizeof(PearValue *));
    if (!name || !*arguments) { free(name); free(*arguments); *arguments = NULL; return NULL; }
    snprintf(name, n, "%s.%s", provider->as.object.name, operation);
    if (modes) {
        mutex_lock(&c->shared->mutex);
        Entry *entry = entry_find(c->shared, name);
        int valid = entry && entry->modes[0] && entry->modes[0] != 't' && !strcmp(entry->modes + 1, modes);
        mutex_unlock(&c->shared->mutex);
        if (!valid) {
            pear_fail(c, "effect provider argument modes do not match");
            free(name); free(*arguments); *arguments = NULL; return NULL;
        }
    }
    (*arguments)[0] = provider;
    if (count) memcpy(*arguments + 1, args, count * sizeof(PearValue *));
    return name;
}
static PearValue *effect_dispatch(PearContext *c, const char *effect, const char *operation, size_t count,
                                  PearValue *const *args, const char **transfers, int *replay) {
    if (pear_cancelled(c)) { pear_fail(c, "task cancelled"); return NULL; }
    PearValue *provider = effect_provider(c, effect);
    if (provider) {
        if (provider->tag == PEAR_RESOURCE && provider->as.resource->kind == RESOURCE_REPLAY) {
            Resource *r = provider->as.resource;
            PearValue *outcome = NULL;
            mutex_lock(&r->mutex);
            for (size_t i = 0; i < r->value->as.sequence.count; ++i) {
                const PearValue *call = r->value->as.sequence.items[i];
                const PearValue *arguments = member(call, "arguments");
                if (r->used[i] || !text_equal(member(call, "effect"), effect) || !text_equal(member(call, "operation"), operation) ||
                    arguments->as.sequence.count != count) continue;
                int equal = 1;
                for (size_t j = 0; equal && j < count; ++j) equal = replay_argument_equal(arguments->as.sequence.items[j], args[j], 0);
                if (!equal) continue;
                r->used[i] = 1;
                outcome = pear_clone(c, member(call, "result"));
                break;
            }
            mutex_unlock(&r->mutex);
            *replay = 1;
            if (!outcome) pear_fail(c, "Replay has no matching unused call");
            return outcome;
        }
        if (provider->tag == PEAR_OBJECT) {
            PearValue **arguments;
            char *name = provider_method_args(c, provider, operation, count, args, *transfers, &arguments);
            if (!name) return NULL;
            PearValue *outcome = NULL;
            if (!*transfers) outcome = pear_call(c, name, count + 1, arguments);
            else {
                size_t expected;
                PearFunction method = resolve_counted(c, name, NULL, &expected);
                if (!method || expected != count + 1) pear_fail(c, "compiled effect method is not available");
                else if (pear_ready(c)) {
                    *transfers = NULL;
                    outcome = method(c, count + 1, arguments);
                }
            }
            free(name); free(arguments); return outcome;
        }
        pear_fail(c, "provider does not implement this effect"); return NULL;
    }
    if (USES(FILES) && !strcmp(effect, "std.files.Files")) return files_call(c, operation, count, args);
    pear_fail(c, "effect has no provider"); return NULL;
}
static void json_write_text(FILE *file, const char *text, size_t count) {
    fputc('"', file);
    for (size_t i = 0; i < count; ++i) {
        unsigned char ch = (unsigned char)text[i];
        if (ch == '"' || ch == '\\') { fputc('\\', file); fputc(ch, file); }
        else if (ch < 0x20) fprintf(file, "\\u%04x", ch);
        else fputc(ch, file);
    }
    fputc('"', file);
}
static void json_write(FILE *file, const PearValue *v) {
    switch (v->tag) {
        case PEAR_UNIT: fputs("null", file); break;
        case PEAR_BOOL: fputs(v->as.boolean ? "true" : "false", file); break;
        case PEAR_INT: fprintf(file, "%" PRId64, v->as.integer); break;
        case PEAR_NAT: fprintf(file, "%" PRIu64, v->as.natural); break;
        case PEAR_FLOAT: {
            char text[40];
            snprintf(text, sizeof(text), "%.17g", v->as.floating);
            fputs(text, file);
            /* Keep the fraction so a replayed JSON value stays a float. */
            if (!strpbrk(text, ".en")) fputs(".0", file);
            break;
        }
        case PEAR_STRING: json_write_text(file, v->as.text.bytes, v->as.text.size); break;
        case PEAR_LIST: case PEAR_TUPLE: case PEAR_MAP:
            fputc(v->tag == PEAR_MAP ? '{' : '[', file);
            for (size_t i = 0; i < v->as.sequence.count; ++i) {
                if (i) fputc(',', file);
                if (v->tag == PEAR_MAP) { json_write(file, v->as.sequence.keys[i]); fputc(':', file); }
                json_write(file, v->as.sequence.items[i]);
            }
            fputc(v->tag == PEAR_MAP ? '}' : ']', file); break;
        default: break;
    }
}
static void record_effect(PearContext *c, const char *effect, const char *operation, size_t count,
                          PearValue *const *args, const PearValue *result) {
    Shared *s = c->shared;
    if (!atomic_load(&s->recording_active)) return;
    PearValue *projected = json_projection(c, result, 0);
    if (projected && result->tag != PEAR_RESULT) {
        PearValue *key = pear_string("Ok", 2);
        if (key) projected = pear_map_owned(c, 1, &key, &projected);
        else { pear_drop(c, projected); projected = NULL; }
    }
    mutex_lock(&s->recording_mutex);
    if (!projected || pear_context_failed(c)) {
        snprintf(s->recording_error, sizeof(s->recording_error), "recording cannot serialize this effect argument or result");
        pear_fail(c, s->recording_error);
        mutex_unlock(&s->recording_mutex); pear_drop(c, projected); return;
    }
    if (!s->recording || s->recording_error[0]) { mutex_unlock(&s->recording_mutex); pear_drop(c, projected); return; }
    FILE *file = s->recording;
    if (s->recorded_calls++) fputc(',', file);
    fputs("{\"effect\":", file); json_write_text(file, effect, strlen(effect));
    fputs(",\"operation\":", file); json_write_text(file, operation, strlen(operation));
    fputs(",\"arguments\":[", file);
    for (size_t i = 0; i < count; ++i) { if (i) fputc(',', file); json_write(file, args[i]); }
    fputs("],\"result\":", file); json_write(file, projected); fputc('}', file);
    if (ferror(file)) {
        snprintf(s->recording_error, sizeof(s->recording_error), "cannot write recording");
        pear_fail(c, s->recording_error);
    }
    mutex_unlock(&s->recording_mutex); pear_drop(c, projected);
}
static PearValue **record_snapshot(PearContext *c, size_t count, PearValue *const *args) {
    if (!atomic_load(&c->shared->recording_active)) return NULL;
    PearValue **snapshot = allocate(c, count, sizeof(PearValue *));
    if (!snapshot) return NULL;
    for (size_t i = 0; i < count; ++i) {
        snapshot[i] = json_projection(c, args[i], 0);
        if (!snapshot[i] || pear_context_failed(c)) {
            pear_fail(c, "cannot project recording value");
            for (size_t j = 0; j <= i; ++j) pear_drop(c, snapshot[j]);
            free(snapshot); return NULL;
        }
    }
    return snapshot;
}
static void record_snapshot_drop(PearContext *c, size_t count, PearValue **snapshot) {
    if (!snapshot) return;
    for (size_t i = 0; i < count; ++i) pear_drop(c, snapshot[i]);
    free(snapshot);
}
PearValue *pear_effect_call_typed(PearContext *c, const char *effect, const char *operation, size_t count,
                                 PearValue *const *args, const PearType *result_type) {
    return pear_effect_call_owned(c, effect, operation, count, args, NULL, result_type);
}
PearValue *pear_effect_call_owned(PearContext *c, const char *effect, const char *operation, size_t count,
                                 PearValue *const *args, const char *modes, const PearType *result_type) {
    count = effect_arg_count(c, count, modes, result_type);
    PearValue **snapshot = pear_ready(c) ? record_snapshot(c, count, args) : NULL;
    int replay = 0;
    PearValue *result = NULL;
    if (!pear_context_failed(c)) result = effect_dispatch(c, effect, operation, count, args, &modes, &replay);
    /* Only entry into a live method consumes transfers. Replay and failures
       before entry still own them, even when recording is disabled. */
    if (modes) for (size_t i = count; i; --i) if (modes[i - 1] == 't') pear_drop(c, args[i - 1]);
    if (pear_context_failed(c)) {
        record_snapshot_drop(c, count, snapshot);
        pear_drop(c, result);
        return NULL;
    }
    const PearValue *payload = replay && result_type->kind != PEAR_TYPE_RESULT ? member(result, "Ok") : result;
    if (!typed_accepts(c, payload, result_type, replay, 0) || pear_context_failed(c)) {
        pear_fail(c, "effect result does not match its declared type");
        pear_drop(c, result); result = NULL;
    } else if (replay) {
        PearValue *decoded = typed_decode(c, payload, result_type, 0, 1);
        pear_drop(c, result); result = decoded;
        if (!result) pear_fail(c, "cannot decode typed Replay result");
    }
    if (result && !pear_context_failed(c) && snapshot) record_effect(c, effect, operation, count, snapshot, result);
    record_snapshot_drop(c, count, snapshot);
    if (pear_context_failed(c)) { pear_drop(c, result); return NULL; }
    return result;
}
static const PearType *files_result_type(PearContext *c, const char *operation) {
    static const PearType unit = {.kind = PEAR_TYPE_UNIT}, boolean = {.kind = PEAR_TYPE_BOOL}, string = {.kind = PEAR_TYPE_STRING};
    static const PearType *const string_child[] = {&string};
    static const char *const message[] = {"message"};
    static const PearType error = {.kind = PEAR_TYPE_OBJECT, .name = "std.files.FileError", .count = 1, .children = string_child, .field_names = message};
    static const PearType list = {.kind = PEAR_TYPE_LIST, .count = 1, .children = string_child};
    static const PearType *const read_children[] = {&string, &error}, *const bool_children[] = {&boolean, &error};
    static const PearType *const list_children[] = {&list, &error}, *const unit_children[] = {&unit, &error};
    static const PearType read_type = {.kind = PEAR_TYPE_RESULT, .count = 2, .children = read_children};
    static const PearType bool_type = {.kind = PEAR_TYPE_RESULT, .count = 2, .children = bool_children};
    static const PearType list_type = {.kind = PEAR_TYPE_RESULT, .count = 2, .children = list_children};
    static const PearType unit_type = {.kind = PEAR_TYPE_RESULT, .count = 2, .children = unit_children};
    const PearType *type = !strcmp(operation, "read") ? &read_type : !strcmp(operation, "exists") ? &bool_type :
        !strcmp(operation, "list") ? &list_type : !strcmp(operation, "write") || !strcmp(operation, "remove") || !strcmp(operation, "mkdir") ? &unit_type : NULL;
    if (!type) pear_fail(c, "unknown Files operation");
    return type;
}
PearValue *pear_effect_call(PearContext *c, const char *effect, const char *operation, size_t count, PearValue *const *args) {
    if (strcmp(effect, "std.files.Files")) { pear_fail(c, "custom effect requires a typed boundary"); return NULL; }
    const PearType *type = files_result_type(c, operation);
    return type ? pear_effect_call_typed(c, effect, operation, count, args, type) : NULL;
}

static PearContext *child_context(PearContext *parent, PearTaskGroup *group) {
    PearContext *c = allocate(parent, 1, sizeof(*c));
    if (!c) return NULL;
    c->shared = parent->shared; atomic_fetch_add(&c->shared->references, 1); c->parent_group = group;
    c->batch_parent = parent->batch_parent;
    c->batch_cancel = parent->batch_cancel;
    c->batch_isolated = parent->batch_isolated;
    size_t count = 0;
    for (PearProviderScope *s = parent->providers; s; s = s->previous) ++count;
    PearProviderScope **scopes = allocate(parent, count, sizeof(*scopes));
    if (!scopes) { pear_context_free(c); return NULL; }
    size_t i = 0;
    for (PearProviderScope *s = parent->providers; s; s = s->previous) scopes[i++] = s;
    while (i) { --i; pear_provide(c, scopes[i]->effect, scopes[i]->provider); }
    free(scopes);
    if (pear_context_failed(c)) { pear_fail(parent, pear_context_error(c)); pear_context_free(c); return NULL; }
    return c;
}
#include "pear_task.c"
PearTaskGroup *pear_scope_enter(PearContext *c) {
    if (c->cleanup_depth && !task_stack_available(c)) return NULL;
    PearTaskGroup *g = allocate(c, 1, sizeof(*g));
    if (!g) return NULL;
    atomic_init(&g->cancelled, 0); g->owner = c;
    g->cleanup = c->cleanup_depth != 0;
    mutex_lock(&task_mutex);
    g->previous = c->groups; c->groups = g;
    mutex_unlock(&task_mutex);
    return g;
}
int pear_cancelled(PearContext *c) {
    if (!c || c->cleanup_depth) return 0;
    if (c->batch_cancel && atomic_load(c->batch_cancel)) return 1;
    if (c->batch_parent && pear_cancelled(c->batch_parent)) return 1;
    if (c->parent_group && atomic_load(&c->parent_group->cancelled)) return 1;
    for (PearTaskGroup *g = c->groups; g; g = g->previous) if (atomic_load(&g->cancelled)) return 1;
    return 0;
}
static void group_fail(PearContext *c, PearTaskGroup *group, const PearValue *outcome) {
    int failed = 0;
    mutex_lock(&task_mutex);
    if (!group->failure && !group->fatal[0]) {
        group->failure = pear_result(0, retain_value(outcome->as.result.value));
        if (!group->failure) {
            snprintf(group->fatal, sizeof(group->fatal), "cannot retain first task failure"); failed = 1;
        }
        cancel_group(group);
    }
    mutex_unlock(&task_mutex);
    if (failed) pear_fail(c, "cannot retain first task failure");
}
static void group_fatal(PearTaskGroup *group, const char *message) {
    mutex_lock(&task_mutex);
    if (!group->fatal[0]) {
        snprintf(group->fatal, sizeof(group->fatal), "%s", message);
        cancel_group(group);
    }
    mutex_unlock(&task_mutex);
}
void pear_scope_fail(PearContext *c, PearTaskGroup *group, PearValue *owned_error) {
    if (group && group->owner == c && owned_error && owned_error->tag == PEAR_RESULT && !owned_error->as.result.ok)
        group_fail(c, group, owned_error);
    else pear_fail(c, "scope failure requires an active group and Err result");
    pear_drop(c, owned_error);
}
#if !defined(__wasm__) || defined(PEAR_ASYNC)
static void task_complete(Task *task, PearValue *result) {
    PearContext *c = task->context;
    release_locks(c);
    for (size_t i = task->count; i; --i)
        if (task->modes[i - 1] == 'r') pear_drop(c, task->arguments[i - 1]);
    free(task->arguments); task->arguments = NULL; task->count = 0;
    if (!result && !pear_context_failed(c)) pear_fail(c, "task returned no value");
    if (pear_context_failed(c)) {
        if (!c->cancellation_fault) group_fatal(task->group, pear_context_error(c));
    } else if (!task->lightweight && returned_error(task->infallible, result))
        group_fail(c, task->group, result);
    task->outcome = result;
}
#endif
#if !defined(__wasm__)
static void thread_body(Task *task) {
    PearContext *c = task->context;
#if defined(PEAR_TEST_HOOKS)
    task_gate(task);
#endif
    PearValue *result = pear_call(c, task->function, task->count, task->arguments);
    while (c->groups) {
        if (returned_error(task->infallible, result)) group_fail(c, c->groups, result);
        PearValue *joined = pear_scope_leave(c, c->groups);
        if (joined && joined->tag == PEAR_RESULT && !joined->as.result.ok) { pear_drop(c, result); result = joined; }
        else pear_drop(c, joined);
    }
    task_complete(task, result);
}
static void *task_run(void *pointer) {
    thread_body(pointer);
    task_publish(pointer);
    return NULL;
}
#endif
static int task_join(PearContext *c, Task *task) {
    mutex_lock(&task_mutex);
#if defined(PEAR_ASYNC) && !defined(__wasm__)
    Waiter waiter;
    if (!task->done) {
        /* A destructor can await a handle started elsewhere. Unlike a group
         * drain, this is a new dependency and can fail before registration. */
        if (!task_stack_available(c)) { mutex_unlock(&task_mutex); return 0; }
        waiter.context = c;
        waiter.next = task->waiters;
        task->waiters = &waiter;
        wait_dependency_changed();
    }
#endif
    while (!task->done) task_wait(c);
    mutex_unlock(&task_mutex);
    return 1;
}
static void task_drop(PearContext *c, Task *task) {
    if (!task || !task_release(task)) return;
    for (size_t i = 0; i < task->count; ++i) if (task->modes && (task->modes[i] == 'r' || task->modes[i] == 't')) pear_drop(c, task->arguments[i]);
    free(task->arguments); free(task->modes);
    pear_drop(c, task->outcome);
    pear_context_free(task->context); free(task);
}
static PearValue *task_start(PearContext *c, PearTaskGroup *g, const char *name, const PearValue *closure,
                             size_t count, PearValue *const *args, int lightweight) {
    size_t captures = closure ? closure->as.function.count : 0;
    mutex_lock(&c->shared->mutex);
    Entry *entry = entry_find(c->shared, name);
    size_t argc = entry ? strlen(entry->modes) : 0;
    int infallible = entry && entry->infallible;
    char *modes = entry ? copy_string(entry->modes, argc) : NULL;
    mutex_unlock(&c->shared->mutex);
    if (c->batch_isolated) pear_fail(c, "batch callbacks cannot spawn tasks");
    else if (!entry || !g || g->owner != c || g != c->groups || captures > argc || count != argc - captures)
        pear_fail(c, "spawn requires an active scope and registered parameter modes");
    else if (!modes) pear_fail(c, "out of memory");
    else if (captures && strspn(modes, "r") < captures) pear_fail(c, "spawned closure captures must be read-only");
    if (!pear_ready(c) || !task_stack_available(c)) {
        drop_transfers(c, entry, captures, count, args);
        free(modes); return NULL;
    }
    Task *task = allocate(c, 1, sizeof(*task));
    PearValue *handle = value_new(PEAR_TASK);
    if (!task || !handle) {
        free(task); free(handle);
        drop_transfers(c, entry, captures, count, args);
        free(modes); pear_fail(c, "out of memory"); return NULL;
    }
    atomic_init(&task->references, 1);
    task->lightweight = lightweight;
    task->infallible = infallible;
    task->modes = modes; task->group = g; task->function = entry->name;
    task->arguments = allocate(c, argc, sizeof(PearValue *));
    task->context = child_context(c, g);
    if (!task->arguments || !task->context) {
        drop_transfers(c, entry, captures, count, args);
        free(handle); task_drop(c, task); return NULL;
    }
    task->count = argc;
    for (size_t i = 0; i < argc; ++i) {
        /* Omitted arguments are evaluated by the callee, also in a task. */
        PearValue *arg = i < captures ? closure->as.function.captures[i] : args[i - captures];
        if (!arg) continue;
        if (modes[i] == 'r' && noncopyable(arg)) modes[i] = 'b';
        task->arguments[i] = modes[i] == 'r' ? pear_clone(c, arg) : arg;
    }
    if (pear_context_failed(c)) { free(handle); task_drop(c, task); return NULL; }
    if (!task_launch(c, g, task)) { free(handle); task_drop(c, task); return NULL; }
    handle->as.task = task;
    return handle;
}
PearValue *pear_spawn(PearContext *c, PearTaskGroup *g, const char *name, size_t count, PearValue *const *args) {
    return task_start(c, g, name, NULL, count, args, 0);
}
PearValue *pear_async(PearContext *c, PearTaskGroup *g, const char *name, size_t count, PearValue *const *args) {
    return task_start(c, g, name, NULL, count, args, 1);
}
PearValue *pear_spawn_invoke(PearContext *c, PearTaskGroup *g, const PearValue *function, size_t count, PearValue *const *args) {
    if (!require(c, function, PEAR_FUNCTION)) return NULL;
    return task_start(c, g, function->as.function.name, function, count, args, 0);
}
PearValue *pear_async_invoke(PearContext *c, PearTaskGroup *g, const PearValue *function, size_t count, PearValue *const *args) {
    if (!require(c, function, PEAR_FUNCTION)) return NULL;
    return task_start(c, g, function->as.function.name, function, count, args, 1);
}
void pear_task_widen(PearContext *c, PearValue *handle) {
    if (require(c, handle, PEAR_TASK)) handle->as.task->widen = handle->as.task->infallible;
}
static int task_fault(PearContext *c, const Task *task) {
    if (!pear_context_failed(task->context)) return 0;
    if (!pear_context_failed(c)) {
        pear_fail(c, pear_context_error(task->context));
        c->cancellation_fault = task->context->cancellation_fault;
    }
    return 1;
}
static PearValue *task_outcome(PearContext *c, PearValue *handle, int take) {
    if (!require(c, handle, PEAR_TASK)) return NULL;
    Task *task = handle->as.task;
    if (!task_join(c, task) || task_fault(c, task)) return NULL;
    mutex_lock(&task_mutex);
    if (task->group && task->lightweight) {
        task_unlink(task);
        task->group = NULL;
        atomic_fetch_sub(&task->references, 1);
    }
    PearValue *outcome = task->outcome;
    if (!outcome) pear_fail(c, "task outcome has already moved");
    else if (take || noncopyable(outcome)) task->outcome = NULL;
    else retain_value(outcome);
    int clone = outcome && task->outcome;
    mutex_unlock(&task_mutex);
    if (clone) {
        PearValue *copy = pear_clone(c, outcome);
        pear_drop(c, outcome);
        outcome = copy;
    }
    if (outcome && task->widen) {
        outcome = pear_result(1, outcome);
        if (!outcome) pear_fail(c, "out of memory");
    }
    return outcome;
}
PearValue *pear_await(PearContext *c, PearValue *handle) {
    return task_outcome(c, handle, 0);
}
PearValue *pear_await_take(PearContext *c, PearValue *handle) {
    return task_outcome(c, handle, 1);
}
PearValue *pear_scope_leave(PearContext *c, PearTaskGroup *g) {
    if (!g || c->groups != g) { pear_fail(c, "task scopes must end in reverse order"); return NULL; }
    group_closing(c, g);
    mutex_lock(&task_mutex);
    if (g->active && !g->waiting) {
        g->waiting = 1;
        wait_dependency_changed();
    }
    while (g->active) task_wait(c);
    c->groups = g->previous;
    Task *remaining = group_detach(g);
    mutex_unlock(&task_mutex);
    while (remaining) {
        Task *task = remaining;
        remaining = task->next;
#if !defined(__wasm__)
        if (task->started) pthread_join(task->thread, NULL);
#endif
        task_drop(c, task);
    }
#ifdef PEAR_UI
    if (c->primary) ui_release_pending(c);
#endif
#ifdef PEAR_DESKTOP
    if (c->primary) release_windows(c->shared);
#endif
    /* Cancellation requests cleanup; it must not replace the earlier cause. */
    if (c->cancellation_fault && (g->failure || g->fatal[0])) { c->error[0] = 0; c->cancellation_fault = 0; }
    if (g->fatal[0]) pear_fail(c, g->fatal);
    PearValue *outcome = NULL;
    if (!pear_context_failed(c)) outcome = g->failure ? g->failure : pear_result(1, pear_unit());
    else pear_drop(c, g->failure);
    g->failure = NULL;
    pear_drop(c, g->discarded);
    free(g); return outcome;
}

static int arity(PearContext *c, size_t actual, size_t expected) {
    if (actual == expected) return 1;
    pear_fail(c, "builtin argument count mismatch"); return 0;
}
static PearValue *files_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    const char *type = "std.files.FileError";
    if (!arity(c, count, !strcmp(op, "write") ? 2 : 1)) return NULL;
    const char *path = c_string(c, args[0]);
    if (!path) return NULL;
#if defined(__wasm__)
    (void)op;
    return error_result(c, type, "capability unavailable: WebAssembly filesystem");
#else
    if (!strcmp(op, "read")) return read_file(c, path, type);
    if (!strcmp(op, "write")) {
        if (!require(c, args[1], PEAR_STRING)) return NULL;
        FILE *file = fopen(path, "wb");
        if (!file) return error_result(c, type, strerror(errno));
        size_t wrote = fwrite(args[1]->as.text.bytes, 1, args[1]->as.text.size, file);
        int error = wrote != args[1]->as.text.size;
        if (fclose(file)) error = 1;
        return error ? error_result(c, type, "file write failed") : pear_result(1, pear_unit());
    }
    if (!strcmp(op, "exists")) {
        struct stat info;
        if (!stat(path, &info)) return pear_result(1, pear_bool(1));
        if (errno == ENOENT || errno == ENOTDIR) return pear_result(1, pear_bool(0));
        return error_result(c, type, strerror(errno));
    }
    if (!strcmp(op, "remove") || !strcmp(op, "mkdir")) {
        int code = !strcmp(op, "remove") ? remove(path) : mkdir(path, 0700);
        return code ? error_result(c, type, strerror(errno)) : pear_result(1, pear_unit());
    }
    if (!strcmp(op, "list")) {
        DIR *dir = opendir(path);
        if (!dir) return error_result(c, type, strerror(errno));
        PearValue *items = pear_sequence(c, PEAR_LIST, 0, NULL);
        struct dirent *entry; int code = 0;
        for (;;) {
            errno = 0; entry = readdir(dir);
            if (!entry) { code = errno; break; }
            if (!strcmp(entry->d_name, ".") || !strcmp(entry->d_name, "..")) continue;
            PearValue *name = pear_string(entry->d_name, strlen(entry->d_name));
            if (!name || !append_owned(c, items, name)) { code = EILSEQ; break; }
        }
        closedir(dir);
        if (code) { pear_drop(c, items); return error_result(c, type, strerror(code)); }
        return pear_result(1, items);
    }
    return error_result(c, type, "unknown Files operation");
#endif
}
static void print_value(FILE *stream, const PearValue *v) {
    if (!v) { fputs("<missing>", stream); return; }
    switch (v->tag) {
        case PEAR_UNIT: fputs("()", stream); break;
        case PEAR_BOOL: fputs(v->as.boolean ? "true" : "false", stream); break;
        case PEAR_INT: fprintf(stream, "%" PRId64, v->as.integer); break;
        case PEAR_NAT: fprintf(stream, "%" PRIu64, v->as.natural); break;
        case PEAR_FLOAT: fprintf(stream, "%.17g", v->as.floating); break;
        case PEAR_STRING: fwrite(v->as.text.bytes, 1, v->as.text.size, stream); break;
        case PEAR_BYTES:
            for (size_t i = 0; i < v->as.text.size; ++i) fprintf(stream, "%02x", (unsigned char)v->as.text.bytes[i]);
            break;
        case PEAR_TUPLE: case PEAR_LIST: case PEAR_SET: case PEAR_MAP:
            fputc(v->tag == PEAR_TUPLE ? '(' : v->tag == PEAR_MAP ? '{' : '[', stream);
            for (size_t i = 0; i < v->as.sequence.count; ++i) {
                if (i) fputs(", ", stream);
                if (v->as.sequence.keys) { print_value(stream, v->as.sequence.keys[i]); fputs(": ", stream); }
                print_value(stream, v->as.sequence.items[i]);
            }
            fputc(v->tag == PEAR_TUPLE ? ')' : v->tag == PEAR_MAP ? '}' : ']', stream); break;
        case PEAR_OBJECT:
            fprintf(stream, "%s{", v->as.object.name);
            for (size_t i = 0; i < v->as.object.count; ++i) {
                if (i) fputs(", ", stream);
                fprintf(stream, "%s: ", v->as.object.names[i]); print_value(stream, v->as.object.fields[i]);
            }
            fputc('}', stream); break;
        case PEAR_RESULT: fputs(v->as.result.ok ? "Ok(" : "Err(", stream); print_value(stream, v->as.result.value); fputc(')', stream); break;
        case PEAR_FUNCTION: fprintf(stream, "<function %s>", v->as.function.name); break;
        case PEAR_RESOURCE:
            if (v->as.resource->kind == RESOURCE_SECRET) {
                size_t size;
                const char *label = secret_label(v->as.resource, &size);
                fwrite(label, 1, size, stream);
            } else fputs("<resource>", stream);
            break;
        case PEAR_TASK: fputs("<task>", stream); break;
        case PEAR_JSON_CURSOR: fputs("<json cursor>", stream); break;
    }
}
void pear_report_error(PearContext *c, const PearValue *payload) {
    Shared *s = c->shared;
    mutex_lock(&s->output_mutex);
    print_value(s->errors, payload); fputc('\n', s->errors); fflush(s->errors);
    mutex_unlock(&s->output_mutex);
}
static PearValue *replace_first(PearContext *c, size_t count, PearValue *const *args) {
    if (!arity(c, count, 3)) return NULL;
    for (size_t i = 0; i < 3; ++i) if (!require(c, args[i], PEAR_STRING)) return NULL;
    const char *source = args[0]->as.text.bytes;
    size_t n = args[0]->as.text.size, search_n = args[1]->as.text.size, replace_n = args[2]->as.text.size;
    const char *match = text_find(args[0], args[1]);
    if (!match) return pear_clone(c, args[0]);
    size_t found = (size_t)(match - source);
    if (replace_n > SIZE_MAX - (n - search_n) - 1) return arithmetic_error(c);
    size_t total = n - search_n + replace_n;
    PearValue *v = text_new(PEAR_STRING, total, args[0]->as.text.count - args[1]->as.text.count + args[2]->as.text.count);
    if (!v) { pear_fail(c, "out of memory"); return NULL; }
    char *text = v->as.text.bytes;
    memcpy(text, source, found); memcpy(text + found, args[2]->as.text.bytes, replace_n);
    memcpy(text + found + replace_n, source + found + search_n, n - found - search_n);
    return v;
}
static PearValue *primitive_value(PearContext *c, PearValue *value) {
    if (!value) pear_fail(c, "out of memory");
    if (pear_context_failed(c)) { pear_drop(c, value); return NULL; }
    return value;
}
static PearValue *primitive_result(PearContext *c, int ok, PearValue *payload) {
    payload = primitive_value(c, payload);
    return payload ? primitive_value(c, pear_result(ok, payload)) : NULL;
}
static PearValue *primitive_data_error(PearContext *c, const char *message) {
    return primitive_result(c, 0, error_value(c, "std.data.DataError", message));
}
static PearValue *primitive_convert(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    if (!arity(c, count, 1)) return NULL;
    if (!strcmp(op, "int_to_string") || !strcmp(op, "nat_to_string")) {
        int signed_value = !strcmp(op, "int_to_string");
        if (!require(c, args[0], signed_value ? PEAR_INT : PEAR_NAT)) return NULL;
        char buffer[32];
        int n = signed_value ? snprintf(buffer, sizeof(buffer), "%" PRId64, args[0]->as.integer) :
            snprintf(buffer, sizeof(buffer), "%" PRIu64, args[0]->as.natural);
        return primitive_value(c, pear_string(buffer, (size_t)n));
    }
    if (!strcmp(op, "int_to_nat")) {
        if (!require(c, args[0], PEAR_INT)) return NULL;
        if (args[0]->as.integer < 0) return primitive_data_error(c, "negative Int cannot become Nat");
        return primitive_result(c, 1, pear_nat((uint64_t)args[0]->as.integer));
    }
    if (!strcmp(op, "nat_to_int")) {
        if (!require(c, args[0], PEAR_NAT)) return NULL;
        if (args[0]->as.natural > INT64_MAX) return primitive_data_error(c, "Nat exceeds the Int range");
        return primitive_result(c, 1, pear_int((int64_t)args[0]->as.natural));
    }
    if (strcmp(op, "parse_int") && strcmp(op, "parse_nat")) {
        pear_fail(c, "unknown conversion primitive"); return NULL;
    }
    if (!require(c, args[0], PEAR_STRING)) return NULL;
    const unsigned char *text = (const unsigned char *)args[0]->as.text.bytes;
    size_t n = args[0]->as.text.size, i = 0;
    int signed_value = !strcmp(op, "parse_int"), negative = 0;
    if (signed_value && n && (text[0] == '-' || text[0] == '+')) { negative = text[0] == '-'; ++i; }
    if (i == n) return primitive_data_error(c, "expected decimal digits");
    uint64_t value = 0, limit = signed_value ? (uint64_t)INT64_MAX + (unsigned)negative : UINT64_MAX;
    for (; i < n; ++i) {
        if (text[i] < '0' || text[i] > '9') return primitive_data_error(c, "expected decimal digits without whitespace");
        unsigned digit = text[i] - '0';
        if (value > (limit - digit) / 10) return primitive_data_error(c, "decimal value is out of range");
        value = value * 10 + digit;
    }
    if (!signed_value) return primitive_result(c, 1, pear_nat(value));
    int64_t integer = negative ? value == (uint64_t)INT64_MAX + 1 ? INT64_MIN : -(int64_t)value : (int64_t)value;
    return primitive_result(c, 1, pear_int(integer));
}
static int ascii_space(unsigned char byte) {
    return byte == ' ' || (byte >= '\t' && byte <= '\r');
}
static PearValue *primitive_split(PearContext *c, const PearValue *text, const PearValue *separator) {
    size_t n = text->as.text.size, width = separator->as.text.size, begin = 0;
    if (!width) return primitive_data_error(c, "split separator must not be empty");
    PearValue *list = primitive_value(c, pear_sequence(c, PEAR_LIST, 0, NULL));
    if (!list) return NULL;
    const char *source = text->as.text.bytes;
    for (;;) {
        const char *match = memmem(source + begin, n - begin, separator->as.text.bytes, width);
        size_t end = match ? (size_t)(match - source) : n;
        PearValue *part = primitive_value(c, text_slice(text, begin, end - begin));
        if (!part || !append_owned(c, list, part)) { pear_drop(c, list); return NULL; }
        if (!match) break;
        begin = end + width;
    }
    return primitive_result(c, 1, list);
}
static PearValue *primitive_string(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    int prefix = !strcmp(op, "starts_with"), suffix = !strcmp(op, "ends_with");
    int split = !strcmp(op, "split"), repeated = !strcmp(op, "repeated");
    if (!arity(c, count, prefix || suffix || split || repeated ? 2 : 1) || !require(c, args[0], PEAR_STRING)) return NULL;
    const char *text = args[0]->as.text.bytes;
    size_t n = args[0]->as.text.size;
    if (prefix || suffix || split) {
        if (!require(c, args[1], PEAR_STRING)) return NULL;
        if (split) return primitive_split(c, args[0], args[1]);
        size_t width = args[1]->as.text.size;
        return primitive_value(c, pear_bool(width <= n &&
            !memcmp(text + (suffix ? n - width : 0), args[1]->as.text.bytes, width)));
    }
    if (repeated) {
        if (!require(c, args[1], PEAR_NAT)) return NULL;
        uint64_t repetitions = args[1]->as.natural;
        if (!n || !repetitions) return primitive_result(c, 1, pear_string("", 0));
        if (repetitions > (SIZE_MAX - 1) / n) return primitive_data_error(c, "repeated text is too large");
        size_t total = n * (size_t)repetitions;
        PearValue *value = primitive_value(c, text_new(PEAR_STRING, total, args[0]->as.text.count * (size_t)repetitions));
        if (!value) return NULL;
        char *buffer = value->as.text.bytes;
        memcpy(buffer, text, n);
        for (size_t written = n; written < total;) {
            size_t chunk = written < total - written ? written : total - written;
            memcpy(buffer + written, buffer, chunk); written += chunk;
        }
        return primitive_result(c, 1, value);
    }
    if (!strcmp(op, "trim")) {
        size_t begin = 0, end = n;
        while (begin < end && ascii_space((unsigned char)text[begin])) ++begin;
        while (end > begin && ascii_space((unsigned char)text[end - 1])) --end;
        return primitive_value(c, text_slice(args[0], begin, end - begin));
    }
    int lower = !strcmp(op, "ascii_lowercase"), upper = !strcmp(op, "ascii_uppercase");
    if (!lower && !upper) { pear_fail(c, "unknown String primitive"); return NULL; }
    PearValue *value = primitive_value(c, text_new(PEAR_STRING, n, args[0]->as.text.count));
    if (!value) return NULL;
    char *buffer = value->as.text.bytes;
    for (size_t i = 0; i < n; ++i) {
        unsigned char byte = (unsigned char)text[i];
        buffer[i] = (char)(lower && byte >= 'A' && byte <= 'Z' ? byte + ('a' - 'A') :
            upper && byte >= 'a' && byte <= 'z' ? byte - ('a' - 'A') : byte);
    }
    return value;
}
static PearValue *maths_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    int pair = !strcmp(op, "min") || !strcmp(op, "max") || !strcmp(op, "pow");
    if (!arity(c, count, pair ? 2 : 1)) return NULL;
    if (!strcmp(op, "abs")) {
        if (!is_number(args[0])) return arithmetic_error(c);
        if (args[0]->tag == PEAR_NAT) return pear_clone(c, args[0]);
        if (args[0]->tag == PEAR_FLOAT) return pear_float(fabs(args[0]->as.floating));
        return args[0]->as.integer < 0 ? pear_unary(c, "-", args[0]) : pear_clone(c, args[0]);
    }
    if (!strcmp(op, "min") || !strcmp(op, "max")) {
        int valid; int order = compare(args[0], args[1], &valid);
        if (!valid) return arithmetic_error(c);
        return pear_clone(c, args[(!strcmp(op, "min") ? order > 0 : order < 0) ? 1 : 0]);
    }
    double x = pear_as_float(c, args[0]), result;
    if (pear_context_failed(c)) return NULL;
    errno = 0;
    if (!strcmp(op, "sqrt")) result = sqrt(x);
    else if (!strcmp(op, "sin")) result = sin(x);
    else if (!strcmp(op, "cos")) result = cos(x);
    else if (!strcmp(op, "floor")) result = floor(x);
    else if (!strcmp(op, "ceil")) result = ceil(x);
    else if (!strcmp(op, "round")) result = round(x);
    else if (!strcmp(op, "pow")) result = pow(x, pear_as_float(c, args[1]));
    else return error_result(c, "std.maths.MathError", "unknown Maths operation");
    return isfinite(result) && errno != EDOM && errno != ERANGE ? pear_result(1, pear_float(result)) :
        error_result(c, "std.maths.MathError", "numeric domain or range error");
}
/* Stable merge sort. A pass only reads from, so when a comparison fails every
   item is still there exactly once and the caller can drop the list. */
static int sort_items(PearContext *c, PearValue **items, size_t count) {
    if (count < 2) return 1;
    PearValue **spare = allocate(c, count, sizeof(*spare));
    if (!spare) return 0;
    PearValue **from = items, **to = spare;
    int valid = 1;
    for (size_t width = 1; valid && width < count; width = width > count / 2 ? count : width * 2) {
        for (size_t begin = 0; valid && begin < count;) {
            size_t middle = width < count - begin ? begin + width : count;
            size_t end = width < count - middle ? middle + width : count;
            size_t left = begin, right = middle, out = begin;
            if (middle < end && compare(from[middle - 1], from[middle], &valid) > 0)
                while (valid && left < middle && right < end)
                    to[out++] = compare(from[left], from[right], &valid) <= 0 ? from[left++] : from[right++];
            memcpy(to + out, from + left, (middle - left) * sizeof(*to)); out += middle - left;
            memcpy(to + out, from + right, (end - right) * sizeof(*to));
            begin = end;
        }
        if (valid) { PearValue **sorted = to; to = from; from = sorted; }
    }
    if (from != items) memcpy(items, from, count * sizeof(*items));
    free(spare);
    if (!valid) pear_fail(c, "sort requires ordered elements");
    return valid;
}
#include "pear_packed.c"
PearValue *pear_data_op(PearContext *c, PearDataOp op, size_t count, PearValue *const *args) {
    size_t expected = op == PEAR_DATA_TEXT ? 1 : (op == PEAR_DATA_SLICE_BYTES || op == PEAR_DATA_PUT) ? 3 : 2;
    if (!pear_ready(c) || !arity(c, count, expected)) return NULL;
    if (op == PEAR_DATA_PACKED_INT || op == PEAR_DATA_PACKED_NAT)
        return packed_get(c, op == PEAR_DATA_PACKED_NAT, args);
    if (op == PEAR_DATA_SLICE_BYTES) {
        if (!require(c, args[0], PEAR_BYTES)) return NULL;
        uint64_t begin = pear_as_nat(c, args[1]), length = pear_as_nat(c, args[2]);
        if (pear_context_failed(c)) return NULL;
        size_t size = args[0]->as.text.size;
        if (begin > size || length > size - begin) return primitive_data_error(c, "byte slice out of bounds");
        if (!length) return primitive_result(c, 1, pear_bytes(NULL, 0));
        PearValue *slice = text_share(PEAR_BYTES, args[0], (size_t)length);
        if (!slice) return primitive_value(c, NULL);
        slice->as.text.bytes += begin;
        slice->as.text.size = (size_t)length;
        slice->as.text.partial |= length != size;
        return primitive_result(c, 1, slice);
    }
    if (op == PEAR_DATA_TEXT) {
        if (!require(c, args[0], PEAR_BYTES)) return NULL;
        size_t scalars;
        if (!utf8_count(args[0]->as.text.bytes, args[0]->as.text.size, &scalars))
            return primitive_data_error(c, "bytes are not valid UTF-8");
        return primitive_result(c, 1, text_share(PEAR_STRING, args[0], scalars));
    }
    if (op == PEAR_DATA_APPEND) {
        if (!mutable(c, args[0]) || !require(c, args[0], PEAR_LIST)) return NULL;
        PearValue *item = pear_clone(c, args[1]);
        return item && append_owned(c, args[0], item) ? primitive_value(c, pear_unit()) : NULL;
    }
    if (USES(DATA_REMOVE) && op == PEAR_DATA_REMOVE) {
        PearValue *list = args[0];
        size_t i;
        if (!mutable(c, list) || !require(c, list, PEAR_LIST) ||
            !numeric_index(c, args[1], list->as.sequence.count, &i)) return NULL;
        PearValue **items = list->as.sequence.items, *removed = items[i];
        size_t last = --list->as.sequence.count;
        memmove(items + i, items + i + 1, (last - i) * sizeof(*items));
        items[last] = NULL;
        pear_drop(c, removed);
        return primitive_value(c, pear_unit());
    }
    if (op == PEAR_DATA_CONTAINS) return primitive_value(c, pear_binary(c, "in", args[1], args[0]));
    if (op == PEAR_DATA_GET) {
        if (!require(c, args[0], PEAR_MAP)) return NULL;
        size_t i = map_find(args[0], args[1]);
        return i == SIZE_MAX ? primitive_data_error(c, "key not found") :
               primitive_result(c, 1, pear_clone(c, args[0]->as.sequence.items[i]));
    }
    if (op == PEAR_DATA_PUT) {
        pear_set_index(c, args[0], args[1], args[2]);
        return primitive_value(c, pear_unit());
    }
    pear_fail(c, "unknown Data operation"); return NULL;
}
static PearValue *data_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    if (!strncmp(op, "packed_", 7)) return packed_call(c, op + 7, count, args);
    if (!strcmp(op, "get")) return pear_data_op(c, PEAR_DATA_GET, count, args);
    if (!strcmp(op, "put")) return pear_data_op(c, PEAR_DATA_PUT, count, args);
    if (!strcmp(op, "contains")) return pear_data_op(c, PEAR_DATA_CONTAINS, count, args);
    if (!strcmp(op, "append")) return pear_data_op(c, PEAR_DATA_APPEND, count, args);
    if (USES(DATA_REMOVE) && !strcmp(op, "remove")) return pear_data_op(c, PEAR_DATA_REMOVE, count, args);
    if (!strcmp(op, "text")) return pear_data_op(c, PEAR_DATA_TEXT, count, args);
    if (!strcmp(op, "slice_bytes")) return pear_data_op(c, PEAR_DATA_SLICE_BYTES, count, args);
    if (!strcmp(op, "list") || !strcmp(op, "map") || !strcmp(op, "set")) {
        if (!arity(c, count, 0)) return NULL;
        return !strcmp(op, "map") ? pear_map(c, 0, NULL, NULL) : pear_sequence(c, !strcmp(op, "list") ? PEAR_LIST : PEAR_SET, 0, NULL);
    }
    size_t expected = !strcmp(op, "range") ? 2 : 1;
    if (!arity(c, count, expected)) return NULL;
    if (!strcmp(op, "bytes")) {
        if (!require(c, args[0], PEAR_STRING)) return NULL;
        return text_share(PEAR_BYTES, args[0], args[0]->as.text.size);
    }
    if (!strcmp(op, "range")) {
        int64_t start = pear_as_int(c, args[0]), end = pear_as_int(c, args[1]);
        if (pear_context_failed(c)) return NULL;
        PearValue *list = pear_sequence(c, PEAR_LIST, 0, NULL);
        for (int64_t i = start; list && i < end; ++i) {
            if (pear_cancelled(c)) { pear_drop(c, list); pear_fail(c, "task cancelled"); return NULL; }
            if (!append_owned(c, list, pear_int(i))) { pear_drop(c, list); return NULL; }
        }
        return list;
    }
    if (!strcmp(op, "keys") || !strcmp(op, "values")) {
        if (!require(c, args[0], PEAR_MAP)) return NULL;
        return pear_sequence(c, PEAR_LIST, args[0]->as.sequence.count, !strcmp(op, "keys") ? args[0]->as.sequence.keys : args[0]->as.sequence.items);
    }
    if (!strcmp(op, "sort")) {
        if (!require(c, args[0], PEAR_LIST)) return NULL;
        PearValue *list = pear_clone(c, args[0]); thaw(list);
        if (!list) return NULL;
        if (!sort_items(c, list->as.sequence.items, list->as.sequence.count)) { pear_drop(c, list); return NULL; }
        return list;
    }
    if (!strcmp(op, "iterator")) {
        if (!require(c, args[0], PEAR_LIST)) return NULL;
        PearValue *v = resource_value(c, RESOURCE_ITERATOR);
        if (v) v->as.resource->value = pear_clone(c, args[0]);
        return v;
    }
    if (!strcmp(op, "next")) {
        if (!mutable(c, args[0])) return NULL;
        Resource *r = get_resource(c, args[0], RESOURCE_ITERATOR);
        if (!r) return NULL;
        mutex_lock(&r->mutex);
        PearValue *result = r->position < r->value->as.sequence.count ?
            pear_result(1, pear_clone(c, r->value->as.sequence.items[r->position++])) :
            error_result(c, "std.data.EndOfIteration", "iterator exhausted");
        mutex_unlock(&r->mutex); return result;
    }
    pear_fail(c, "unknown Data operation"); return NULL;
}

#include "pear_regex.c"
#include "pear_captures.c"
#include "pear_process.c"
#include "pear_cli.c"
#include "pear_std.c"

static PearValue *terminal_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    const char *type = "std.terminal.TerminalError";
    if (!arity(c, count, !strcmp(op, "write") ? 1 : 0)) return NULL;
    if (!strcmp(op, "write")) {
        if (!require(c, args[0], PEAR_STRING)) return NULL;
        size_t size = args[0]->as.text.size;
        mutex_lock(&c->shared->output_mutex);
        FILE *output = c->shared->output;
        int failed = fwrite(args[0]->as.text.bytes, 1, size, output) != size || fflush(output);
        mutex_unlock(&c->shared->output_mutex);
        return failed ? error_result(c, type, "terminal write failed") : primitive_result(c, 1, pear_unit());
    }
#if defined(__wasm__)
    return error_result(c, type, "capability unavailable: WebAssembly terminal input and size");
#else
    if (!strcmp(op, "size")) {
        struct winsize size;
        if (ioctl(STDOUT_FILENO, TIOCGWINSZ, &size) < 0 && ioctl(STDIN_FILENO, TIOCGWINSZ, &size) < 0)
            return error_result(c, type, "no terminal size available");
        if (!size.ws_col || !size.ws_row) return error_result(c, type, "terminal dimensions are unknown");
        const char *names[] = {"columns", "rows"};
        PearValue *fields[] = {pear_nat(size.ws_col), pear_nat(size.ws_row)};
        PearValue *result = pear_object(c, "std.terminal.Size", 2, names, fields, NULL);
        pear_drop(c, fields[0]); pear_drop(c, fields[1]);
        return primitive_result(c, 1, result);
    }
    if (strcmp(op, "read_key")) return error_result(c, type, "unknown terminal operation");
    if (!c->primary) return error_result(c, type, "terminal input requires the main task");
    if (c->input_start != c->input_end) return error_result(c, type, "standard input has buffered data");
    struct termios original;
    if (tcgetattr(STDIN_FILENO, &original) < 0) return error_result(c, type, "standard input is not a terminal");
    struct termios mode = original;
    mode.c_lflag &= ~(ICANON | ECHO | ISIG | IEXTEN);
    mode.c_iflag &= ~(IXON | ICRNL);
    mode.c_cc[VMIN] = 1;
    mode.c_cc[VTIME] = 0;
    if (tcsetattr(STDIN_FILENO, TCSANOW, &mode) < 0) return error_result(c, type, strerror(errno));
    unsigned char bytes[4];
    size_t n = 0, needed = 1;
    const char *error = NULL;
    while (n < needed) {
        // Only the first byte can wait indefinitely. A broken sequence must not
        // leave the terminal in noncanonical mode waiting for another key.
        if (n) {
            struct pollfd input = { .fd = STDIN_FILENO, .events = POLLIN };
            int ready = poll(&input, 1, 1000);
            if (ready < 0 && errno == EINTR) continue;
            if (ready <= 0) { error = ready ? strerror(errno) : "incomplete UTF-8 key"; break; }
        }
        ssize_t got = read(STDIN_FILENO, bytes + n, 1);
        if (got < 0 && errno == EINTR) continue;
        if (got <= 0) { error = got ? strerror(errno) : "end of terminal input"; break; }
        if (++n == 1) {
            unsigned b = bytes[0];
            if (b >= 0xc2 && b <= 0xf4) needed = b < 0xe0 ? 2 : b < 0xf0 ? 3 : 4;
        } else if ((bytes[n - 1] & 0xc0) != 0x80) break;
    }
    int restored;
    do { restored = tcsetattr(STDIN_FILENO, TCSANOW, &original); } while (restored < 0 && errno == EINTR);
    if (restored < 0) return error_result(c, type, "cannot restore terminal settings");
    if (error) return error_result(c, type, error);
    if (!utf8_width(bytes, n)) return error_result(c, type, "invalid UTF-8 key");
    return primitive_result(c, 1, pear_string((const char *)bytes, n));
#endif
}

#ifdef PEAR_DESKTOP
#include "desktop/bindings.c"
#endif
#ifdef PEAR_UI
#include "ui/bindings.c"
#endif

static int temporal_leap(int64_t year) {
    return year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
}
static int temporal_month_days(int64_t year, int month) {
    static const int days[] = {31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31};
    return days[month - 1] + (month == 2 && temporal_leap(year));
}
/* Count days from year 0000; that year is a leap year in the proleptic Gregorian calendar. */
static int64_t temporal_year_days(int64_t year) {
    return 365 * year + (year + 3) / 4 - (year + 99) / 100 + (year + 399) / 400;
}
static int temporal_from_components(const int64_t parts[7], int64_t *milliseconds) {
    int64_t year = parts[0], month = parts[1], day = parts[2];
    if (year < 0 || year > 9999 || month < 1 || month > 12 || day < 1 ||
        day > temporal_month_days(year, (int)month) || parts[3] < 0 || parts[3] > 23 ||
        parts[4] < 0 || parts[4] > 59 || parts[5] < 0 || parts[5] > 59 ||
        parts[6] < 0 || parts[6] > 999) return 0;
    int64_t days = temporal_year_days(year) - temporal_year_days(1970) + day - 1;
    for (int current = 1; current < month; ++current) days += temporal_month_days(year, current);
    *milliseconds = days * INT64_C(86400000) + ((parts[3] * 60 + parts[4]) * 60 + parts[5]) * 1000 + parts[6];
    return 1;
}
static int temporal_components(int64_t milliseconds, int64_t parts[7]) {
    int64_t epoch = temporal_year_days(1970);
    if (milliseconds < -epoch * INT64_C(86400000) ||
        milliseconds >= (temporal_year_days(10000) - epoch) * INT64_C(86400000)) return 0;
    int64_t days = milliseconds / INT64_C(86400000), remainder = milliseconds % INT64_C(86400000);
    if (remainder < 0) { --days; remainder += INT64_C(86400000); }
    days += epoch;
    int64_t low = 0, high = 10000;
    while (low + 1 < high) {
        int64_t middle = (low + high) / 2;
        if (temporal_year_days(middle) <= days) low = middle;
        else high = middle;
    }
    parts[0] = low; days -= temporal_year_days(low);
    int month = 1;
    while (days >= temporal_month_days(low, month)) days -= temporal_month_days(low, month++);
    parts[1] = month; parts[2] = days + 1;
    parts[3] = remainder / 3600000; remainder %= 3600000;
    parts[4] = remainder / 60000; remainder %= 60000;
    parts[5] = remainder / 1000; parts[6] = remainder % 1000;
    return 1;
}
static int64_t temporal_decimal(const char *text, size_t offset, size_t width) {
    int64_t value = 0;
    for (size_t i = 0; i < width; ++i) value = value * 10 + text[offset + i] - '0';
    return value;
}
static PearValue *temporal_error(PearContext *c, const char *message) {
    return primitive_result(c, 0, error_value(c, "std.temporal.TimeError", message));
}
static PearValue *temporal_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    const char *type = "std.temporal.TimeError";
    int clock = !strcmp(op, "now") || !strcmp(op, "monotonic");
    if (!arity(c, count, clock ? 0 : !strcmp(op, "from_parts") ? 7 : 1)) return NULL;
    if (clock) {
        struct timespec now;
        if (clock_gettime(!strcmp(op, "now") ? CLOCK_REALTIME : CLOCK_MONOTONIC, &now)) return error_result(c, type, strerror(errno));
        int64_t milliseconds;
        if (__builtin_mul_overflow((int64_t)now.tv_sec, INT64_C(1000), &milliseconds) ||
            __builtin_add_overflow(milliseconds, (int64_t)(now.tv_nsec / 1000000), &milliseconds))
            return error_result(c, type, "time is out of range");
        return pear_result(1, pear_int(milliseconds));
    }
    if (!strcmp(op, "sleep")) {
        uint64_t remaining = pear_as_nat(c, args[0]);
        if (pear_context_failed(c)) return NULL;
#if defined(__wasm__) && defined(PEAR_ASYNC)
        if (c->groups) return wasi_sleep(c, remaining);
#endif
        while (remaining) {
            if (pear_cancelled(c)) { pear_fail(c, "task cancelled"); return NULL; }
            uint64_t chunk = remaining < 10 ? remaining : 10;
            struct timespec delay = {0, (long)chunk * 1000000};
            while (nanosleep(&delay, &delay)) {
                if (errno != EINTR) return error_result(c, type, strerror(errno));
                if (pear_cancelled(c)) { pear_fail(c, "task cancelled"); return NULL; }
            }
            remaining -= chunk;
        }
        return pear_result(1, pear_unit());
    }
    if (!strcmp(op, "from_parts")) {
        int64_t parts[7], milliseconds;
        for (size_t i = 0; i < 7; ++i) parts[i] = pear_as_int(c, args[i]);
        if (pear_context_failed(c)) return NULL;
        if (!temporal_from_components(parts, &milliseconds)) return temporal_error(c, "invalid UTC calendar components");
        return primitive_result(c, 1, pear_int(milliseconds));
    }
    if (!strcmp(op, "format") || !strcmp(op, "parts")) {
        int64_t milliseconds = pear_as_int(c, args[0]), parts[7];
        if (pear_context_failed(c)) return NULL;
        if (!temporal_components(milliseconds, parts)) return temporal_error(c, "time is out of range");
        if (!strcmp(op, "parts")) {
            PearValue *values[7] = {0};
            for (size_t i = 0; i < 7; ++i) {
                values[i] = primitive_value(c, pear_int(parts[i]));
                if (!values[i]) {
                    for (size_t j = 0; j < i; ++j) pear_drop(c, values[j]);
                    return NULL;
                }
            }
            return primitive_result(c, 1, pear_sequence_owned(c, PEAR_LIST, 7, values));
        }
        char buffer[25];
        int n = snprintf(buffer, sizeof(buffer), "%04d-%02d-%02dT%02d:%02d:%02d.%03dZ",
            (int)parts[0], (int)parts[1], (int)parts[2], (int)parts[3], (int)parts[4], (int)parts[5], (int)parts[6]);
        return primitive_result(c, 1, pear_string(buffer, (size_t)n));
    }
    if (!strcmp(op, "parse")) {
        if (!require(c, args[0], PEAR_STRING)) return NULL;
        const char *text = args[0]->as.text.bytes;
        size_t n = args[0]->as.text.size;
        if (n != 20 && n != 24) return temporal_error(c, "expected UTC ISO 8601 timestamp");
        for (size_t i = 0; i < n; ++i) {
            char separator = i == 4 || i == 7 ? '-' : i == 10 ? 'T' : i == 13 || i == 16 ? ':' : i == n - 1 ? 'Z' : i == 19 ? '.' : 0;
            if (separator ? text[i] != separator : text[i] < '0' || text[i] > '9')
                return temporal_error(c, "invalid UTC timestamp");
        }
        int64_t parts[7] = {
            temporal_decimal(text, 0, 4), temporal_decimal(text, 5, 2), temporal_decimal(text, 8, 2),
            temporal_decimal(text, 11, 2), temporal_decimal(text, 14, 2), temporal_decimal(text, 17, 2),
            n == 24 ? temporal_decimal(text, 20, 3) : 0,
        }, milliseconds;
        if (!temporal_from_components(parts, &milliseconds)) return temporal_error(c, "invalid UTC calendar components");
        return primitive_result(c, 1, pear_int(milliseconds));
    }
    return error_result(c, type, "unknown Temporal operation");
}

#if !defined(__wasm__)
typedef struct HttpBuffer { char *data; size_t size; } HttpBuffer;
static size_t http_write(char *data, size_t size, size_t count, void *user) {
    HttpBuffer *buffer = user;
    if (size && count > SIZE_MAX / size) return 0;
    size_t n = size * count;
    if (n > SIZE_MAX - buffer->size - 1) return 0;
    char *next = realloc(buffer->data, buffer->size + n + 1);
    if (!next) return 0;
    buffer->data = next; memcpy(next + buffer->size, data, n); buffer->size += n; next[buffer->size] = 0;
    return n;
}
static int http_progress(void *data, curl_off_t a, curl_off_t b, curl_off_t d, curl_off_t e) {
    (void)a; (void)b; (void)d; (void)e; return pear_cancelled(data);
}
static pthread_once_t curl_once = PTHREAD_ONCE_INIT;
static CURLcode curl_init_status;
static void initialize_curl(void) { curl_init_status = curl_global_init(CURL_GLOBAL_DEFAULT); }
static PearValue *http_prepare(PearContext *c, int request, PearValue *const *args, HttpBuffer *buffer, CURL **easy) {
    const char *type = "std.net.NetError";
    const char *method = request ? c_string(c, args[0]) : "GET";
    const char *url = c_string(c, args[request ? 1 : 0]);
    if (!method || !url) return NULL;
    if (strncmp(url, "http://", 7) && strncmp(url, "https://", 8))
        return error_result(c, type, "only HTTP and HTTPS are supported");
    if (strchr(method, '\r') || strchr(method, '\n')) return error_result(c, type, "invalid HTTP method");
    if (request && !require(c, args[2], PEAR_STRING)) return NULL;
    pthread_once(&curl_once, initialize_curl);
    CURL *curl = curl_init_status == CURLE_OK ? curl_easy_init() : NULL;
    if (!curl) return error_result(c, type, "HTTP initialization failed");
    if (curl_easy_setopt(curl, CURLOPT_URL, url) ||
        curl_easy_setopt(curl, CURLOPT_CUSTOMREQUEST, method) ||
        curl_easy_setopt(curl, CURLOPT_PROTOCOLS_STR, "http,https") ||
        curl_easy_setopt(curl, CURLOPT_NOSIGNAL, 1L) ||
        curl_easy_setopt(curl, CURLOPT_CONNECTTIMEOUT_MS, 5000L) ||
        curl_easy_setopt(curl, CURLOPT_TIMEOUT_MS, 30000L) ||
        curl_easy_setopt(curl, CURLOPT_WRITEFUNCTION, http_write) ||
        curl_easy_setopt(curl, CURLOPT_WRITEDATA, buffer) ||
        curl_easy_setopt(curl, CURLOPT_XFERINFOFUNCTION, http_progress) ||
        curl_easy_setopt(curl, CURLOPT_XFERINFODATA, c) ||
        curl_easy_setopt(curl, CURLOPT_NOPROGRESS, 0L) ||
        (request && (curl_easy_setopt(curl, CURLOPT_POSTFIELDS, args[2]->as.text.bytes) ||
                     curl_easy_setopt(curl, CURLOPT_POSTFIELDSIZE_LARGE, (curl_off_t)args[2]->as.text.size)))) {
        curl_easy_cleanup(curl);
        return error_result(c, type, "HTTP initialization failed");
    }
    *easy = curl;
    return NULL;
}
static PearValue *http_result(PearContext *c, CURL *curl, HttpBuffer *buffer, CURLcode code) {
    const char *type = "std.net.NetError";
    long status = 0;
    if (code == CURLE_OK) code = curl_easy_getinfo(curl, CURLINFO_RESPONSE_CODE, &status);
    if (code != CURLE_OK) return error_result(c, type, curl_easy_strerror(code));
    if (status >= 400) return error_result(c, type, "HTTP server returned an error status");
    return text_result(c, buffer->data, buffer->size, type, "HTTP body is not UTF-8");
}

static PearValue *tcp_resolve(PearContext *c, PearValue *const *args, struct addrinfo **addresses) {
    const char *host = c_string(c, args[0]);
    uint64_t port = pear_as_nat(c, args[1]);
    if (!host || pear_context_failed(c)) return NULL;
    if (!port || port > 65535) return error_result(c, "std.net.NetError", "TCP port is out of range");
    char service[8]; snprintf(service, sizeof(service), "%" PRIu64, port);
    struct addrinfo hints = {.ai_socktype = SOCK_STREAM, .ai_family = AF_UNSPEC};
    int code = getaddrinfo(host, service, &hints, addresses);
    return code ? error_result(c, "std.net.NetError", gai_strerror(code)) : NULL;
}

enum { TCP_TIMEOUT_MS = 5000 };
static int tcp_timeouts(int fd) {
    struct timeval timeout = {TCP_TIMEOUT_MS / 1000, (TCP_TIMEOUT_MS % 1000) * 1000};
    return !setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout)) &&
           !setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &timeout, sizeof(timeout));
}
static PearValue *tcp_socket(PearContext *c, int fd, int listening) {
    PearValue *value = resource_value(c, RESOURCE_SOCKET);
    if (!value) { close(fd); return NULL; }
    value->as.resource->descriptor = fd;
    value->as.resource->listening = listening;
    return primitive_result(c, 1, value);
}
typedef union TcpAddress {
    struct sockaddr address;
    struct sockaddr_in v4;
    struct sockaddr_in6 v6;
} TcpAddress;
static PearValue *tcp_listen(PearContext *c, const PearValue *host, uint64_t port) {
    const char *type = "std.net.NetError";
    if (!require(c, host, PEAR_STRING) || pear_context_failed(c)) return NULL;
    if (port > 65535) return error_result(c, type, "TCP port is out of range");
    const char *ip = host->as.text.bytes;
    if (memchr(ip, 0, host->as.text.size)) return error_result(c, type, "invalid TCP address");
    TcpAddress addr = {0};
    socklen_t length;
    if (inet_pton(AF_INET, ip, &addr.v4.sin_addr) == 1) {
        addr.v4.sin_family = AF_INET; addr.v4.sin_port = htons((uint16_t)port);
        length = sizeof(addr.v4);
    } else if (inet_pton(AF_INET6, ip, &addr.v6.sin6_addr) == 1) {
        addr.v6.sin6_family = AF_INET6; addr.v6.sin6_port = htons((uint16_t)port);
        length = sizeof(addr.v6);
    } else return error_result(c, type, "expected an IPv4 or IPv6 address");
#ifdef __APPLE__
    addr.address.sa_len = (uint8_t)length;
#endif
    int fd = socket(addr.address.sa_family, SOCK_STREAM, 0);
    if (fd < 0) return error_result(c, type, strerror(errno));
    if (!tcp_timeouts(fd) || bind(fd, &addr.address, length) || listen(fd, SOMAXCONN)) {
        int code = errno; close(fd); return error_result(c, type, strerror(code));
    }
    return tcp_socket(c, fd, 1);
}
#endif
static PearValue *net_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    const char *type = "std.net.NetError";
    int local_port = !strcmp(op, "tcp_local_port"), accepting = !strcmp(op, "tcp_accept");
    size_t expected = !strcmp(op, "request") ? 3 :
        !strcmp(op, "get") || !strcmp(op, "close") || local_port || accepting ? 1 : 2;
    if (!arity(c, count, expected)) return NULL;
#if defined(__wasm__)
    (void)args;
    return error_result(c, type, "capability unavailable: WebAssembly network");
#else
    if (!strcmp(op, "get") || !strcmp(op, "request")) {
        HttpBuffer buffer = {0};
        CURL *curl = NULL;
        PearValue *error = http_prepare(c, !strcmp(op, "request"), args, &buffer, &curl);
        if (!curl) return error;
        PearValue *result = http_result(c, curl, &buffer, curl_easy_perform(curl));
        curl_easy_cleanup(curl);
        free(buffer.data);
        return result;
    }
    if (!strcmp(op, "tcp_listen")) return tcp_listen(c, args[0], pear_as_nat(c, args[1]));
    if (!strcmp(op, "tcp_connect")) {
        struct addrinfo *addresses = NULL;
        PearValue *error = tcp_resolve(c, args, &addresses);
        if (error || pear_context_failed(c)) return error;
        int fd = -1;
        for (struct addrinfo *address = addresses; address; address = address->ai_next) {
            fd = socket(address->ai_family, address->ai_socktype, address->ai_protocol);
            if (fd < 0) continue;
            if (tcp_timeouts(fd) && !connect(fd, address->ai_addr, address->ai_addrlen)) break;
            close(fd); fd = -1;
        }
        freeaddrinfo(addresses);
        if (fd < 0) return error_result(c, type, "TCP connection failed");
        return tcp_socket(c, fd, 0);
    }
    Resource *r = get_resource(c, args[0], RESOURCE_SOCKET);
    if (!r || (!local_port && !mutable(c, args[0]))) return NULL;
    mutex_lock(&r->mutex);
    if (r->descriptor < 0) { mutex_unlock(&r->mutex); return error_result(c, type, "socket is closed"); }
    PearValue *result = NULL;
    if (!strcmp(op, "close")) {
        int code = close(r->descriptor); r->descriptor = -1;
        result = code ? error_result(c, type, strerror(errno)) : pear_result(1, pear_unit());
    } else if (local_port) {
        TcpAddress addr;
        socklen_t length = sizeof(addr);
        if (getsockname(r->descriptor, &addr.address, &length)) result = error_result(c, type, strerror(errno));
        else {
            uint16_t port = addr.address.sa_family == AF_INET ? addr.v4.sin_port : addr.v6.sin6_port;
            result = primitive_result(c, 1, pear_nat(ntohs(port)));
        }
    } else if (accepting != r->listening) {
        result = error_result(c, type, accepting ? "expected a TCP listener" : "expected a connected socket");
    } else if (accepting) {
        int fd;
        do { fd = accept(r->descriptor, NULL, NULL); } while (fd < 0 && errno == EINTR && !pear_cancelled(c));
        if (fd < 0) result = error_result(c, type, strerror(errno));
        else if (!tcp_timeouts(fd)) {
            int code = errno; close(fd); result = error_result(c, type, strerror(code));
        } else result = tcp_socket(c, fd, 0);
    } else if (!strcmp(op, "tcp_send")) {
        if (require(c, args[1], PEAR_BYTES)) {
            size_t offset = 0, n = args[1]->as.text.size;
            while (offset < n && !pear_cancelled(c)) {
                size_t chunk = n - offset > INT_MAX ? INT_MAX : n - offset;
                ssize_t sent = send(r->descriptor, args[1]->as.text.bytes + offset, chunk, MSG_NOSIGNAL);
                if (sent < 0 && errno == EINTR) continue;
                if (sent <= 0) break;
                offset += (size_t)sent;
            }
            result = offset == n ? pear_result(1, pear_nat(offset)) : error_result(c, type, "TCP send failed or cancelled");
        }
    } else if (!strcmp(op, "tcp_receive")) {
        uint64_t n = pear_as_nat(c, args[1]);
        if (!pear_context_failed(c)) {
            if (n > INT_MAX) result = error_result(c, type, "receive limit exceeds supported size");
            else {
                char *data = allocate(c, (size_t)n, 1);
                if (data) {
                    ssize_t got;
                    do { got = recv(r->descriptor, data, (size_t)n, 0); } while (got < 0 && errno == EINTR && !pear_cancelled(c));
                    result = got >= 0 ? pear_result(1, pear_bytes((const uint8_t *)data, (size_t)got)) : error_result(c, type, strerror(errno));
                    free(data);
                }
            }
        }
    } else result = error_result(c, type, "unknown Net operation");
    mutex_unlock(&r->mutex); return result;
#endif
}
static PearValue *crypto_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    const char *type = "std.crypto.CryptoError";
    size_t expected = !strcmp(op, "hmac_sha256") || !strcmp(op, "constant_time_equal") ? 2 : 1;
    if (!arity(c, count, expected)) return NULL;
    if (strcmp(op, "random_bytes")) for (size_t i = 0; i < count; ++i) if (!require(c, args[i], PEAR_BYTES)) return NULL;
#if defined(__wasm__)
    (void)args;
    if (!strcmp(op, "constant_time_equal")) { pear_fail(c, "capability unavailable: WebAssembly crypto"); return NULL; }
    return error_result(c, type, "capability unavailable: WebAssembly crypto");
#else
    if (!strcmp(op, "constant_time_equal")) {
        size_t n = args[0]->as.text.size;
        return pear_bool(n == args[1]->as.text.size && !CRYPTO_memcmp(args[0]->as.text.bytes, args[1]->as.text.bytes, n));
    }
    if (!strcmp(op, "random_bytes")) {
        uint64_t n = pear_as_nat(c, args[0]);
        if (pear_context_failed(c)) return NULL;
        if (n > INT_MAX) return error_result(c, type, "random byte request is too large");
        unsigned char *data = allocate(c, (size_t)n, 1);
        if (!data) return NULL;
        int ok = RAND_bytes(data, (int)n);
        PearValue *result = ok == 1 ? pear_result(1, pear_bytes(data, (size_t)n)) : error_result(c, type, "system random provider failed");
        OPENSSL_cleanse(data, (size_t)n); free(data); return result;
    }
    unsigned char digest[EVP_MAX_MD_SIZE]; unsigned int size = 0; int ok = 0;
    if (!strcmp(op, "sha256")) ok = EVP_Digest(args[0]->as.text.bytes, args[0]->as.text.size, digest, &size, EVP_sha256(), NULL);
    else if (!strcmp(op, "hmac_sha256")) {
        if (args[0]->as.text.size > INT_MAX) return error_result(c, type, "HMAC key is too large");
        ok = HMAC(EVP_sha256(), args[0]->as.text.bytes, (int)args[0]->as.text.size,
                  (const unsigned char *)args[1]->as.text.bytes, args[1]->as.text.size, digest, &size) != NULL;
    }
    PearValue *result = ok ? pear_result(1, pear_bytes(digest, size)) : error_result(c, type, "cryptographic operation failed");
    OPENSSL_cleanse(digest, sizeof(digest)); return result;
#endif
}
#include "pear_batch.c"

static PearValue *concurrency_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    const char *type = "std.concurrency.ConcurrencyError";
    if (!strcmp(op, "pool") || !strcmp(op, "batch") || !strcmp(op, "batch_bytes"))
        return batch_call(c, op, count, args);
    if (!arity(c, count, !strcmp(op, "lock") ? 0 : 1)) return NULL;
    if (!strcmp(op, "thread")) {
#if defined(__wasm__)
        return error_result(c, type, "capability unavailable: WebAssembly concurrency");
#else
        if (!c->groups) return error_result(c, type, "thread requires an active task scope");
        PearValue *task = pear_spawn_invoke(c, c->groups, args[0], 0, NULL);
        return task ? pear_result(1, task) : NULL;
#endif
    }
    if (!strcmp(op, "join")) {
        PearValue *outcome = pear_await(c, args[0]);
        return join_result(args[0], outcome);
    }
    if (!strcmp(op, "lock")) return pear_result(1, resource_value(c, RESOURCE_LOCK));
    Resource *r = get_resource(c, args[0], RESOURCE_LOCK);
    if (!r) return NULL;
    if (!strcmp(op, "acquire")) {
        PearValue *out = NULL;
        lock_acquire(c, r, NULL, &out);
        return out;
    }
    if (!strcmp(op, "release")) {
        if (!lock_release(c, r)) return error_result(c, type, "lock is not owned by this task");
        return pear_result(1, pear_unit());
    }
    return error_result(c, type, "unknown Concurrency operation");
}
PearValue *pear_builtin(PearContext *c, const char *name, size_t count, PearValue *const *args) {
    if (pear_cancelled(c)) { pear_fail(c, "task cancelled"); return NULL; }
    /* Hot collection and text primitives go first; no other name has these prefixes. */
    if (USES(DATA) && !strncmp(name, "std.data.", 9)) return data_call(c, name + 9, count, args);
    if (USES(STRING) && !strncmp(name, "pear.runtime.string.", 20)) return primitive_string(c, name + 20, count, args);
    if (!strcmp(name, "print") || !strcmp(name, "log")) {
        if (!arity(c, count, 1)) return NULL;
        mutex_lock(&c->shared->output_mutex);
        print_value(c->shared->output, args[0]); fputc('\n', c->shared->output); fflush(c->shared->output);
        mutex_unlock(&c->shared->output_mutex);
        return pear_unit();
    }
    if (!strcmp(name, "len")) return arity(c, count, 1) ? pear_nat(pear_length(c, args[0])) : NULL;
    if (!strcmp(name, "Ok") || !strcmp(name, "Err"))
        return arity(c, count, 1) ? pear_result(!strcmp(name, "Ok"), pear_clone(c, args[0])) : NULL;
    if (!strcmp(name, "Replay")) return arity(c, count, 1) ? replay_open(c, args[0]) : NULL;
    if (!strcmp(name, "pear.runtime.cli.args"))
        return arity(c, count, 0) ? pear_sequence(c, PEAR_LIST, c->shared->argument_count, c->shared->arguments) : NULL;
    if (USES(CLI) && (!strcmp(name, "std.cli.write_stdout") || !strcmp(name, "std.cli.write_stderr"))) return cli_write(c, name + 8, count, args);
    if (USES(CLI) && !strncmp(name, "std.cli.", 8)) return cli_call(c, name + 8, count, args);
    if (USES(NATIVE) && !strcmp(name, "std.native.call")) return native_call(c, count, args);
    if (USES(PROCESS) && !strcmp(name, "std.process.run")) return process_run(c, count, args);
    if (USES(TERMINAL) && !strncmp(name, "std.terminal.", 13)) return terminal_call(c, name + 13, count, args);
    if (!strncmp(name, "std.desktop.", 12)) {
#ifdef PEAR_DESKTOP
        return desktop_call(c, name + 12, count, args);
#else
        return error_result(c, "std.desktop.DesktopError", "capability unavailable: native desktop");
#endif
    }
    if (!strcmp(name, "String.replace") || !strcmp(name, "string_replace_first")) return replace_first(c, count, args);
    if (USES(UNICODE) && (!strncmp(name, "String.from_codepoint", 21) || !strncmp(name, "String.codepoint", 16) || !strcmp(name, "Bytes.from_list")))
        return unicode_call(c, name, count, args);
    if (USES(SECRET) && !strncmp(name, "std.secret.", 11)) return secret_call(c, name + 11, count, args);
    if (USES(ENV) && !strncmp(name, "std.env.", 8)) return env_call(c, name + 8, count, args);
    if (USES(BUILDER) && !strncmp(name, "std.builder.", 12)) return builder_call(c, name + 12, count, args);
    if (USES(JSON) && !strncmp(name, "std.json.", 9)) return json_call(c, name + 9, count, args);
    if (USES(STREAM) && !strncmp(name, "std.stream.", 11)) return stream_call(c, name + 11, count, args);
    if (USES(DATA) && !strcmp(name, "String.bytes")) return data_call(c, "bytes", count, args);
    if (USES(CONVERT) && !strncmp(name, "pear.runtime.convert.", 21)) return primitive_convert(c, name + 21, count, args);
    if (!strncmp(name, "std.files.Files.", 16)) return pear_effect_call(c, "std.files.Files", name + 16, count, args);
    if (!strncmp(name, "std.files.", 10)) return pear_effect_call(c, "std.files.Files", name + 10, count, args);
    if (USES(MATHS) && !strncmp(name, "std.maths.", 10)) return maths_call(c, name + 10, count, args);
    if (USES(REGEX) && !strcmp(name, "std.regex.compile")) return regex_compile(c, count, args);
    if (USES(REGEX) && !strcmp(name, "std.regex.is_match")) return regex_is_match(c, count, args);
    if (USES(REGEX) && !strcmp(name, "std.regex.captures")) return regex_captures(c, count, args);
    if (USES(TEMPORAL) && !strncmp(name, "std.temporal.", 13)) return temporal_call(c, name + 13, count, args);
    if (USES(NET) && !strncmp(name, "std.net.", 8)) return net_call(c, name + 8, count, args);
    if (USES(CRYPTO) && !strncmp(name, "std.crypto.", 11)) return crypto_call(c, name + 11, count, args);
    if (USES(CONCURRENCY) && !strncmp(name, "std.concurrency.", 16)) return concurrency_call(c, name + 16, count, args);
    pear_fail(c, "unknown native function or builtin"); return NULL;
}

#if defined(PEAR_ASYNC)
#include "pear_wait.c"
#endif

/* Pass scalars by address across generated-code boundaries. Clang's aggregate
 * calling convention differs between native and wasm32 targets. */
void pear_ir_unbox(PearContext *c, const PearValue *v, PearScalar *out) { *out = pear_unbox(c, v); }
void pear_ir_unbox_owned(PearContext *c, PearValue *v, PearScalar *out) { *out = pear_unbox_owned(c, v); }
PearValue *pear_ir_box(const PearScalar *v) { return pear_box(*v); }
void pear_ir_operate_scalar(PearContext *c, PearOperator op, const PearScalar *a, const PearScalar *b, PearScalar *out) {
    *out = pear_operate_scalar(c, op, *a, *b);
}
void pear_ir_test(PearContext *c, PearOperator op, const PearValue *a, const PearValue *b, PearScalar *out) {
    *out = pear_test(c, op, a, b);
}
void pear_ir_negate(PearContext *c, const PearScalar *v, PearScalar *out) { *out = pear_negate(c, *v); }
int pear_ir_is_scalar(const PearValue *v, const PearScalar *scalar) { return pear_is_scalar(v, *scalar); }
const PearValue *pear_ir_index_at(PearContext *c, const PearValue *v, const PearScalar *i) { return pear_index_at(c, v, *i); }
void pear_ir_set_index_at(PearContext *c, PearValue *v, const PearScalar *i, PearValue *owned) { pear_set_index_at(c, v, *i, owned); }
PearValue *pear_ir_index_take_at(PearContext *c, PearValue *v, const PearScalar *i) { return pear_index_take_at(c, v, *i); }
void pear_ir_byte_at(PearContext *c, const PearValue *v, const PearScalar *i, PearScalar *out) { *out = pear_byte_at(c, v, *i); }
void pear_ir_byte(PearContext *c, const PearValue *v, size_t i, PearScalar *out) { *out = pear_byte(c, v, i); }
int pear_ir_truth(PearContext *c, const PearScalar *v) { return pear_truth(c, *v); }
int64_t pear_ir_scalar_to_int(PearContext *c, const PearScalar *v) { return pear_scalar_to_int(c, *v); }
uint64_t pear_ir_scalar_to_nat(PearContext *c, const PearScalar *v) { return pear_scalar_to_nat(c, *v); }
