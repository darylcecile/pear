//! Scroll offsets and the shape of a scroll bar.
use crate::scene::Rect;

/// The pointer target of a scroll bar.
pub(super) const BAR: f32 = 12.0;
const THUMB: f32 = 6.0;
const MARGIN: f32 = 3.0;
const SHORTEST: f32 = 28.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Axis {
    X,
    Y,
}

#[derive(Debug, Default)]
pub(super) struct Scroll {
    pub offset: [f64; 2],
    /// How far the content can move. Zero if it fits.
    pub max: [f64; 2],
    /// True if the layout keeps room for the bar.
    pub gutter: bool,
}

impl Scroll {
    /// Returns true if the offset changed.
    pub fn to(&mut self, offset: [f64; 2]) -> bool {
        let next = [0, 1].map(|axis| offset[axis].clamp(0.0, self.max[axis]));
        let changed = next != self.offset;
        self.offset = next;
        changed
    }

    pub fn by(&mut self, delta: [f64; 2]) -> bool {
        self.to([self.offset[0] + delta[0], self.offset[1] + delta[1]])
    }

    /// Moves the least distance that shows `start..end` of the content in a view of `size`.
    pub fn show(&mut self, axis: Axis, start: f64, end: f64, size: f64) -> bool {
        let mut offset = self.offset;
        let at = &mut offset[axis as usize];
        if start < *at || end - start > size {
            *at = start;
        } else if end > *at + size {
            *at = end - size;
        }
        self.to(offset)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Bar {
    pub track: Rect,
    pub thumb: Rect,
    /// Content distance for each pixel that the thumb moves.
    pub ratio: f64,
}

/// `view` is the visible box of the scrolling node. The bar stops before its round corners.
pub(super) fn bar(view: Rect, radius: f32, scroll: &Scroll, axis: Axis) -> Option<Bar> {
    let max = scroll.max[axis as usize];
    let (start, length) = match axis {
        Axis::X => (view.x, view.w),
        Axis::Y => (view.y, view.h),
    };
    let margin = MARGIN.max(radius / 2.0);
    let room = length - 2.0 * margin;
    if max < 0.5 || room < SHORTEST {
        return None;
    }
    let share = f64::from(length) / (f64::from(length) + max);
    let size = (f64::from(room) * share).max(f64::from(SHORTEST)) as f32;
    let free = f64::from(room - size).max(1.0);
    let at = start + margin + (free * scroll.offset[axis as usize] / max) as f32;
    let (track, thumb) = match axis {
        Axis::X => (
            [view.x, view.y + view.h - BAR, view.w, BAR],
            [at, view.y + view.h - MARGIN - THUMB, size, THUMB],
        ),
        Axis::Y => (
            [view.x + view.w - BAR, view.y, BAR, view.h],
            [view.x + view.w - MARGIN - THUMB, at, THUMB, size],
        ),
    };
    Some(Bar {
        track: rect(track),
        thumb: rect(thumb),
        ratio: max / free,
    })
}

fn rect([x, y, w, h]: [f32; 4]) -> Rect {
    Rect { x, y, w, h }
}

pub(super) fn contains(rect: Rect, [x, y]: [f32; 2]) -> bool {
    x >= rect.x && y >= rect.y && x < rect.x + rect.w && y < rect.y + rect.h
}

pub(super) fn intersect(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    Rect {
        x,
        y,
        w: ((a.x + a.w).min(b.x + b.w) - x).max(0.0),
        h: ((a.y + a.h).min(b.y + b.h) - y).max(0.0),
    }
}

pub(super) fn grow(rect: Rect, by: f32) -> Rect {
    Rect {
        x: rect.x - by,
        y: rect.y - by,
        w: rect.w + 2.0 * by,
        h: rect.h + 2.0 * by,
    }
}
