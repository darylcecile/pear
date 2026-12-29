/* Closed-loop HTTP load for the async server comparison.
   Usage: load PORT CLIENTS SLOW DELAY_MS THREADS WARM_MS MEASURE_MS REQUESTS
   SLOW clients send half of each request, wait DELAY_MS, then send the rest.
   REQUESTS > 0 sends that exact number of requests instead of a timed run. */
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <netinet/in.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>
#ifdef __linux__
#include <sys/epoll.h>
#else
#include <sys/event.h>
#endif

enum { EVENTS = 256, REPLY = 512, BUCKETS = 2400, TIMEOUT_MS = 5000 };
enum State { IDLE, CONNECTING, DELAYED, READING };
enum Failure { REFUSED, TIMED_OUT, WRONG, DROPPED, CLIENT, FAILURES };
static const char *const failure_names[FAILURES] = {"refused", "timed_out", "wrong_reply", "dropped", "client_limit"};

typedef struct {
    const char *request, *reply;
    size_t request_size, reply_size;
} Exchange;
typedef struct {
    int fd, slow;
    enum State state;
    size_t received;
    double started, due;
    char reply[REPLY];
} Client;
typedef struct {
    float *items;
    size_t count, capacity;
} Samples;
typedef struct {
    pthread_t thread;
    Client *clients, **delayed;
    size_t count, delay_head, delay_count;
    long quota, started, completed;
    int poller;
    Samples samples[2];
    long failures[FAILURES], late_failures[FAILURES];
    double cpu;
} Worker;

static struct sockaddr_in address;
static double delay_ms, measure_start, measure_end;
static long fixed_requests;
static atomic_long finished;

#define HEADERS(status, size) "HTTP/1.1 " status "\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\nContent-Length: " size "\r\n\r\n"
#define EXCHANGE(path, reply) {"GET " path " HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", reply, sizeof("GET " path " HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n") - 1, sizeof(reply) - 1}
/* Slow and fast clients expect different replies, so a crossed reply is an error. */
static const Exchange exchanges[2] = {
    EXCHANGE("/health", HEADERS("200 OK", "3") "ok\n"),
    EXCHANGE("/ready", HEADERS("200 OK", "6") "ready\n"),
};

static double clock_ms(clockid_t clock) {
    struct timespec now;
    clock_gettime(clock, &now);
    return (double)now.tv_sec * 1e3 + (double)now.tv_nsec / 1e6;
}
static void die(const char *message) { perror(message); exit(2); }

#ifdef __linux__
static int poller_open(void) { return epoll_create1(0); }
static int watch(Worker *w, Client *c, int writing) {
    struct epoll_event event = {.events = (writing ? EPOLLOUT : EPOLLIN) | EPOLLONESHOT, .data.ptr = c};
    return epoll_ctl(w->poller, writing ? EPOLL_CTL_ADD : EPOLL_CTL_MOD, c->fd, &event);
}
static int ready(Worker *w, Client **clients, int timeout) {
    struct epoll_event events[EVENTS];
    int count = epoll_wait(w->poller, events, EVENTS, timeout);
    for (int i = 0; i < count; ++i) clients[i] = events[i].data.ptr;
    return count;
}
#else
static int poller_open(void) { return kqueue(); }
static int watch(Worker *w, Client *c, int writing) {
    struct kevent event;
    EV_SET(&event, c->fd, writing ? EVFILT_WRITE : EVFILT_READ, EV_ADD | EV_ONESHOT, 0, 0, c);
    return kevent(w->poller, &event, 1, NULL, 0, NULL);
}
static int ready(Worker *w, Client **clients, int timeout) {
    struct kevent events[EVENTS];
    struct timespec wait = {timeout / 1000, (long)(timeout % 1000) * 1000000};
    int count = kevent(w->poller, NULL, 0, events, EVENTS, &wait);
    for (int i = 0; i < count; ++i) clients[i] = events[i].udata;
    return count;
}
#endif

