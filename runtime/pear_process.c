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

enum { PROCESS_OUTPUT_LIMIT = 8 * 1024 * 1024 };
typedef struct { char *data; size_t size, capacity; } ProcessBuffer;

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

/* Drain both pipes together. Waiting for one to close first can deadlock. */
static const char *process_wait(PearContext *c, pid_t *pid, int out, int err, uint64_t timeout,
                                ProcessBuffer *buffers, int *status) {
    struct pollfd pipes[] = {{out, POLLIN, 0}, {err, POLLIN, 0}};
    struct timespec start, now;
    if (clock_gettime(CLOCK_MONOTONIC, &start)) return strerror(errno);
    size_t remaining = PROCESS_OUTPUT_LIMIT;
    for (;;) {
        if (pear_cancelled(c)) { pear_fail(c, "task cancelled"); return "task cancelled"; }
        int drained = pipes[0].fd < 0 && pipes[1].fd < 0;
        if (drained) {
            pid_t result = waitpid(*pid, status, WNOHANG);
            if (result == *pid) return NULL;
            if (result < 0 && errno != EINTR) { *pid = 0; return strerror(errno); }
        }
        if (clock_gettime(CLOCK_MONOTONIC, &now)) return strerror(errno);
        int64_t elapsed = (now.tv_sec - start.tv_sec) * INT64_C(1000) +
                          (now.tv_nsec - start.tv_nsec) / 1000000;
        if ((uint64_t)elapsed >= timeout) return "process timed out";
        int delay = drained ? 1 : 10;
        if (timeout - elapsed < (uint64_t)delay) delay = (int)(timeout - elapsed);
        if (poll(pipes, 2, delay) < 0) {
            if (errno == EINTR) continue;
            return strerror(errno);
        }
        for (int i = 0; i < 2; ++i) {
            if (!pipes[i].revents) continue;
            char chunk[8192];
            ssize_t bytes = read(pipes[i].fd, chunk, sizeof(chunk));
            if (bytes < 0 && errno == EINTR) continue;
            if (bytes < 0) return strerror(errno);
            if (!bytes) { pipes[i].fd = -1; continue; }
            if ((size_t)bytes > remaining) return "process output exceeds 8 MiB";
            remaining -= (size_t)bytes;
            ProcessBuffer *buffer = &buffers[i];
            if (buffer->size + bytes > buffer->capacity) {
                size_t capacity = buffer->capacity ? 2 * buffer->capacity : sizeof(chunk);
                char *data = realloc(buffer->data, capacity);
                if (!data) { pear_fail(c, "out of memory"); return "out of memory"; }
                buffer->data = data;
                buffer->capacity = capacity;
            }
            memcpy(buffer->data + buffer->size, chunk, (size_t)bytes);
            buffer->size += (size_t)bytes;
        }
    }
}

static const char *process_execute(PearContext *c, char **argv, uint64_t timeout,
                                   ProcessBuffer *buffers, int *status) {
    int out[2], err[2];
    int code = process_pipe(out);
    if (code) return strerror(code);
    code = process_pipe(err);
    if (code) { close(out[0]); close(out[1]); return strerror(code); }
    pid_t pid;
    code = process_spawn(&pid, argv, out[1], err[1]);
    close(out[1]); close(err[1]);
    const char *error = code ? strerror(code) : process_wait(c, &pid, out[0], err[0], timeout, buffers, status);
    close(out[0]); close(err[0]);
    if (!code && pid > 0 && error) {
        /* The child leads its own group. Stop pipeline members on failure too. */
        kill(-pid, SIGKILL);
        while (waitpid(pid, status, 0) < 0 && errno == EINTR) {}
    }
    return error;
}

static PearValue *process_run(PearContext *c, size_t count, PearValue *const *args) {
    const char *type = "std.process.ProcessError";
    if (!arity(c, count, 3) || !require(c, args[0], PEAR_STRING) ||
        !require(c, args[1], PEAR_LIST) || !require(c, args[2], PEAR_NAT)) return NULL;
    uint64_t timeout = args[2]->as.natural;
    if (!timeout) return primitive_result(c, 0, error_value(c, type, "process timeout must be positive"));
    size_t n = args[1]->as.sequence.count;
    char **argv = allocate(c, n + 2, sizeof(char *));
    if (!argv) return NULL;
    for (size_t i = 0; i <= n; ++i) {
        PearValue *value = i ? args[1]->as.sequence.items[i - 1] : args[0];
        if (!require(c, value, PEAR_STRING)) { free(argv); return NULL; }
        if ((!i && !value->as.text.size) || memchr(value->as.text.bytes, 0, value->as.text.size)) {
            free(argv);
            return primitive_result(c, 0, error_value(c, type, "empty program or NUL in process arguments"));
        }
        argv[i] = value->as.text.bytes;
    }
    int status;
    ProcessBuffer buffers[2] = {0};
    const char *error = process_execute(c, argv, timeout, buffers, &status);
    free(argv);
    PearValue *fields[3] = {0};
    for (int i = 0; !error && i < 2; ++i) {
        fields[i + 1] = pear_string(buffers[i].data, buffers[i].size);
        if (!fields[i + 1]) {
            size_t scalars;
            if (utf8_count(buffers[i].data, buffers[i].size, &scalars)) pear_fail(c, "out of memory");
            error = "process output is not UTF-8";
        }
    }
    free(buffers[0].data); free(buffers[1].data);
    if (!error) fields[0] = primitive_value(c, pear_int(WIFEXITED(status) ? WEXITSTATUS(status) : -WTERMSIG(status)));
    if (error || pear_context_failed(c)) {
        for (int i = 0; i < 3; ++i) pear_drop(c, fields[i]);
        return pear_context_failed(c) ? NULL : primitive_result(c, 0, error_value(c, type, error));
    }
    const char *names[] = {"exit_code", "stdout", "stderr"};
    return primitive_result(c, 1, pear_object_owned(c, "std.process.Output", 3, names, fields, NULL));
}
#else
static PearValue *process_run(PearContext *c, size_t count, PearValue *const *args) {
    (void)args;
    if (!arity(c, count, 3)) return NULL;
    return primitive_result(c, 0, error_value(c, "std.process.ProcessError", "capability unavailable: process execution"));
}
#endif
