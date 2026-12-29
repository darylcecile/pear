/* Included by runtime_test.c. Run with PEAR_WORKERS=1. */
static atomic_int io_signal = -1, io_progress = -1;

static int io_resume(PearContext *context, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    (void)frame;
    int done = pear_poll_builtin(context, args[0]->as.text.bytes, count - 1, args + 1, out);
    if (!done && atomic_load(&io_signal) >= 0 && text_equal(args[0], "std.net.tcp_send")) {
        /* A large send also yields between chunks. Wait for actual backpressure. */
        struct pollfd writable = {args[1]->as.resource->descriptor, POLLOUT, 0};
        int flags = fcntl(writable.fd, F_GETFL);
        CHECK(flags >= 0 && (flags & O_NONBLOCK));
        if (poll(&writable, 1, 0) > 0) return 0;
    }
    int fd = -1;
    if (!done) fd = atomic_exchange(&io_signal, -1);
    else if (text_equal(args[0], "std.net.tcp_local_port")) fd = atomic_exchange(&io_progress, -1);
    if (fd >= 0) CHECK(write(fd, "!", 1) == 1);
    return done;
}

static PearValue *io_start(const char *modes, PearValue *const *args) {
    PearValue *task = O(pear_async(c, c->groups, modes, strlen(modes), args));
    CHECK(task);
    return task;
}

#define IO(modes, op, ...) io_start(modes, (PearValue *[]){S(op), __VA_ARGS__})
#define DONE(task) O(pear_await_take(c, task))

static void io_pending(int pipefd[2]) {
    struct pollfd p = {pipefd[0], POLLIN, 0};
    char byte;
    CHECK(poll(&p, 1, 3000) == 1 && read(pipefd[0], &byte, 1) == 1 && byte == '!');
    close(pipefd[0]); close(pipefd[1]);
}

