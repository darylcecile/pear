# Native GPU canvases

Use `Painter.native_gpu(name: String, animated: Bool = false)` to draw with a
trusted native extension. The name selects a callback, not a library path.
Pear does not load code from the name. This requires Metal on macOS or DX12 on
Windows. Linux and other GPU backends report an error.

```pear
import std.ui.{ Painter }

view Preview() {
  Canvas(width: 320, height: 180, label: "Preview", draw: fn(mut p: Painter) {
    p.native_gpu("preview", animated: true)
  })
}
```

Link the extension to the same UI host as the application. Include
[`pear_gpu.h`](../runtime/ui/pear_gpu.h). Register on the UI thread before the
first draw. The host copies the UTF-8 name. A second registration replaces the
first on that thread. Unregister before freeing the context or unloading code.
Do not call Pear, re-enter the UI host, or throw exceptions from the callback.

For example, this Objective-C extension clears the canvas to blue:

```objc
#import <Metal/Metal.h>
#include "pear_gpu.h"

static int32_t preview(const PearGpuFrame *frame, void *context) {
    (void)context;
    if (frame->backend != PEAR_GPU_METAL) return 1;
    id<MTLCommandQueue> queue = (__bridge id<MTLCommandQueue>)frame->queue;
    id<MTLCommandBuffer> commands = [queue commandBuffer];
    MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
    pass.colorAttachments[0].texture = (__bridge id<MTLTexture>)frame->texture;
    pass.colorAttachments[0].loadAction = MTLLoadActionClear;
    pass.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 1, 1);
    pass.colorAttachments[0].storeAction = MTLStoreActionStore;
    id<MTLRenderCommandEncoder> encoder = [commands renderCommandEncoderWithDescriptor:pass];
    if (!encoder) return 2;
    [encoder endEncoding];
    [commands commit];
    return 0;
}

int install_preview(void) {
    return pear_gpu_register("preview", sizeof("preview") - 1, preview, NULL);
}

int remove_preview(void) {
    return pear_gpu_register("preview", sizeof("preview") - 1, NULL, NULL);
}
```

## Frame ownership and ordering

The frame gives the actual device, queue and offscreen texture used by the
compositor. All handles are borrowed for the call. Do not release or cache
them. Check the device and pixel dimensions each time. They can change after
device loss or resize. With `animated: true`, `time` is elapsed time in seconds.
Otherwise it is zero. Return zero on success. A nonzero status reports a draw
error.

Pear clears the target to transparent black before the callback. Write RGBA8
unorm pixels with sRGB color and straight alpha. The compositor applies opacity
and premultiplies the color. Submit all work to the supplied queue
before returning. Pear then samples the texture on the same queue. Do not
present it. Keep extension-owned resources alive until the GPU finishes.

On Windows, cast the handles to `ID3D12Device *`, `ID3D12CommandQueue *` and
`ID3D12Resource *`. Create a render target view for the resource. Record a
direct command list and call `ExecuteCommandLists` on the supplied queue.
The texture enters and must leave in `D3D12_RESOURCE_STATE_RENDER_TARGET`.
Use a fence before recycling allocators or releasing resources. If you submit
work and then report an error, wait for completion before returning because
Pear can discard the frame.
