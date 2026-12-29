/* Private part of pear_runtime.c. A call owns its child until waitpid. */
#if defined(__APPLE__) || \
    (defined(__linux__) && defined(__GLIBC__) && (__GLIBC__ > 2 || __GLIBC_MINOR__ >= 34))
#if defined(__APPLE__)
#include <crt_externs.h>
#endif
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <spawn.h>
#include <sys/wait.h>

#define PEAR_PROCESS_AVAILABLE 1
enum { PROCESS_OUTPUT_LIMIT = 8 * 1024 * 1024 };
typedef struct { char *data; size_t size, capacity; } ProcessBuffer;
typedef struct {
    pid_t pid;
    int fd[2], status;
    ProcessBuffer buffers[2];
    struct timespec start;
    uint64_t timeout;
} Process;

static int process_pipe(int ends[2]) {
#if defined(__APPLE__)
    if (pipe(ends)) return errno;
#else
    if (pipe2(ends, O_CLOEXEC)) return errno;
#endif
    int code = 0;
    for (int i = 0; i < 2; ++i) {
        /* Closed standard descriptors can be reused by pipe. Keep the
           sources distinct from all three spawn redirection targets. */
        if (ends[i] <= STDERR_FILENO) {
            int fd = fcntl(ends[i], F_DUPFD_CLOEXEC, STDERR_FILENO + 1);
            if (fd < 0) { code = errno; break; }
            close(ends[i]);
            ends[i] = fd;
        }
#if defined(__APPLE__)
        else if (fcntl(ends[i], F_SETFD, FD_CLOEXEC) < 0) { code = errno; break; }
#endif
    }
    if (code) { close(ends[0]); close(ends[1]); }
    return code;
}

static int process_spawn(pid_t *pid, char **argv, int out, int err) {
    posix_spawn_file_actions_t files;
    posix_spawnattr_t attr;
    int code = posix_spawn_file_actions_init(&files);
    if (code) return code;
    code = posix_spawnattr_init(&attr);
    if (code) { posix_spawn_file_actions_destroy(&files); return code; }
    /* The CLI ignores SIGPIPE. A pipeline must behave like a native one. */
    sigset_t defaults;
    sigemptyset(&defaults);
    sigaddset(&defaults, SIGPIPE);
    code = posix_spawnattr_setsigdefault(&attr, &defaults);
    short flags = POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_SETSIGDEF;
#if defined(__APPLE__)
    flags |= POSIX_SPAWN_CLOEXEC_DEFAULT;
    char **env = *_NSGetEnviron();
#else
    char **env = environ;
#endif
    if (!code) code = posix_spawnattr_setflags(&attr, flags);
    if (!code) code = posix_spawn_file_actions_addopen(&files, 0, "/dev/null", O_RDONLY, 0);
    if (!code) code = posix_spawn_file_actions_adddup2(&files, out, 1);
    if (!code) code = posix_spawn_file_actions_adddup2(&files, err, 2);
#if !defined(__APPLE__)
    if (!code) code = posix_spawn_file_actions_addclosefrom_np(&files, 3);
#endif
    if (!code) code = posix_spawnp(pid, argv[0], &files, &attr, argv, env);
    posix_spawnattr_destroy(&attr);
    posix_spawn_file_actions_destroy(&files);
    return code;
}

static int process_launch(Process *p, char **argv) {
    int out[2], err[2];
    int code = process_pipe(out);
    if (code) return code;
    code = process_pipe(err);
    if (code) { close(out[0]); close(out[1]); return code; }
    p->fd[0] = out[0]; p->fd[1] = err[0];
    pid_t pid;
    if (fcntl(out[0], F_SETFL, O_NONBLOCK) || fcntl(err[0], F_SETFL, O_NONBLOCK)) code = errno;
    if (!code) code = process_spawn(&pid, argv, out[1], err[1]);
    close(out[1]); close(err[1]);
    if (!code) {
        p->pid = pid;
        if (clock_gettime(CLOCK_MONOTONIC, &p->start)) code = errno;
    }
    return code;
}

static const char *process_start(PearContext *c, Process *p, size_t count, PearValue *const *args) {
    p->fd[0] = p->fd[1] = -1;
    if (!arity(c, count, 3) || !require(c, args[0], PEAR_STRING) ||
        !require(c, args[1], PEAR_LIST) || !require(c, args[2], PEAR_NAT)) return NULL;
    p->timeout = args[2]->as.natural;
    if (!p->timeout) return "process timeout must be positive";
    size_t n = args[1]->as.sequence.count;
    char **argv = allocate(c, n + 2, sizeof(char *));
    if (!argv) return NULL;
    for (size_t i = 0; i <= n; ++i) {
        PearValue *value = i ? args[1]->as.sequence.items[i - 1] : args[0];
        if (!require(c, value, PEAR_STRING)) { free(argv); return NULL; }
        if ((!i && !value->as.text.size) || memchr(value->as.text.bytes, 0, value->as.text.size)) {
            free(argv);
            return "empty program or NUL in process arguments";
        }
        argv[i] = value->as.text.bytes;
    }
    int code = process_launch(p, argv);
    free(argv);
    return code ? strerror(code) : NULL;
}

