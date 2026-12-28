//! Colors for each state, and the fade between two states.
use super::node::{Control, Node};
use super::theme::{Theme, fade, mix, over};
use crate::model::{Color, Look, Role, Token};
use crate::scene::Rgba;
use std::time::Duration;

const HOVER: f32 = 0.05;
const PRESS: f32 = 0.11;
const DISABLED: f32 = 0.45;
const FADE_MS: u32 = 120;
const CLEAR: Rgba = Rgba([0.0; 4]);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct State {
    pub hover: bool,
    pub press: bool,
    pub focus: bool,
}

/// The resolved look of one node.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Visual {
    pub fill: Rgba,
    /// `None` takes the color of the parent.
    pub color: Option<Rgba>,
    pub border: Rgba,
    pub opacity: f32,
    pub radius: f32,
    /// How far a check box or a switch is on, from 0 to 1.
    pub on: f32,
    /// How strongly a control shows the pointer, from 0 to 1.
    pub hover: f32,
}

impl Visual {
    fn mix(self, to: Self, t: f32) -> Self {
        let number = |a: f32, b: f32| a + (b - a) * t;
        Self {
            fill: mix(self.fill, to.fill, t),
            color: match (self.color, to.color) {
                (Some(from), Some(to)) => Some(mix(from, to, t)),
                (_, to) => to,
            },
            border: mix(self.border, to.border, t),
            opacity: number(self.opacity, to.opacity),
            radius: number(self.radius, to.radius),
            on: number(self.on, to.on),
            hover: number(self.hover, to.hover),
        }
    }
}

/// What the content of a node shows on, after the last look change.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Backdrop {
    /// The opaque color behind the content.
    pub color: Rgba,
    /// The opacity of the content, with the opacity of the nodes around it.
    pub opacity: f32,
}

impl Backdrop {
    /// The backdrop inside a node with this fill and opacity, in front of `self`.
    pub fn inside(self, fill: Rgba, opacity: f32) -> Self {
        let opacity = self.opacity * opacity;
        Self {
            color: over(fade(fill, opacity), self.color),
            opacity,
        }
    }
}

/// The visual on screen and the one it moves to.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Shown {
    pub now: Visual,
    pub target: Visual,
    from: Visual,
    start: Duration,
    ms: u32,
    mounted: bool,
}

impl Shown {
    /// Starts a fade to `target`. Zero milliseconds and the first look apply at once.
    pub fn aim(&mut self, target: Visual, ms: u32, now: Duration) {
        if self.mounted && target == self.target {
            return;
        }
        self.from = self.now;
        self.target = target;
        self.start = now;
        self.ms = if self.mounted { ms } else { 0 };
        self.mounted = true;
        if self.ms == 0 {
            self.now = target;
        }
    }

    pub fn moving(&self) -> bool {
        self.ms > 0
    }

    pub fn step(&mut self, now: Duration) {
        let t = progress(self.start, self.ms, now);
        self.now = self.from.mix(self.target, t);
        if t >= 1.0 {
            self.finish();
        }
    }

    pub fn finish(&mut self) {
        self.ms = 0;
        self.now = self.target;
    }
}

/// Fast at the start and slow at the end.
pub(super) fn progress(start: Duration, ms: u32, now: Duration) -> f32 {
    let passed = now.saturating_sub(start).as_secs_f32() * 1000.0;
    let left = 1.0 - (passed / ms.max(1) as f32).clamp(0.0, 1.0);
    1.0 - left * left * left
}

pub(super) fn fade_ms(node: &Node, state: State) -> u32 {
    let default = if state.press { 0 } else { FADE_MS };
    node.style().animate_ms.unwrap_or(default)
}

/// `inherited` is the text color of the parent. `behind` is the opaque color behind the node.
pub(super) fn target(
    node: &Node,
    state: State,
    theme: Theme,
    inherited: Rgba,
    behind: Rgba,
) -> Visual {
    let style = node.style();
    let look = merge(style, state);
    let color = |color: Option<Color>| color.map(|color| theme.color(color));
    let base = base_fill(node, theme);
    let fill = color(look.background).unwrap_or(base);
    // The node's own opacity fades text and fill together, so the choice leaves it out.
    let on = |text| Some(theme.on(over(fill, behind), text));
    let text = match color(look.color).or_else(|| text_color(node, theme)) {
        text if fill.0[3] <= 0.0 => text,
        None => on(inherited),
        Some(text) if look.color.is_none() => on(text),
        text => text,
    };
    let shade = shade(node, state);
    let fill = if shade > 0.0 {
        theme.tint(fill, text.unwrap_or(inherited), shade, behind)
    } else {
        fill
    };
    let hover = f32::from(state.hover || state.press);
    Visual {
        fill,
        color: text,
        border: color(look.border_color).unwrap_or_else(|| border(node, state, theme)),
        opacity: look.opacity.unwrap_or(1.0).clamp(0.0, 1.0)
            * if node.enabled() { 1.0 } else { DISABLED },
        radius: node.metrics.radius,
        on: f32::from(node.spec.flags.checked),
        hover,
    }
}

fn merge(style: &crate::model::Style, state: State) -> Look {
    let mut look = style.look;
    let states = [
        (state.focus, style.focus),
        (state.hover, style.hover),
        (state.press, style.press),
    ];
    for (_, over) in states.iter().filter(|(active, _)| *active) {
        look.background = over.background.or(look.background);
        look.color = over.color.or(look.color);
        look.border_color = over.border_color.or(look.border_color);
        look.opacity = over.opacity.or(look.opacity);
    }
    look
}

fn base_fill(node: &Node, theme: Theme) -> Rgba {
    match node.control {
        Control::Button | Control::Field => theme.token(Token::Surface),
        _ => CLEAR,
    }
}

fn text_color(node: &Node, theme: Theme) -> Option<Rgba> {
    let token = match (node.control, node.spec.role) {
        (Control::Button | Control::Field, _) => Token::Text,
        (Control::Link, _) => Token::Accent,
        (_, Role::Status) => Token::Muted,
        (_, Role::Alert) => Token::Danger,
        _ => return None,
    };
    Some(theme.token(token))
}

/// The default change of the background, unless the style has its own look for the state.
fn shade(node: &Node, state: State) -> f32 {
    let style = node.style();
    let own = |look: &Look| *look != Look::default();
    let shaded = match node.control {
        Control::Button => true,
        Control::Plain => node.clickable(),
        _ => false,
    };
    match state {
        _ if !shaded => 0.0,
        State { press: true, .. } if !own(&style.press) => PRESS,
        State { hover: true, .. } if !own(&style.hover) && !state.press => HOVER,
        _ => 0.0,
    }
}

fn border(node: &Node, state: State, theme: Theme) -> Rgba {
    let style = node.style();
    match node.control {
        Control::Field | Control::Check | Control::Switch => {
            let amount = 0.35 * f32::from(state.hover || state.press);
            mix(theme.outline(), theme.token(Token::Text), amount)
        }
        Control::Button if style.look.background.is_some() && style.border.is_none() => CLEAR,
        _ if node.metrics.border > 0.0 => theme.token(Token::Border),
        _ => CLEAR,
    }
}
