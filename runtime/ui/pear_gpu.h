/* Trusted native renderers for Painter.native_gpu. See docs/native-gpu.md. */
#ifndef PEAR_GPU_H
#define PEAR_GPU_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

enum { PEAR_GPU_METAL = 1, PEAR_GPU_DX12 = 2 };

/* Borrowed for this call only. Cleared RGBA8Unorm, sRGB color, straight alpha. */
typedef struct {
    uint32_t backend;
    void *device;  /* id<MTLDevice>       or ID3D12Device * */
    void *queue;   /* id<MTLCommandQueue> or ID3D12CommandQueue * */
    void *texture; /* id<MTLTexture>      or ID3D12Resource * */
    uint32_t width, height; /* pixels */
    float time; /* seconds */
} PearGpuFrame;

/* Submit on frame->queue before returning. Leave DX12 in RENDER_TARGET state.
 * Return zero on success. Do not re-enter Pear or unwind across the ABI. */
typedef int32_t (*PearGpuDraw)(const PearGpuFrame *frame, void *context);

/* Register or replace on the UI thread. NULL draw removes the registration.
 * Copies length bytes of nonempty UTF-8. Returns 1 on success, 0 on error.
 * The caller owns context and keeps it and draw valid until removal. */
int32_t pear_gpu_register(const char *name, size_t length, PearGpuDraw draw, void *context);

#ifdef __cplusplus
}
#endif
#endif
