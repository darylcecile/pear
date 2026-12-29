/* Included by pear_runtime.c. The calling frame keeps loans alive through
   completion. Copy the pointer array: generated callers can build it on stack. */
static int wait_result(PearContext *c, PearValue **out, PearValue *value) {
    if (pear_ready(c)) { *out = value; return 1; }
    /* Cancellation can race with a successful open or a provider returning
       an owned value. Complete its drop before resuming the caller. */
    *out = NULL;
    c->call->dropping_wait_result = !pear_poll_drop(c, value);
    return !c->call->dropping_wait_result;
}

/* A rejected call still owns its take arguments. Drop in reverse order and
   finish each pending destructor before starting another. */
static int wait_drop_args(PearContext *c, size_t count, PearValue *const *args, const char *modes) {
    if (!modes) return 1;
    while (count) {
        if (modes[count - 1] == 't') {
            PearValue *value = c->wait_data ? NULL : args[count - 1];
            if (!pear_poll_drop(c, value)) {
                c->call->drop_effect_args = count;
                return 0;
            }
        }
        --count;
    }
    c->call->drop_effect_args = 0;
    return 1;
}

#if !defined(__wasm__)
#include <fcntl.h>
#if defined(__APPLE__)
#include <sys/event.h>
#elif defined(__linux__)
#include <sys/syscall.h>
#endif

enum { WAIT_READ = 1, WAIT_WRITE = 2 };

static int wait_ready(PearContext *c, PearValue **out, PearValue *value) {
    free(c->wait_data);
    c->wait_data = NULL;
    return wait_result(c, out, value);
}

static int wait_block(PearContext *c, void (*work)(PearContext *)) {
    if (task_block(c, work)) return 1;
    pear_fail(c, "cannot submit blocking work");
    return 0;
}

typedef struct {
    const char *effect, *name, *modes;
    const PearType *type;
    size_t count;
    PearValue *result;
    PearValue *args[];
} BlockingCall;

static void blocking_call(PearContext *c) {
    BlockingCall *call = c->wait_data;
    if (call->effect)
        call->result = pear_effect_call_owned(c, call->effect, call->name, call->count, call->args, call->modes, call->type);
    else
        call->result = pear_builtin(c, call->name, call->count, call->args);
}

static int wait_blocking_call(PearContext *c, const char *effect, const char *name, size_t count,
                              PearValue *const *args, const char *modes, const PearType *type, PearValue **out) {
    BlockingCall *call = c->wait_data;
    if (call) return wait_ready(c, out, call->result);
    if (count > (SIZE_MAX - sizeof(*call)) / sizeof(*args)) {
        pear_fail(c, "allocation size overflow"); return 1;
    }
    call = allocate(c, 1, sizeof(*call) + count * sizeof(*args));
    if (!call) return wait_drop_args(c, count, args, modes);
    call->effect = effect; call->name = name; call->count = count; call->type = type; call->modes = modes;
    if (count) memcpy(call->args, args, count * sizeof(*args));
    c->wait_data = call;
    if (wait_block(c, blocking_call)) return 0;
    free(call); c->wait_data = NULL;
    return wait_drop_args(c, count, args, modes);
}

typedef struct {
    int fd, flags;
    int64_t deadline;
    size_t offset;
    struct addrinfo *addresses, *next;
    PearValue *args[2], *error;
} TcpWait;

static int64_t io_now_ms(PearContext *c) {
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now)) { pear_fail(c, strerror(errno)); return 0; }
    return now.tv_sec * INT64_C(1000) + now.tv_nsec / 1000000;
}

static int tcp_park(PearContext *c, int fd, int event, int64_t deadline) {
    int64_t delay = deadline - io_now_ms(c);
    if (pear_context_failed(c) || delay <= 0) return 0;
    if (pear_scheduler_wait(&fd, &event, 1, delay)) return 1;
    pear_fail(c, "cannot register socket readiness");
    return 0;
}

static void resolve_host(PearContext *c) {
    TcpWait *w = c->wait_data;
    if (pear_cancelled(c)) return;
    w->error = tcp_resolve(c, w->args, &w->addresses);
    w->next = w->addresses;
}

