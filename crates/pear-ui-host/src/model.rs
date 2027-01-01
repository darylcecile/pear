//! The validated data that passes between the session (C boundary and passes),
//! the tree (identity, layout, text, input, animation) and accessibility.
use crate::scene::{Rect, Rgba};
use std::sync::Arc;

pub type Id = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Column,
    Row,
    Stack,
    Scroll,
    Lazy,
    Text,
    Input,
    Canvas,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    None,
    Group,
    Text,
    Heading,
    Button,
    Checkbox,
    Switch,
    TextInput,
    Slider,
    List,
    ListItem,
    Image,
    Link,
    Progress,
    Status,
    Alert,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub focus: bool,
    pub click: bool,
    pub checked: bool,
    pub disabled: bool,
    pub drag: bool,
    pub multiline: bool,
    pub password: bool,
    pub decorative: bool,
}

/// `Theme` colors resolve at paint time, so a theme change needs no Pear code.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Color {
    Theme(Token),
    Fixed(Rgba),
}

/// The numbers are the public token ids in `std.ui`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Token {
    Background = 1,
    Surface = 2,
    Raised = 3,
    Text = 4,
    Muted = 5,
    Accent = 6,
    OnAccent = 7,
    Danger = 8,
    OnDanger = 9,
    Border = 10,
    Focus = 11,
    Track = 12,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
    Between,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub background: Option<Color>,
    pub color: Option<Color>,
    pub border_color: Option<Color>,
    pub opacity: Option<f32>,
}

/// `None` means that the widget default applies. The session rejects non-finite numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub padding_x: Option<f32>,
    pub padding_y: Option<f32>,
    pub gap: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub min_width: Option<f32>,
    pub max_width: Option<f32>,
    pub min_height: Option<f32>,
    pub max_height: Option<f32>,
    pub grow: Option<f32>,
    pub align: Option<Align>,
    pub justify: Option<Align>,
    pub radius: Option<f32>,
    pub border: Option<f32>,
    pub shadow: Option<f32>,
    pub text_size: Option<f32>,
    pub weight: Option<u32>,
    pub animate_ms: Option<u32>,
    pub look: Look,
    pub hover: Look,
    pub press: Look,
    pub focus: Look,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Range {
    pub value: f64,
    pub minimum: f64,
    pub maximum: f64,
    pub step: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Vector(Vector),
    Gpu(Arc<crate::scene::GpuDraw>),
    Rect {
        rect: Rect,
        radius: f32,
        stroke: f32,
        color: Color,
    },
    Circle {
        center: [f32; 2],
        radius: f32,
        stroke: f32,
        color: Color,
    },
    Line {
        from: [f32; 2],
        to: [f32; 2],
        width: f32,
        color: Color,
    },
    Text {
        at: [f32; 2],
        size: f32,
        color: Color,
        text: Arc<str>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Vector {
    Begin,
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
    Draw(Color, f32),
    Save,
    Restore,
    Transform(tiny_skia::Transform),
    Clip,
    Linear([f32; 2], [f32; 2], [Color; 2]),
    Radial([f32; 2], f32, [Color; 2]),
    Image {
        rect: Rect,
        pixels: Arc<tiny_skia::Pixmap>,
    },
    Blend(tiny_skia::BlendMode),
}

#[derive(Clone, Debug)]
pub struct NodeSpec {
    pub id: Id,
    pub kind: Kind,
    pub role: Role,
    pub flags: Flags,
    pub level: u32,
    pub text: Arc<str>,
    pub label: Arc<str>,
    pub description: Arc<str>,
    pub hint: Arc<str>,
    pub style: Arc<Style>,
    /// For `Kind::Lazy`: count, first, end and row height.
    pub range: Range,
    pub paint: Arc<[Paint]>,
    /// Indexes into `Frame::nodes`.
    pub children: Vec<u32>,
}

/// One complete build pass. The session guarantees unique ids and an acyclic tree.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub nodes: Vec<NodeSpec>,
    pub roots: Vec<u32>,
}

/// Platform input in logical pixels. The window and headless tests produce the same values.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Resize {
        width: f32,
        height: f32,
        scale: f32,
    },
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerLeave,
    PointerDown,
    PointerUp,
    Wheel {
        dx: f32,
        dy: f32,
    },
    Text(String),
    /// Text composition. `None` ends it.
    Compose(Option<String>),
    Key {
        key: Key,
        shift: bool,
        command: bool,
    },
    DarkMode(bool),
    HighContrast(bool),
    ReduceMotion(bool),
    /// False while another window has the keyboard. It hides the caret and the focus ring.
    Active(bool),
    /// Requests from assistive technology, also used by tests.
    Click(Id),
    Focus(Id),
    SetText(Id, String),
    SetValue(Id, f64),
    /// Scroll a node into view without moving focus.
    Reveal(Id),
    /// Scroll a box by logical pixels on x and y.
    Scroll {
        id: Id,
        by: [f64; 2],
    },
    /// Select text of an input. Byte offsets in `Accessible::value`.
    Select {
        id: Id,
        anchor: usize,
        focus: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Tab,
    Enter,
    Space,
    Escape,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    SelectAll,
    Copy,
    Cut,
    Paste,
    WordLeft,
    WordRight,
    WordBackspace,
    WordDelete,
}

/// An event for Pear. Hover, scroll, focus and animation do not produce one.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub node: Id,
    pub kind: EventKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EventKind {
    Click,
    Text(String),
    Value(f64),
    Submit,
    Pointer { x: f32, y: f32, pressed: bool },
}

/// One entry of the accessibility tree, in reading order. Bounds are logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Accessible {
    pub id: Id,
    pub depth: u32,
    pub role: Role,
    pub flags: Flags,
    pub level: u32,
    pub focused: bool,
    pub name: String,
    pub description: String,
    pub value: String,
    pub range: Range,
    /// The place among the built rows, for a row of a list. Hidden rows count too.
    pub row: Option<usize>,
    /// `None` if the content fits.
    pub scroll: Option<Scrolled>,
    pub bounds: Rect,
    /// Resolved text and background colors, for the contrast audit. `None` without text.
    pub colors: Option<(Rgba, Rgba)>,
    pub text_size: f32,
    pub weight: u32,
    /// The characters and the selection of an input.
    pub edit: Option<EditText>,
}

/// How far the content of a box moved, and how far it can move, on x and y.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scrolled {
    pub offset: [f64; 2],
    pub max: [f64; 2],
}

/// Where the characters of an input are. Offsets are bytes in `Accessible::value`, so a password
/// has the offsets of its bullets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditText {
    /// The fixed end of the selection.
    pub anchor: usize,
    /// The caret.
    pub focus: usize,
    /// In reading order. An empty line has a run without characters.
    pub runs: Vec<TextRun>,
}

/// At most 255 characters of one visual line and one direction. A character is a grapheme, and
/// a newline is the last character of its line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextRun {
    /// Runs with the same number are on the same line.
    pub line: u32,
    pub start: usize,
    pub end: usize,
    pub rtl: bool,
    /// Logical pixels in the window. Text can be outside of the visible part of the input.
    pub bounds: Rect,
    /// The bytes of each character.
    pub lengths: Vec<u8>,
    /// From the left edge of `bounds`, or from its right edge if `rtl`.
    pub positions: Vec<f32>,
    pub widths: Vec<f32>,
    /// The characters that start a word.
    pub words: Vec<u8>,
}
