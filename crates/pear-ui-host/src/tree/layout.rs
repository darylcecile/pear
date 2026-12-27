//! Box layout. Taffy keeps the sizes of every part that did not change.
use super::Tree;
use super::node::{Control, Node};
use super::scroll::BAR;
use super::text::Fonts;
use crate::model::{Align, Kind};
use taffy::prelude::*;
use taffy::{LayoutInput, LayoutOutput, Overflow, Point, TaffyTree, compute_leaf_layout};

/// The height that an unsized scrolling list keeps when nothing gives it more.
const SCROLL_HEIGHT: f32 = 96.0;
const FIELD_WIDTH: f32 = 160.0;
const FIELD_NARROW: f32 = 80.0;
const FIELD_LINES: [f32; 2] = [3.0, 10.0];

pub(super) type Flow = TaffyTree<u32>;

/// How a parent arranges its children.
#[derive(Clone, Copy)]
enum Direction {
    Down,
    Across,
    Layered,
    Rows(f32),
}

fn direction(node: &Node) -> Direction {
    match node.spec.kind {
        Kind::Row => Direction::Across,
        Kind::Stack => Direction::Layered,
        Kind::Lazy => Direction::Rows(node.spec.range.step as f32),
        _ => Direction::Down,
    }
}

impl Tree {
    /// Writes the box styles that changed.
    pub(super) fn restyle(&mut self) {
        self.mark_filling();
        for index in 1..self.nodes.len() {
            let node = &self.nodes[index];
            self.set_flow(node.flow, style(node, &self.nodes[node.parent]));
        }
        let root = Style {
            size: Size {
                width: length(self.size[0]),
                height: length(self.size[1]),
            },
            flex_direction: FlexDirection::Column,
            ..Style::default()
        };
        self.set_flow(self.nodes[0].flow, root);
    }

    fn set_flow(&mut self, flow: NodeId, style: Style) {
        if self.flow.style(flow).is_ok_and(|old| *old != style) {
            self.flow.set_style(flow, style).expect("live layout node");
        }
    }

    /// A list without a height fills the free space, and so do the boxes around it.
    fn mark_filling(&mut self) {
        for node in &mut self.nodes {
            node.fills = matches!(node.spec.kind, Kind::Scroll | Kind::Lazy)
                && node.style().height.is_none();
        }
        for index in (1..self.nodes.len()).rev() {
            let (fills, parent) = (self.nodes[index].fills, self.nodes[index].parent);
            let parent = &mut self.nodes[parent];
            let grows = matches!(parent.spec.kind, Kind::Column | Kind::Row | Kind::Stack);
            parent.fills |= fills && grows && parent.style().height.is_none();
        }
    }

    pub(super) fn arrange(&mut self) {
        if std::mem::take(&mut self.dirty.flow) {
            self.restyle();
        }
        for pass in 0..3 {
            self.compute();
            if !self.update_gutters(pass == 2) {
                break;
            }
        }
    }

    fn compute(&mut self) {
        let root = self.nodes[0].flow;
        let space = Size {
            width: AvailableSpace::Definite(self.size[0]),
            height: AvailableSpace::Definite(self.size[1]),
        };
        let (nodes, fonts) = (&mut self.nodes, &mut self.fonts);
        self.flow
            .compute_layout_with_measure(root, space, |inputs, _, index, style| {
                measure(inputs, style, index.map(|i| &mut nodes[*i as usize]), fonts)
            })
            .expect("live layout root");
        self.computed += 1;
    }

    /// Keeps room for a scroll bar only while the content overflows. Returns true on a change.
    fn update_gutters(&mut self, last: bool) -> bool {
        let mut changed = false;
        for index in 1..self.nodes.len() {
            let node = &self.nodes[index];
            if !matches!(node.spec.kind, Kind::Scroll | Kind::Lazy) {
                continue;
            }
            let overflows = self.overflow(index)[1] >= 0.5;
            let had = node.scroll.as_ref().is_some_and(|scroll| scroll.gutter);
            if had == overflows || (last && had) {
                continue;
            }
            if let Some(scroll) = &mut self.nodes[index].scroll {
                scroll.gutter = overflows;
            }
            let node = &self.nodes[index];
            self.set_flow(node.flow, style(node, &self.nodes[node.parent]));
            changed = true;
        }
        changed
    }

