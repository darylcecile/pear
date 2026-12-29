/* Included by pear_runtime.c. This lock protects task membership, wait queues
 * and publication. Run user code, drop values and join threads outside it. */
#if !defined(__wasm__)
static Mutex task_mutex = PTHREAD_MUTEX_INITIALIZER;
static Cond task_changed = PTHREAD_COND_INITIALIZER;
static void *task_run(void *pointer);
static void thread_body(Task *task);
#if defined(PEAR_TEST_HOOKS)
static int task_gate(Task *task);
#endif
#else
static Mutex task_mutex;
#endif
static void group_fatal(PearTaskGroup *group, const char *message);
static void group_fail(PearContext *c, PearTaskGroup *group, const PearValue *outcome);
#if defined(PEAR_ASYNC)
static void task_complete(Task *task, PearValue *result);
static void task_publish(Task *task);
static PearValue *task_outcome(PearContext *c, PearValue *handle, int take);
static int resume_task(Task *task);
static int schedule_task(PearContext *c, Task *task);
#if defined(__wasm__)
static Task *ready_head, *ready_tail;
static void wasi_step(PearContext *c, uint64_t until);
static void timer_remove(Task *task);
static void enqueue(Task *task) {
    if (task->timer_slot) timer_remove(task);
    if (task->queued) return;
    if (ready_tail) ready_tail->ready_next = task;
    else ready_head = task;
    ready_tail = task;
    task->queued = 1;
}
#endif
#endif

static int task_stack_available(PearContext *c) {
#if defined(PEAR_ASYNC) && !defined(__wasm__)
    if (!pear_scheduler_stack_available()) {
        pear_fail(c, "nested task cleanup exceeds helper stack budget");
        return 0;
    }
#else
    (void)c;
#endif
    return 1;
}
static void wait_dependency_changed(void) {
#if defined(PEAR_ASYNC) && !defined(__wasm__)
    pear_scheduler_notify();
#endif
}
#if defined(PEAR_ASYNC) && !defined(__wasm__)
static int task_needed(void *context, uint64_t id);
#endif
static void task_wait(PearContext *c) {
#if !defined(__wasm__)
    (void)c;
#if defined(PEAR_ASYNC)
    uint64_t ticket = pear_scheduler_prepare_wait(c, task_needed);
    if (ticket) {
        mutex_unlock(&task_mutex);
        pear_scheduler_help(ticket);
        mutex_lock(&task_mutex);
        return;
    }
#endif
    pthread_cond_wait(&task_changed, &task_mutex);
#elif defined(PEAR_ASYNC)
    wasi_step(c, UINT64_MAX);
#else
    pear_fail(c, "capability unavailable: WebAssembly threads");
#endif
}

#if !defined(__wasm__)
static void task_signal(void) {
#if defined(PEAR_ASYNC)
    pear_scheduler_notify();
#endif
    pthread_cond_broadcast(&task_changed);
}
#endif

static void task_wake(PearContext *c, int cancel) {
#if defined(PEAR_ASYNC)
    Task *task = c->task;
    if (task && task->lightweight && !task->done) {
#if defined(__wasm__)
        enqueue(task);
#else
        if (cancel) pear_scheduler_cancel(task->id);
        else pear_scheduler_wake(task->id);
        pear_scheduler_notify();
#endif
        return;
    }
#endif
    (void)c; (void)cancel;
#if !defined(__wasm__)
    task_signal();
#endif
}

static void cancel_group(PearTaskGroup *group) {
    if (atomic_exchange(&group->cancelled, 1)) return;
    task_wake(group->owner, 1);
    for (Task *task = group->tasks; task; task = task->next) {
        task_wake(task->context, 1);
        /* A join inside a destructor is part of the required cleanup. */
        for (PearTaskGroup *g = task->context->groups; g; g = g->previous)
            if (!g->cleanup) cancel_group(g);
    }
}

static void group_closing(PearContext *c, PearTaskGroup *group) {
    if (pear_context_failed(c) && !c->cancellation_fault) group_fatal(group, pear_context_error(c));
    if (pear_cancelled(c)) {
        mutex_lock(&task_mutex);
        cancel_group(group);
        mutex_unlock(&task_mutex);
    }
}

static void task_link(Task **head, Task *task) {
    task->next = *head; task->link = head;
    if (*head) (*head)->link = &task->next;
    *head = task;
}
static void task_unlink(Task *task) {
    *task->link = task->next;
    if (task->next) task->next->link = task->link;
    task->link = NULL; task->next = NULL;
}

/* Once no handle can observe a failed job, retain only the earliest such
 * result, not its arguments, context, or any later discarded results. */
static void discard_result(Task *task) {
    PearTaskGroup *g = task->group;
    if (!g->discarded || task->sequence < g->discarded_sequence) {
        PearValue *previous = g->discarded;
        g->discarded = task->outcome; g->discarded_sequence = task->sequence;
        task->outcome = previous;
    }
    task_unlink(task);
    task->group = NULL;
}
static int task_release(Task *task) {
    mutex_lock(&task_mutex);
    size_t refs = atomic_fetch_sub(&task->references, 1) - 1;
    if (refs == 1 && task->lightweight && task->done && task->group) {
        discard_result(task);
        refs = 0;
    }
    mutex_unlock(&task_mutex);
    return refs == 0;
}

