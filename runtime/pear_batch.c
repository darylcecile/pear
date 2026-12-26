/* Included by pear_runtime.c. A batch has no queue: workers claim indices
   from one synchronous invocation, so submission cannot block a worker. */
#if !defined(__wasm__)
typedef struct BatchPool BatchPool;
typedef struct BatchWorker {
    BatchPool *pool;
    pthread_t thread;
    size_t index;
} BatchWorker;

struct BatchPool {
    pthread_mutex_t mutex;
    pthread_cond_t start, done;
    BatchWorker *workers;
    PearContext **contexts;
    size_t worker_count, started, generation, remaining, next, count;
    int stopping, result_bytes;
    atomic_int cancelled;
    const PearValue *input, *callback;
    PearValue **results;
    char fault[512];
};

static void *batch_worker(void *arg) {
    BatchWorker *worker = arg;
    BatchPool *pool = worker->pool;
    size_t generation = 0;
    pthread_mutex_lock(&pool->mutex);
    for (;;) {
        while (!pool->stopping && generation == pool->generation)
            pthread_cond_wait(&pool->start, &pool->mutex);
        if (pool->stopping) break;
        generation = pool->generation;
        PearContext *context = pool->contexts[worker->index];
        for (;;) {
            if (pool->next == pool->count || pear_cancelled(context)) break;
            size_t index = pool->next++;
            pthread_mutex_unlock(&pool->mutex);
            PearValue *position = pear_nat((uint64_t)index);
            if (!position) pear_fail(context, "out of memory");
            PearValue *args[] = {pool->input->as.sequence.items[index], position};
            PearValue *result = position ? pear_invoke(context, pool->callback, 2, args) : NULL;
            while (context->groups) {
                PearValue *joined = pear_scope_leave(context, context->groups);
                if (joined && joined->tag == PEAR_RESULT && !joined->as.result.ok)
                    pear_fail(context, "batch callback child failed");
                pear_drop(context, joined);
            }
            if (result && (result == args[0] || result == position)) {
                pear_fail(context, "batch callback returned a borrowed input");
                result = NULL;
            }
            pear_drop(context, position);
            if (!result && !pear_context_failed(context)) pear_fail(context, "batch callback returned no value");
            if (result && !pear_context_failed(context)) {
                if (pool->result_bytes) {
                    require(context, result, PEAR_BYTES);
                } else {
                    uint64_t value = pear_as_nat(context, result);
                    pear_drop(context, result);
                    result = pear_context_failed(context) ? NULL : pear_nat(value);
                    if (!result && !pear_context_failed(context)) pear_fail(context, "out of memory");
                }
            }
            if (pear_context_failed(context)) { pear_drop(context, result); result = NULL; }
            pthread_mutex_lock(&pool->mutex);
            if (pear_context_failed(context)) {
                if (!context->cancellation_fault && !pool->fault[0])
                    snprintf(pool->fault, sizeof(pool->fault), "%s", pear_context_error(context));
                atomic_store(&pool->cancelled, 1);
                break;
            }
            pool->results[index] = result;
        }
        if (!--pool->remaining) pthread_cond_signal(&pool->done);
    }
    pthread_mutex_unlock(&pool->mutex);
    return NULL;
}

static void batch_pool_drop(Resource *resource) {
    BatchPool *pool = resource->state;
    if (!pool) return;
    pthread_mutex_lock(&pool->mutex);
    pool->stopping = 1;
    pthread_cond_broadcast(&pool->start);
    pthread_mutex_unlock(&pool->mutex);
    for (size_t i = 0; i < pool->started; ++i) pthread_join(pool->workers[i].thread, NULL);
    pthread_cond_destroy(&pool->done);
    pthread_cond_destroy(&pool->start);
    pthread_mutex_destroy(&pool->mutex);
    free(pool->contexts);
    free(pool->workers);
    free(pool);
    resource->state = NULL;
}