    /// How far the content is larger than its box.
    pub(super) fn overflow(&self, index: usize) -> [f64; 2] {
        let node = &self.nodes[index];
        let Ok(layout) = self.flow.layout(node.flow) else {
            return [0.0; 2];
        };
        let x = f64::from(layout.scroll_width());
        if node.spec.kind != Kind::Lazy {
            return [x, f64::from(layout.scroll_height())];
        }
        let range = node.spec.range;
        let edges = f64::from(2.0 * (node.metrics.padding[1] + node.metrics.border));
        let content = range.value * range.step + edges;
        [x, (content - f64::from(layout.size.height)).max(0.0)]
    }
}

fn style(node: &Node, parent: &Node) -> Style {
    let own = node.style();
    let optional = |value: Option<f32>| value.map_or(auto(), Dimension::length);
    let limit = |value: Option<f32>| value.map_or(LengthPercentageAuto::auto(), length);
    let [x, y] = node.metrics.padding;
    let gutter = node.scroll.as_ref().is_some_and(|scroll| scroll.gutter);
    let right = if gutter { x.max(BAR) } else { x };
    let mut style = Style {
        size: Size {
            width: optional(own.width),
            height: optional(own.height),
        },
        min_size: Size {
            width: limit(own.min_width),
            height: limit(own.min_height.or_else(|| least_height(node))),
        },
        max_size: Size {
            width: limit(own.max_width),
            height: limit(own.max_height),
        },
        padding: Rect {
            left: length(x),
            right: length(right),
            top: length(y),
            bottom: length(y),
        },
        border: Rect::length(node.metrics.border),
        ..Style::default()
    };
    if hidden(node) {
        style.display = Display::None;
    }
    if matches!(node.spec.kind, Kind::Scroll | Kind::Lazy) {
        style.overflow = Point {
            x: Overflow::Hidden,
            y: Overflow::Hidden,
        };
    }
    container(node, &mut style);
    item(node, parent, &mut style);
    style
}

/// Empty text takes no room and no gap.
fn hidden(node: &Node) -> bool {
    node.spec.kind == Kind::Text && node.block.is_empty() && node.control == Control::Plain
}

fn least_height(node: &Node) -> Option<f32> {
    if node.style().height.is_some() {
        return None;
    }
    let scrolls = matches!(node.spec.kind, Kind::Scroll | Kind::Lazy);
    match node.fills {
        true if scrolls => Some(
            node.style()
                .max_height
                .unwrap_or(f32::MAX)
                .min(SCROLL_HEIGHT),
        ),
        true => Some(0.0),
        false => (node.metrics.min_height > 0.0).then_some(node.metrics.min_height),
    }
}

fn container(node: &Node, style: &mut Style) {
    let own = node.style();
    let gap = if node.spec.kind == Kind::Lazy {
        0.0
    } else {
        node.metrics.gap
    };
    style.gap = Size {
        width: length(gap),
        height: length(gap),
    };
    if node.spec.kind == Kind::Stack {
        style.display = Display::Grid;
        style.grid_template_columns = vec![fr(1.0)];
        style.grid_template_rows = vec![fr(1.0)];
        style.justify_items = items(own.align.unwrap_or(Align::Stretch));
        style.align_items = items(own.justify.unwrap_or(Align::Stretch));
        return;
    }
    let across = node.spec.kind == Kind::Row;
    let button = node.control == Control::Button;
    style.flex_direction = if across {
        FlexDirection::Row
    } else {
        FlexDirection::Column
    };
    style.align_items = items(own.align.unwrap_or(match across {
        true => Align::Center,
        false => Align::Stretch,
    }));
    style.justify_content = match own.justify {
        None if button => AlignContent::CENTER,
        None | Some(Align::Start | Align::Stretch) => AlignContent::START,
        Some(Align::Center) => AlignContent::CENTER,
        Some(Align::End) => AlignContent::END,
        Some(Align::Between) => AlignContent::SPACE_BETWEEN,
    };
}

fn items(align: Align) -> AlignItems {
    match align {
        Align::Start | Align::Between => AlignItems::START,
        Align::Center => AlignItems::CENTER,
        Align::End => AlignItems::END,
        Align::Stretch => AlignItems::STRETCH,
    }
}

