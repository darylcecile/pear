//! The retained tree: diff by id, layout, text, focus, scroll, text editing and animation.
//!
//! A commit or an input only marks what it changed. `tick` then does the marked steps in order:
//! layout, positions, looks and the scene. An unchanged frame marks nothing.
mod access;
mod commit;
mod controls;
mod edit;
mod focus;
mod hover;
mod keys;
mod layout;
mod look;
mod node;
mod paint;
mod place;
mod pointer;
mod reading;
mod rows;
mod scroll;
#[cfg(test)]
mod tests;
mod text;
mod theme;

use crate::model::{Event, EventKind, Frame, Id, Input};
use crate::scene::Scene;
use focus::Focus;
use keys::Press;
use layout::Flow;
use node::Node;
use pointer::Pointer;
use std::collections::HashMap;
use std::time::Duration;
use text::Fonts;
use theme::Theme;

/// The time between two frames of an animation, for a 120 Hz screen.
const FRAME: Duration = Duration::from_millis(8);

/// The result of one tick.
#[derive(Clone, Debug, Default)]
pub struct Tick {
    /// `None` if the pixels did not change.
    pub scene: Option<Scene>,
    /// When to call `tick` again without input, for animation and the caret.
    pub wake: Option<Duration>,
    /// True if a lazy list needs rows that the last frame did not build.
    pub rebuild: bool,
}

/// The steps that the next tick must do.
#[derive(Debug, Default)]
struct Dirty {
    /// Box styles.
    flow: bool,
    layout: bool,
    place: bool,
    look: bool,
    paint: bool,
    /// Go to the new positions and colors without animation.
    snap: bool,
}

pub struct Tree {
    /// Reading order, parents first. The first node is the window.
    nodes: Vec<Node>,
    index: HashMap<Id, usize>,
    flow: Flow,
    fonts: Fonts,
    theme: Theme,
    /// Logical pixels.
    size: [f32; 2],
    scale: f32,
    now: Duration,
    /// Reduced motion.
    still: bool,
    /// A position or a size is on its way.
    moving: bool,
    /// The last looks found a stack layer by its rect, so a new geometry needs new looks.
    layered: bool,
    pointer: Pointer,
    focus: Focus,
    copied: Option<String>,
    to_reveal: Option<Id>,
    /// The rows that each lazy list last asked for.
    asked: HashMap<Id, (u64, u64)>,
    dirty: Dirty,
    /// How many times the layout ran. Tests use it to prove that idle work is zero.
    computed: u64,
}

impl Tree {
    /// Size in logical pixels.
    pub fn new(width: f32, height: f32, scale: f32) -> Self {
        let mut flow = Flow::new();
        flow.disable_rounding();
        let root = flow.new_leaf_with_context(taffy::Style::default(), 0);
        let mut window = Node::new(commit::window(), root.expect("new layout node"));
        window.end = 1;
        Self {
            nodes: vec![window],
            index: HashMap::from([(0, 0)]),
            flow,
            fonts: Fonts::new(scale),
            theme: Theme::default(),
            size: [width, height],
            scale,
            now: Duration::ZERO,
            still: false,
            moving: false,
            layered: false,
            pointer: Pointer::default(),
            focus: Focus::default(),
            copied: None,
            to_reveal: None,
            asked: HashMap::new(),
            dirty: Dirty {
                flow: true,
                layout: true,
                paint: true,
                ..Dirty::default()
            },
            computed: 0,
        }
    }

    pub fn commit(&mut self, frame: Frame) {
        self.apply(frame);
    }

    pub fn input(&mut self, input: Input) -> Vec<Event> {
        self.settle();
        let mut events = Vec::new();
        self.handle(input, &mut events);
        events
    }

