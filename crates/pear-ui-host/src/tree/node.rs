//! One retained node, and the widget defaults that a style can replace.
use super::edit::Editor;
use super::look::{Backdrop, Shown};
use super::scroll::{Axis, Scroll};
use super::text::{Block, Font};
use crate::model::{Align, Kind, NodeSpec, Role, Style};
use crate::scene::Rect;
use std::time::Duration;
use taffy::NodeId;

/// The height that buttons and single-line inputs share.
const CONTROL: f32 = 32.0;
/// The smallest pointer target.
pub(super) const TARGET: f32 = 24.0;
pub(super) const CHECK: f32 = 16.0;
pub(super) const SWITCH: [f32; 2] = [32.0, 18.0];
const LABEL_GAP: f32 = 8.0;

/// The built-in widget that a node looks and acts like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Control {
    Plain,
    Button,
    Link,
    Check,
    Switch,
    Field,
    Slider,
    Progress,
}

impl Control {
    fn of(spec: &NodeSpec) -> Self {
        let own_paint = !spec.paint.is_empty();
        match (spec.kind, spec.role) {
            (Kind::Input, _) => Self::Field,
            (Kind::Text | Kind::Row, Role::Button) => Self::Button,
            (Kind::Text | Kind::Row, Role::Link) => Self::Link,
            (Kind::Text, Role::Checkbox) => Self::Check,
            (Kind::Text, Role::Switch) => Self::Switch,
            (Kind::Canvas, Role::Slider) if !own_paint => Self::Slider,
            (Kind::Canvas, Role::Progress) if !own_paint => Self::Progress,
            _ => Self::Plain,
        }
    }

    /// The part before the label of a check box or a switch.
    pub fn indicator(self) -> Option<[f32; 2]> {
        match self {
            Self::Check => Some([CHECK; 2]),
            Self::Switch => Some(SWITCH),
            _ => None,
        }
    }
}

/// Style numbers after the widget defaults, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Metrics {
    pub padding: [f32; 2],
    pub gap: f32,
    pub border: f32,
    pub radius: f32,
    pub min_height: f32,
    pub font: Font,
    /// Vertical place of the text.
    pub align: Align,
}

impl Metrics {
    fn of(spec: &NodeSpec, control: Control) -> Self {
        let style = &*spec.style;
        let (size, weight) = text_default(spec, control);
        let size = style.text_size.unwrap_or(size).max(1.0);
        let border = style.border.unwrap_or(match control {
            Control::Button | Control::Field => 1.0,
            _ => 0.0,
        });
        let line = (size * if size < 18.0 { 1.43 } else { 1.3 }).round();
        let padding = padding(control);
        Self {
            padding: [
                style.padding_x.unwrap_or(padding[0]),
                style.padding_y.unwrap_or((padding[1] - border).max(0.0)),
            ],
            gap: style.gap.unwrap_or(match control {
                Control::Button | Control::Link => LABEL_GAP,
                _ => 0.0,
            }),
            border,
            radius: style.radius.unwrap_or(match control {
                Control::Button | Control::Field => 7.0,
                Control::Check | Control::Switch | Control::Link => 4.0,
                Control::Slider | Control::Progress => TARGET,
                Control::Plain => 0.0,
            }),
            min_height: min_height(control),
            font: Font {
                size,
                weight: style.weight.map_or(weight, |weight| weight as f32),
                line,
                align: style.justify.unwrap_or(match control {
                    Control::Button => Align::Center,
                    _ => Align::Start,
                }),
            },
            align: style.align.unwrap_or(match control {
                Control::Plain => Align::Start,
                Control::Field if spec.flags.multiline => Align::Start,
                _ => Align::Center,
            }),
        }
    }

    /// The box inside the border and the padding.
    pub fn inner(&self, rect: Rect) -> Rect {
        let [x, y] = self.padding.map(|padding| padding + self.border);
        Rect {
            x: rect.x + x,
            y: rect.y + y,
            w: (rect.w - 2.0 * x).max(0.0),
            h: (rect.h - 2.0 * y).max(0.0),
        }
    }
}

fn text_default(spec: &NodeSpec, control: Control) -> (f32, f32) {
    let heading = match (spec.role, spec.level) {
        (Role::Heading, 0 | 1) => 24.0,
        (Role::Heading, 2) => 18.0,
        (Role::Heading, 3) => 16.0,
        (Role::Heading, _) => 14.0,
        _ if control == Control::Button => return (14.0, 500.0),
        _ => return (14.0, 400.0),
    };
    (heading, 600.0)
}

fn padding(control: Control) -> [f32; 2] {
    match control {
        Control::Button => [12.0, 6.0],
        Control::Field => [10.0, 6.0],
        _ => [0.0; 2],
    }
}