static void io_network(void) {
    PearTaskGroup *g = pear_scope_enter(c);
    PearValue *host = S("127.0.0.1");
    PearValue *listener = (PearValue *)ok(DONE(IO("rrr", "std.net.tcp_listen", host, N(0))));
    PearValue *port = (PearValue *)ok(B("std.net.tcp_local_port", listener));
    err(DONE(IO("rmr", "std.net.tcp_receive", listener, N(8))));
    int gate[2];
    CHECK(!pipe(gate)); atomic_store(&io_signal, gate[1]);
    PearValue *accepting = IO("rm", "std.net.tcp_accept", listener);
    io_pending(gate);
    PearValue *first = (PearValue *)ok(DONE(IO("rrr", "std.net.tcp_connect", host, port)));
    PearValue *peer = (PearValue *)ok(DONE(accepting));
    err(DONE(IO("rm", "std.net.tcp_accept", peer)));
    CHECK(!pear_length(c, ok(DONE(IO("rmr", "std.net.tcp_receive", peer, N(0))))));
    err(DONE(IO("rmr", "std.net.tcp_receive", peer, N(UINT64_MAX))));
    CHECK(!pipe(gate)); atomic_store(&io_signal, gate[1]);
    PearValue *quiet = IO("rmr", "std.net.tcp_receive", peer, N(8));
    io_pending(gate);

    /* Do not let the quiet client send until another exchange finishes. */
    PearValue *second = (PearValue *)ok(DONE(IO("rrr", "std.net.tcp_connect", host, port)));
    PearValue *busy = (PearValue *)ok(DONE(IO("rm", "std.net.tcp_accept", listener)));
    PearValue *request = B("std.data.bytes", S("Pear"));
    CHECK(integer(ok(DONE(IO("rmr", "std.net.tcp_send", second, request)))) == 4);
    CHECK(pear_equal(ok(DONE(IO("rmr", "std.net.tcp_receive", busy, N(4)))), request));
    CHECK(integer(ok(DONE(IO("rmr", "std.net.tcp_send", busy, request)))) == 4);
    CHECK(pear_equal(ok(B("std.net.tcp_receive", second, N(4))), request));
    ok(B("std.net.tcp_send", first, request));
    CHECK(pear_equal(ok(DONE(quiet)), request));

    size_t size = 2 * 1024 * 1024;
    uint8_t *payload = malloc(size);
    CHECK(payload);
    for (size_t i = 0; i < size; ++i) payload[i] = (uint8_t)(i % 251);
    int capacity = 8192;
    CHECK(!setsockopt(first->as.resource->descriptor, SOL_SOCKET, SO_SNDBUF, &capacity, sizeof(capacity)));
    CHECK(!pipe(gate)); atomic_store(&io_signal, gate[1]);
    PearValue *sending = IO("rmr", "std.net.tcp_send", first, O(pear_bytes(payload, size)));
    io_pending(gate);
    CHECK(!pipe(gate)); atomic_store(&io_progress, gate[1]);
    PearValue *probe = IO("rr", "std.net.tcp_local_port", listener);
    io_pending(gate);
    CHECK(pear_equal(ok(DONE(probe)), port));
    size_t offset = 0;
    while (offset < size) {
        uint8_t chunk[8192];
        ssize_t n = recv(peer->as.resource->descriptor, chunk, sizeof(chunk), 0);
        CHECK(n > 0 && (size_t)n <= size - offset && !memcmp(chunk, payload + offset, (size_t)n));
        offset += (size_t)n;
    }
    CHECK(pear_as_nat(c, ok(DONE(sending))) == size);
    CHECK(!(fcntl(first->as.resource->descriptor, F_GETFL) & O_NONBLOCK));
    free(payload);
    CHECK(!shutdown(first->as.resource->descriptor, SHUT_WR));
    err(DONE(IO("rmr", "std.net.tcp_send", first, request)));
    ok(DONE(IO("rm", "std.net.close", first)));
    err(DONE(IO("rmr", "std.net.tcp_send", first, request)));
    CHECK(!pear_length(c, ok(DONE(IO("rmr", "std.net.tcp_receive", peer, N(8))))));
    /* A connection reset is an error, not an orderly EOF. */
    struct linger reset = {1, 0};
    CHECK(!setsockopt(second->as.resource->descriptor, SOL_SOCKET, SO_LINGER, &reset, sizeof(reset)));
    ok(B("std.net.close", second));
    err(DONE(IO("rmr", "std.net.tcp_receive", busy, N(8))));
    ok(B("std.net.close", listener));
    /* Reserve the port without listening so another test cannot take it. */
    int reserved = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in address = {.sin_family = AF_INET, .sin_addr.s_addr = htonl(INADDR_LOOPBACK)};
    socklen_t length = sizeof(address);
    CHECK(reserved >= 0 && !bind(reserved, (struct sockaddr *)&address, length));
    CHECK(!getsockname(reserved, (struct sockaddr *)&address, &length));
    PearValue *refused = DONE(IO("rrr", "std.net.tcp_connect", host, N(ntohs(address.sin_port))));
    err(refused);
    text(pear_field(c, pear_result_value(c, refused), "message"), "TCP connection failed");
    CHECK(!close(reserved));
    err(DONE(IO("rrr", "std.net.tcp_connect", host, N(0))));
    ok(O(pear_scope_leave(c, g)));
}