static PearValue *join_result(const PearValue *handle, PearValue *outcome) {
    if (!outcome) return NULL;
    Task *task = handle->as.task;
    if (outcome->tag == PEAR_RESULT && (!task->infallible || task->widen)) return outcome;
    return pear_result(1, outcome);
}

#if !defined(__wasm__) || defined(PEAR_ASYNC)
static int returned_error(int infallible, const PearValue *result) {
    return !infallible && pear_tag(result) == PEAR_RESULT && !result->as.result.ok;
}
static void task_publish(Task *task) {
    PearTaskGroup *g = task->group;
    PearContext *c = task->context;
    if (pear_context_failed(c)) {
        pear_drop(c, task->outcome);
        task->outcome = NULL;
    }
    mutex_lock(&task_mutex);
    task->done = 1;
    c->parent_group = NULL;
    task_unlink(task);
#if defined(PEAR_ASYNC)
    for (Waiter *w = task->waiters; w; w = w->next) {
        task_wake(w->context, 0);
        w->context = NULL;
    }
    task->waiters = NULL;
#endif
    int release = 1;
    if (task->lightweight && returned_error(task->infallible, task->outcome)) {
        task->sequence = ++g->sequence;
        task_link(&g->unobserved, task);
        if (atomic_load(&task->references) == 1) discard_result(task);
        else release = 0;
    } else {
        task->group = NULL;
#if !defined(__wasm__)
        if (task->started) {
            task_link(&g->finished, task);
            release = 0;
        }
#endif
    }
#if !defined(__wasm__)
    task_signal();
#endif
    mutex_unlock(&task_mutex);
    if (release) task_drop(c, task);
    mutex_lock(&task_mutex);
    if (!--g->active && g->waiting) task_wake(g->owner, 0);
#if !defined(__wasm__)
    task_signal();
#endif
    mutex_unlock(&task_mutex);
}
#endif

static void select_outcome(PearTaskGroup *g) {
    if (g->failure || g->fatal[0]) return;
    Task *first = g->unobserved;
    while (first && first->next) first = first->next;
    if (first && (!g->discarded || first->sequence < g->discarded_sequence))
        g->failure = retain_value(first->outcome);
    else { g->failure = g->discarded; g->discarded = NULL; }
}
static Task *group_detach(PearTaskGroup *g) {
    select_outcome(g);
    Task *remaining = g->finished;
    while (g->unobserved) {
        Task *task = g->unobserved;
        task_unlink(task);
        task->group = NULL;
        task->next = remaining; remaining = task;
    }
    return remaining;
}

/* Even when copying the signature or creating the frame failed, take
 * arguments have already left the caller. Captures themselves are loans. */
static void drop_transfers(PearContext *c, Entry *entry, size_t captures, size_t count, PearValue *const *args) {
    if (!entry) return;
    while (count) {
        size_t i = --count;
        mutex_lock(&c->shared->mutex);
        size_t n = strlen(entry->modes);
        int take = captures < n && i < n - captures && entry->modes[captures + i] == 't';
        mutex_unlock(&c->shared->mutex);
        if (take) pear_drop(c, args[i]);
    }
}