static int connect_finish(PearContext *c, TcpWait *w, int connected, PearValue **out) {
    if (w->addresses) freeaddrinfo(w->addresses);
    PearValue *result = w->error;
    if (connected && !fcntl(w->fd, F_SETFL, 0)) result = tcp_socket(c, w->fd, 0);
    else {
        if (w->fd >= 0) close(w->fd);
        if (!result && !pear_context_failed(c) && !pear_cancelled(c))
            result = error_result(c, "std.net.NetError", "TCP connection failed");
    }
    return wait_ready(c, out, result);
}

static int wait_connect(PearContext *c, PearValue *const *args, PearValue **out) {
    TcpWait *w = c->wait_data;
    if (!w) {
        w = allocate(c, 1, sizeof(*w));
        if (!w) return 1;
        c->wait_data = w;
        w->fd = -1;
        memcpy(w->args, args, sizeof(w->args));
        if (wait_block(c, resolve_host)) return 0;
    }
    if (w->error || pear_context_failed(c) || pear_cancelled(c)) return connect_finish(c, w, 0, out);
    if (w->fd >= 0) {
        /* A wake can also mean cancellation, timeout or a stale notification.
           SO_ERROR alone can still be zero while a connect is in progress. */
        struct pollfd descriptor = {w->fd, POLLOUT, 0};
        int n = io_now_ms(c) < w->deadline ? poll(&descriptor, 1, 0) : 0;
        if (n > 0) {
            int error;
            socklen_t len = sizeof(error);
            if (!getsockopt(w->fd, SOL_SOCKET, SO_ERROR, &error, &len) && !error)
                return connect_finish(c, w, 1, out);
        } else if ((!n || errno == EINTR) && tcp_park(c, w->fd, WAIT_WRITE, w->deadline)) return 0;
        close(w->fd); w->fd = -1;
    }
    while (w->next && !pear_context_failed(c) && !pear_cancelled(c)) {
        struct addrinfo *address = w->next;
        w->next = address->ai_next;
        w->fd = socket(address->ai_family, address->ai_socktype, address->ai_protocol);
        if (w->fd < 0) continue;
        if (tcp_timeouts(w->fd) && !fcntl(w->fd, F_SETFL, O_NONBLOCK)) {
            w->deadline = io_now_ms(c) + TCP_TIMEOUT_MS;
            if (!connect(w->fd, address->ai_addr, address->ai_addrlen)) return connect_finish(c, w, 1, out);
            if ((errno == EINPROGRESS || errno == EINTR) && tcp_park(c, w->fd, WAIT_WRITE, w->deadline)) return 0;
        }
        close(w->fd); w->fd = -1;
    }
    return connect_finish(c, w, 0, out);
}

/* The new socket may inherit O_NONBLOCK from the listening socket. */
static int accept_nonblocking(int listener) {
    int fd = accept(listener, NULL, NULL);
    if (fd < 0 || (!fcntl(fd, F_SETFL, 0) && tcp_timeouts(fd))) return fd;
    int code = errno;
    close(fd);
    errno = code;
    return -1;
}

static int socket_finish(PearContext *c, TcpWait *w, PearValue **out, PearValue *value) {
    if (fcntl(w->fd, F_SETFL, w->flags)) pear_fail(c, strerror(errno));
    return wait_ready(c, out, value);
}

static PearValue *tcp_try_receive(PearContext *c, int fd, size_t limit, int *retry) {
    struct pollfd descriptor = {fd, POLLIN, 0};
    /* Only probe first to avoid a large allocation on an idle socket. */
    if (limit > 65536 && !poll(&descriptor, 1, 0)) { *retry = 1; return NULL; }
    uint8_t *data = allocate(c, limit, 1);
    if (!data) return NULL;
    ssize_t got = limit ? recv(fd, data, limit, MSG_DONTWAIT) : 0;
    int code = errno;
    PearValue *result = got < 0 ? NULL : primitive_result(c, 1, pear_bytes(data, (size_t)got));
    free(data);
    if (got < 0) {
        *retry = code == EAGAIN || code == EWOULDBLOCK || code == EINTR;
        if (!*retry) result = error_result(c, "std.net.NetError", strerror(code));
    }
    return result;
}

