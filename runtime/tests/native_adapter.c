#include "../pear_native.h"
#include <string.h>

int pear_native_v1(const char *operation, const uint8_t *input, size_t size,
                   PearNativeReply reply, void *context) {
    if (!strcmp(operation, "after_colon")) {
        const uint8_t *colon = memchr(input, ':', size);
        if (!colon) return 7;
        reply(context, colon + 1, size - (size_t)(colon + 1 - input));
    } else if (!strcmp(operation, "twice")) {
        reply(context, input, size);
        reply(context, input, size);
    } else if (!strcmp(operation, "oversize")) {
        reply(context, input, PEAR_NATIVE_MAX_REPLY + 1);
    }
    return 0;
}
