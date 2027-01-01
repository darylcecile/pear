//! Trusted UI-thread extensions. See runtime/ui/pear_gpu.h.
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;

#[repr(C)]
pub struct PearGpuFrame {
    pub backend: u32,
    pub device: *mut c_void,
    pub queue: *mut c_void,
    pub texture: *mut c_void,
    pub width: u32,
    pub height: u32,
    pub time: f32,
}

type Draw = unsafe extern "C" fn(*const PearGpuFrame, *mut c_void) -> i32;

thread_local! {
    static CALLBACKS: RefCell<HashMap<String, (Draw, *mut c_void)>> = RefCell::default();
}

/// Install or replace a renderer. A null callback removes it.
///
/// # Safety
/// `name` must be readable for `length` bytes. The callback and context must
/// remain valid until removed and follow the contract in `pear_gpu.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pear_gpu_register(
    name: *const u8,
    length: usize,
    callback: Option<Draw>,
    context: *mut c_void,
) -> i32 {
    if name.is_null() || length == 0 || length > isize::MAX as usize {
        return 0;
    }
    let Ok(name) = std::str::from_utf8(unsafe { std::slice::from_raw_parts(name, length) }) else {
        return 0;
    };
    CALLBACKS
        .try_with(|callbacks| {
            let mut callbacks = callbacks.borrow_mut();
            if let Some(draw) = callback {
                callbacks.insert(name.to_owned(), (draw, context));
            } else {
                callbacks.remove(name);
            }
            1
        })
        .unwrap_or(0)
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) fn draw(
    name: &str,
    _: &wgpu::Device,
    _: &wgpu::Queue,
    _: &wgpu::Texture,
    _: f32,
) -> Result<(), String> {
    Err(format!(
        "native GPU canvas '{name}' requires macOS Metal or Windows DX12"
    ))
}

#[cfg(any(target_os = "macos", windows))]
pub(crate) fn draw(
    name: &str,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    target: &wgpu::Texture,
    time: f32,
) -> Result<(), String> {
    #[cfg(windows)]
    use wgpu::hal::api::Dx12 as Api;
    #[cfg(target_os = "macos")]
    use wgpu::hal::api::Metal as Api;

    let (callback, context) = CALLBACKS
        .with_borrow(|callbacks| callbacks.get(name).copied())
        .ok_or_else(|| format!("native GPU canvas '{name}' is not registered on this thread"))?;

    // Initialize the texture in wgpu and leave it in RENDER_TARGET state.
    // Otherwise first sampling can clear the native drawing.
    let view = target.create_view(&Default::default());
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("pear native GPU canvas"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    queue.submit([encoder.finish()]);

    let unsupported = || format!("native GPU canvas '{name}' requires a Metal or DX12 device");
    // Keep HAL guards alive across the call. The extension borrows these
    // handles and submits on this queue without changing wgpu's tracked state.
    let device = unsafe { device.as_hal::<Api>() }.ok_or_else(unsupported)?;
    let queue = unsafe { queue.as_hal::<Api>() }.ok_or_else(unsupported)?;
    let texture = unsafe { target.as_hal::<Api>() }.ok_or_else(unsupported)?;
    #[cfg(target_os = "macos")]
    let (backend, device, queue, texture) = (
        1,
        std::ptr::from_ref(&**device.raw_device()).cast_mut().cast(),
        std::ptr::from_ref(queue.as_raw()).cast_mut().cast(),
        std::ptr::from_ref(texture.raw_handle()).cast_mut().cast(),
    );
    #[cfg(windows)]
    let (backend, device, queue, texture) = {
        use windows_core::Interface;
        (
            2,
            device.raw_device().as_raw(),
            queue.as_raw().as_raw(),
            unsafe { texture.raw_resource() }.as_raw(),
        )
    };
    let frame = PearGpuFrame {
        backend,
        device,
        queue,
        texture,
        width: target.width(),
        height: target.height(),
        time,
    };
    let status = unsafe { callback(&frame, context) };
    if status != 0 {
        return Err(format!(
            "native GPU canvas '{name}' failed with status {status}"
        ));
    }
    Ok(())
}

#[test]
fn registered_canvas_receives_native_frame_on_supported_backends() {
    unsafe extern "C" fn inspect(frame: *const PearGpuFrame, context: *mut c_void) -> i32 {
        let frame = unsafe { &*frame };
        let observed = unsafe { &mut *context.cast::<bool>() };
        *observed = !frame.device.is_null()
            && !frame.queue.is_null()
            && !frame.texture.is_null()
            && (frame.width, frame.height, frame.time) == (8, 4, 1.25)
            && ((cfg!(windows) && frame.backend == 2)
                || (cfg!(target_os = "macos") && frame.backend == 1));
        0
    }

    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    if cfg!(windows) {
        desc.backends = wgpu::Backends::DX12;
    } else if cfg!(target_os = "macos") {
        desc.backends = wgpu::Backends::METAL;
    }
    let instance = wgpu::Instance::new(desc);
    let adapter = match pollster::block_on(instance.request_adapter(&Default::default())) {
        Ok(adapter) => adapter,
        Err(error) => {
            eprintln!("skipped: {error}");
            return;
        }
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: 8,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        texture_binding_view_dimension: None,
        view_formats: &[],
    });
    let mut observed = false;
    let name = "test";
    let context = std::ptr::from_mut(&mut observed).cast();
    unsafe { pear_gpu_register(name.as_ptr(), name.len(), Some(inspect), context) };
    let result = draw(name, &device, &queue, &target, 1.25);
    unsafe { pear_gpu_register(name.as_ptr(), name.len(), None, std::ptr::null_mut()) };
    if cfg!(any(windows, target_os = "macos")) {
        result.unwrap();
        assert!(observed);
    } else {
        assert!(
            result
                .unwrap_err()
                .contains("requires macOS Metal or Windows DX12")
        );
    }
}