static PearValue *tcp_try_send(PearContext *c, TcpWait *w, const PearValue *bytes, int *retry) {
    size_t left = bytes->as.text.size - w->offset;
    if (!left) return primitive_result(c, 1, pear_nat(w->offset));
    size_t chunk = left < 65536 ? left : 65536;
    ssize_t n = send(w->fd, bytes->as.text.bytes + w->offset, chunk, MSG_DONTWAIT | MSG_NOSIGNAL);
    if (n > 0) {
        w->offset += (size_t)n;
        if ((size_t)n == left) return primitive_result(c, 1, pear_nat(w->offset));
        w->deadline = io_now_ms(c) + TCP_TIMEOUT_MS;
    } else if (!n || (errno != EINTR && errno != EAGAIN && errno != EWOULDBLOCK))
        return error_result(c, "std.net.NetError", "TCP send failed or cancelled");
    *retry = 1;
    return NULL;
}

static int wait_socket(PearContext *c, const char *op, PearValue *const *args, PearValue **out) {
    int accepting = !strcmp(op, "tcp_accept"), writing = !strcmp(op, "tcp_send");
    const char *type = "std.net.NetError";
    TcpWait *w = c->wait_data;
    if (!w) {
        Resource *r = get_resource(c, args[0], RESOURCE_SOCKET);
        if (!r || !mutable(c, args[0])) return 1;
        if (r->descriptor < 0) { *out = error_result(c, type, "socket is closed"); return 1; }
        if (accepting != r->listening) {
            const char *message = accepting ? "expected a TCP listener" : "expected a connected socket";
            *out = error_result(c, type, message); return 1;
        }
        if (writing && !require(c, args[1], PEAR_BYTES)) return 1;
        if (!accepting && !writing && pear_as_nat(c, args[1]) > INT_MAX) {
            *out = error_result(c, type, "receive limit exceeds supported size"); return 1;
        }
        if (pear_context_failed(c)) return 1;
        w = allocate(c, 1, sizeof(*w));
        if (!w) return 1;
        c->wait_data = w;
        /* Darwin can wait for send-buffer space despite MSG_DONTWAIT.
           Keep O_NONBLOCK for the entire exclusive loan, even across wakes. */
        w->fd = r->descriptor;
        w->flags = fcntl(w->fd, F_GETFL);
        if (w->flags < 0 || fcntl(w->fd, F_SETFL, w->flags | O_NONBLOCK))
            return wait_ready(c, out, error_result(c, type, strerror(errno)));
        w->deadline = io_now_ms(c) + TCP_TIMEOUT_MS;
        if (!accepting) w->args[1] = args[1];
    }
    if (!pear_ready(c)) return socket_finish(c, w, out, NULL);
    int retry = 0;
    PearValue *value = NULL;
    if (io_now_ms(c) >= w->deadline) retry = 1;
    else if (accepting) {
        int fd = accept_nonblocking(w->fd);
        if (fd >= 0) value = tcp_socket(c, fd, 0);
        else if (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) retry = 1;
        else value = error_result(c, type, strerror(errno));
    } else if (writing) value = tcp_try_send(c, w, w->args[1], &retry);
    else value = tcp_try_receive(c, w->fd, (size_t)pear_as_nat(c, w->args[1]), &retry);
    if (retry) {
        int event = writing ? WAIT_WRITE : WAIT_READ;
        if (tcp_park(c, w->fd, event, w->deadline)) return 0;
        const char *message = writing ? "TCP send failed or cancelled" : strerror(EAGAIN);
        if (!pear_context_failed(c)) value = error_result(c, type, message);
    }
    return socket_finish(c, w, out, value);
}

typedef struct {
    PearContext *context;
    PearValue *args[3], *result;
    HttpBuffer body;
    CURLM *multi;
    CURL *easy;
    int *fds, *events;
    size_t count, capacity;
    int64_t deadline;
    int request, attached, waiting, done;
} HttpWait;

