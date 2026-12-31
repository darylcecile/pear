// Link to the same DLL as the C runtime, and inspect the borrowed DX12 objects.
#include "pear_gpu.h"
#include "pear_ui.h"
#include <d3d12.h>
#include <assert.h>
#include <stdio.h>

static int32_t inspect(const PearGpuFrame *frame, void *context) {
    assert(frame->backend == PEAR_GPU_DX12);
    auto device = static_cast<ID3D12Device *>(frame->device);
    auto queue = static_cast<ID3D12CommandQueue *>(frame->queue);
    auto texture = static_cast<ID3D12Resource *>(frame->texture);
    assert(device && queue && texture);
    assert(SUCCEEDED(device->GetDeviceRemovedReason()));
    assert(queue->GetDesc().Type == D3D12_COMMAND_LIST_TYPE_DIRECT);
    auto desc = texture->GetDesc();
    assert(desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D);
    assert(desc.Format == DXGI_FORMAT_R8G8B8A8_UNORM);
    assert(desc.Flags & D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
    assert(desc.Width == frame->width && desc.Height == frame->height);
    *static_cast<bool *>(context) = true;
    return 0;
}

int main() {
    bool called = false;
    PearUiText name = {"dx12", 4};
    assert(pear_gpu_register(name.data, name.length, inspect, &called));
    PearUi *ui = pear_ui_open(name, 128, 96, PEAR_UI_HEADLESS);
    assert(ui && pear_ui_next(ui) == 1 && pear_ui_pass(ui) == PEAR_UI_BUILD);
    PearUiStyle style = {};
    style.set = PEAR_UI_SET_WIDTH | PEAR_UI_SET_HEIGHT;
    style.width = 80;
    style.height = 64;
    PearUiNode node = {};
    node.kind = PEAR_UI_CANVAS;
    node.style = &style;
    auto id = pear_ui_node(ui, 1, &node);
    PearUiPaint paint = {};
    paint.kind = PEAR_UI_GPU_NATIVE;
    paint.text = name;
    assert(id && pear_ui_paint(ui, id, &paint, 1) == 1);
    assert(pear_ui_pass(ui) == PEAR_UI_DONE);
    if (pear_ui_screenshot(ui, {"dx12.png", 8}) != 1) {
        auto error = pear_ui_error(ui);
        fprintf(stderr, "%.*s\n", static_cast<int>(error.length), error.data);
        return 1;
    }
    assert(called);
    pear_ui_close(ui);
    assert(pear_gpu_register(name.data, name.length, nullptr, nullptr));
}
