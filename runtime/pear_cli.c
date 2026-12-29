/* Included by pear_runtime.c. Only the main task owns the stream and adapters. */
#define CLI_MAX_READ (16u * 1024 * 1024)

static ssize_t cli_fill(PearContext *c, size_t capacity) {
    size_t available = c->input_end - c->input_start;
    if (c->input_start && available) memmove(c->input, c->input + c->input_start, available);
    c->input_start = 0;
    c->input_end = available;
    if (capacity > c->input_capacity) {
        char *input = realloc(c->input, capacity);
        if (!input) { pear_fail(c, "out of memory"); return -1; }
        c->input = input;
        c->input_capacity = capacity;
    }
    ssize_t n;
    do { n = read(STDIN_FILENO, c->input + available, capacity - available); } while (n < 0 && errno == EINTR);
    if (n > 0) c->input_end += (size_t)n;
    return n;
}

static PearValue *cli_read_line(PearContext *c) {
    const char *type = "std.cli.CliError";
    size_t scanned = 0;
    for (;;) {
        size_t available = c->input_end - c->input_start;
        if (available) {
            char *start = c->input + c->input_start;
            char *end = memchr(start + scanned, '\n', available - scanned);
            scanned = end ? (size_t)(end - start) + 1 : available;
            if (scanned > CLI_MAX_READ) return error_result(c, type, "stdin line exceeds 16 MiB");
            if (end) break;
        }
        /* One extra byte distinguishes an exact-limit final line from overflow. */
        size_t capacity = c->input_capacity < 65536 ? 65536 : c->input_capacity;
        if (available == capacity) capacity = capacity > CLI_MAX_READ / 2 ? CLI_MAX_READ + 1 : capacity * 2;
        ssize_t n = cli_fill(c, capacity);
        if (n < 0) return pear_context_failed(c) ? NULL : error_result(c, type, strerror(errno));
        if (!n) break;
    }
    const char *start = c->input + c->input_start;
    c->input_start += scanned;
    PearValue *text = pear_string(start, scanned);
    size_t scalars;
    if (!text && !utf8_count(start, scanned, &scalars)) return error_result(c, type, "stdin line is not valid UTF-8");
    return primitive_result(c, 1, text);
}

/* Any task may write. The shared mutex keeps each call's bytes together. */
static PearValue *cli_write(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    if (!arity(c, count, 1) || !require(c, args[0], PEAR_BYTES)) return NULL;
    Shared *s = c->shared;
    mutex_lock(&s->output_mutex);
    FILE *stream = !strcmp(op, "write_stdout") ? s->output : s->errors;
    size_t size = args[0]->as.text.size;
    int failed = fwrite(args[0]->as.text.bytes, 1, size, stream) != size || fflush(stream);
    int code = errno;
    if (failed) clearerr(stream);
    mutex_unlock(&s->output_mutex);
    return failed ? error_result(c, "std.cli.CliError", strerror(code)) : primitive_result(c, 1, pear_unit());
}
static PearValue *cli_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    const char *type = "std.cli.CliError";
    int line = !strcmp(op, "read_line");
    if (!arity(c, count, line ? 0 : 1)) return NULL;
    if (!c->primary) return error_result(c, type, "CLI operation requires the main task");
    if (line) return cli_read_line(c);
    uint64_t value = pear_as_nat(c, args[0]);
    if (pear_context_failed(c)) return NULL;
    if (!strcmp(op, "set_exit_code")) {
        if (value > 255) return error_result(c, type, "exit code must be from 0 through 255");
        c->exit_code = (int)value;
        return primitive_result(c, 1, pear_unit());
    }
    if (strcmp(op, "read_stdin")) { pear_fail(c, "unknown CLI operation"); return NULL; }
    if (!value || value > CLI_MAX_READ) return error_result(c, type, "stdin limit must be from 1 through 16777216");
    if (c->input_start == c->input_end && cli_fill(c, (size_t)value) < 0)
        return pear_context_failed(c) ? NULL : error_result(c, type, strerror(errno));
    size_t n = c->input_end - c->input_start;
    if (n > value) n = (size_t)value;
    const uint8_t *start = (const uint8_t *)c->input + c->input_start;
    c->input_start += n;
    return primitive_result(c, 1, pear_bytes(start, n));
}

#if !defined(__wasm__)
typedef struct NativeReply {
    PearContext *context;
    PearValue *bytes;
    int invalid;
} NativeReply;

static void native_reply(void *user, const uint8_t *data, size_t size) {
    NativeReply *reply = user;
    if (reply->bytes || (!data && size) || size > PEAR_NATIVE_MAX_REPLY) {
        reply->invalid = 1;
        return;
    }
    reply->bytes = primitive_value(reply->context, pear_bytes(data, size));
}

static NativeLibrary *native_library(PearContext *c, const char *name, const char **error) {
    for (NativeLibrary *lib = c->libraries; lib; lib = lib->next)
        if (!strcmp(lib->name, name)) return lib;
    char key[sizeof("PEAR_NATIVE_") + NATIVE_NAME_SIZE];
    snprintf(key, sizeof(key), "PEAR_NATIVE_%s", name);
    const char *path = getenv(key);
    if (!path || path[0] != '/') { *error = "native library requires an absolute path from the host"; return NULL; }
    void *handle = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    if (!handle) { *error = "cannot load native library"; return NULL; }
    PearNativeCall *call = (PearNativeCall *)dlsym(handle, "pear_native_v1");
    if (!call) { dlclose(handle); *error = "missing pear_native_v1 adapter"; return NULL; }
    NativeLibrary *lib = allocate(c, 1, sizeof(*lib));
    if (!lib) { dlclose(handle); return NULL; }
    strcpy(lib->name, name);
    lib->handle = handle;
    lib->call = call;
    lib->next = c->libraries;
    c->libraries = lib;
    return lib;
}
#endif

static PearValue *native_call(PearContext *c, size_t count, PearValue *const *args) {
    const char *type = "std.native.NativeError";
    if (!arity(c, count, 3) || !require(c, args[0], PEAR_STRING) ||
        !require(c, args[1], PEAR_STRING) || !require(c, args[2], PEAR_BYTES)) return NULL;
#if defined(__wasm__)
    return error_result(c, type, "capability unavailable: native libraries");
#else
    if (!c->primary) return error_result(c, type, "native calls require the main task");
    const char *name = args[0]->as.text.bytes, *operation = args[1]->as.text.bytes;
    size_t n = args[0]->as.text.size;
    if (!n || n >= NATIVE_NAME_SIZE || strspn(name, "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_") != n)
        return error_result(c, type, "invalid native library name");
    if (!*operation || strlen(operation) != args[1]->as.text.size)
        return error_result(c, type, "expected a nonempty operation without NUL");
    const char *error = NULL;
    NativeLibrary *lib = native_library(c, name, &error);
    if (!lib) return error ? error_result(c, type, error) : NULL;
    NativeReply reply = {.context = c};
    int status = lib->call(operation, (const uint8_t *)args[2]->as.text.bytes,
                           args[2]->as.text.size, native_reply, &reply);
    if (status || reply.invalid || !reply.bytes) {
        pear_drop(c, reply.bytes);
        if (pear_context_failed(c)) return NULL;
        if (!status) return error_result(c, type, "expected one native reply of at most 16 MiB");
        char message[64];
        snprintf(message, sizeof(message), "native call failed with status %d", status);
        return error_result(c, type, message);
    }
    return primitive_result(c, 1, reply.bytes);
#endif
}
