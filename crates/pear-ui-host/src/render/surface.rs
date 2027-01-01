//! The window surface: configuration, resize, loss and presentation.
use super::Gpu;
use crate::scene::Scene;
use std::sync::Arc;
use winit::window::Window;

pub(super) struct Surface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    state: State,
}

#[cfg(all(feature = "native-check", target_os = "linux"))]
impl super::Renderer {
    pub(crate) fn presented(&self) -> bool {
        let gpu = self.gpu.as_ref().unwrap();
        !gpu.lost.load(super::Ordering::Relaxed) && gpu.surface.as_ref().unwrap().state.shown
    }

    pub(crate) fn destroy_device(&self) {
        let gpu = self.gpu.as_ref().unwrap();
        let info = gpu.adapter.get_info();
        assert_eq!(info.device_type, wgpu::DeviceType::Cpu);
        println!("linux: presented on {:?} ({})", info.backend, info.name);
        gpu.device.destroy();
        // wgpu delivers the lost callback after the last submission completes.
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(std::time::Duration::from_secs(10)),
            })
            .unwrap();
        assert!(gpu.lost.load(super::Ordering::Relaxed));
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct State {
    pub configured: bool,
    /// The last presented frame shows the cached scene, so the same scene needs no new frame.
    pub shown: bool,
}

impl Surface {
    pub fn create(
        instance: &wgpu::Instance,
        window: &Arc<Window>,
    ) -> Result<wgpu::Surface<'static>, String> {
        instance
            .create_surface(window.clone())
            .map_err(|e| format!("cannot draw in the window: {e}"))
    }

    pub fn new(surface: wgpu::Surface<'static>, adapter: &wgpu::Adapter) -> Result<Self, String> {
        let caps = surface.get_capabilities(adapter);
        let unsupported = "the window cannot show this graphics device's images";
        // Blending happens in sRGB space, so a target that stores values as they are is preferred.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.has_srgb_suffix())
            .or_else(|| caps.formats.first().copied())
            .ok_or(unsupported)?;
        let mut config = surface
            .get_default_config(adapter, 1, 1)
            .ok_or(unsupported)?;
        config.format = format;
        if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            config.alpha_mode = wgpu::CompositeAlphaMode::Opaque;
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        config.desired_maximum_frame_latency = 1;
        config.view_formats.clear();
        Ok(Self {
            surface,
            config,
            state: State::default(),
        })
    }

    fn configure(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(device, &self.config);
        self.state = State {
            configured: true,
            shown: false,
        };
    }
}

impl State {
    /// What the answer of the system to a request for a frame means. A frame counts as shown
    /// only after it was presented.
    pub fn judge(&mut self, texture: wgpu::CurrentSurfaceTexture) -> Result<Acquired, String> {
        self.shown = false;
        match texture {
            wgpu::CurrentSurfaceTexture::Success(t) => Ok(Acquired::Frame(t)),
            wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
                self.configured = false;
                Ok(Acquired::Frame(t))
            }
            wgpu::CurrentSurfaceTexture::Occluded => Ok(Acquired::Skip),
            wgpu::CurrentSurfaceTexture::Timeout => Ok(Acquired::Retry),
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.configured = false;
                Ok(Acquired::Retry)
            }
            wgpu::CurrentSurfaceTexture::Lost => Ok(Acquired::Lost),
            wgpu::CurrentSurfaceTexture::Validation => {
                self.configured = false;
                Err("the window surface is not valid".into())
            }
        }
    }
}

pub(super) enum Acquired {
    Frame(wgpu::SurfaceTexture),
    Skip,
    /// Nothing to draw into yet; ask the window for another frame.
    Retry,
    Lost,
}

impl Gpu {
    /// Draws `scene` into the window. Returns without drawing when the window already shows it.
    pub(super) fn present(
        &mut self,
        window: &Arc<Window>,
        scene: &Scene,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        let unchanged = !scene.animated() && self.frame.matches(scene, width, height);
        let mut acquired = self.acquire(width, height, unchanged)?;
        if let Acquired::Lost = acquired {
            // Only the surface is gone: make a new one for the same device, and try once more.
            self.surface = None;
            let surface = Surface::create(&self.instance, window)?;
            self.surface = Some(Surface::new(surface, &self.adapter)?);
            acquired = self.acquire(width, height, false)?;
        }
        let frame = match acquired {
            Acquired::Frame(frame) => frame,
            Acquired::Skip => return Ok(()),
            Acquired::Retry => {
                window.request_redraw();
                return Ok(());
            }
            Acquired::Lost => return Err("the window surface was lost".into()),
        };
        let format = self.surface()?.config.format;
        self.prepare(scene, width, height, format)?;
        let view = frame.texture.create_view(&Default::default());
        let encoder = self.record(&view, format, scene.background);
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        self.surface()?.state.shown = true;
        Ok(())
    }

    fn surface(&mut self) -> Result<&mut Surface, String> {
        self.surface
            .as_mut()
            .ok_or_else(|| "the renderer has no window".into())
    }

    fn acquire(&mut self, width: u32, height: u32, unchanged: bool) -> Result<Acquired, String> {
        let device = self.device.clone();
        let s = self.surface()?;
        let resized = s.config.width != width || s.config.height != height;
        if !s.state.configured || resized {
            s.configure(&device, width, height);
        } else if unchanged && s.state.shown {
            return Ok(Acquired::Skip);
        }
        let mut texture = s.surface.get_current_texture();
        if let wgpu::CurrentSurfaceTexture::Outdated = texture {
            s.configure(&device, width, height);
            texture = s.surface.get_current_texture();
        }
        s.state.judge(texture)
    }
}