static int task_launch(PearContext *c, PearTaskGroup *g, Task *task) {
    mutex_lock(&task_mutex);
#if !defined(__wasm__)
    while (g->finished) {
        Task *finished = g->finished;
        task_unlink(finished);
        mutex_unlock(&task_mutex);
        pthread_join(finished->thread, NULL);
        task_drop(c, finished);
        mutex_lock(&task_mutex);
    }
#endif
    if (!pear_ready(c)) {
        mutex_unlock(&task_mutex);
        return 0;
    }
    task_link(&g->tasks, task);
    ++g->active;
    atomic_fetch_add(&task->references, 1);
    int started = 0;
#if defined(PEAR_ASYNC)
    task->context->task = task;
    if (task->lightweight || (c->task && c->task->lightweight)) {
        started = schedule_task(c, task);
#else
    if (task->lightweight) {
        pear_fail(c, "lightweight task scheduler is not linked");
#endif
    } else {
#if defined(__wasm__)
        pear_fail(c, "capability unavailable: WebAssembly threads");
#else
        int code = pthread_create(&task->thread, NULL, task_run, task);
        if (code) pear_fail(c, strerror(code));
        else started = task->started = 1;
#endif
    }
    if (!started) {
        --g->active;
        task_unlink(task);
        atomic_fetch_sub(&task->references, 1);
    }
    mutex_unlock(&task_mutex);
    return started;
}

static int lock_release(PearContext *c, Resource *r) {
    mutex_lock(&task_mutex);
    if (r->lock_owner != c) { mutex_unlock(&task_mutex); return 0; }
    Resource **link = &c->locks;
    while (*link != r) link = &(*link)->next_lock;
    *link = r->next_lock;
    r->lock_owner = NULL;
    if (r->waiters) task_wake(r->waiters->context, 0);
    mutex_unlock(&task_mutex);
    resource_drop(c, r);
    return 1;
}
static void release_locks(PearContext *c) {
    while (c->locks) lock_release(c, c->locks);
}
static void remove_waiter(Resource *r, Waiter *waiter) {
    Waiter *previous = NULL;
    for (Waiter *w = r->waiters; w != waiter; w = w->next) previous = w;
    if (previous) previous->next = waiter->next;
    else r->waiters = waiter->next;
    if (r->last_waiter == waiter) r->last_waiter = previous;
    waiter->context = NULL;
}
static int lock_acquire(PearContext *c, Resource *r, Waiter *pending, PearValue **out) {
    Waiter local = {0};
    Waiter *waiter = pending ? pending : &local;
    mutex_lock(&task_mutex);
    if (r->lock_owner == c) {
        mutex_unlock(&task_mutex);
        *out = error_result(c, "std.concurrency.ConcurrencyError", "lock is not recursive");
        return 1;
    }
    while ((r->lock_owner || (r->waiters && r->waiters != waiter)) && !pear_cancelled(c)) {
        if (!waiter->context) {
            if (!pending && !task_stack_available(c)) {
                mutex_unlock(&task_mutex); *out = NULL; return 1;
            }
            waiter->context = c; waiter->next = NULL;
            if (r->last_waiter) r->last_waiter->next = waiter;
            else r->waiters = waiter;
            r->last_waiter = waiter;
            wait_dependency_changed();
        }
        if (pending) { mutex_unlock(&task_mutex); return 0; }
        task_wait(c);
    }
    if (waiter->context) remove_waiter(r, waiter);
    if (pear_cancelled(c)) {
        if (!r->lock_owner && r->waiters) task_wake(r->waiters->context, 0);
        mutex_unlock(&task_mutex); pear_fail(c, "task cancelled"); *out = NULL; return 1;
    }
    atomic_fetch_add(&r->references, 1);
    r->lock_owner = c; r->next_lock = c->locks; c->locks = r;
    if (r->waiters) wait_dependency_changed();
    mutex_unlock(&task_mutex);
    *out = pear_result(1, pear_unit());
    return 1;
}

#if defined(PEAR_ASYNC)
void pear_register_async(PearContext *c, const char *name, size_t size, PearResume resume, PearRelease release) {
    Shared *s = c->shared;
    mutex_lock(&s->mutex);
    Entry *entry = entry_find(s, name);
    if (entry) {
        entry->frame_size = size;
        entry->resume = resume; entry->release = release;
        entry->lazy_resume = !resume;
    } else pear_fail(c, "register parameter modes before the resumable entry");
    mutex_unlock(&s->mutex);
}
#endif

#if defined(PEAR_TEST_HOOKS) && !defined(__wasm__)
/* Measurement builds share one readiness registration for the release pipe. */
static int task_gate(Task *task) {
    const char *spec = getenv("PEAR_TEST_TASK_GATE");
    int arrival, release;
    if (!spec || sscanf(spec, "%d,%d", &arrival, &release) != 2) return 1;
#ifdef PEAR_ASYNC
    static Task *leader, *followers;
    if (task->gate == 2) return 1;
    if (!task->gate && write(arrival, ".", 1) != 1) pear_fail(task->context, "task gate signal failed");
    if (task->lightweight) {
        mutex_lock(&task_mutex);
        if (!task->gate && leader) {
            task->gate = 1;
            task->gate_next = followers; followers = task;
            mutex_unlock(&task_mutex); return 0;
        }
        if (!task->gate) {
            int read_event = 1;
            task->gate = 1;
            if (pear_scheduler_wait(&release, &read_event, 1, -1)) {
                leader = task;
                mutex_unlock(&task_mutex); return 0;
            }
            pear_fail(task->context, "task gate wait failed");
        }
        while (followers) {
            Task *next = followers;
            followers = next->gate_next;
            next->gate = 2;
            if (next != task) task_wake(next->context, 0);
        }
        leader = NULL; task->gate = 2;
        mutex_unlock(&task_mutex); return 1;
    }
#else
    if (write(arrival, ".", 1) != 1) pear_fail(task->context, "task gate signal failed");
#endif
    struct pollfd fd = {.fd = release, .events = POLLIN};
    while (poll(&fd, 1, -1) < 0) if (errno != EINTR) { pear_fail(task->context, "task gate wait failed"); break; }
    return 1;
}
#endif

#if defined(PEAR_ASYNC)
static int wait_builtin(PearContext *, const char *, size_t, PearValue *const *, PearValue **);
static int wait_effect_call_typed(PearContext *, const char *, const char *, size_t, PearValue *const *, const PearType *, PearValue **);
static int wait_effect_call_owned(PearContext *, const char *, const char *, size_t, PearValue *const *,
                                  const char *, const PearType *, PearValue **);

#if !defined(__wasm__)
/* Only the scheduler can look up an ID. Its exclusive lease lasts until
 * finish, including the full duration of each blocking operation. */
enum { TASK_BUCKETS = 1024 };
static Task *scheduled[TASK_BUCKETS];
static Task **task_slot(uint64_t id) {
    Task **slot = &scheduled[id % TASK_BUCKETS];
    while (*slot && (*slot)->id != id) slot = &(*slot)->chain;
    return slot;
}
/* Under task_mutex, follow only live waits from the offered job back to the
 * helper. The tail points to itself so each context is queued at most once,
 * even for cycles. Do not recurse on the blocked helper's stack. */
static void queue_waiter(PearContext **tail, PearContext *c) {
    if (c->wait_next) return;
    (*tail)->wait_next = c;
    *tail = c;
    c->wait_next = c;
}
static int task_needed(void *context, uint64_t id) {
    Task *job = *task_slot(id);
    if (!job) return 0;
    PearContext *first = job->context, *tail = first, *c = first;
    first->wait_next = first;
    while (c != context) {
        if (c->parent_group && c->parent_group->waiting)
            queue_waiter(&tail, c->parent_group->owner);
        if (c->task)
            for (Waiter *w = c->task->waiters; w; w = w->next) queue_waiter(&tail, w->context);
        for (Resource *r = c->locks; r; r = r->next_lock)
            for (Waiter *w = r->waiters; w; w = w->next) queue_waiter(&tail, w->context);
        if (c == tail) break;
        c = c->wait_next;
    }
    while (first != tail) {
        PearContext *next = first->wait_next;
        first->wait_next = NULL;
        first = next;
    }
    tail->wait_next = NULL;
    return c == context;
}
/* Publish each callback's writes at the C boundary, even when the scheduler
 * switches threads. Overlap would violate the scheduler's ownership contract. */
static Task *task_claim(uint64_t id, int finish) {
    mutex_lock(&task_mutex);
    Task **slot = task_slot(id);
    Task *task = *slot;
    if (!task || atomic_exchange_explicit(&task->running, 1, memory_order_acquire)) {
        fputs("invalid or concurrent task callback\n", stderr);
        abort();
    }
    if (finish) *slot = task->chain;
    mutex_unlock(&task_mutex);
    return task;
}
static void task_finish(uint64_t id) { task_publish(task_claim(id, 1)); }
static int task_resume(uint64_t id) {
    Task *task = task_claim(id, 0);
    int state = resume_task(task);
    atomic_store_explicit(&task->running, 0, memory_order_release);
    return state;
}
static void scheduled_thread(uint64_t id) {
    Task *task = task_claim(id, 0);
    thread_body(task);
    atomic_store_explicit(&task->running, 0, memory_order_release);
}
static void task_work(uint64_t id) {
    Task *task = task_claim(id, 0);
    task->work(task->context);
    atomic_store_explicit(&task->running, 0, memory_order_release);
}
static int task_block(PearContext *c, void (*work)(PearContext *)) {
    if (!pear_scheduler_block(task_work)) return 0;
    c->task->work = work;
    return 1;
}
#endif
static int schedule_task(PearContext *c, Task *task) {
#if defined(__wasm__)
    if (!task->lightweight) { pear_fail(c, "capability unavailable: WebAssembly threads"); return 0; }
    enqueue(task);
#else
    Shared *s = c->shared;
    if (!s->scheduler) s->scheduler = pear_scheduler_acquire();
    atomic_init(&task->running, 0);
    task->id = pear_scheduler_id();
    int started = 0;
    if (s->scheduler && task->id) {
        if (task->lightweight) started = pear_scheduler_start(s->scheduler, task->id, task_resume, task_finish);
        else started = pear_scheduler_thread(s->scheduler, task->id, scheduled_thread, task_finish);
    }
    if (!started) { pear_fail(c, "cannot start the task scheduler or worker"); return 0; }
    Task **head = &scheduled[task->id % TASK_BUCKETS];
    task->chain = *head; *head = task;
#endif
    return 1;
}

static uint64_t monotonic_ns(void) {
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now)) return UINT64_MAX;
    return (uint64_t)now.tv_sec * UINT64_C(1000000000) + (uint64_t)now.tv_nsec;
}