static int http_watch(CURL *easy, curl_socket_t fd, int action, void *opaque, void *socket_data) {
    (void)easy; (void)socket_data;
    HttpWait *w = opaque;
    size_t i = 0;
    while (i < w->count && w->fds[i] != fd) ++i;
    if (action == CURL_POLL_REMOVE || action == CURL_POLL_NONE) {
        if (i < w->count) {
            --w->count;
            w->fds[i] = w->fds[w->count]; w->events[i] = w->events[w->count];
        }
        return 0;
    }
    if (i == w->capacity) {
        size_t capacity = w->capacity ? w->capacity * 2 : 4;
        int *storage = allocate(w->context, capacity, 2 * sizeof(int));
        if (!storage) return -1;
        if (i) {
            memcpy(storage, w->fds, i * sizeof(int));
            memcpy(storage + capacity, w->events, i * sizeof(int));
        }
        free(w->fds);
        w->fds = storage; w->events = storage + capacity; w->capacity = capacity;
    }
    if (i == w->count) ++w->count;
    w->fds[i] = fd;
    w->events[i] = action == CURL_POLL_IN ? WAIT_READ : action == CURL_POLL_OUT ? WAIT_WRITE : WAIT_READ | WAIT_WRITE;
    return 0;
}

static int http_timer(CURLM *multi, long delay, void *opaque) {
    (void)multi;
    HttpWait *w = opaque;
    int64_t now = io_now_ms(w->context);
    w->deadline = delay < 0 || delay > INT64_MAX - now ? INT64_MAX : now + delay;
    return pear_context_failed(w->context) ? -1 : 0;
}

static int http_start(HttpWait *w) {
    w->result = http_prepare(w->context, w->request, w->args, &w->body, &w->easy);
    if (!w->easy) return 0;
    w->multi = curl_multi_init();
    if (!w->multi ||
        curl_multi_setopt(w->multi, CURLMOPT_SOCKETFUNCTION, http_watch) ||
        curl_multi_setopt(w->multi, CURLMOPT_SOCKETDATA, w) ||
        curl_multi_setopt(w->multi, CURLMOPT_TIMERFUNCTION, http_timer) ||
        curl_multi_setopt(w->multi, CURLMOPT_TIMERDATA, w) ||
        curl_multi_add_handle(w->multi, w->easy)) {
        w->result = error_result(w->context, "std.net.NetError", "HTTP initialization failed");
        return 0;
    }
    w->attached = 1;
    return 1;
}

static void http_release(HttpWait *w) {
    if (w->attached) curl_multi_remove_handle(w->multi, w->easy);
    if (w->easy) curl_easy_cleanup(w->easy);
    if (w->multi) curl_multi_cleanup(w->multi);
    free(w->body.data);
    free(w->fds);
    w->done = 1;
}

/* The callback can replace the watch list. Dispatch only one ready socket
   before consulting that list again. The scheduler also permits early wakes. */
static int http_event(HttpWait *w, curl_socket_t *fd, int *mask) {
    if (io_now_ms(w->context) >= w->deadline) return 1;
    for (size_t i = 0; i < w->count; ++i) {
        struct pollfd p = {.fd = w->fds[i]};
        if (w->events[i] & WAIT_READ) p.events |= POLLIN;
        if (w->events[i] & WAIT_WRITE) p.events |= POLLOUT;
        if (poll(&p, 1, 0) <= 0) continue;
        if (p.revents & (POLLIN | POLLHUP)) *mask |= CURL_CSELECT_IN;
        if (p.revents & POLLOUT) *mask |= CURL_CSELECT_OUT;
        if (p.revents & (POLLERR | POLLNVAL)) *mask |= CURL_CSELECT_ERR;
        *fd = p.fd;
        return 1;
    }
    return 0;
}

/* Never wait inside libcurl. Use a bounded helper for the action itself:
   some libcurl builds resolve names synchronously, even with multi. */
