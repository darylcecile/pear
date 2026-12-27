//! The native event pump and its deterministic, display-free counterpart.
#![forbid(unsafe_code)]

use crate::a11y;
use crate::model::{Event, EventKind, Frame, Id, Input, Key};
use crate::render::Renderer;
use crate::scene::Scene;
use crate::session::{MAX_TEXT, Result};
use crate::tree::Tree;
use mundy::{Interest, Preferences};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs::File;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as LogicalKey, ModifiersState, NamedKey};
use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
use winit::window::{Theme, Window as OsWindow, WindowId};

#[derive(Debug)]
enum UserEvent {
    Access(accesskit_winit::Event),
    Preferences(WindowId, Preferences),
    #[cfg(feature = "native-check")]
    ProbeWake(WindowId),
    #[cfg(feature = "native-check")]
    Probe(WindowId, Probe),
}

#[cfg(feature = "native-check")]
#[derive(Debug)]
enum Probe {
    Resize(f64, f64),
    Minimized(bool),
    Close,
}

impl From<accesskit_winit::Event> for UserEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::Access(event)
    }
}

// Winit permits one event loop per process. Park it on the opening
// thread so a subsequent run can create a new window after close.
thread_local! {
    static PARKED: RefCell<Option<EventLoop<UserEvent>>> = const { RefCell::new(None) };
}

struct Native {
    events: Option<EventLoop<UserEvent>>,
    proxy: EventLoopProxy<UserEvent>,
    title: String,
    size: LogicalSize<f32>,
    display: Option<Display>,
    modifiers: ModifiersState,
    clipboard: Option<arboard::Clipboard>,
    error: Option<String>,
    closed: bool,
    occluded: bool,
    redraw_requested: bool,
    frames: u64,
    #[cfg(feature = "native-check")]
    accessibility_updates: u64,
    #[cfg(feature = "native-check")]
    inputs: u64,
}

struct Display {
    _preferences: mundy::Subscription,
    adapter: accesskit_winit::Adapter,
    renderer: Renderer,
    window: Arc<OsWindow>,
}

impl Drop for Native {
    fn drop(&mut self) {
        self.display.take();
        if let Some(events) = self.events.take() {
            let _ = PARKED.try_with(|slot| slot.replace(Some(events)));
        }
    }
}

#[derive(Default)]
enum Composition {
    #[default]
    Idle,
    /// WM_IME_STARTCOMPOSITION until the result or end. None if the field lost focus.
    Windows(Option<Id>),
    Preview(Id),
    DiscardCommit,
}

pub(crate) struct Window {
    pub tree: Tree,
    native: Option<Box<Native>>,
    events: VecDeque<Event>,
    event_bytes: usize,
    composition: Composition,
    start: Instant,
    wake: Option<Instant>,
    dirty: bool,
    redraw: bool,
    rebuild: bool,
    last: Option<Scene>,
    offscreen: Option<Renderer>,
    clipboard: String,
}

fn validate_size(width: f32, height: f32, scale: f32) -> Result<()> {
    if ![width, height].iter().all(|n| (1.0..=16_384.).contains(n))
        || !(0.25..=16.).contains(&scale)
        || width * height * scale * scale > 33_554_432.
    {
        return Err("invalid UI window dimensions or scale".into());
    }
    Ok(())
}

impl Window {
    pub fn new(title: String, width: f32, height: f32, headless: bool) -> Result<Self> {
        validate_size(width, height, 1.)?;
        let mut state = Self {
            tree: Tree::new(width, height, 1.),
            native: None,
            events: VecDeque::new(),
            event_bytes: 0,
            composition: Composition::Idle,
            start: Instant::now(),
            wake: None,
            dirty: false,
            redraw: false,
            rebuild: true,
            last: None,
            offscreen: None,
            clipboard: String::new(),
        };
        if headless {
            state.tree.input(Input::ReduceMotion(true));
        } else {
            #[cfg(target_os = "macos")]
            if objc2::MainThreadMarker::new().is_none() {
                return Err("native UI windows must open on the main thread".into());
            }
            #[cfg(target_os = "linux")]
            if !crate::abi::is_main_thread() {
                return Err("native UI windows must open on the main thread".into());
            }
            let events = match PARKED.with(RefCell::take) {
                Some(events) => events,
                None => EventLoop::with_user_event()
                    .build()
                    .map_err(|e| format!("cannot open UI event loop: {e}"))?,
            };
            events.set_control_flow(ControlFlow::Wait);
            state.native = Some(Box::new(Native {
                proxy: events.create_proxy(),
                events: Some(events),
                title,
                size: LogicalSize::new(width, height),
                display: None,
                modifiers: ModifiersState::default(),
                clipboard: None,
                error: None,
                closed: false,
                occluded: false,
                redraw_requested: false,
                frames: 0,
                #[cfg(feature = "native-check")]
                accessibility_updates: 0,
                #[cfg(feature = "native-check")]
                inputs: 0,
            }));
            state.pump(Some(Duration::ZERO))?;
            if state.display().is_none() {
                return Err("window system did not create a UI window".into());
            }
        }
        Ok(state)
    }