#if defined(__wasm__)
/* The ready queue never scans sleeping tasks. The minimum deadline is at
 * the root. One-based slots let cancellation remove any timer in O(log n). */
static Task **timers;
static size_t timer_count, timer_capacity;
static void timer_place(size_t i, Task *task) {
    timers[i] = task;
    task->timer_slot = i + 1;
}
static void timer_insert_at(size_t i, Task *task) {
    while (i && timers[(i - 1) / 2]->deadline > task->deadline) {
        size_t parent = (i - 1) / 2;
        timer_place(i, timers[parent]);
        i = parent;
    }
    while (2 * i + 1 < timer_count) {
        size_t child = 2 * i + 1;
        if (child + 1 < timer_count && timers[child + 1]->deadline < timers[child]->deadline) ++child;
        if (timers[child]->deadline >= task->deadline) break;
        timer_place(i, timers[child]);
        i = child;
    }
    timer_place(i, task);
}
static int timer_add(Task *task) {
    if (timer_count == timer_capacity) {
        if (timer_capacity > SIZE_MAX / sizeof(*timers) / 2) return 0;
        size_t capacity = timer_capacity ? 2 * timer_capacity : 16;
        Task **next = realloc(timers, capacity * sizeof(*timers));
        if (!next) return 0;
        timers = next;
        timer_capacity = capacity;
    }
    size_t i = timer_count++;
    timer_insert_at(i, task);
    return 1;
}
static void timer_remove(Task *task) {
    size_t i = task->timer_slot - 1;
    task->timer_slot = 0;
    if (i != --timer_count) timer_insert_at(i, timers[timer_count]);
    if (!timer_count) { free(timers); timers = NULL; timer_capacity = 0; }
}
static void wasi_step(PearContext *c, uint64_t until) {
    uint64_t now = timer_count || !ready_head ? monotonic_ns() : 0;
    while (timer_count && timers[0]->deadline <= now) enqueue(timers[0]);
    if (!ready_head) {
        if (until != UINT64_MAX && until <= now) return;
        uint64_t first = until;
        if (timer_count && timers[0]->deadline < first) first = timers[0]->deadline;
        __wasi_subscription_t subscription = {.u = {.tag = __WASI_EVENTTYPE_CLOCK, .u.clock = {
            .id = __WASI_CLOCKID_MONOTONIC, .timeout = first - now, .precision = 1
        }}};
        __wasi_event_t event;
        size_t count;
        if (first == UINT64_MAX || __wasi_poll_oneoff(&subscription, &event, 1, &count) || !count || event.error) {
            pear_fail(c, "WebAssembly task wait cannot make progress");
            if (c->parent_group) cancel_group(c->parent_group);
            if (c->groups) cancel_group(c->groups);
        }
        return;
    }
    Task *task = ready_head;
    ready_head = task->ready_next;
    if (!ready_head) ready_tail = NULL;
    task->ready_next = NULL;
    int state = resume_task(task);
    task->queued = 0;
    if (state == PEAR_DONE) task_publish(task);
    else if (state == PEAR_YIELD) enqueue(task);
}