static void io_http_and_files(void) {
    PearTaskGroup *g = pear_scope_enter(c);
    PearValue *listener = (PearValue *)ok(B("std.net.tcp_listen", S("127.0.0.1"), N(0)));
    unsigned port = (unsigned)integer(ok(B("std.net.tcp_local_port", listener)));
    char url[128];
    snprintf(url, sizeof(url), "http://127.0.0.1:%u/test", port);
    PearValue *request = IO("rrrr", "std.net.request", S("POST"), S(url), S("fruit"));
    PearValue *server = (PearValue *)ok(B("std.net.tcp_accept", listener));
    CHECK(pear_length(c, ok(B("std.net.tcp_receive", server, N(4096)))) > 0);

    /* Keep both a socket and a file pending until the process has finished. */
    const char *path = ".groundwork/cache/runtime/wait-input";
    CHECK(!mkfifo(path, 0600));
    PearValue *read_task = IO("rr", "std.files.read", S(path));
    int writer = open(path, O_WRONLY);
    CHECK(writer >= 0);
    PearValue *command = O(pear_sequence(c, PEAR_LIST, 2, (PearValue *[]){
        S("-c"), S("dd if=/dev/zero bs=8192 count=16 >&2 2>/dev/null; printf ok; exit 7")}));
    PearValue *run = IO("rrrr", "std.process.run", S("/bin/sh"), command, N(5000));
    const PearValue *output = ok(DONE(run));
    CHECK(integer(pear_field(c, output, "exit_code")) == 7);
    text(pear_field(c, output, "stdout"), "ok");
    CHECK(pear_length(c, pear_field(c, output, "stderr")) == 131072);
    err(DONE(IO("rrrr", "std.process.run", S("/no-such-pear-command"), command, N(5000))));
    CHECK(write(writer, "pear", 4) == 4 && !close(writer));
    text(ok(DONE(read_task)), "pear");
    CHECK(!remove(path));
    PearValue *reply = S("HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\npear");
    ok(B("std.net.tcp_send", server, B("std.data.bytes", reply)));
    text(ok(DONE(request)), "pear");
    err(DONE(IO("rr", "std.net.get", S("file:///not-allowed"))));
    err(DONE(IO("rrrr", "std.net.request", S("G\nET"), S(url), S(""))));
    for (int kind = 1; kind <= 3; ++kind) {
        Server fixture; pthread_t thread;
        unsigned local = server_start(&fixture, &thread, kind);
        snprintf(url, sizeof(url), "http://127.0.0.1:%u/test", local);
        PearValue *result = DONE(IO("rr", "std.net.get", S(url)));
        if (kind == 1) text(ok(result), "pear"); else err(result);
        CHECK(!pthread_join(thread, NULL));
    }
    ok(O(pear_scope_leave(c, g)));
}

static int io_provider(PearContext *context, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    (void)frame;
    CHECK(count == 2);
    if (text_equal(args[1], "wrong type")) { *out = object(context, args[1]); return 1; }
    PearValue *logged;
    if (!pear_poll_builtin(context, "log", 1, args + 1, &logged)) return 0;
    pear_drop(context, logged);
    *out = pear_result(1, pear_clone(context, args[1]));
    return 1;
}

static void io_fault(const char *message) {
    CHECK(!pear_scope_leave(c, c->groups));
    CHECK(!strcmp(pear_context_error(c), message));
    clear_error();
}

static const PearType io_number = {.kind = PEAR_TYPE_INT};
static PearValue *open_box(PearContext *context, size_t count, PearValue *const *args) {
    CHECK(count == 2);
    PearValue *number = pear_clone(context, pear_field(context, args[1], "nested"));
    pear_drop(context, args[1]);
    return number;
}

static int poll_open_box(PearContext *context, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    (void)frame;
    return pear_poll_effect_call_owned(context, "Boxes", "open", count, args, "t", &io_number, out);
}