fn min_height(control: Control) -> f32 {
    match control {
        Control::Button | Control::Field => CONTROL,
        Control::Link | Control::Check | Control::Switch | Control::Slider => TARGET,
        Control::Progress => 6.0,
        Control::Plain => 0.0,
    }
}

/// A position or size change on its way.
#[derive(Clone, Copy, Debug)]
pub(super) struct Motion {
    pub from: Placement,
    pub start: Duration,
}

/// Where layout put a node, relative to its parent's content.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Placement {
    pub at: [f64; 2],
    pub size: [f32; 2],
}

pub(super) struct Node {
    pub spec: NodeSpec,
    pub control: Control,
    pub metrics: Metrics,
    pub parent: usize,
    /// One past the last descendant.
    pub end: usize,
    pub depth: u32,
    pub flow: NodeId,
    /// True if a scrolling descendant fills the free space.
    pub fills: bool,
    /// Absolute logical bounds after scrolling and motion.
    pub rect: Rect,
    /// The part of the window where the node can show.
    pub clip: Rect,
    pub placed: Option<Placement>,
    pub motion: Option<Motion>,
    pub shown: Shown,
    pub backdrop: Backdrop,
    pub block: Block,
    /// The placeholder of an input, or the text of a canvas.
    pub extra: Vec<Block>,
    pub editor: Option<Box<Editor>>,
    pub scroll: Option<Box<Scroll>>,
}

impl Node {
    pub fn new(spec: NodeSpec, flow: NodeId) -> Self {
        let control = Control::of(&spec);
        let scrolls = matches!(spec.kind, Kind::Scroll | Kind::Lazy | Kind::Input);
        Self {
            control,
            metrics: Metrics::of(&spec, control),
            parent: 0,
            end: 0,
            depth: 0,
            flow,
            fills: false,
            rect: Rect::default(),
            clip: Rect::default(),
            placed: None,
            motion: None,
            shown: Shown::default(),
            backdrop: Backdrop::default(),
            block: Block::default(),
            extra: Vec::new(),
            editor: (spec.kind == Kind::Input).then(|| Box::new(Editor::new(&spec))),
            scroll: scrolls.then(Box::default),
            spec,
        }
    }

    pub fn replace(&mut self, spec: NodeSpec) {
        self.control = Control::of(&spec);
        self.metrics = Metrics::of(&spec, self.control);
        self.spec = spec;
    }

    pub fn style(&self) -> &Style {
        &self.spec.style
    }

    pub fn has_text(&self) -> bool {
        matches!(self.spec.kind, Kind::Text | Kind::Input)
    }

    pub fn inner(&self) -> Rect {
        self.metrics.inner(self.rect)
    }

    /// The box of the text, after the indicator of a check box or a switch.
    pub fn text_box(&self) -> Rect {
        let mut inner = self.inner();
        let inset = self.inset();
        inner.x += inset;
        inner.w = (inner.w - inset).max(0.0);
        inner
    }

    pub fn inset(&self) -> f32 {
        let gap = if self.block.is_empty() {
            0.0
        } else {
            LABEL_GAP
        };
        self.control
            .indicator()
            .map_or(0.0, |[width, _]| width + gap)
    }

    pub fn enabled(&self) -> bool {
        !self.spec.flags.disabled
    }

    pub fn clickable(&self) -> bool {
        self.enabled() && self.spec.flags.click
    }

    pub fn draggable(&self) -> bool {
        self.enabled() && self.spec.flags.drag
    }

    pub fn focusable(&self) -> bool {
        self.enabled() && self.spec.flags.focus
    }

    pub fn has_range(&self) -> bool {
        self.spec.kind == Kind::Canvas && self.spec.range.maximum > self.spec.range.minimum
    }

    /// Where the value is in its range, from 0 to 1.
    pub fn level(&self) -> f32 {
        let range = self.spec.range;
        let width = range.maximum - range.minimum;
        if width > 0.0 {
            ((range.value - range.minimum) / width).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }

    pub fn interactive(&self) -> bool {
        self.clickable() || self.draggable() || self.focusable()
    }

    /// True for a box with more content than it can show.
    pub fn scrolls(&self) -> bool {
        self.scrolls_on(Axis::X) || self.scrolls_on(Axis::Y)
    }

    pub fn scrolls_on(&self, axis: Axis) -> bool {
        let scroll = self.scroll.as_ref().filter(|_| !self.is_field());
        scroll.is_some_and(|scroll| scroll.max[axis as usize] > 0.0)
    }

    pub fn is_field(&self) -> bool {
        self.spec.kind == Kind::Input
    }
}