static void http_action(PearContext *c) {
    HttpWait *w = c->wait_data;
    if (pear_cancelled(c) || pear_context_failed(c)) { http_release(w); return; }
    int mask = 0, running = 0;
    curl_socket_t fd = CURL_SOCKET_TIMEOUT;
    if (!w->multi) {
        if (!http_start(w)) { http_release(w); return; }
    } else if (!http_event(w, &fd, &mask)) return;
    if (fd == CURL_SOCKET_TIMEOUT) w->deadline = INT64_MAX;
    CURLMcode code = curl_multi_socket_action(w->multi, fd, mask, &running);
    if (code == CURLM_OK && running && !pear_cancelled(c) && !pear_context_failed(c)) return;
    if (!pear_context_failed(c) && !pear_cancelled(c)) {
        int remaining;
        CURLMsg *msg = curl_multi_info_read(w->multi, &remaining);
        if (code != CURLM_OK) w->result = error_result(c, "std.net.NetError", curl_multi_strerror(code));
        else if (!msg || msg->msg != CURLMSG_DONE) w->result = error_result(c, "std.net.NetError", "HTTP transfer failed");
        else w->result = http_result(c, w->easy, &w->body, msg->data.result);
    }
    http_release(w);
}

static int wait_http(PearContext *c, size_t count, PearValue *const *args, PearValue **out) {
    HttpWait *w = c->wait_data;
    if (!w) {
        w = allocate(c, 1, sizeof(*w));
        if (!w) return 1;
        c->wait_data = w;
        w->context = c; w->request = count == 3;
        memcpy(w->args, args, count * sizeof(*args));
    } else if (w->done) return wait_ready(c, out, w->result);
    else if (!w->waiting && !pear_cancelled(c) && !pear_context_failed(c)) {
        int64_t timeout = w->deadline - io_now_ms(c);
        if (timeout < 0) timeout = 0;
        if (w->deadline == INT64_MAX) timeout = -1;
        if ((w->count || timeout >= 0) && pear_scheduler_wait(w->fds, w->events, w->count, timeout)) {
            w->waiting = 1;
            return 0;
        }
        pear_fail(c, "cannot register HTTP readiness");
    }
    w->waiting = 0;
    if (wait_block(c, http_action)) return 0;
    if (!w->multi) return wait_ready(c, out, NULL);
    /* Cleanup can join a resolver. Keep the handles until a helper owns it. */
    c->task->yielding = 1;
    return 0;
}

#if defined(PEAR_PROCESS_AVAILABLE)
typedef struct {
    Process process;
    PearValue *args[3], *result;
    int exit_fd, stopping;
    char error[256];
} ProcessWait;

static void launch_process(PearContext *c) {
    ProcessWait *w = c->wait_data;
    if (pear_cancelled(c)) return;
    Process *p = &w->process;
    const char *error = process_start(c, p, 3, w->args);
    if (!error && p->pid) return;
    if (p->pid) { kill(-p->pid, SIGKILL); process_reap(p); }
    w->result = process_finish(c, p, error);
}

static void reap_process(PearContext *c) {
    ProcessWait *w = c->wait_data;
    process_reap(&w->process);
    w->result = process_finish(c, &w->process, w->error);
}

/* A child can close both pipes long before exit. Watch its lifetime without
   consuming a helper (or delaying cancellation in a blocking waitpid). */
static int process_exit_fd(pid_t pid) {
#if defined(__APPLE__)
    int fd = kqueue();
    if (fd < 0) return -1;
    struct kevent change;
    EV_SET(&change, pid, EVFILT_PROC, EV_ADD | EV_ONESHOT, NOTE_EXIT, 0, NULL);
    if (kevent(fd, &change, 1, NULL, 0, NULL) < 0) { close(fd); return -1; }
    return fd;
#elif defined(SYS_pidfd_open)
    return (int)syscall(SYS_pidfd_open, pid, 0);
#else
    (void)pid;
    return -1;
#endif
}

