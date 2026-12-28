//! The colors behind the 12 tokens, for light, dark and high contrast.
use crate::model::{Color, Token};
use crate::scene::Rgba;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    pub contrast: bool,
}

const fn hex(value: u32) -> Rgba {
    Rgba([
        ((value >> 16) & 255) as f32 / 255.0,
        ((value >> 8) & 255) as f32 / 255.0,
        (value & 255) as f32 / 255.0,
        1.0,
    ])
}

/// In token order: background, surface, raised, text, muted, accent, on accent,
/// danger, on danger, border, focus, track.
const LIGHT: [u32; 12] = [
    0xfafaf8, 0xffffff, 0xf1f2ee, 0x1c1e1a, 0x5f635a, 0x3f7018, 0xffffff, 0xb3261e, 0xffffff,
    0xdcded7, 0x5b9a22, 0xdfe1da,
];
const DARK: [u32; 12] = [
    0x161815, 0x1e201c, 0x2a2d28, 0xecede8, 0xa6aa9f, 0xa9cf63, 0x16200a, 0xf2857b, 0x2a0806,
    0x393d35, 0xc2e683, 0x3b3f37,
];
const LIGHT_CONTRAST: [u32; 12] = [
    0xffffff, 0xffffff, 0xf4f4f4, 0x000000, 0x2b2b2b, 0x1f4a00, 0xffffff, 0x8a0000, 0xffffff,
    0x000000, 0x0040c0, 0xb8b8b8,
];
const DARK_CONTRAST: [u32; 12] = [
    0x000000, 0x000000, 0x1c1c1c, 0xffffff, 0xe0e0e0, 0xc8ff5a, 0x000000, 0xffa39a, 0x000000,
    0xffffff, 0xffe600, 0x5a5a5a,
];

impl Theme {
    pub fn token(self, token: Token) -> Rgba {
        let colors = match (self.dark, self.contrast) {
            (false, false) => &LIGHT,
            (true, false) => &DARK,
            (false, true) => &LIGHT_CONTRAST,
            (true, true) => &DARK_CONTRAST,
        };
        hex(colors[token as usize - 1])
    }

    pub fn color(self, color: Color) -> Rgba {
        match color {
            Color::Theme(token) => self.token(token),
            Color::Fixed(color) => color,
        }
    }

    /// The outline of a control, at least 3:1 against the surface tokens.
    pub fn outline(self) -> Rgba {
        match (self.dark, self.contrast) {
            (_, true) => self.token(Token::Border),
            (false, _) => hex(0x84887e),
            (true, _) => hex(0x7b8073),
        }
    }

    pub fn shadow(self) -> Rgba {
        Rgba([0.0, 0.0, 0.0, if self.dark { 0.5 } else { 0.16 }])
    }

    /// The text color on an opaque background, when the program sets no text color.
    pub fn on(self, background: Rgba, text: Rgba) -> Rgba {
        if contrast(text, background) >= 4.5 {
            return text;
        }
        if background == self.token(Token::Accent) {
            return self.token(Token::OnAccent);
        }
        if background == self.token(Token::Danger) {
            return self.token(Token::OnDanger);
        }
        let (light, dark) = (Rgba([1.0; 4]), Rgba([0.0, 0.0, 0.0, 1.0]));
        if contrast(light, background) >= contrast(dark, background) {
            light
        } else {
            dark
        }
    }

    /// The default hover and press background over the opaque `behind`.
    /// It never costs readable contrast.
    pub fn tint(self, background: Rgba, text: Rgba, amount: f32, behind: Rgba) -> Rgba {
        let tinted = shift(background, text, amount);
        if contrast(text, over(tinted, behind)) >= 4.5 {
            return tinted;
        }
        let lighter = luminance(text) > luminance(over(background, behind));
        let away = if lighter { 0.0 } else { 1.0 };
        let mut shaded = shift(background, Rgba([away, away, away, 1.0]), amount);
        // Only the color moves away from the text, so the contrast can only grow. A nearly
        // clear fill has less alpha than `amount`, so more of the away color also adds contrast.
        if background.0[3] >= NEARLY_CLEAR {
            shaded.0[3] = background.0[3];
        }
        shaded
    }
}

/// Below this alpha, a hover or press shade replaces the fill instead of mixing with it.
const NEARLY_CLEAR: f32 = 0.05;

/// `background` moved toward `color` by `amount`.
fn shift(background: Rgba, color: Rgba, amount: f32) -> Rgba {
    let [r, g, b, _] = color.0;
    if background.0[3] < NEARLY_CLEAR {
        return Rgba([r, g, b, amount]);
    }
    mix(background, Rgba([r, g, b, 1.0]), amount)
}

/// A fully transparent end takes the color of the other end, so a fade never passes through black.
pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let (from, to) = (fade_from(a, b), fade_from(b, a));
    let mut out = from.0;
    for (value, to) in out.iter_mut().zip(to.0) {
        *value += (to - *value) * t;
    }
    Rgba(out)
}

fn fade_from(color: Rgba, other: Rgba) -> Rgba {
    if color.0[3] == 0.0 {
        fade(other, 0.0)
    } else {
        color
    }
}

pub fn fade(color: Rgba, opacity: f32) -> Rgba {
    let [r, g, b, a] = color.0;
    Rgba([r, g, b, a * opacity])
}

/// `top` drawn over an opaque `below`. An opaque `top` stays exact, so it still equals its token.
pub fn over(top: Rgba, below: Rgba) -> Rgba {
    let [r, g, b, alpha] = top.0;
    if alpha <= 0.0 {
        return below;
    }
    if alpha >= 1.0 {
        return Rgba([r, g, b, 1.0]);
    }
    let mut out = mix(below, top, alpha);
    out.0[3] = 1.0;
    out
}

fn luminance(color: Rgba) -> f32 {
    let linear = |value: f32| {
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    let [r, g, b, _] = color.0;
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// WCAG contrast ratio of two opaque colors.
pub fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