static void record(Samples *samples, double value) {
    if (samples->count == samples->capacity) {
        samples->capacity = samples->capacity ? samples->capacity * 2 : 65536;
        samples->items = realloc(samples->items, samples->capacity * sizeof(float));
        if (!samples->items) die("samples");
    }
    samples->items[samples->count++] = (float)value;
}
/* A reset frees the local port at once. A normal close would exhaust them. */
static void disconnect(Client *c) {
    struct linger reset = {1, 0};
    setsockopt(c->fd, SOL_SOCKET, SO_LINGER, &reset, sizeof(reset));
    close(c->fd);
    c->fd = -1; c->state = IDLE;
}
static void finish(Worker *w, Client *c, int failure) {
    double now = clock_ms(CLOCK_MONOTONIC);
    int counted = fixed_requests || (now >= measure_start && now < measure_end);
    if (c->fd >= 0) disconnect(c);
    c->state = IDLE;
    ++w->completed; atomic_fetch_add(&finished, 1);
    if (failure >= 0) ++*(counted ? &w->failures[failure] : &w->late_failures[failure]);
    else if (counted) record(&w->samples[c->slow], now - c->started - (c->slow ? delay_ms : 0));
}
static void start(Worker *w, Client *c) {
    ++w->started;
    c->received = 0; c->started = clock_ms(CLOCK_MONOTONIC); c->state = CONNECTING;
    c->fd = socket(AF_INET, SOCK_STREAM, 0);
    if (c->fd < 0 || fcntl(c->fd, F_SETFL, O_NONBLOCK)) { finish(w, c, CLIENT); return; }
    if (connect(c->fd, (struct sockaddr *)&address, sizeof(address)) && errno != EINPROGRESS) {
        finish(w, c, errno == ECONNREFUSED ? REFUSED : CLIENT); return;
    }
    if (watch(w, c, 1)) finish(w, c, CLIENT);
}
static int transmit(Client *c, size_t from, size_t to) {
    ssize_t size = (ssize_t)(to - from);
    return send(c->fd, exchanges[c->slow].request + from, (size_t)size, 0) == size;
}
static void connected(Worker *w, Client *c) {
    int error = 0; socklen_t length = sizeof(error);
    getsockopt(c->fd, SOL_SOCKET, SO_ERROR, &error, &length);
    if (error) { finish(w, c, error == ECONNREFUSED ? REFUSED : DROPPED); return; }
    size_t size = exchanges[c->slow].request_size;
    if (!transmit(c, 0, c->slow ? size / 2 : size)) { finish(w, c, DROPPED); return; }
    if (!c->slow) {
        c->state = READING;
        if (watch(w, c, 0)) finish(w, c, CLIENT);
        return;
    }
    c->state = DELAYED; c->due = clock_ms(CLOCK_MONOTONIC) + delay_ms;
    w->delayed[(w->delay_head + w->delay_count++) % w->count] = c;
}
static void receive(Worker *w, Client *c) {
    const Exchange *exchange = &exchanges[c->slow];
    ssize_t size = recv(c->fd, c->reply + c->received, REPLY - c->received, 0);
    if (size <= 0) { finish(w, c, DROPPED); return; }
    c->received += (size_t)size;
    if (c->received > exchange->reply_size || memcmp(c->reply, exchange->reply, c->received)) finish(w, c, WRONG);
    else if (c->received == exchange->reply_size) finish(w, c, -1);
    else if (watch(w, c, 0)) finish(w, c, CLIENT);
}
static void send_delayed(Worker *w) {
    double now = clock_ms(CLOCK_MONOTONIC);
    while (w->delay_count && w->delayed[w->delay_head]->due <= now) {
        Client *c = w->delayed[w->delay_head];
        w->delay_head = (w->delay_head + 1) % w->count; --w->delay_count;
        size_t size = exchanges[c->slow].request_size;
        c->state = READING;
        if (!transmit(c, size / 2, size)) finish(w, c, DROPPED);
        else if (watch(w, c, 0)) finish(w, c, CLIENT);
    }
}
static void expire(Worker *w) {
    double limit = clock_ms(CLOCK_MONOTONIC) - TIMEOUT_MS;
    for (size_t i = 0; i < w->count; ++i) {
        Client *c = &w->clients[i];
        if ((c->state == CONNECTING || c->state == READING) && c->started < limit) finish(w, c, TIMED_OUT);
    }
}
static int may_start(const Worker *w) {
    return fixed_requests ? w->started < w->quota : clock_ms(CLOCK_MONOTONIC) < measure_end;
}
static size_t refill(Worker *w) {
    size_t active = 0;
    for (size_t i = 0; i < w->count; ++i) {
        if (w->clients[i].state == IDLE && may_start(w)) start(w, &w->clients[i]);
        active += w->clients[i].state != IDLE;
    }
    return active;
}
static int next_timeout(const Worker *w) {
    if (!w->delay_count) return 100;
    double left = w->delayed[w->delay_head]->due - clock_ms(CLOCK_MONOTONIC);
    return left <= 0 ? 0 : left > 100 ? 100 : (int)ceil(left);
}
static void *run(void *pointer) {
    Worker *w = pointer;
    Client *clients[EVENTS];
    double before = -1, last_check = 0;
    while (refill(w) || may_start(w)) {
        int count = ready(w, clients, next_timeout(w));
        if (count < 0 && errno != EINTR) die("event wait");
        for (int i = 0; i < count; ++i) (clients[i]->state == CONNECTING ? connected : receive)(w, clients[i]);
        send_delayed(w);
        double now = clock_ms(CLOCK_MONOTONIC);
        if (now - last_check >= 100) { expire(w); last_check = now; }
        if (before < 0 && now >= measure_start) before = clock_ms(CLOCK_THREAD_CPUTIME_ID);
        if (now < measure_end || fixed_requests) w->cpu = clock_ms(CLOCK_THREAD_CPUTIME_ID) - (before < 0 ? 0 : before);
    }
    return NULL;
}