static int process_park(ProcessWait *w, uint64_t remaining) {
    int fds[2], events[] = {WAIT_READ, WAIT_READ};
    size_t count = 0;
    for (int i = 0; i < 2; ++i)
        if (w->process.fd[i] >= 0) fds[count++] = w->process.fd[i];
    if (!count) {
        if (w->exit_fd < 0) w->exit_fd = process_exit_fd(w->process.pid);
        if (w->exit_fd >= 0) fds[count++] = w->exit_fd;
        /* Older kernels lack pidfd_open. Also cover exit during registration. */
        else if (remaining > 10) remaining = 10;
    }
    int64_t timeout = remaining > INT_MAX ? INT_MAX : (int64_t)remaining;
    return pear_scheduler_wait(fds, events, count, timeout);
}

static int wait_process(PearContext *c, PearValue *const *args, PearValue **out) {
    ProcessWait *w = c->wait_data;
    if (!w) {
        w = allocate(c, 1, sizeof(*w));
        if (!w) return 1;
        c->wait_data = w;
        w->exit_fd = -1;
        memcpy(w->args, args, sizeof(w->args));
        if (wait_block(c, launch_process)) return 0;
    }
    Process *p = &w->process;
    if (!p->pid) return wait_ready(c, out, w->result);
    if (!w->stopping) {
        uint64_t remaining;
        const char *error = process_step(c, p, &remaining);
        if (!error && p->pid) {
            if (process_park(w, remaining)) return 0;
            error = "cannot register process readiness";
        }
        if (w->exit_fd >= 0) close(w->exit_fd);
        if (!p->pid) return wait_ready(c, out, process_finish(c, p, error));
        snprintf(w->error, sizeof(w->error), "%s", error);
        w->stopping = 1;
        kill(-p->pid, SIGKILL);
        if (wait_block(c, reap_process)) return 0;
    }
    /* Even when helper submission fails, the task still owns the child. */
    pid_t result = waitpid(p->pid, &p->status, WNOHANG);
    if (!result || (result < 0 && errno == EINTR)) {
        if (!pear_scheduler_wait(NULL, NULL, 0, 1)) c->task->yielding = 1;
        return 0;
    }
    return wait_ready(c, out, process_finish(c, p, w->error));
}
#endif
#endif

/* Object providers can themselves call a provider or pause for I/O. Keep
   their pre-call recording snapshot with the caller, not the current wait. */
typedef struct {
    char *method;
    PearValue **args, **snapshot, *result;
    const char *effect, *operation;
    size_t count;
    int recording;
} ProviderCall;

#if !defined(__wasm__)
static void record_provider(PearContext *c) {
    ProviderCall *call = c->call->effect_data;
    record_effect(c, call->effect, call->operation, call->count, call->snapshot, call->result);
}
#endif

static int wait_provider(PearContext *c, PearValue *provider, const char *effect, const char *operation,
                         size_t count, PearValue *const *args, const char *modes, const PearType *type, PearValue **out) {
    ProviderCall *call = c->call->effect_data;
    if (!call) {
        call = allocate(c, 1, sizeof(*call));
        if (!call) return wait_drop_args(c, count, args, modes);
        c->call->effect_data = call;
        call->effect = effect; call->operation = operation; call->count = count;
        call->snapshot = record_snapshot(c, count, args);
        if (!pear_context_failed(c))
            call->method = provider_method_args(c, provider, operation, count, args, modes, &call->args);
        if (!call->method) {
            record_snapshot_drop(c, count, call->snapshot);
            free(call); c->call->effect_data = NULL;
            return wait_drop_args(c, count, args, modes);
        }
    }
    if (!call->recording) {
        if (!pear_poll_call(c, call->method, count + 1, call->args, &call->result)) return 0;
        if (!pear_context_failed(c) && !typed_accepts(c, call->result, type, 0, 0))
            pear_fail(c, "effect result does not match its declared type");
#if !defined(__wasm__)
        if (call->snapshot && call->result && !pear_context_failed(c)) {
            call->recording = 1;
            if (wait_block(c, record_provider)) return 0;
        }
#endif
    }
    record_snapshot_drop(c, count, call->snapshot);
    PearValue *result = call->result;
    free(call->method); free(call->args); free(call);
    c->call->effect_data = NULL;
    return wait_result(c, out, result);
}