static const char *process_read(PearContext *c, Process *p, int i) {
    char chunk[8192];
    ssize_t bytes = read(p->fd[i], chunk, sizeof(chunk));
    if (bytes < 0 && (errno == EINTR || errno == EAGAIN || errno == EWOULDBLOCK)) return NULL;
    if (bytes < 0) return strerror(errno);
    if (!bytes) { close(p->fd[i]); p->fd[i] = -1; return NULL; }
    size_t used = p->buffers[0].size + p->buffers[1].size;
    if ((size_t)bytes > PROCESS_OUTPUT_LIMIT - used) return "process output exceeds 8 MiB";
    ProcessBuffer *buffer = &p->buffers[i];
    if (buffer->size + bytes > buffer->capacity) {
        size_t capacity = buffer->capacity ? 2 * buffer->capacity : sizeof(chunk);
        char *data = realloc(buffer->data, capacity);
        if (!data) { pear_fail(c, "out of memory"); return "out of memory"; }
        buffer->data = data;
        buffer->capacity = capacity;
    }
    memcpy(buffer->data + buffer->size, chunk, (size_t)bytes);
    buffer->size += (size_t)bytes;
    return NULL;
}

/* Drain each pipe once per turn. Waiting for one to close first can deadlock. */
static const char *process_step(PearContext *c, Process *p, uint64_t *remaining) {
    if (pear_cancelled(c)) { pear_fail(c, "task cancelled"); return "task cancelled"; }
    for (int i = 0; i < 2; ++i) {
        if (p->fd[i] < 0) continue;
        const char *error = process_read(c, p, i);
        if (error) return error;
    }
    if (p->fd[0] < 0 && p->fd[1] < 0) {
        pid_t result = waitpid(p->pid, &p->status, WNOHANG);
        if (result == p->pid) { p->pid = 0; return NULL; }
        if (result < 0 && errno != EINTR) { p->pid = 0; return strerror(errno); }
    }
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now)) return strerror(errno);
    uint64_t elapsed = (now.tv_sec - p->start.tv_sec) * INT64_C(1000) +
                       (now.tv_nsec - p->start.tv_nsec) / 1000000;
    if (elapsed >= p->timeout) return "process timed out";
    *remaining = p->timeout - elapsed;
    return NULL;
}

static void process_reap(Process *p) {
    while (waitpid(p->pid, &p->status, 0) < 0 && errno == EINTR) {}
    p->pid = 0;
}

static PearValue *process_finish(PearContext *c, Process *p, const char *error) {
    ProcessBuffer *buffers = p->buffers;
    for (int i = 0; i < 2; ++i) if (p->fd[i] >= 0) close(p->fd[i]);
    PearValue *fields[3] = {0};
    for (int i = 0; !error && !pear_context_failed(c) && i < 2; ++i) {
        fields[i + 1] = pear_string(buffers[i].data, buffers[i].size);
        if (!fields[i + 1]) {
            size_t scalars;
            if (utf8_count(buffers[i].data, buffers[i].size, &scalars)) pear_fail(c, "out of memory");
            error = "process output is not UTF-8";
        }
    }
    free(buffers[0].data); free(buffers[1].data);
    if (!error && !pear_context_failed(c)) {
        int code = WIFEXITED(p->status) ? WEXITSTATUS(p->status) : -WTERMSIG(p->status);
        fields[0] = primitive_value(c, pear_int(code));
    }
    if (error || pear_context_failed(c)) {
        for (int i = 0; i < 3; ++i) pear_drop(c, fields[i]);
        return pear_context_failed(c) ? NULL : error_result(c, "std.process.ProcessError", error);
    }
    const char *names[] = {"exit_code", "stdout", "stderr"};
    return primitive_result(c, 1, pear_object_owned(c, "std.process.Output", 3, names, fields, NULL));
}
static PearValue *process_run(PearContext *c, size_t count, PearValue *const *args) {
    Process p = {0};
    const char *error = process_start(c, &p, count, args);
    while (!error && p.pid) {
        uint64_t remaining;
        error = process_step(c, &p, &remaining);
        if (error || !p.pid) break;
        struct pollfd pipes[] = {{p.fd[0], POLLIN, 0}, {p.fd[1], POLLIN, 0}};
        int delay = p.fd[0] < 0 && p.fd[1] < 0 ? 1 : 10;
        if (remaining < (uint64_t)delay) delay = (int)remaining;
        if (poll(pipes, 2, delay) < 0 && errno != EINTR) error = strerror(errno);
    }
    if (p.pid) {
        /* The child leads its own group. Stop pipeline members on failure too. */
        kill(-p.pid, SIGKILL);
        process_reap(&p);
    }
    return process_finish(c, &p, error);
}
#else
static PearValue *process_run(PearContext *c, size_t count, PearValue *const *args) {
    (void)args;
    if (!arity(c, count, 3)) return NULL;
    return primitive_result(c, 0, error_value(c, "std.process.ProcessError", "capability unavailable: process execution"));
}
#endif