static int ascending(const void *a, const void *b) {
    float x = *(const float *)a, y = *(const float *)b;
    return (x > y) - (x < y);
}
static double percentile(const Samples *s, double fraction) {
    size_t rank = (size_t)ceil(fraction * (double)s->count);
    return s->items[rank ? rank - 1 : 0];
}
/* Buckets grow by 1%. The first starts at 1 microsecond. */
static void print_histogram(const Samples *s) {
    long buckets[BUCKETS] = {0};
    for (size_t i = 0; i < s->count; ++i) {
        double index = log(s->items[i] < 1e-3 ? 1 : s->items[i] * 1e3) / log(1.01);
        ++buckets[index >= BUCKETS ? BUCKETS - 1 : (int)index];
    }
    printf(",\"histogram\":{");
    const char *comma = "";
    for (int i = 0; i < BUCKETS; ++i) if (buckets[i]) { printf("%s\"%d\":%ld", comma, i, buckets[i]); comma = ","; }
    printf("}");
}
static void print_samples(const char *name, Samples *s) {
    printf(",\"%s\":{\"count\":%zu", name, s->count);
    if (s->count) {
        qsort(s->items, s->count, sizeof(float), ascending);
        printf(",\"p50_ms\":%.4f,\"p99_ms\":%.4f,\"max_ms\":%.4f", percentile(s, .5), percentile(s, .99), percentile(s, 1));
        print_histogram(s);
    }
    printf("}");
}
static void append(Samples *all, const Samples *part) {
    for (size_t i = 0; i < part->count; ++i) record(all, part->items[i]);
}
static void report(Worker *workers, size_t threads, double elapsed) {
    Samples all = {0}, kinds[2] = {{0}, {0}};
    double cpu = 0;
    for (size_t i = 0; i < threads; ++i) {
        for (int kind = 0; kind < 2; ++kind) { append(&kinds[kind], &workers[i].samples[kind]); append(&all, &workers[i].samples[kind]); }
        if (workers[i].cpu > cpu) cpu = workers[i].cpu;
    }
    printf("{\"elapsed_ms\":%.3f,\"busiest_client_cpu\":%.4f,\"requests_per_second\":%.3f", elapsed, cpu / elapsed, (double)all.count / elapsed * 1e3);
    printf(",\"errors\":{");
    for (int kind = 0; kind < FAILURES; ++kind) {
        long count = 0;
        for (size_t i = 0; i < threads; ++i) count += workers[i].failures[kind] + workers[i].late_failures[kind];
        printf("%s\"%s\":%ld", kind ? "," : "", failure_names[kind], count);
    }
    printf("}");
    print_samples("all", &all); print_samples("fast", &kinds[0]); print_samples("slow", &kinds[1]);
    printf("}\n");
}

static void prepare(Worker *w, size_t index, size_t threads, size_t clients, size_t slow) {
    w->count = clients / threads + (index < clients % threads);
    w->quota = fixed_requests / (long)threads + ((long)index < fixed_requests % (long)threads);
    w->clients = calloc(w->count, sizeof(Client)); w->delayed = calloc(w->count, sizeof(Client *));
    w->poller = poller_open();
    if (!w->clients || !w->delayed || w->poller < 0) die("client");
    size_t slow_here = slow / threads + (index < slow % threads);
    for (size_t i = 0; i < w->count; ++i) { w->clients[i].fd = -1; w->clients[i].slow = i < slow_here; }
}
/* Report progress so that the driver can match memory to completed requests. */
static void watch_progress(void) {
    if (!fixed_requests) return;
    struct timespec pause = {0, 5000000};
    for (long step = 1; step <= 20; ++step) {
        while (atomic_load(&finished) < fixed_requests * step / 20) nanosleep(&pause, NULL);
        printf("finished %ld\n", atomic_load(&finished)); fflush(stdout);
    }
}
int main(int argc, char **argv) {
    if (argc != 9) { fprintf(stderr, "usage: load PORT CLIENTS SLOW DELAY_MS THREADS WARM_MS MEASURE_MS REQUESTS\n"); return 2; }
    long value[9];
    for (int i = 1; i < 9; ++i) value[i] = strtol(argv[i], NULL, 10);
    size_t clients = (size_t)value[2], slow = (size_t)value[3], threads = (size_t)value[5];
    if (!threads || clients < threads || slow > clients) { fprintf(stderr, "invalid client count\n"); return 2; }
    address = (struct sockaddr_in){.sin_family = AF_INET, .sin_port = htons((uint16_t)value[1]), .sin_addr.s_addr = htonl(INADDR_LOOPBACK)};
    delay_ms = (double)value[4]; fixed_requests = value[8];
    signal(SIGPIPE, SIG_IGN);
    double now = clock_ms(CLOCK_MONOTONIC);
    measure_start = fixed_requests ? now : now + (double)value[6];
    measure_end = fixed_requests ? INFINITY : measure_start + (double)value[7];
    Worker *workers = calloc(threads, sizeof(*workers));
    if (!workers) die("threads");
    for (size_t i = 0; i < threads; ++i) {
        prepare(&workers[i], i, threads, clients, slow);
        if (pthread_create(&workers[i].thread, NULL, run, &workers[i])) die("thread");
    }
    watch_progress();
    for (size_t i = 0; i < threads; ++i) pthread_join(workers[i].thread, NULL);
    report(workers, threads, fixed_requests ? clock_ms(CLOCK_MONOTONIC) - now : (double)value[7]);
    return 0;
}