/* A synchronous caller is also the only worker on WASI. Its own timer
 * bounds the host wait even when every child is waiting for a later event. */
static PearValue *wasi_sleep(PearContext *c, uint64_t ms) {
    uint64_t now = monotonic_ns();
    if (now == UINT64_MAX) return error_result(c, "std.temporal.TimeError", strerror(errno));
    if (ms > (UINT64_MAX - now) / 1000000)
        return error_result(c, "std.temporal.TimeError", "time is out of range");
    uint64_t until = now + ms * 1000000;
    while (now < until) {
        if (!pear_ready(c)) return NULL;
        wasi_step(c, until);
        now = monotonic_ns();
        if (now == UINT64_MAX) return error_result(c, "std.temporal.TimeError", strerror(errno));
    }
    return pear_result(1, pear_unit());
}
#endif

static int poll_sleep(PearContext *c, size_t argc, PearValue *const *args, PearValue **out) {
    Task *task = c->task;
    if (!pear_ready(c)) { task->deadline = 0; *out = NULL; return 1; }
    uint64_t now = monotonic_ns();
    if (now == UINT64_MAX) {
        task->deadline = 0;
        *out = error_result(c, "std.temporal.TimeError", strerror(errno)); return 1;
    }
    if (!task->deadline) {
        if (argc != 1) pear_fail(c, "builtin argument count mismatch");
        uint64_t ms = argc == 1 ? pear_as_nat(c, args[0]) : 0;
        if (pear_context_failed(c)) { *out = NULL; return 1; }
        if (ms > (UINT64_MAX - now) / 1000000) {
            *out = error_result(c, "std.temporal.TimeError", "time is out of range"); return 1;
        }
        task->deadline = now + ms * 1000000;
    }
    if (task->deadline <= now) {
        task->deadline = 0; *out = pear_result(1, pear_unit()); return 1;
    }
#if defined(__wasm__)
    if (!timer_add(task)) {
        task->deadline = 0;
        pear_fail(c, "cannot allocate task timer"); *out = NULL; return 1;
    }
#else
    uint64_t remaining = task->deadline - now;
    int64_t ms = (int64_t)((remaining - 1) / 1000000 + 1);
    if (!pear_scheduler_wait(NULL, NULL, 0, ms)) {
        task->deadline = 0;
        *out = error_result(c, "std.temporal.TimeError", "cannot register timer"); return 1;
    }
#endif
    return 0;
}

