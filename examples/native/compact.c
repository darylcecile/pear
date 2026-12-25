#include "pear_native.h"
#include <jv.h>
#include <limits.h>
#include <string.h>

int pear_native_v1(const char *operation, const uint8_t *input, size_t size,
                   PearNativeReply reply, void *context) {
    if (strcmp(operation, "compact") || size > INT_MAX) return 1;
    jv value = jv_parse_sized((const char *)input, (int)size);
    if (!jv_is_valid(value)) {
        jv_free(value);
        return 2;
    }
    jv text = jv_dump_string(value, 0);
    int length = jv_string_length_bytes(jv_copy(text));
    reply(context, (const uint8_t *)jv_string_value(text), (size_t)length);
    jv_free(text);
    return 0;
}