static void io_owned_effect(void) {
    const char *path = ".groundwork/cache/runtime/wait-owned.json";
    pear_register(c, "Provider.open", open_box, "rt");
    pear_register(c, "unbox", NULL, "t");
    pear_register_async(c, "unbox", 0, poll_open_box, NULL);
    PearValue *provider = O(pear_object(c, "Provider", 0, NULL, NULL, NULL));
    unsigned initial = destructors;
    for (int replay = 0; replay < 2; ++replay) {
        if (replay) provider = B("Replay", S(path));
        else pear_record_begin(c, path);
        PearProviderScope *scope = pear_provide(c, "Boxes", provider);
        PearValue *box = object(c, I(3));
        CHECK(integer(O(pear_effect_call_owned(c, "Boxes", "open", 1, &box, "t", &io_number))) == 3);
        PearTaskGroup *g = pear_scope_enter(c);
        box = object(c, I(5));
        CHECK(integer(DONE(O(pear_async(c, g, "unbox", 1, &box)))) == 5);
        ok(O(pear_scope_leave(c, g)));
        CHECK(destructors == initial + 2);
        initial += 2;
        pear_end_provide(c, scope);
        if (!replay) pear_record_end(c);
    }
    CHECK(!remove(path));

    /* No provider consumes the argument on these two failure paths. */
    provider = O(pear_object(c, "Missing", 0, NULL, NULL, NULL));
    PearProviderScope *scope = pear_provide(c, "Boxes", provider);
    pear_scope_enter(c);
    PearValue *box = object(c, I(8));
    CHECK(O(pear_async(c, c->groups, "unbox", 1, &box)));
    io_fault("effect provider argument modes do not match");
    pear_end_provide(c, scope);
    pear_scope_enter(c);
    atomic_store(&reject_block, 1);
    box = object(c, I(9));
    CHECK(O(pear_async(c, c->groups, "unbox", 1, &box)));
    io_fault("cannot submit blocking work");
    PearValue *args[] = {object(c, I(10)), I(11)};
    CHECK(!pear_effect_call_owned(c, "Boxes", "open", 2, args, "t", &io_number));
    CHECK(!strcmp(pear_context_error(c), "effect argument count mismatch"));
    clear_error();
    CHECK(integer(args[1]) == 11 && destructors == initial + 3);
}

static void io_recording(void) {
    const char *record = ".groundwork/cache/runtime/wait-record.json";
    const char *output = ".groundwork/cache/runtime/wait-output";
    pear_set_output(c, output, NULL);
    pear_register(c, "Provider.read", provider_method, "rr");
    pear_register_async(c, "Provider.read", 0, io_provider, NULL);
    PearValue *provider = O(pear_object(c, "Provider", 0, NULL, NULL, NULL));
    PearProviderScope *scope = pear_provide(c, "std.files.Files", provider);
    pear_record_begin(c, record);
    PearTaskGroup *g = pear_scope_enter(c);
    text(ok(DONE(IO("rr", "std.files.read", S("through provider")))), "through provider");
    ok(O(pear_scope_leave(c, g)));
    pear_end_provide(c, scope);
    pear_record_end(c);
    pear_set_output(c, NULL, NULL);
    text(ok(B("std.files.read", S(output))), "through provider\n");
    g = pear_scope_enter(c);
    PearValue *replay = DONE(IO("rr", "Replay", S(record)));
    scope = pear_provide(c, "std.files.Files", replay);
    text(ok(DONE(IO("rr", "std.files.read", S("through provider")))), "through provider");
    ok(O(pear_scope_leave(c, g)));
    pear_end_provide(c, scope);
    CHECK(!remove(record) && !remove(output));

    scope = pear_provide(c, "std.files.Files", provider);
    unsigned initial = destructors;
    pear_scope_enter(c);
    IO("rr", "std.files.read", S("wrong type"));
    io_fault("effect result does not match its declared type");
    CHECK(destructors == initial + 1);
    pear_end_provide(c, scope);
}

static void io_rejections(void) {
    PearValue *host = S("127.0.0.1");
    PearValue *listener = (PearValue *)ok(B("std.net.tcp_listen", host, N(0)));
    PearValue *port = (PearValue *)ok(B("std.net.tcp_local_port", listener));
    char url[128];
    snprintf(url, sizeof(url), "http://127.0.0.1:%u/", (unsigned)integer(port));
    const char *path = ".groundwork/cache/runtime/not-written";
    pear_scope_enter(c);
    atomic_store(&reject_block, 1);
    IO("rrr", "std.files.write", S(path), S("unwanted"));
    io_fault("cannot submit blocking work");
    CHECK(access(path, F_OK) == -1 && errno == ENOENT);

    pear_scope_enter(c);
    atomic_store(&reject_block, 1);
    IO("rrr", "std.net.tcp_connect", host, port);
    io_fault("cannot submit blocking work");
    pear_scope_enter(c);
    atomic_store(&reject_block, 1);
    IO("rrrr", "std.process.run", S("/bin/sleep"), O(pear_sequence(c, PEAR_LIST, 0, NULL)), N(1000));
    io_fault("cannot submit blocking work");
    pear_scope_enter(c);
    atomic_store(&reject_wait, 1);
    IO("rm", "std.net.tcp_accept", listener);
    io_fault("cannot register socket readiness");
    CHECK(!(fcntl(listener->as.resource->descriptor, F_GETFL) & O_NONBLOCK));

    /* Refuse readiness and then the cleanup helper. The runtime still owns
       the transfer or child and must finish releasing it before scope exit. */
    pear_scope_enter(c);
    atomic_store(&reject_wait, 1);
    atomic_store(&reject_block, 2);
    IO("rr", "std.net.get", S(url));
    io_fault("cannot register HTTP readiness");
    PearValue *args = O(pear_sequence(c, PEAR_LIST, 1, (PearValue *[]){S("30")}));
    pear_scope_enter(c);
    atomic_store(&reject_wait, 1);
    atomic_store(&reject_block, 2);
    IO("rrrr", "std.process.run", S("/bin/sleep"), args, N(30000));
    io_fault("cannot submit blocking work");
}