static int poll_await(PearContext *c, PearValue *handle, PearValue **out, int take) {
    if (!require(c, handle, PEAR_TASK)) { *out = NULL; return 1; }
    Task *task = handle->as.task;
    mutex_lock(&task_mutex);
    if (!task->done) {
        Waiter *w = &c->task->waiter;
        if (pear_cancelled(c)) {
            if (w->context) {
                Waiter **link = &task->waiters;
                while (*link != w) link = &(*link)->next;
                *link = w->next; w->context = NULL;
            }
            mutex_unlock(&task_mutex);
            pear_fail(c, "task cancelled"); *out = NULL; return 1;
        }
        if (!w->context) {
            w->context = c; w->next = task->waiters; task->waiters = w;
            wait_dependency_changed();
        }
        mutex_unlock(&task_mutex); return 0;
    }
    mutex_unlock(&task_mutex);
    *out = task_outcome(c, handle, take);
    return 1;
}
int pear_poll_await(PearContext *c, PearValue *handle, PearValue **out) {
    return poll_await(c, handle, out, 0);
}
int pear_poll_await_take(PearContext *c, PearValue *handle, PearValue **out) {
    return poll_await(c, handle, out, 1);
}
int pear_poll_scope_leave(PearContext *c, PearTaskGroup *g, PearValue **out) {
    if (!g || g != c->groups) {
        pear_fail(c, "task scopes must end in reverse order"); *out = NULL; return 1;
    }
    group_closing(c, g);
    mutex_lock(&task_mutex);
    int pending = g->active != 0;
    if (pending && !g->waiting) wait_dependency_changed();
    g->waiting = pending;
    if (!pending) select_outcome(g);
    mutex_unlock(&task_mutex);
    if (pending) return 0;
    /* A discarded error can itself own a blocking destructor. Keep the
     * group on the scope stack until all losing outcomes have drained. */
    if (g->discarded) {
        if (!pear_poll_drop(c, g->discarded)) return 0;
        g->discarded = NULL;
    }
    if (g->fatal[0] && g->failure) {
        if (!pear_poll_drop(c, g->failure)) return 0;
        g->failure = NULL;
    }
    *out = pear_scope_leave(c, g);
    return 1;
}
int pear_poll_builtin(PearContext *c, const char *name, size_t count, PearValue *const *args, PearValue **out) {
    if (!strcmp(name, "std.temporal.sleep")) return poll_sleep(c, count, args, out);
    if (!strcmp(name, "std.concurrency.acquire") && count == 1) {
        Resource *r = get_resource(c, args[0], RESOURCE_LOCK);
        if (!r) { *out = NULL; return 1; }
        return lock_acquire(c, r, &c->task->waiter, out);
    }
    if (!strcmp(name, "std.concurrency.join") && count == 1) {
        if (!pear_poll_await(c, args[0], out)) return 0;
        *out = join_result(args[0], *out);
        return 1;
    }
    if (!strcmp(name, "std.concurrency.thread") || !strcmp(name, "std.concurrency.lock") ||
        !strcmp(name, "std.concurrency.release")) {
        *out = pear_builtin(c, name, count, args); return 1;
    }
    return wait_builtin(c, name, count, args, out);
}
int pear_poll_effect_call_typed(PearContext *c, const char *effect, const char *operation, size_t count,
                                PearValue *const *args, const PearType *type, PearValue **out) {
    return wait_effect_call_typed(c, effect, operation, count, args, type, out);
}
int pear_poll_effect_call_owned(PearContext *c, const char *effect, const char *operation, size_t count,
                                PearValue *const *args, const char *modes, const PearType *type, PearValue **out) {
    return wait_effect_call_owned(c, effect, operation, count, args, modes, type, out);
}
int pear_poll_effect_call(PearContext *c, const char *effect, const char *operation, size_t count,
                          PearValue *const *args, PearValue **out) {
    if (strcmp(effect, "std.files.Files")) {
        pear_fail(c, "custom effect requires a typed boundary"); *out = NULL; return 1;
    }
    const PearType *type = files_result_type(c, operation);
    if (!type) { *out = NULL; return 1; }
    return pear_poll_effect_call_typed(c, effect, operation, count, args, type, out);
}

/* Calls own a stable argument vector and compiler-sized frame. A caller and
 * its child never run together. The child deposits its return value in the
 * caller before that caller polls the same call site again. */
struct Call {
    Call *parent;
    PearTaskGroup *base;
    Entry *entry;
    PearFunction function;
    PearResume resume;
    PearRelease release;
    void *storage, *effect_data;
    PearValue *result, *child, *discard;
    int started, returned, child_ready, dropping_wait_result, infallible;
    size_t count, drop_effect_args;
    PearValue *args[];
};

static int push_call(PearContext *c, const char *name, const PearValue *closure, size_t count, PearValue *const *args) {
    size_t captures = closure ? closure->as.function.count : 0;
    mutex_lock(&c->shared->mutex);
    Entry *entry = entry_find(c->shared, name);
    size_t expected = entry ? strlen(entry->modes) : 0;
    mutex_unlock(&c->shared->mutex);
    if (!entry || captures > expected || count != expected - captures)
        pear_fail(c, "resumable function argument count mismatch");
    Call *call = NULL;
    if (entry && captures <= expected && count == expected - captures)
        call = allocate(c, 1, sizeof(*call) + expected * sizeof(PearValue *));
    if (!call) {
        drop_transfers(c, entry, captures, count, args);
        return 0;
    }
    call->parent = c->call; call->entry = entry; call->base = c->groups;
    call->count = expected;
    if (captures) memcpy(call->args, closure->as.function.captures, captures * sizeof(PearValue *));
    if (count) memcpy(call->args + captures, args, count * sizeof(PearValue *));
    c->call = call;
    return 1;
}
static int poll_call(PearContext *c, const char *name, const PearValue *closure, size_t count,
                     PearValue *const *args, PearValue **out) {
    Call *call = c->call;
    if (call->child_ready) {
        *out = call->child;
        call->child = NULL; call->child_ready = 0;
        return 1;
    }
    *out = NULL;
    return !push_call(c, name, closure, count, args);
}
int pear_poll_call(PearContext *c, const char *name, size_t count, PearValue *const *args, PearValue **out) {
    return poll_call(c, name, NULL, count, args, out);
}
int pear_poll_invoke(PearContext *c, const PearValue *function, size_t count, PearValue *const *args, PearValue **out) {
    if (!require(c, function, PEAR_FUNCTION)) { *out = NULL; return 1; }
    return poll_call(c, function->as.function.name, function, count, args, out);
}