fn item(node: &Node, parent: &Node, style: &mut Style) {
    let own = node.style();
    let direction = direction(parent);
    // Buttons and check boxes keep their natural width unless the parent asks for more.
    let natural = matches!(
        node.control,
        Control::Button | Control::Link | Control::Check | Control::Switch
    );
    let keep = natural && parent.style().align.is_none();
    match direction {
        Direction::Down => {
            let root = parent.spec.id == 0;
            style.flex_grow = own
                .grow
                .unwrap_or(f32::from(node.fills || root && !natural));
            style.flex_shrink = f32::from(node.fills);
            style.align_self = keep.then_some(AlignItems::START);
            zero_basis(node, style);
        }
        Direction::Across => {
            let wide = matches!(
                node.control,
                Control::Field | Control::Slider | Control::Progress
            );
            let grows = node.fills || wide && own.width.is_none();
            style.flex_grow = own.grow.unwrap_or(f32::from(grows));
            style.flex_shrink = f32::from(node.spec.kind != Kind::Canvas || wide);
            style.align_self = node.fills.then_some(AlignItems::STRETCH);
        }
        Direction::Layered => {
            style.grid_row = line(1);
            style.grid_column = line(1);
            style.justify_self = keep.then_some(AlignItems::START);
            style.align_self =
                (natural && parent.style().justify.is_none()).then_some(AlignItems::START);
        }
        Direction::Rows(height) => {
            style.flex_shrink = 0.0;
            style.size.height = length(height);
            style.min_size.height = length(0.0);
        }
    }
}

/// A list that fills the space must not first ask for the height of all its rows.
fn zero_basis(node: &Node, style: &mut Style) {
    if node.fills && matches!(node.spec.kind, Kind::Scroll | Kind::Lazy) {
        style.flex_basis = length(0.0);
    }
}

fn measure(
    inputs: LayoutInput,
    style: &Style,
    node: Option<&mut Node>,
    fonts: &mut Fonts,
) -> LayoutOutput {
    compute_leaf_layout(
        inputs,
        style,
        |_, _| 0.0,
        |known, space| {
            let Some(node) = node else {
                return Size::ZERO;
            };
            let natural = natural_size(node, fonts, known.width, space.width);
            Size {
                width: known.width.unwrap_or(natural[0]),
                height: known.height.unwrap_or(natural[1]),
            }
        },
    )
}

fn natural_size(
    node: &mut Node,
    fonts: &mut Fonts,
    known: Option<f32>,
    space: AvailableSpace,
) -> [f32; 2] {
    match (node.spec.kind, node.control) {
        (Kind::Text, _) => text_size(node, fonts, known, space),
        (Kind::Input, _) => field_size(node, fonts, known, space),
        (_, Control::Slider | Control::Progress) => [FIELD_WIDTH, node.metrics.min_height],
        _ => [0.0; 2],
    }
}

fn text_size(
    node: &mut Node,
    fonts: &mut Fonts,
    known: Option<f32>,
    space: AvailableSpace,
) -> [f32; 2] {
    let inset = node.inset();
    let width = match (known, space) {
        (Some(width), _) | (None, AvailableSpace::Definite(width)) => Some(width - inset),
        (None, AvailableSpace::MinContent) => Some(node.block.narrowest(fonts)),
        (None, AvailableSpace::MaxContent) => None,
    };
    let [w, h] = node.block.measure(fonts, width.map(|width| width.max(0.0)));
    [w + inset, h]
}

fn field_size(
    node: &mut Node,
    fonts: &mut Fonts,
    known: Option<f32>,
    space: AvailableSpace,
) -> [f32; 2] {
    let line = node.metrics.font.line;
    let width = match (known, space) {
        (Some(width), _) => width,
        (None, AvailableSpace::Definite(width)) => width.min(FIELD_WIDTH),
        (None, AvailableSpace::MinContent) => FIELD_NARROW,
        (None, AvailableSpace::MaxContent) => FIELD_WIDTH,
    };
    if !node.spec.flags.multiline {
        return [width, line];
    }
    let text = node.block.measure(fonts, Some(width))[1];
    let [least, most] = FIELD_LINES.map(|lines| lines * line);
    [width, text.clamp(least, most)]
}