static PearValue *batch_pool_create(PearContext *c, const PearValue *size) {
    const char *type = "std.concurrency.ConcurrencyError";
    if (c->batch_isolated) return error_result(c, type, "batch callbacks cannot create pools");
    uint64_t count = pear_as_nat(c, size);
    if (pear_context_failed(c)) return NULL;
    if (!count || count > 64) return error_result(c, type, "worker count must be from 1 through 64");
    PearValue *value = resource_value(c, RESOURCE_BATCH_POOL);
    BatchPool *pool = allocate(c, 1, sizeof(*pool));
    if (!value || !pool) { pear_drop(c, value); free(pool); return NULL; }
    int error = pthread_mutex_init(&pool->mutex, NULL);
    if (error) { pear_drop(c, value); free(pool); return error_result(c, type, strerror(error)); }
    error = pthread_cond_init(&pool->start, NULL);
    if (error) {
        pthread_mutex_destroy(&pool->mutex); pear_drop(c, value); free(pool);
        return error_result(c, type, strerror(error));
    }
    error = pthread_cond_init(&pool->done, NULL);
    if (error) {
        pthread_cond_destroy(&pool->start); pthread_mutex_destroy(&pool->mutex);
        pear_drop(c, value); free(pool); return error_result(c, type, strerror(error));
    }
    atomic_init(&pool->cancelled, 0);
    value->as.resource->state = pool;
    pool->worker_count = (size_t)count;
    pool->workers = allocate(c, pool->worker_count, sizeof(*pool->workers));
    pool->contexts = allocate(c, pool->worker_count, sizeof(*pool->contexts));
    if (!pool->workers || !pool->contexts) { pear_drop(c, value); return NULL; }
    for (size_t i = 0; i < pool->worker_count; ++i) {
        pool->workers[i].pool = pool;
        pool->workers[i].index = i;
        error = pthread_create(&pool->workers[i].thread, NULL, batch_worker, &pool->workers[i]);
        if (error) {
            pear_drop(c, value);
            return error_result(c, type, strerror(error));
        }
        ++pool->started;
    }
    return primitive_result(c, 1, value);
}

static PearValue *batch_run(PearContext *c, PearValue *const *args, int result_bytes) {
    const char *type = "std.concurrency.ConcurrencyError";
    if (!mutable(c, args[0])) return NULL;
    Resource *resource = get_resource(c, args[0], RESOURCE_BATCH_POOL);
    if (!resource || !require(c, args[1], PEAR_LIST) || !require(c, args[2], PEAR_FUNCTION)) return NULL;
    for (size_t i = 0; i < args[1]->as.sequence.count; ++i)
        if (!require(c, args[1]->as.sequence.items[i], PEAR_BYTES)) return NULL;
    if (args[2]->as.function.count)
        return error_result(c, type, "batch callbacks cannot capture values");
    char *modes = NULL;
    PearFunction function = resolve(c, args[2]->as.function.name, &modes);
    int valid = function && modes && !strcmp(modes, "rr");
    free(modes);
    if (pear_context_failed(c)) return NULL;
    if (!valid) return error_result(c, type, "batch callback requires two read-only parameters");
    size_t count = args[1]->as.sequence.count;
    if (count > SIZE_MAX / sizeof(PearValue *))
        return error_result(c, type, "batch is too large");
    BatchPool *pool = resource->state;
    PearValue **results = allocate(c, (size_t)count, sizeof(*results));
    if (!results) return NULL;
    size_t initialized = 0;
    for (; initialized < pool->worker_count; ++initialized) {
        PearContext *child = child_context(c, NULL);
        if (!child) break;
        child->batch_parent = c;
        child->batch_cancel = &pool->cancelled;
        child->batch_isolated = 1;
        pool->contexts[initialized] = child;
    }
    if (initialized != pool->worker_count) {
        for (size_t i = 0; i < initialized; ++i) pear_context_free(pool->contexts[i]);
        free(results);
        return NULL;
    }
    pthread_mutex_lock(&pool->mutex);
    pool->input = args[1];
    pool->callback = args[2];
    pool->results = results;
    pool->result_bytes = result_bytes;
    pool->count = (size_t)count;
    pool->next = 0;
    pool->remaining = pool->worker_count;
    pool->fault[0] = 0;
    atomic_store(&pool->cancelled, 0);
    ++pool->generation;
    pthread_cond_broadcast(&pool->start);
    while (pool->remaining) pthread_cond_wait(&pool->done, &pool->mutex);
    pthread_mutex_unlock(&pool->mutex);
    for (size_t i = 0; i < pool->worker_count; ++i) pear_context_free(pool->contexts[i]);
    if (pool->fault[0]) pear_fail(c, pool->fault);
    else if (pear_cancelled(c)) pear_fail(c, "task cancelled");
    if (pear_context_failed(c)) {
        for (size_t i = 0; i < (size_t)count; ++i) pear_drop(c, results[i]);
        free(results);
        return NULL;
    }
    PearValue *list = pear_sequence_owned(c, PEAR_LIST, (size_t)count, results);
    free(results);
    return list ? primitive_result(c, 1, list) : NULL;
}
#else
static void batch_pool_drop(Resource *resource) { (void)resource; }
#endif

static PearValue *batch_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    size_t expected = !strcmp(op, "pool") ? 1 : 3;
    if (!arity(c, count, expected)) return NULL;
#if defined(__wasm__)
    (void)args;
    return error_result(c, "std.concurrency.ConcurrencyError", "capability unavailable: WebAssembly concurrency");
#else
    return expected == 1 ? batch_pool_create(c, args[0]) : batch_run(c, args, !strcmp(op, "batch_bytes"));
#endif
}