    fn display(&self) -> Option<&Display> {
        self.native.as_ref()?.display.as_ref()
    }

    fn clipboard(&mut self) -> Result<&mut arboard::Clipboard> {
        let native = self
            .native
            .as_mut()
            .ok_or("headless windows use a private clipboard")?;
        if native.clipboard.is_none() {
            native.clipboard = Some(
                arboard::Clipboard::new().map_err(|e| format!("cannot open UI clipboard: {e}"))?,
            );
        }
        Ok(native.clipboard.as_mut().unwrap())
    }

    pub fn input(&mut self, mut input: Input) -> Result<()> {
        if matches!(self.composition, Composition::DiscardCommit) {
            self.composition = Composition::Idle;
        }
        #[cfg(feature = "native-check")]
        if let Some(native) = &mut self.native {
            native.inputs += 1;
        }
        match input {
            Input::Resize {
                width,
                height,
                scale,
            } => validate_size(width, height, scale)?,
            Input::SetValue(_, value) if !value.is_finite() => {
                return Err("UI input values must be finite".into());
            }
            Input::Key {
                key: Key::Paste, ..
            } => {
                let text = if self.native.is_none() {
                    self.clipboard.clone()
                } else {
                    match self.clipboard()?.get_text() {
                        Ok(text) => text,
                        Err(arboard::Error::ContentNotAvailable) => return Ok(()),
                        Err(error) => return Err(format!("cannot read UI clipboard: {error}")),
                    }
                };
                input = Input::Text(text);
            }
            _ => {}
        }
        if let Input::Text(s) | Input::Compose(Some(s)) | Input::SetText(_, s) = &input
            && s.len() > MAX_TEXT
        {
            return Err("UI text input exceeds 1 MiB".into());
        }
        for event in self.tree.input(input) {
            self.enqueue(event)?;
        }
        self.check_ime_focus();
        if let Some(text) = self.tree.take_copied() {
            if self.native.is_none() {
                self.clipboard = text;
            } else {
                self.clipboard()?
                    .set_text(text)
                    .map_err(|e| format!("cannot write UI clipboard: {e}"))?;
            }
        }
        self.dirty = true;
        self.request_redraw();
        Ok(())
    }

    pub fn enqueue(&mut self, event: Event) -> Result<()> {
        let bytes = match &event.kind {
            EventKind::Text(text) => text.len(),
            _ => 0,
        };
        if self.events.len() >= 4096 || self.event_bytes + bytes > 16 << 20 {
            return Err("UI event queue is full".into());
        }
        if matches!(event.kind, EventKind::Text(_))
            && let Some(pending) = self.tree.pending_edits(event.node)
        {
            *pending += 1;
        }
        self.event_bytes += bytes;
        self.events.push_back(event);
        Ok(())
    }

    pub fn pop_event(&mut self) -> Option<Event> {
        let event = self.events.pop_front()?;
        if let EventKind::Text(text) = &event.kind {
            self.event_bytes -= text.len();
            if let Some(pending) = self.tree.pending_edits(event.node) {
                *pending -= 1;
            }
        }
        Some(event)
    }

    pub fn commit(&mut self, frame: Frame) -> Result<()> {
        self.tree.commit(frame);
        self.check_ime_focus();
        self.rebuild = false;
        self.dirty = true;
        self.tick()?;
        if self.redraw {
            self.request_redraw();
            if self.native.is_some() {
                self.pump(Some(Duration::ZERO))?;
            }
        }
        Ok(())
    }

    pub fn scene(&self) -> Option<&Scene> {
        self.last.as_ref()
    }

    fn request_redraw(&mut self) {
        if let Some(native) = &mut self.native
            && !native.occluded
            && !native.redraw_requested
            && let Some(display) = &native.display
        {
            native.redraw_requested = true;
            display.window.request_redraw();
        }
    }

    fn accessibility(&mut self) {
        let Some(native) = &mut self.native else {
            return;
        };
        let Some(display) = &mut native.display else {
            return;
        };
        display.adapter.update_if_active(|| {
            #[cfg(feature = "native-check")]
            {
                native.accessibility_updates += 1;
            }
            a11y::update(
                &self.tree.accessible(),
                &native.title,
                display.window.scale_factor() as f32,
            )
            .expect("active accessibility adapter requires a tree")
        });
    }

