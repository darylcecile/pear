//! Text shaping and line breaking. A block shapes only when its text, font or scale changes.
use crate::model::Align;
use crate::scene::{GlyphRun, Rgba};
use parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, FontFamilyName, FontVariation,
    FontVariations, FontWeight, GenericFamily, Layout, LayoutContext, LineHeight, OverflowWrap,
    PositionedLayoutItem, StyleProperty, setting::Tag,
};
use std::borrow::Cow;
use std::sync::Arc;

/// Slack for rounding between the measured and the final width, in physical pixels.
const SLACK: f32 = 0.5;

pub(super) struct Fonts {
    fonts: FontContext,
    layouts: LayoutContext<()>,
    pub scale: f32,
    /// How many blocks were shaped. Tests use it to prove that a change stays local.
    pub shaped: u64,
}

impl Fonts {
    pub fn new(scale: f32) -> Self {
        Self {
            fonts: FontContext::new(),
            layouts: LayoutContext::new(),
            scale,
            shaped: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Font {
    pub size: f32,
    pub weight: f32,
    pub line: f32,
    pub align: Align,
}

#[derive(Default)]
pub(super) struct Block {
    text: Arc<str>,
    font: Option<Font>,
    layout: Option<Layout<()>>,
    /// The narrowest and the natural width, in physical pixels.
    widths: (f32, f32),
    /// The width of the last line break. `None` breaks only at newlines.
    broken: Option<f32>,
    runs: Option<([f32; 2], Vec<GlyphRun>)>,
}

impl Block {
    /// Returns true if the block must be measured again.
    pub fn set(&mut self, text: &Arc<str>, font: Font) -> bool {
        if self.font == Some(font) && self.text == *text {
            return false;
        }
        self.text = text.clone();
        self.font = Some(font);
        self.reset();
        true
    }

    /// Drops everything that depends on the scale.
    pub fn reset(&mut self) {
        self.layout = None;
        self.runs = None;
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    fn shape(&mut self, fonts: &mut Fonts) {
        let Some(font) = self.font.filter(|_| self.layout.is_none()) else {
            return;
        };
        fonts.shaped += 1;
        let mut builder =
            fonts
                .layouts
                .ranged_builder(&mut fonts.fonts, &self.text, fonts.scale, true);
        let family = [
            FontFamilyName::Generic(GenericFamily::SystemUi),
            FontFamilyName::Generic(GenericFamily::SansSerif),
        ];
        builder.push_default(StyleProperty::FontFamily(FontFamily::List(Cow::Borrowed(
            &family,
        ))));
        builder.push_default(StyleProperty::FontSize(font.size));
        builder.push_default(StyleProperty::FontWeight(FontWeight::new(font.weight)));
        // System fonts have a wider design for small text. The axis counts logical pixels, and a
        // font without it ignores the setting.
        let optical = [FontVariation::new(Tag::new(b"opsz"), font.size)];
        builder.push_default(StyleProperty::FontVariations(FontVariations::from(
            &optical,
        )));
        builder.push_default(StyleProperty::LineHeight(LineHeight::Absolute(font.line)));
        builder.push_default(StyleProperty::OverflowWrap(OverflowWrap::BreakWord));
        let mut layout = builder.build(&self.text);
        let widths = layout.calculate_content_widths();
        self.widths = (widths.min.ceil(), widths.max.ceil());
        layout.set_alignment(alignment(font.align), AlignmentOptions::default());
        layout.break_all_lines(None);
        self.broken = None;
        self.layout = Some(layout);
        self.runs = None;
    }

    /// Breaks lines to fit `width` physical pixels.
    pub fn fit(&mut self, fonts: &mut Fonts, width: Option<f32>) {
        self.shape(fonts);
        let width = width.filter(|width| self.widths.1 > width + SLACK);
        if width == self.broken {
            return;
        }
        if let Some(layout) = &mut self.layout {
            layout.break_all_lines(width.map(|width| width + SLACK));
        }
        self.broken = width;
        self.runs = None;
    }

    /// The size in logical pixels when at most `width` logical pixels are available.
    pub fn measure(&mut self, fonts: &mut Fonts, width: Option<f32>) -> [f32; 2] {
        let scale = fonts.scale;
        self.fit(fonts, width.map(|width| width * scale));
        let Some(layout) = &self.layout else {
            return [0.0; 2];
        };
        let wide = match self.broken {
            Some(_) => layout.width().ceil(),
            None => self.widths.1,
        };
        [wide / scale, layout.height() / scale]
    }

    pub fn narrowest(&mut self, fonts: &mut Fonts) -> f32 {
        self.shape(fonts);
        self.widths.0 / fonts.scale
    }

    pub fn layout(&self) -> Option<&Layout<()>> {
        self.layout.as_ref()
    }

    /// Physical size of the broken text.
    pub fn size(&self) -> [f32; 2] {
        self.layout
            .as_ref()
            .map_or([0.0; 2], |layout| [layout.width(), layout.height()])
    }

    /// Free space to the left of the text in a box of `width` physical pixels.
    pub fn indent(&self, width: f32) -> f32 {
        let (Some(layout), Some(font), None) = (&self.layout, self.font, self.broken) else {
            return 0.0;
        };
        let free = (width - layout.width()).max(0.0);
        match (font.align, layout.is_rtl()) {
            (Align::Center, _) => (free / 2.0).round(),
            (Align::End, false) | (Align::Start | Align::Stretch | Align::Between, true) => free,
            _ => 0.0,
        }
    }

    /// The glyphs with the text's top left corner at `origin`.
    pub fn runs(&mut self, origin: [f32; 2], color: Rgba) -> impl Iterator<Item = GlyphRun> + '_ {
        let fresh = self.runs.as_ref().is_some_and(|(at, _)| *at == origin);
        if !fresh {
            let runs = self
                .layout
                .as_ref()
                .map_or(Vec::new(), |layout| glyphs(layout, origin));
            self.runs = Some((origin, runs));
        }
        let runs = self.runs.as_ref().map_or(&[][..], |(_, runs)| runs);
        runs.iter().map(move |run| GlyphRun {
            color,
            ..run.clone()
        })
    }
}

fn alignment(align: Align) -> Alignment {
    match align {
        Align::Center => Alignment::Center,
        Align::End => Alignment::End,
        Align::Start | Align::Stretch | Align::Between => Alignment::Start,
    }
}

fn glyphs(layout: &Layout<()>, [x, y]: [f32; 2]) -> Vec<GlyphRun> {
    let items = layout
        .lines()
        .flat_map(|line| line.items().collect::<Vec<_>>());
    items
        .filter_map(|item| {
            let PositionedLayoutItem::GlyphRun(run) = item else {
                return None;
            };
            Some(GlyphRun {
                font: run.run().font().clone(),
                size: run.run().font_size(),
                coords: run
                    .run()
                    .normalized_coords()
                    .iter()
                    .map(|c| c.to_bits())
                    .collect(),
                color: Rgba::default(),
                glyphs: run
                    .positioned_glyphs()
                    .map(|glyph| (glyph.id, [x + glyph.x, y + glyph.y]))
                    .collect(),
            })
        })
        .collect()
}