static void io_shutdown(void) {
    PearTaskGroup *g = pear_scope_enter(c);
    PearValue *shell = S("/bin/sh");
    PearValue *command = O(pear_sequence(c, PEAR_LIST, 2, (PearValue *[]){
        S("-c"), S("exec 1>&- 2>&-; exec sleep 5")}));
    PearValue *timeout = DONE(IO("rrrr", "std.process.run", shell, command, N(30)));
    err(timeout);
    text(pear_field(c, pear_result_value(c, timeout), "message"), "process timed out");

    PearValue *listener = (PearValue *)ok(B("std.net.tcp_listen", S("127.0.0.1"), N(0)));
    int gate[2]; CHECK(!pipe(gate)); atomic_store(&io_signal, gate[1]);
    IO("rm", "std.net.tcp_accept", listener);
    io_pending(gate);
    PearValue *http = (PearValue *)ok(B("std.net.tcp_listen", S("127.0.0.1"), N(0)));
    unsigned port = (unsigned)integer(ok(B("std.net.tcp_local_port", http)));
    char url[128];
    snprintf(url, sizeof(url), "http://127.0.0.1:%u/wait", port);
    IO("rr", "std.net.get", S(url));
    PearValue *server = (PearValue *)ok(B("std.net.tcp_accept", http));
    CHECK(pear_length(c, ok(B("std.net.tcp_receive", server, N(4096)))) > 0);
    const char *path = ".groundwork/cache/runtime/wait-pid";
    CHECK(!mkfifo(path, 0600));
    command = O(pear_sequence(c, PEAR_LIST, 2, (PearValue *[]){
        S("-c"), S("echo $$ > .groundwork/cache/runtime/wait-pid; exec sleep 30")}));
    IO("rrrr", "std.process.run", shell, command, N(30000));
    FILE *pidfile = fopen(path, "r");
    int pid;
    CHECK(pidfile && fscanf(pidfile, "%d", &pid) == 1 && pid > 0);
    CHECK(!fclose(pidfile) && !remove(path));
    pear_scope_fail(c, g, error_result(c, "FirstCause", "stop"));
    PearValue *outcome = O(pear_scope_leave(c, g));
    err(outcome);
    text(pear_field(c, pear_result_value(c, outcome), "message"), "stop");
    CHECK(!(fcntl(listener->as.resource->descriptor, F_GETFL) & O_NONBLOCK));
    CHECK(waitpid(pid, NULL, WNOHANG) == -1 && errno == ECHILD);
    while (pear_length(c, ok(B("std.net.tcp_receive", server, N(4096))))) {}
}

static void async_waits(void) {
    start();
    const char *modes[] = {"rr", "rm", "rrr", "rmr", "rrrr"};
    for (size_t i = 0; i < sizeof(modes) / sizeof(*modes); ++i) {
        pear_register(c, modes[i], NULL, modes[i]);
        pear_register_async(c, modes[i], 0, io_resume, NULL);
    }
    io_network();
    io_http_and_files();
    io_shutdown();
    io_rejections();
    io_recording();
    io_owned_effect();
    finish();
}

#undef IO
#undef DONE
