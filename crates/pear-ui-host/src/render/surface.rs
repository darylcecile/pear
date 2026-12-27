//! The window surface: configuration, resize, loss and presentation.
use super::Gpu;
use crate::scene::Scene;
use std::sync::Arc;
use winit::window::Window;

pub(super) struct Surface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    configured: bool,
    /// The last presented frame shows the cached scene, so the same scene needs no new frame.
    shown: bool,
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
            configured: false,
            shown: false,
        })
    }

    fn configure(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(device, &self.config);
        self.configured = true;
        self.shown = false;
    }
}

enum Acquired {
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
        let unchanged = self.frame.matches(scene, width, height);
        let frame = match self.acquire(width, height, unchanged)? {
            Acquired::Frame(frame) => frame,
            Acquired::Skip => return Ok(()),
            Acquired::Retry => {
                window.request_redraw();
                return Ok(());
            }
            Acquired::Lost => {
                // Only the surface is gone: make a new one for the same device, and try once more.
                self.surface = None;
                let surface = Surface::create(&self.instance, window)?;
                self.surface = Some(Surface::new(surface, &self.adapter)?);
                match self.acquire(width, height, false)? {
                    Acquired::Frame(frame) => frame,
                    Acquired::Skip => return Ok(()),
                    Acquired::Retry => {
                        window.request_redraw();
                        return Ok(());
                    }
                    Acquired::Lost => return Err("the window surface was lost".into()),
                }
            }
        };
        let format = self.surface()?.config.format;
        self.prepare(scene, width, height, format.has_srgb_suffix())?;
        let view = frame.texture.create_view(&Default::default());
        let encoder = self.record(&view, format, scene.background);
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        self.surface()?.shown = true;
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
        if !s.configured || resized {
            s.configure(&device, width, height);
        } else if unchanged && s.shown {
            return Ok(Acquired::Skip);
        }
        for _ in 0..2 {
            match s.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(t) => return Ok(Acquired::Frame(t)),
                wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
                    s.configured = false;
                    return Ok(Acquired::Frame(t));
                }
                wgpu::CurrentSurfaceTexture::Occluded => {
                    s.shown = false;
                    return Ok(Acquired::Skip);
                }
                wgpu::CurrentSurfaceTexture::Timeout => {
                    s.shown = false;
                    return Ok(Acquired::Retry);
                }
                wgpu::CurrentSurfaceTexture::Outdated => s.configure(&device, width, height),
                wgpu::CurrentSurfaceTexture::Lost => return Ok(Acquired::Lost),
                wgpu::CurrentSurfaceTexture::Validation => {
                    s.configured = false;
                    return Err("the window surface is not valid".into());
                }
            }
        }
        s.shown = false;
        Ok(Acquired::Retry)
    }
}