static int wait_effect_call_typed(PearContext *c, const char *effect, const char *operation, size_t count,
                                  PearValue *const *args, const PearType *type, PearValue **out) {
    return wait_effect_call_owned(c, effect, operation, count, args, NULL, type, out);
}
static int wait_effect_call_owned(PearContext *c, const char *effect, const char *operation, size_t count,
                                 PearValue *const *args, const char *modes, const PearType *type, PearValue **out) {
    *out = NULL;
    if (c->call->dropping_wait_result) return wait_result(c, out, NULL);
    if (c->call->drop_effect_args) return wait_drop_args(c, c->call->drop_effect_args, args, modes);
    if (!c->wait_data && !c->call->effect_data) {
        count = effect_arg_count(c, count, modes, type);
        if (!pear_ready(c)) return wait_drop_args(c, count, args, modes);
    }
    PearValue *provider = effect_provider(c, effect);
    if (c->call->effect_data || (provider && provider->tag == PEAR_OBJECT))
        return wait_provider(c, provider, effect, operation, count, args, modes, type, out);
#if !defined(__wasm__)
    if (modes || c->wait_data || (USES(FILES) && !provider && !strcmp(effect, "std.files.Files")) ||
        atomic_load(&c->shared->recording_active))
        return wait_blocking_call(c, effect, operation, count, args, modes, type, out);
#endif
    /* In-memory Replay and missing-provider/capability errors do no live I/O. */
    *out = pear_effect_call_owned(c, effect, operation, count, args, modes, type);
    return 1;
}

#if !defined(__wasm__)
static int blocking_builtin(const char *name) {
    return !strcmp(name, "print") || !strcmp(name, "log") || !strcmp(name, "Replay") ||
           !strcmp(name, "std.cli.write_stdout") || !strcmp(name, "std.cli.write_stderr") ||
           !strcmp(name, "std.terminal.write") || !strncmp(name, "std.stream.", 11) ||
           !strcmp(name, "std.data.remove") ||
           !strcmp(name, "std.net.close") || !strcmp(name, "std.concurrency.pool") ||
           !strcmp(name, "std.concurrency.batch") || !strcmp(name, "std.concurrency.batch_bytes");
}
#endif

static int wait_builtin(PearContext *c, const char *name, size_t count, PearValue *const *args, PearValue **out) {
    *out = NULL;
    if (c->call->dropping_wait_result) return wait_result(c, out, NULL);
    if (!strncmp(name, "std.files.", 10)) {
        const char *op = !strncmp(name, "std.files.Files.", 16) ? name + 16 : name + 10;
        return wait_effect_call_typed(c, "std.files.Files", op, count, args, files_result_type(c, op), out);
    }
#if !defined(__wasm__)
    if (!c->wait_data && pear_cancelled(c)) { pear_fail(c, "task cancelled"); return 1; }
    if (USES(NET) && !strncmp(name, "std.net.", 8)) {
        const char *op = name + 8;
        if (!strcmp(op, "tcp_connect"))
            return !arity(c, count, 2) || wait_connect(c, args, out);
        if (!strcmp(op, "tcp_accept") || !strcmp(op, "tcp_receive") || !strcmp(op, "tcp_send")) {
            size_t expected = !strcmp(op, "tcp_accept") ? 1 : 2;
            return !arity(c, count, expected) || wait_socket(c, op, args, out);
        }
        if (!strcmp(op, "get") || !strcmp(op, "request")) {
            size_t expected = !strcmp(op, "get") ? 1 : 3;
            return !arity(c, count, expected) || wait_http(c, count, args, out);
        }
    }
#if defined(PEAR_PROCESS_AVAILABLE)
    if (USES(PROCESS) && !strcmp(name, "std.process.run"))
        return !arity(c, count, 3) || wait_process(c, args, out);
#endif
    if (blocking_builtin(name)) return wait_blocking_call(c, NULL, name, count, args, NULL, NULL, out);
#endif
    *out = pear_builtin(c, name, count, args);
    return 1;
}