    fn tick(&mut self) -> Result<()> {
        let now = Instant::now();
        let elapsed = if self.native.is_some() {
            now.duration_since(self.start)
        } else {
            Duration::ZERO
        };
        let tick = self.tree.tick(elapsed);
        self.wake = tick.wake.and_then(|delay| now.checked_add(delay));
        self.rebuild |= tick.rebuild;
        if let Some(display) = self.native.as_mut().and_then(|n| n.display.as_mut()) {
            if let Some(rect) = self.tree.caret() {
                display.window.set_ime_cursor_area(
                    LogicalPosition::new(rect.x, rect.y),
                    LogicalSize::new(rect.w.max(1.), rect.h.max(1.)),
                );
            }
            if self.dirty {
                self.accessibility();
            }
        }
        if tick.scene.is_some() {
            self.last = tick.scene;
            self.redraw = true;
        }
        if self.native.as_ref().is_some_and(|n| n.occluded) {
            self.wake = None;
        }
        self.dirty = false;
        Ok(())
    }

    fn draw(&mut self) -> Result<()> {
        let requested = self.native.as_mut().unwrap().redraw_requested;
        self.native.as_mut().unwrap().redraw_requested = false;
        if self.dirty || self.wake.is_some_and(|t| t <= Instant::now()) {
            self.tick()?;
        }
        let native = self.native.as_mut().unwrap();
        if native.occluded || (!self.redraw && requested) {
            return Ok(());
        }
        if let Some(scene) = &self.last {
            let display = native.display.as_mut().unwrap();
            display.window.pre_present_notify();
            display.renderer.draw(scene)?;
            native.frames += 1;
            self.redraw = false;
        }
        Ok(())
    }

    pub fn screenshot(&mut self, path: &str) -> Result<()> {
        if self.dirty {
            self.tick()?;
            if self.redraw {
                self.request_redraw();
            }
        }
        let scene = self
            .last
            .as_ref()
            .ok_or("build a UI frame before taking a screenshot")?;
        if self.offscreen.is_none() {
            self.offscreen = Some(Renderer::new(None)?);
        }
        let rgba = self.offscreen.as_mut().unwrap().read(scene)?;
        let file = File::create(path).map_err(|e| format!("cannot create UI screenshot: {e}"))?;
        let mut encoder = png::Encoder::new(file, scene.width, scene.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())
    }

    fn pump(&mut self, timeout: Option<Duration>) -> Result<()> {
        let mut events = self.native.as_mut().unwrap().events.take().unwrap();
        let status = events.pump_app_events(timeout, self);
        let native = self.native.as_mut().unwrap();
        native.events = Some(events);
        if let PumpStatus::Exit(_) = status {
            native.closed = true;
        }
        if let Some(error) = native.error.take() {
            return Err(error);
        }
        Ok(())
    }

