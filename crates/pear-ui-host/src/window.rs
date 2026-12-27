//! The native event pump and its deterministic, display-free counterpart.
#![forbid(unsafe_code)]

use crate::a11y;
use crate::model::{Event, EventKind, Frame, Input, Key};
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
    composing: bool,
    clipboard: Option<arboard::Clipboard>,
    error: Option<String>,
    closed: bool,
    occluded: bool,
    redraw_requested: bool,
    frames: u64,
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

pub(crate) struct Window {
    pub tree: Tree,
    native: Option<Box<Native>>,
    events: VecDeque<Event>,
    event_bytes: usize,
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
                composing: false,
                clipboard: None,
                error: None,
                closed: false,
                occluded: false,
                redraw_requested: false,
                frames: 0,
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

    fn clipboard(&mut self) -> Option<&mut arboard::Clipboard> {
        let native = self.native.as_mut()?;
        if native.clipboard.is_none() {
            native.clipboard = arboard::Clipboard::new().ok();
        }
        native.clipboard.as_mut()
    }

    pub fn input(&mut self, mut input: Input) -> Result<()> {
        match input {
            Input::Resize {
                width,
                height,
                scale,
            } => validate_size(width, height, scale)?,
            Input::Key {
                key: Key::Paste, ..
            } => {
                let text = if self.native.is_none() {
                    self.clipboard.clone()
                } else if let Some(text) = self.clipboard().and_then(|c| c.get_text().ok()) {
                    text
                } else {
                    return Ok(());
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
        if let Some(text) = self.tree.take_copied() {
            if self.native.is_none() {
                self.clipboard = text;
            } else if let Some(clipboard) = self.clipboard() {
                let _ = clipboard.set_text(text);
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
        self.event_bytes += bytes;
        self.events.push_back(event);
        Ok(())
    }

    pub fn pop_event(&mut self) -> Option<Event> {
        let event = self.events.pop_front()?;
        if let EventKind::Text(text) = &event.kind {
            self.event_bytes -= text.len();
        }
        Some(event)
    }

    pub fn commit(&mut self, frame: Frame) -> Result<()> {
        self.tree.commit(frame);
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
        self.tree = Tree::new(size.width, size.height, scale as f32);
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
            } if event.state == ElementState::Pressed && !native.composing => {
                let Some(input) =
                    keyboard(event.logical_key, event.text.as_deref(), native.modifiers)
                else {
                    return Ok(());
                };
                input
            }
            WindowEvent::Ime(Ime::Preedit(text, _)) => {
                native.composing = !text.is_empty();
                Input::Compose(native.composing.then_some(text))
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                native.composing = false;
                self.input(Input::Compose(None))?;
                Input::Text(text)
            }
            WindowEvent::Ime(Ime::Disabled) | WindowEvent::Focused(false) => {
                native.composing = false;
                native.modifiers = ModifiersState::default();
                Input::Compose(None)
            }
            WindowEvent::RedrawRequested => return self.draw(),
            _ => return Ok(()),
        };
        self.input(input)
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
                    if let Some(input) = a11y::request(&request) {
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
    let key = match key {
        LogicalKey::Named(named) => match named {
            NamedKey::Tab => Key::Tab,
            NamedKey::Enter => Key::Enter,
            NamedKey::Space => Key::Space,
            NamedKey::Escape => Key::Escape,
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
        _ => return Err("unknown UI key".into()),
    };
    let command = matches!(key, Key::SelectAll | Key::Copy | Key::Cut | Key::Paste);
    Ok(Input::Key {
        key,
        shift,
        command,
    })
}
