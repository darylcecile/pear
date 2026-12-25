#ifndef PEAR_NATIVE_H
#define PEAR_NATIVE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Borrow arguments only for the duration of this synchronous call. On success,
 * call reply once on the calling thread, then return 0. Pear copies the data
 * before reply returns. A nonzero return reports an adapter error. */
#define PEAR_NATIVE_MAX_REPLY (16u * 1024 * 1024)
typedef void (*PearNativeReply)(void *context, const uint8_t *data, size_t size);
typedef int PearNativeCall(const char *operation, const uint8_t *input, size_t size,
                           PearNativeReply reply, void *context);
PearNativeCall pear_native_v1;

#ifdef __cplusplus
}
#endif
#endif
