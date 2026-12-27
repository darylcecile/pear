//! The characters of an input, for screen readers.
use super::node::Node;
use super::place::text_origin;
use crate::model::{EditText, TextRun};
use crate::scene::Rect;
use parley::layout::{Cluster, Line};

/// Assistive technology counts the characters of a run in one byte.
const MOST: usize = u8::MAX as usize;

/// One grapheme on a line. Physical pixels, from the left edge of the text.
struct Character {
    start: usize,
    end: usize,
    left: f32,
    width: f32,
    rtl: bool,
    space: bool,
    /// The text has a word boundary before it.
    boundary: bool,
}

/// `None` without an input, or before its text has a layout.
pub(super) fn characters(node: &Node, scale: f32) -> Option<EditText> {
    let editor = node.editor.as_ref()?;
    let layout = node.block.layout()?;
    let text = node.block.text();
    if text != &**editor.display() {
        return None;
    }
    let origin = text_origin(node, scale);
    let lines = layout.lines().enumerate();
    let runs = lines
        .flat_map(|(number, line)| {
            let mut runs = line_runs(&line, text, origin, scale);
            runs.iter_mut().for_each(|run| run.line = number as u32);
            runs
        })
        .collect();
    let (anchor, focus) = editor.ends();
    Some(EditText {
        anchor,
        focus,
        runs,
    })
}

fn line_runs(line: &Line<'_, ()>, text: &str, [x, y]: [f32; 2], scale: f32) -> Vec<TextRun> {
    let metrics = line.metrics();
    let row = Rect {
        x,
        y: y + metrics.block_min_coord,
        w: 0.0,
        h: metrics.line_height,
    };
    let start = line.text_range().start.min(text.len());
    let characters = on_line(line, text);
    if characters.is_empty() {
        let x = x + metrics.offset;
        return vec![TextRun {
            start,
            end: start,
            bounds: logical(Rect { x, ..row }, scale),
            ..TextRun::default()
        }];
    }
    characters
        .chunk_by(|a, b| a.rtl == b.rtl)
        .flat_map(|part| part.chunks(MOST))
        .map(|part| run(part, part[0].start == start, row, scale))
        .collect()
}

/// The characters of a line in reading order.
fn on_line(line: &Line<'_, ()>, text: &str) -> Vec<Character> {
    let mut left = line.metrics().offset;
    let mut characters = Vec::new();
    for cluster in line.runs().flat_map(|run| run.visual_clusters()) {
        let width = cluster.advance();
        // The layout of an empty text has a space that is not in the text.
        if cluster.text_range().end <= text.len() {
            split(&cluster, left, text, &mut characters);
        }
        left += width;
    }
    characters.sort_by_key(|character| character.start);
    characters
}

/// Adds a cluster. One that is too long for a byte becomes its single code points.
fn split(cluster: &Cluster<'_, ()>, left: f32, text: &str, out: &mut Vec<Character>) {
    let range = cluster.text_range();
    let whole = Character {
        start: range.start,
        end: range.end,
        left,
        width: cluster.advance(),
        rtl: cluster.is_rtl(),
        space: cluster.is_space_or_nbsp() || cluster.is_hard_line_break(),
        boundary: cluster.is_word_boundary(),
    };
    if range.len() <= MOST {
        out.push(whole);
        return;
    }
    let parts = text[range.clone()].char_indices();
    out.extend(parts.map(|(at, c)| Character {
        start: range.start + at,
        end: range.start + at + c.len_utf8(),
        width: if at == 0 { whole.width } else { 0.0 },
        boundary: whole.boundary && at == 0,
        ..whole
    }));
}

/// `first` is true at the start of a line, where white space is a word.
fn run(part: &[Character], first: bool, row: Rect, scale: f32) -> TextRun {
    let left = part.iter().map(|c| c.left).fold(f32::MAX, f32::min);
    let right = part
        .iter()
        .map(|c| c.left + c.width)
        .fold(f32::MIN, f32::max);
    let area = Rect {
        x: row.x + left,
        w: right - left,
        ..row
    };
    let rtl = part[0].rtl;
    let position = |c: &Character| match rtl {
        true => right - c.left - c.width,
        false => c.left - left,
    };
    let starts = |(at, c): &(usize, &Character)| c.boundary && !c.space || first && *at == 0;
    TextRun {
        start: part[0].start,
        end: part[part.len() - 1].end,
        rtl,
        bounds: logical(area, scale),
        lengths: part.iter().map(|c| (c.end - c.start) as u8).collect(),
        positions: part.iter().map(|c| position(c) / scale).collect(),
        widths: part.iter().map(|c| c.width / scale).collect(),
        words: part
            .iter()
            .enumerate()
            .filter(starts)
            .map(|(at, _)| at as u8)
            .collect(),
        ..TextRun::default()
    }
}

fn logical(rect: Rect, scale: f32) -> Rect {
    Rect {
        x: rect.x / scale,
        y: rect.y / scale,
        w: rect.w / scale,
        h: rect.h / scale,
    }
}