#if !defined(__wasm__)
static void release_transfers(PearContext *c) {
    Call *call = c->call;
    drop_transfers(c, call->entry, 0, call->count, call->args);
}
static void resolve_task_entry(PearContext *c) {
    Shared *s = c->shared;
    Entry *e = c->call->entry;
    mutex_lock(&s->mutex);
    while (e->resolving) pthread_cond_wait(&s->resolved, &s->mutex);
    if (!e->lazy_resume) {
        int ready = e->resume != NULL;
        mutex_unlock(&s->mutex);
        if (!ready && !resolve(c, e->name, NULL)) pear_fail(c, "compiled function is not available");
        return;
    }
    e->resolving = 1;
    PearResolver resolver = s->resolver;
    void *data = s->resolver_data;
    mutex_unlock(&s->mutex);
    static const char prefix[] = "$async:";
    size_t n = strlen(e->name) + sizeof(prefix);
    char *key = allocate(c, n, 1);
    if (key) {
        snprintf(key, n, "%s%s", prefix, e->name);
        PearFunction function = resolver(c, key, data);
        void (*install)(PearContext *);
        memcpy(&install, &function, sizeof(install));
        if (install) install(c);
        free(key);
    }
    mutex_lock(&s->mutex);
    if (!e->resume) pear_fail(c, "resumable function is not available");
    e->resolving = 0;
    pthread_cond_broadcast(&s->resolved);
    mutex_unlock(&s->mutex);
}
#endif

static int prepare_call(PearContext *c, Call *call) {
    Entry *e = call->entry;
    mutex_lock(&c->shared->mutex);
    call->resume = e->resume; call->function = e->function;
    call->infallible = e->infallible;
    call->release = e->release;
    size_t size = e->frame_size;
    int missing = e->lazy_resume || (!e->resume && !e->function);
#if !defined(__wasm__)
    int lazy = missing && c->shared->resolver;
#endif
    mutex_unlock(&c->shared->mutex);
    if (pear_ready(c)) {
#if !defined(__wasm__)
        if (lazy && task_block(c, resolve_task_entry)) return 0;
#endif
        if (missing) pear_fail(c, "compiled task function is not available");
        else if (call->resume) call->storage = allocate(c, 1, size);
    }
    call->started = 1;
    if (pear_context_failed(c)) {
        call->returned = 1;
#if !defined(__wasm__)
        if (call->count && task_block(c, release_transfers)) return 0;
#endif
        drop_transfers(c, e, 0, call->count, call->args);
    }
    return 1;
}

static int resume_call(PearContext *c, Call *call) {
    if (!call->started && !prepare_call(c, call)) return 0;
#if defined(PEAR_TEST_HOOKS) && !defined(__wasm__)
    if (!call->parent && !call->returned && !task_gate(c->task)) return 0;
#endif
    if (!call->returned) {
        if (call->resume) {
            if (!call->resume(c, call->storage, call->count, call->args, &call->result)) return 0;
        } else call->result = call->function(c, call->count, call->args);
        call->returned = 1;
    }
    while (call->discard || c->groups != call->base) {
        if (call->discard) {
            if (!pear_poll_drop(c, call->discard)) return 0;
            call->discard = NULL;
            continue;
        }
        if (returned_error(call->infallible, call->result))
            group_fail(c, c->groups, call->result);
        PearValue *joined = NULL;
        if (!pear_poll_scope_leave(c, c->groups, &joined)) return 0;
        if (joined && !joined->as.result.ok) {
            call->discard = call->result; call->result = joined;
        } else pear_drop(c, joined);
    }
    if (call->storage && call->release) call->release(c, call->storage);
    free(call->storage);
    c->call = call->parent;
    if (c->call) {
        c->call->child = call->result;
        c->call->child_ready = 1;
    } else task_complete(c->task, call->result);
    free(call);
    return 1;
}

int pear_budget(PearContext *c) {
    if (--c->task->budget > 0) return 1;
    c->task->yielding = 1;
    return 0;
}
static int resume_task(Task *task) {
    PearContext *c = task->context;
    task->budget = 128; task->yielding = 0;
    if (!c->call && !push_call(c, task->function, NULL, task->count, task->arguments)) {
        task_complete(task, NULL); return PEAR_DONE;
    }
    while (c->call) {
        Call *call = c->call;
        if (!resume_call(c, call) && c->call == call) return task->yielding ? PEAR_YIELD : PEAR_PARK;
        if (c->call && !pear_budget(c)) return PEAR_YIELD;
    }
#if !defined(__wasm__)
    if (noncopyable(task->outcome)) return PEAR_FINISH_BLOCKING;
#endif
    return PEAR_DONE;
}

/* Mutations can release the previous owner. Preserve the synchronous operation
 * (including destructor order), but run blocking cleanup on a bounded helper. */
typedef enum {
    DROP_VALUE, DROP_FRAME, ASSIGN, ASSIGN_OWNED, SET_FIELD, SET_FIELD_OWNED,
    SET_INDEX, SET_INDEX_OWNED, SET_INDEX_AT, GLOBAL_SET, END_PROVIDE
} CleanupOp;
typedef struct {
    CleanupOp op;
    void *target;
    const void *key;
    PearValue *value;
    PearScalar index;
} Cleanup;