    fn handle(&mut self, input: Input, events: &mut Vec<Event>) {
        match input {
            Input::Resize {
                width,
                height,
                scale,
            } => self.resize([width, height], scale),
            Input::PointerMove { x, y } => self.pointer_move([x, y], events),
            Input::PointerLeave => self.pointer_leave(),
            Input::PointerDown => self.pointer_down(events),
            Input::PointerUp => self.pointer_up(events),
            Input::Wheel { dx, dy } => self.wheel(dx, dy),
            Input::Text(text) => self.type_text(&text, events),
            Input::Compose(text) => self.compose(text, events),
            Input::Key {
                key,
                shift,
                command,
            } => self.key(
                Press {
                    key,
                    shift,
                    command,
                },
                events,
            ),
            Input::DarkMode(dark) => self.set_theme(Theme { dark, ..self.theme }),
            Input::HighContrast(contrast) => self.set_theme(Theme {
                contrast,
                ..self.theme
            }),
            Input::ReduceMotion(still) => self.set_still(still),
            Input::Active(active) => self.set_active(active),
            Input::Click(id) => self.click(id, events),
            Input::Focus(id) => self.focus_by_id(id),
            Input::SetText(id, text) => self.replace_text(id, &text, events),
            Input::SetValue(id, value) => self.set_value_by_id(id, value, events),
            Input::Reveal(id) => self.reveal(id),
            Input::Scroll { id, by } => self.scroll_by_id(id, by),
            Input::Select { id, anchor, focus } => self.select_text(id, anchor, focus),
        }
    }

    /// `now` is the time since the window opened. Tests pass a fixed clock.
    pub fn tick(&mut self, now: Duration) -> Tick {
        self.now = now;
        self.dirty.place |= self.moving;
        self.settle();
        self.count_click();
        if self.needs_rows() {
            return Tick {
                scene: None,
                wake: Some(Duration::ZERO),
                rebuild: true,
            };
        }
        self.update_hover();
        let fading = self.update_looks();
        self.dirty.snap = false;
        let blink = self.update_caret();
        let paint = std::mem::take(&mut self.dirty.paint) || fading;
        let animates = self.moving || self.nodes.iter().any(|node| node.shown.moving());
        Tick {
            scene: paint.then(|| self.paint()),
            wake: if animates { Some(FRAME) } else { blink },
            rebuild: false,
        }
    }

    /// Text from the last copy or cut, for the system clipboard.
    pub fn take_copied(&mut self) -> Option<String> {
        self.copied.take()
    }

    /// Brings layout and positions up to date.
    fn settle(&mut self) {
        let (layout, moved) = (std::mem::take(&mut self.dirty.layout), self.moving);
        if layout {
            self.arrange();
        }
        if std::mem::take(&mut self.dirty.place) || layout {
            self.place();
            self.placed();
        }
        let target = self.to_reveal.take().and_then(|id| self.find(id));
        if target.is_some_and(|index| self.bring_into_view(index)) {
            self.place();
            self.placed();
        }
        // A new layout or the end of a move can change which stack layer covers a node.
        self.dirty.look |= self.layered && (layout || (moved && !self.moving));
        self.focus.follow = false;
    }

    fn placed(&mut self) {
        self.dirty.paint = true;
        self.pointer.moved = true;
    }

    fn resize(&mut self, size: [f32; 2], scale: f32) {
        if self.size == size && self.scale == scale {
            return;
        }
        self.size = size;
        if self.scale != scale {
            self.rescale(scale);
        }
        self.dirty.flow = true;
        self.dirty.layout = true;
        self.dirty.snap = true;
    }

    fn rescale(&mut self, scale: f32) {
        self.scale = scale;
        self.fonts.scale = scale;
        for node in &mut self.nodes {
            node.block.reset();
            node.extra.iter_mut().for_each(text::Block::reset);
            self.flow.mark_dirty(node.flow).expect("live layout node");
        }
    }

    fn set_theme(&mut self, theme: Theme) {
        if self.theme != theme {
            self.theme = theme;
            self.dirty.snap = true;
            self.recolor();
        }
    }

    fn set_still(&mut self, still: bool) {
        self.still = still;
        self.dirty.place |= self.moving;
    }

    fn find(&self, id: Id) -> Option<usize> {
        self.index.get(&id).copied()
    }

    fn reveal(&mut self, id: Id) {
        self.to_reveal = Some(id);
    }

    /// Resolves the looks again at the next tick.
    fn recolor(&mut self) {
        self.dirty.look = true;
        self.dirty.paint = true;
    }

    fn event(&self, index: usize, kind: EventKind) -> Event {
        Event {
            node: self.nodes[index].spec.id,
            kind,
        }
    }
}