    pub fn next(&mut self) -> Result<bool> {
        while let Some(native) = &self.native {
            if native.closed {
                return Ok(false);
            }
            if self.rebuild || !self.events.is_empty() {
                return Ok(true);
            }
            if self.dirty {
                self.tick()?;
                if self.rebuild {
                    return Ok(true);
                }
            }
            // Even if presentation used the whole animation interval,
            // dispatch pending input before drawing another frame.
            self.pump(
                self.wake
                    .map(|t| t.saturating_duration_since(Instant::now())),
            )?;
            if self.wake.is_some_and(|t| t <= Instant::now()) {
                self.tick()?;
                if self.redraw {
                    self.request_redraw();
                }
            }
        }
        Ok(true)
    }

    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let native = self.native.as_mut().unwrap();
        if native.display.is_some() || native.error.is_some() {
            return Ok(());
        }
        let attrs = OsWindow::default_attributes()
            .with_title(&native.title)
            .with_inner_size(native.size)
            .with_visible(false);
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| format!("cannot create UI window: {e}"))?,
        );
        let proxy = native.proxy.clone();
        let adapter =
            accesskit_winit::Adapter::with_event_loop_proxy(event_loop, &window, proxy.clone());
        let renderer = Renderer::new(Some(window.clone()))?;
        let id = window.id();
        let preferences = Preferences::subscribe(Interest::All, move |prefs| {
            let _ = proxy.send_event(UserEvent::Preferences(id, prefs));
        });
        let scale = window.scale_factor();
        let size = window.inner_size().to_logical::<f32>(scale);
        validate_size(size.width, size.height, scale as f32)?;
        self.tree.input(Input::Resize {
            width: size.width,
            height: size.height,
            scale: scale as f32,
        });
        self.tree
            .input(Input::DarkMode(window.theme() == Some(Theme::Dark)));
        window.set_ime_allowed(true);
        window.set_visible(true);
        native.display = Some(Display {
            _preferences: preferences,
            adapter,
            renderer,
            window,
        });
        Ok(())
    }

    fn handle(&mut self, event: WindowEvent) -> Result<()> {
        let native = self.native.as_mut().unwrap();
        let display = native.display.as_mut().unwrap();
        display.adapter.process_event(&display.window, &event);
        let scale = display.window.scale_factor() as f32;
        let input = match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                native.closed = true;
                return Ok(());
            }
            WindowEvent::Resized(size) => {
                let size = size.to_logical::<f32>(scale as f64);
                if size.width < 1. || size.height < 1. {
                    native.occluded = true;
                    self.wake = None;
                    return Ok(());
                }
                native.occluded = false;
                Input::Resize {
                    width: size.width,
                    height: size.height,
                    scale,
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                let size = display.window.inner_size().to_logical::<f32>(scale_factor);
                Input::Resize {
                    width: size.width.max(1.),
                    height: size.height.max(1.),
                    scale: scale_factor as f32,
                }
            }
            WindowEvent::Occluded(occluded) => {
                native.occluded = occluded;
                if occluded {
                    self.wake = None;
                    native.redraw_requested = false;
                } else {
                    self.dirty = true;
                    self.redraw = true;
                    self.request_redraw();
                }
                return Ok(());
            }
            WindowEvent::ThemeChanged(theme) => Input::DarkMode(theme == Theme::Dark),
            WindowEvent::CursorMoved { position, .. } => Input::PointerMove {
                x: position.x as f32 / scale,
                y: position.y as f32 / scale,
            },
            WindowEvent::CursorLeft { .. } => Input::PointerLeave,
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } => match state {
                ElementState::Pressed => Input::PointerDown,
                ElementState::Released => Input::PointerUp,
            },
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(x, y) => Input::Wheel {
                    dx: x * 40.,
                    dy: y * 40.,
                },
                MouseScrollDelta::PixelDelta(p) => Input::Wheel {
                    dx: p.x as f32 / scale,
                    dy: p.y as f32 / scale,
                },
            },
            WindowEvent::ModifiersChanged(mods) => {
                native.modifiers = mods.state();
                return Ok(());
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state == ElementState::Pressed && !self.tree.composing() => {
                let Some(input) =
                    keyboard(event.logical_key, event.text.as_deref(), native.modifiers)
                else {
                    return Ok(());
                };
                input
            }
            WindowEvent::Ime(ime) => return self.ime(ime),
            WindowEvent::Focused(active) => {
                if !active {
                    native.modifiers = ModifiersState::default();
                }
                Input::Active(active)
            }
            WindowEvent::RedrawRequested => return self.draw(),
            _ => return Ok(()),
        };
        self.input(input)
    }

    fn check_ime_focus(&mut self) {
        if let Composition::Windows(Some(owner)) = self.composition
            && self.tree.ime_target() != Some(owner)
        {
            self.composition = Composition::Windows(None);
        }
    }

    fn ime(&mut self, ime: Ime) -> Result<()> {
        self.platform_ime(ime, cfg!(target_os = "windows"))
    }

    fn platform_ime(&mut self, ime: Ime, enabled_starts_composition: bool) -> Result<()> {
        let target = self.tree.ime_target();
        let previous = std::mem::take(&mut self.composition);
        let interrupted = match previous {
            Composition::Windows(owner) => owner.is_none() || owner != target,
            Composition::Preview(id) => Some(id) != target || !self.tree.composing(),
            _ => false,
        };
        match ime {
            Ime::Enabled if enabled_starts_composition => {
                self.composition = Composition::Windows(target);
            }
            Ime::Enabled => {}
            Ime::Disabled => self.input(Input::Compose(None))?,
            Ime::Preedit(text, _) if matches!(previous, Composition::Windows(_)) => {
                // Windows can send the result at WM_IME_ENDCOMPOSITION, before Disabled.
                if !interrupted {
                    self.input(Input::Compose((!text.is_empty()).then_some(text)))?;
                }
                self.composition = previous;
            }
            Ime::Preedit(text, _) if text.is_empty() => {
                self.input(Input::Compose(None))?;
                // Winit sends a clear immediately before a commit, but also on cancellation.
                if interrupted {
                    self.composition = Composition::DiscardCommit;
                }
            }
            Ime::Preedit(_, _) if interrupted => self.composition = previous,
            Ime::Preedit(text, _) => {
                if let Some(id) = target {
                    self.input(Input::Compose(Some(text)))?;
                    self.composition = Composition::Preview(id);
                }
            }
            Ime::Commit(text) => {
                if target.is_some()
                    && !interrupted
                    && !matches!(previous, Composition::DiscardCommit)
                {
                    self.input(Input::Text(text))?;
                }
            }
        }
        Ok(())
    }

    fn handle_user(&mut self, event: UserEvent) -> Result<()> {
        let Some(display) = self.display() else {
            return Ok(());
        };
        let id = display.window.id();
        match event {
            UserEvent::Access(e) if e.window_id == id => match e.window_event {
                accesskit_winit::WindowEvent::InitialTreeRequested => self.accessibility(),
                accesskit_winit::WindowEvent::ActionRequested(request) => {
                    if let Some(input) = a11y::request(&request, &self.tree.accessible()) {
                        self.input(input)?;
                    }
                }
                accesskit_winit::WindowEvent::AccessibilityDeactivated => {}
            },
            UserEvent::Preferences(window, prefs) if window == id => {
                if !prefs.color_scheme.is_no_preference() {
                    self.input(Input::DarkMode(prefs.color_scheme.is_dark()))?;
                }
                self.input(Input::HighContrast(
                    prefs.contrast.is_more() || prefs.contrast.is_custom(),
                ))?;
                self.input(Input::ReduceMotion(prefs.reduced_motion.is_reduce()))?;
            }
            #[cfg(feature = "native-check")]
            UserEvent::ProbeWake(window) if window == id => self.rebuild = true,
            #[cfg(feature = "native-check")]
            UserEvent::Probe(window, command) if window == id => {
                let window = self.display().unwrap().window.clone();
                match command {
                    Probe::Resize(width, height) => {
                        let _ = window.request_inner_size(LogicalSize::new(width, height));
                    }
                    Probe::Minimized(value) => window.set_minimized(value),
                    Probe::Close => {
                        #[cfg(target_os = "macos")]
                        crate::abi::native_request_close(&window)?;
                        #[cfg(not(target_os = "macos"))]
                        self.handle(WindowEvent::CloseRequested)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl ApplicationHandler<UserEvent> for Window {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Err(e) = self.open(event_loop) {
            self.native.as_mut().unwrap().error = Some(e);
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        // A parked loop has already resumed.
        if cause != StartCause::Init && self.display().is_none() {
            self.resumed(event_loop);
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.display().is_some_and(|d| d.window.id() == id)
            && let Err(e) = self.handle(event)
        {
            self.native.as_mut().unwrap().error = Some(e);
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: UserEvent) {
        if let Err(e) = self.handle_user(event) {
            self.native.as_mut().unwrap().error = Some(e);
        }
    }
}

fn keyboard(key: LogicalKey, text: Option<&str>, mods: ModifiersState) -> Option<Input> {
    let command = if cfg!(target_os = "macos") {
        mods.super_key()
    } else {
        mods.control_key() && !mods.alt_key()
    };
    let word = if cfg!(target_os = "macos") {
        mods.alt_key() && !command
    } else {
        mods.control_key() && !mods.alt_key()
    };
    let key = match key {
        LogicalKey::Named(named) => match named {
            NamedKey::Tab => Key::Tab,
            NamedKey::Enter => Key::Enter,
            NamedKey::Space => Key::Space,
            NamedKey::Escape => Key::Escape,
            NamedKey::Backspace if word => Key::WordBackspace,
            NamedKey::Delete if word => Key::WordDelete,
            NamedKey::ArrowLeft if word => Key::WordLeft,
            NamedKey::ArrowRight if word => Key::WordRight,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Delete => Key::Delete,
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            _ => return None,
        },
        LogicalKey::Character(value) if command => match value.as_str() {
            "a" | "A" => Key::SelectAll,
            "c" | "C" => Key::Copy,
            "x" | "X" => Key::Cut,
            "v" | "V" => Key::Paste,
            _ => return None,
        },
        _ if !command => {
            let text = text.filter(|s| !s.is_empty() && !s.chars().any(char::is_control))?;
            return Some(Input::Text(text.into()));
        }
        _ => return None,
    };
    Some(Input::Key {
        key,
        shift: mods.shift_key(),
        command,
    })
}

pub(crate) fn key_input(name: &str) -> Result<Input> {
    let shift = name.starts_with("Shift+");
    let name = name.strip_prefix("Shift+").unwrap_or(name);
    let key = match name {
        "Tab" => Key::Tab,
        "Enter" => Key::Enter,
        "Space" => Key::Space,
        "Escape" => Key::Escape,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "Left" | "ArrowLeft" => Key::Left,
        "Right" | "ArrowRight" => Key::Right,
        "Up" | "ArrowUp" => Key::Up,
        "Down" | "ArrowDown" => Key::Down,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "SelectAll" => Key::SelectAll,
        "Copy" => Key::Copy,
        "Cut" => Key::Cut,
        "Paste" => Key::Paste,
        "WordLeft" => Key::WordLeft,
        "WordRight" => Key::WordRight,
        "WordBackspace" => Key::WordBackspace,
        "WordDelete" => Key::WordDelete,
        _ => return Err("unknown UI key".into()),
    };
    let command = matches!(key, Key::SelectAll | Key::Copy | Key::Cut | Key::Paste);
    Ok(Input::Key {
        key,
        shift,
        command,
    })
}

#[cfg(any(test, feature = "native-check"))]
fn probe_frame() -> Frame {
    use crate::model::{Flags, Kind, NodeSpec, Role, Style};
    let mut nodes = Vec::new();
    for (id, kind, role, text) in [
        (1, Kind::Text, Role::Heading, "My reading list"),
        (2, Kind::Input, Role::TextInput, "Read one chapter"),
        (3, Kind::Text, Role::Checkbox, "Try Pear's native widgets"),
        (4, Kind::Text, Role::Button, "Add book"),
        (5, Kind::Column, Role::None, ""),
    ] {
        nodes.push(NodeSpec {
            id,
            kind,
            role,
            flags: Flags {
                focus: matches!(id, 2..=4),
                click: matches!(id, 3 | 4),
                ..Flags::default()
            },
            level: u32::from(id == 1),
            text: text.into(),
            label: if id == 2 { "New book" } else { "" }.into(),
            description: "".into(),
            hint: "What will you read?".into(),
            style: Default::default(),
            range: Default::default(),
            paint: Default::default(),
            children: Vec::new(),
        });
    }
    nodes[4].children = vec![0, 1, 2, 3];
    nodes[4].style = Arc::new(Style {
        padding_x: Some(24.),
        padding_y: Some(24.),
        gap: Some(16.),
        ..Style::default()
    });
    Frame {
        nodes,
        roots: vec![4],
    }
}

#[cfg(feature = "native-check")]
fn probe_until(window: &mut Window, ready: impl Fn(&Window) -> bool) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !ready(window) {
        let now = Instant::now();
        if now >= deadline {
            let native = window.native.as_ref().unwrap();
            return Err(format!(
                "native probe timed out: OS size={:?}, scene={:?}, dirty={}, redraw={}, requested={}, occluded={}, frames={}",
                native.display.as_ref().unwrap().window.inner_size(),
                window.last.as_ref().map(|s| (s.width, s.height)),
                window.dirty,
                window.redraw,
                native.redraw_requested,
                native.occluded,
                native.frames,
            ));
        }
        window.pump(Some(deadline - now))?;
    }
    Ok(())
}

/// A bounded driver for our own windows. Clipboard checks use the headless clipboard.
#[cfg(feature = "native-check")]
pub fn native_check(screenshot: &str) -> Result<()> {
    let mut headless = Window::new(String::new(), 640., 400., true)?;
    headless.commit(probe_frame())?;
    headless.input(Input::Focus(2))?;
    headless.input(key_input("SelectAll")?)?;
    headless.input(key_input("Copy")?)?;
    headless.input(key_input("End")?)?;
    headless.input(key_input("Paste")?)?;
    assert_eq!(headless.clipboard, "Read one chapter");
    assert!(headless.pop_event().is_some_and(|e| matches!(
        e.kind, EventKind::Text(ref text) if text == "Read one chapterRead one chapter"
    )));

    for sequence in 0..3 {
        let mut window = Window::new(format!("Pear UI probe {sequence}"), 640., 400., false)?;
        window.commit(probe_frame())?;
        probe_until(&mut window, |w| w.native.as_ref().unwrap().frames > 0)?;
        if sequence == 0 {
            probe_native_events(&mut window, screenshot)?;
        }
        probe_command(&window, Probe::Close)?;
        assert!(!window.next()?);
    }
    println!("native: three sequential windows closed; own close-button action verified");
    Ok(())
}

#[cfg(feature = "native-check")]
fn probe_native_events(window: &mut Window, screenshot: &str) -> Result<()> {
    let native = window.native.as_ref().unwrap();
    let os = native.display.as_ref().unwrap().window.clone();
    #[cfg(target_os = "macos")]
    {
        crate::abi::native_accessibility_children(&os)?;
        probe_until(window, |w| {
            w.native.as_ref().unwrap().accessibility_updates > 0
        })?;
        assert!(crate::abi::native_accessibility_children(&os)? > 0);
        println!("native: accesskit_winit activated through NSView accessibilityChildren");
    }

    // The first notification subscription and first presentation may still be pending.
    probe_wait(window, Duration::from_secs(1))?;
    let inputs = window.native.as_ref().unwrap().inputs;
    let (cpu, wall, frames) = probe_wait(window, Duration::from_secs(3))?;
    let inputs = window.native.as_ref().unwrap().inputs - inputs;
    println!(
        "idle: wall_s={:.3} cpu_ms={:.3} frames={frames} inputs={inputs}",
        wall.as_secs_f64(),
        cpu.as_secs_f64() * 1000.
    );
    assert_eq!(inputs, 0, "native input interrupted the idle measurement");
    assert_eq!(frames, 0);
    assert!(cpu < Duration::from_millis(150));

    for (width, height) in [(720., 420.), (600., 380.), (680., 440.)] {
        probe_command(window, Probe::Resize(width, height))?;
        probe_until(window, |w| {
            let Some(scene) = &w.last else {
                return false;
            };
            scene.width == (width * os.scale_factor()) as u32
                && scene.height == (height * os.scale_factor()) as u32
                && !w.redraw
        })
        .map_err(|error| format!("resize to {width}x{height}: {error}"))?;
    }
    window.input(Input::Focus(2))?;
    window.handle(WindowEvent::Ime(Ime::Enabled))?;
    window.handle(WindowEvent::Ime(Ime::Preedit(
        "にほん".into(),
        Some((0, 9)),
    )))?;
    assert!(window.events.is_empty());
    window.handle(WindowEvent::Ime(Ime::Commit("日本".into())))?;
    assert!(window.pop_event().is_some_and(|e| matches!(
        e.kind, EventKind::Text(ref text) if text.contains("日本")
    )));
    window.input(key_input("Tab")?)?;
    assert!(
        window
            .tree
            .accessible()
            .iter()
            .any(|a| a.id == 3 && a.focused)
    );

    for scheme in [mundy::ColorScheme::Dark, mundy::ColorScheme::Light] {
        let mut prefs = Preferences::default();
        prefs.color_scheme = scheme;
        prefs.contrast = mundy::Contrast::More;
        prefs.reduced_motion = mundy::ReducedMotion::Reduce;
        window.handle_user(UserEvent::Preferences(os.id(), prefs))?;
        window.tick()?;
    }
    window.input(Input::Resize {
        width: 680.,
        height: 440.,
        scale: 1.5,
    })?;
    window.tick()?;
    assert_eq!(window.last.as_ref().unwrap().width, 1020);
    let size = os.inner_size();
    window.handle(WindowEvent::Resized(size))?;
    window.tick()?;
    window.request_redraw();
    window.pump(Some(Duration::ZERO))?;
    window.screenshot(screenshot)?;

    probe_command(window, Probe::Minimized(true))?;
    probe_until(window, |w| w.native.as_ref().unwrap().occluded)?;
    assert!(window.wake.is_none());
    let frames = window.native.as_ref().unwrap().frames;
    window.input(Input::HighContrast(false))?;
    window.tick()?;
    assert!(window.wake.is_none());
    assert_eq!(frames, window.native.as_ref().unwrap().frames);
    probe_command(window, Probe::Minimized(false))?;
    probe_until(window, |w| {
        let native = w.native.as_ref().unwrap();
        !native.occluded && native.frames > frames && !w.redraw
    })?;
    println!(
        "native: OS resize/minimize/restore; synthetic IME/preferences/scale; headless clipboard verified"
    );
    Ok(())
}

#[cfg(feature = "native-check")]
fn probe_command(window: &Window, command: Probe) -> Result<()> {
    let native = window.native.as_ref().unwrap();
    let id = native.display.as_ref().unwrap().window.id();
    // AppKit can emit events synchronously from window mutations. Keep them
    // inside the pump, where winit has an installed event handler.
    native
        .proxy
        .send_event(UserEvent::Probe(id, command))
        .map_err(|e| e.to_string())
}

#[cfg(feature = "native-check")]
fn probe_wait(window: &mut Window, duration: Duration) -> Result<(Duration, Duration, u64)> {
    window.rebuild = false;
    let native = window.native.as_ref().unwrap();
    let frames = native.frames;
    let proxy = native.proxy.clone();
    let id = native.display.as_ref().unwrap().window.id();
    let cpu = crate::abi::process_cpu_time()?;
    let wall = Instant::now();
    let wake = std::thread::spawn(move || {
        std::thread::sleep(duration);
        proxy.send_event(UserEvent::ProbeWake(id))
    });
    let open = window.next()?;
    let elapsed = wall.elapsed();
    let cpu = crate::abi::process_cpu_time()?.saturating_sub(cpu);
    wake.join()
        .map_err(|_| "probe wake thread panicked")?
        .map_err(|e| e.to_string())?;
    if !open || elapsed < duration {
        return Err("unexpected input or close interrupted the native idle probe".into());
    }
    window.rebuild = false;
    Ok((
        cpu,
        elapsed,
        window.native.as_ref().unwrap().frames - frames,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(text: &str) -> Frame {
        let mut frame = probe_frame();
        frame.nodes[1].text = text.into();
        frame
    }

    fn open(text: &str) -> Window {
        let mut window = Window::new(String::new(), 640., 400., true).unwrap();
        window.commit(field(text)).unwrap();
        window.input(Input::Focus(2)).unwrap();
        window
    }

    fn check(window: &Window, value: &str, selection: (usize, usize)) {
        let items = window.tree.accessible();
        let item = items.iter().find(|item| item.id == 2).unwrap();
        assert_eq!(item.value, value);
        let edit = item.edit.as_ref().unwrap();
        assert_eq!((edit.anchor, edit.focus), selection);
    }

    #[test]
    fn queued_edits_keep_the_caret_until_the_program_changes_the_text() {
        let mut window = open("ac");
        window.clipboard = "1é".into();
        window.input(key_input("Left").unwrap()).unwrap();
        window.input(Input::Text("b".into())).unwrap();
        window.input(key_input("Paste").unwrap()).unwrap();
        window.input(key_input("Backspace").unwrap()).unwrap();
        window.input(Input::Text("2".into())).unwrap();
        for expected in ["abc", "ab1éc", "ab1c", "ab12c"] {
            let EventKind::Text(text) = window.pop_event().unwrap().kind else {
                panic!("expected a text edit");
            };
            assert_eq!(text, expected);
            window.commit(field(&text)).unwrap();
        }
        check(&window, "ab12c", (4, 4));
        window.input(Input::Text("3".into())).unwrap();
        assert_eq!(
            window.pop_event().unwrap().kind,
            EventKind::Text("ab123c".into())
        );
        window.commit(field("AB12ÉC")).unwrap();
        check(&window, "AB12ÉC", (4, 4));
        window.commit(field("")).unwrap();
        check(&window, "", (0, 0));
    }

    #[test]
    fn ime_preview_replaces_a_selection_only_on_commit() {
        let mut window = open("Péars");
        window
            .input(Input::Select {
                id: 2,
                anchor: 5,
                focus: 1,
            })
            .unwrap();
        window.ime(Ime::Enabled).unwrap();
        let preview = || Ime::Preedit("に".into(), Some((3, 3)));
        let clear = || Ime::Preedit(String::new(), None);
        window.ime(preview()).unwrap();
        check(&window, "Pにs", (4, 4));
        window.ime(Ime::Disabled).unwrap();
        check(&window, "Péars", (5, 1));
        window.ime(Ime::Enabled).unwrap();
        window.ime(preview()).unwrap();
        window.input(Input::Active(false)).unwrap();
        window.ime(Ime::Commit("日".into())).unwrap();
        check(&window, "Péars", (5, 1));
        window.input(Input::Active(true)).unwrap();
        window.ime(preview()).unwrap();
        window.ime(Ime::Preedit("にち".into(), None)).unwrap();
        window.ime(clear()).unwrap();
        check(&window, "Péars", (5, 1));
        window.ime(Ime::Commit("日".into())).unwrap();
        check(&window, "P日s", (4, 4));
        assert_eq!(
            window.pop_event().unwrap().kind,
            EventKind::Text("P日s".into())
        );
        assert!(window.events.is_empty());
        window.ime(preview()).unwrap();
        window.commit(Frame::default()).unwrap();
        let mut next = field("New");
        next.nodes[1].id = 6;
        window.commit(next).unwrap();
        window.input(Input::Focus(6)).unwrap();
        window.ime(clear()).unwrap();
        window.ime(Ime::Commit("日".into())).unwrap();
        window.input(Input::Text("!".into())).unwrap();
        assert_eq!(
            window.pop_event().unwrap().kind,
            EventKind::Text("New!".into())
        );

        window.commit(field("")).unwrap();
        window.input(Input::Focus(2)).unwrap();
        window.ime(preview()).unwrap();
        let mut disabled = field("");
        disabled.nodes[1].flags.disabled = true;
        window.commit(disabled).unwrap();
        window.commit(field("")).unwrap();
        window.input(Input::Focus(2)).unwrap();
        window.ime(clear()).unwrap();
        window.ime(Ime::Commit("日".into())).unwrap();
        check(&window, "", (0, 0));

        let mut pair = field("");
        pair.nodes[2] = pair.nodes[1].clone();
        pair.nodes[2].id = 6;
        for windows in [true, false] {
            window.commit(pair.clone()).unwrap();
            window.input(Input::Focus(2)).unwrap();
            window.platform_ime(Ime::Enabled, windows).unwrap();
            window.input(Input::Focus(6)).unwrap();
            window.ime(preview()).unwrap();
            window.ime(clear()).unwrap();
            window.ime(Ime::Commit("日".into())).unwrap();
            window.ime(Ime::Disabled).unwrap();
            let edit = Event {
                node: 6,
                kind: EventKind::Text("日".into()),
            };
            assert_eq!(window.pop_event(), (!windows).then_some(edit));
        }

        window.commit(pair.clone()).unwrap();
        window.input(Input::Focus(6)).unwrap();
        window.platform_ime(Ime::Enabled, true).unwrap();
        window.input(Input::Focus(2)).unwrap();
        window.input(Input::Focus(6)).unwrap();
        window.ime(clear()).unwrap();
        window.ime(Ime::Commit("日".into())).unwrap();
        window.ime(Ime::Disabled).unwrap();
        window.platform_ime(Ime::Enabled, true).unwrap();
        window.ime(clear()).unwrap();
        window.ime(Ime::Commit("é".into())).unwrap();
        window.ime(Ime::Disabled).unwrap();
        assert_eq!(
            window.pop_event().unwrap().kind,
            EventKind::Text("é".into())
        );

        window.commit(pair).unwrap();
        window.input(Input::Focus(2)).unwrap();
        window.ime(preview()).unwrap();
        window.input(Input::Focus(6)).unwrap();
        window.ime(Ime::Preedit("にち".into(), None)).unwrap();
        window.ime(clear()).unwrap();
        window.ime(Ime::Commit("日".into())).unwrap();
        assert!(window.events.is_empty());

        window.input(Input::Focus(2)).unwrap();
        window.ime(preview()).unwrap();
        window.ime(clear()).unwrap();
        window.input(Input::Focus(6)).unwrap();
        window.ime(clear()).unwrap();
        window.ime(Ime::Commit("é".into())).unwrap();
        assert_eq!(
            window.pop_event().unwrap(),
            Event {
                node: 6,
                kind: EventKind::Text("é".into())
            }
        );
    }
}