static void cleanup_run(PearContext *c, const Cleanup *op) {
    switch (op->op) {
        case DROP_VALUE: pear_drop(c, op->target); break;
        case DROP_FRAME: pear_frame_free(op->target); break;
        case ASSIGN: pear_assign(c, op->target, op->value); break;
        case ASSIGN_OWNED: pear_assign_owned(c, op->target, op->value); break;
        case SET_FIELD: pear_set_field(c, op->target, op->key, op->value); break;
        case SET_FIELD_OWNED: pear_set_field_owned(c, op->target, op->key, op->value); break;
        case SET_INDEX: pear_set_index(c, op->target, op->key, op->value); break;
        case SET_INDEX_OWNED: pear_set_index_owned(c, op->target, op->key, op->value); break;
        case SET_INDEX_AT: pear_set_index_at(c, op->target, op->index, op->value); break;
        case GLOBAL_SET: pear_global_set(c, op->key, op->value); break;
        case END_PROVIDE: pear_end_provide(c, op->target); break;
    }
}
#if !defined(__wasm__)
static void cleanup_work(PearContext *c) {
    cleanup_run(c, c->wait_data);
}
static int blocking_drop(PearValue *v) {
    if (!v) return 0;
    if (v->tag == PEAR_RESOURCE && v->as.resource->kind == RESOURCE_SOCKET) {
        Resource *socket = v->as.resource;
        if (socket->descriptor < 0) return 0;
        /* Without SO_LINGER the kernel drains queued data in the background.
         * Keep listeners, linger and unknown socket settings on a helper. */
        struct linger linger;
        socklen_t size = sizeof(linger);
        return socket->listening ||
               getsockopt(socket->descriptor, SOL_SOCKET, SO_LINGER, &linger, &size) ||
               size != sizeof(linger) || linger.l_onoff;
    }
    if (v->tag == PEAR_TASK) {
        mutex_lock(&task_mutex);
        Task *task = v->as.task;
        /* A pending task can publish a linear result before this drop.
         * An unobserved error can also displace an earlier saved owner. */
        int blocking = !task->done || task->group || noncopyable(task->outcome);
        mutex_unlock(&task_mutex);
        return blocking;
    }
    return noncopyable(v);
}
static int blocking_cleanup(const Cleanup *op) {
    if (op->op == GLOBAL_SET) return 1;
    if (op->op == DROP_FRAME) {
        PearFrame *frame = op->target;
        for (size_t i = 0; frame && i < frame->count; ++i)
            if (blocking_drop(frame->values[i])) return 1;
        return 0;
    }
    if (op->op == END_PROVIDE) {
        PearProviderScope *scope = op->target;
        return scope && blocking_drop(scope->provider);
    }
    return blocking_drop(op->target) || blocking_drop(op->value);
}
#endif

static int poll_cleanup(PearContext *c, Cleanup op) {
#if !defined(__wasm__)
    if (c->wait_data) {
        free(c->wait_data); c->wait_data = NULL;
        return 1;
    }
    if (blocking_cleanup(&op)) {
        Cleanup *saved = allocate(c, 1, sizeof(*saved));
        if (saved) {
            *saved = op;
            c->wait_data = saved;
            if (task_block(c, cleanup_work)) return 0;
            free(saved); c->wait_data = NULL;
            pear_fail(c, "cannot register task cleanup");
        }
    }
#endif
    cleanup_run(c, &op);
    return 1;
}
int pear_poll_drop(PearContext *c, PearValue *owned) {
    return poll_cleanup(c, (Cleanup){.op = DROP_VALUE, .target = owned});
}
int pear_poll_frame_free(PearContext *c, PearFrame *frame) {
    return poll_cleanup(c, (Cleanup){.op = DROP_FRAME, .target = frame});
}
int pear_poll_assign(PearContext *c, PearValue *dst, const PearValue *v) {
    return poll_cleanup(c, (Cleanup){.op = ASSIGN, .target = dst, .value = (PearValue *)v});
}
int pear_poll_assign_owned(PearContext *c, PearValue *dst, PearValue *v) {
    return poll_cleanup(c, (Cleanup){.op = ASSIGN_OWNED, .target = dst, .value = v});
}
int pear_poll_set_field(PearContext *c, PearValue *dst, const char *name, const PearValue *v) {
    return poll_cleanup(c, (Cleanup){.op = SET_FIELD, .target = dst, .key = name, .value = (PearValue *)v});
}
int pear_poll_set_field_owned(PearContext *c, PearValue *dst, const char *name, PearValue *v) {
    return poll_cleanup(c, (Cleanup){.op = SET_FIELD_OWNED, .target = dst, .key = name, .value = v});
}
int pear_poll_set_index(PearContext *c, PearValue *dst, const PearValue *key, const PearValue *v) {
    return poll_cleanup(c, (Cleanup){.op = SET_INDEX, .target = dst, .key = key, .value = (PearValue *)v});
}
int pear_poll_set_index_owned(PearContext *c, PearValue *dst, const PearValue *key, PearValue *v) {
    return poll_cleanup(c, (Cleanup){.op = SET_INDEX_OWNED, .target = dst, .key = key, .value = v});
}
int pear_poll_set_index_at(PearContext *c, PearValue *dst, const PearScalar *key, PearValue *v) {
    return poll_cleanup(c, (Cleanup){.op = SET_INDEX_AT, .target = dst, .index = *key, .value = v});
}
int pear_poll_global_set(PearContext *c, const char *name, PearValue *v) {
    return poll_cleanup(c, (Cleanup){.op = GLOBAL_SET, .key = name, .value = v});
}
int pear_poll_end_provide(PearContext *c, PearProviderScope *scope) {
    return poll_cleanup(c, (Cleanup){.op = END_PROVIDE, .target = scope});
}
int pear_poll_scope_fail(PearContext *c, PearTaskGroup *group, PearValue *error) {
    if (!c->wait_data) {
        if (group && group->owner == c && error && error->tag == PEAR_RESULT && !error->as.result.ok)
            group_fail(c, group, error);
        else pear_fail(c, "scope failure requires an active group and Err result");
    }
    return pear_poll_drop(c, error);
}
#endif
