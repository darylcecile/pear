/* Hold the lookup of "held.invalid" until the driver closes a named pipe.
 * Load this library only into the program under test. */
#define _GNU_SOURCE
#include <fcntl.h>
#include <netdb.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#if defined(__APPLE__)
#define real_lookup getaddrinfo
#else
#include <dlfcn.h>
static int real_lookup(const char *host, const char *service, const struct addrinfo *hints,
                       struct addrinfo **result) {
    int (*next)(const char *, const char *, const struct addrinfo *, struct addrinfo **) =
        dlsym(RTLD_NEXT, "getaddrinfo");
    return next ? next(host, service, hints, result) : EAI_SYSTEM;
}
#endif

static void hold(void) {
    const char *path = getenv("PEAR_TEST_NAME_GATE");
    int gate = path ? open(path, O_RDONLY) : -1;
    char byte;
    if (gate < 0) return;
    while (read(gate, &byte, 1) > 0) {}
    close(gate);
}

#if defined(__APPLE__)
static int held_lookup(const char *host, const char *service, const struct addrinfo *hints,
                       struct addrinfo **result) {
#else
int getaddrinfo(const char *host, const char *service, const struct addrinfo *hints,
                struct addrinfo **result) {
#endif
    if (!host || strcmp(host, "held.invalid")) return real_lookup(host, service, hints, result);
    hold();
    return real_lookup("127.0.0.1", service, hints, result);
}

#if defined(__APPLE__)
__attribute__((used, section("__DATA,__interpose"))) static const struct {
    const void *replacement, *original;
} interpose = {(const void *)held_lookup, (const void *)getaddrinfo};
#endif
