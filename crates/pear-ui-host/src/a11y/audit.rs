//! The audit: problems a screen reader or keyboard user would meet.
//! Contrast follows WCAG 2.2 1.4.3 and target size follows 2.5.8.
use super::Issue;
use super::text::role_name;
use super::view::{Info, View, view};
use crate::model::{Accessible, Role};
use crate::scene::{Rect, Rgba};
use std::collections::HashMap;

/// 2.5.8 minimum target size, in CSS (logical) pixels.
const TARGET: f32 = 24.0;

pub(super) fn audit(items: &[Accessible]) -> Vec<Issue> {
    let view = view(items);
    let mut issues = Vec::new();
    missing_names(&view, &mut issues);
    contrast(&view, &mut issues);
    small_targets(&view, &mut issues);
    duplicate_names(&view, &mut issues);
    headings(&view, &mut issues);
    focusable_hidden(&view, &mut issues);
    issues
}

fn issue(item: &Accessible, code: &'static str, message: String) -> Issue {
    Issue {
        id: item.id,
        code,
        message,
        name: item.name.clone(),
    }
}

fn noun(item: &Accessible, role: Role) -> String {
    match role {
        Role::Group if item.scroll.is_some() => "scroll region".into(),
        Role::None => "control".into(),
        role => role_name(role).replace('_', " "),
    }
}

fn missing_names(view: &View, issues: &mut Vec<Issue>) {
    for (item, info) in view.kept_items() {
        let needs = matches!(
            info.role,
            Role::Button
                | Role::Checkbox
                | Role::Switch
                | Role::TextInput
                | Role::Slider
                | Role::Link
                | Role::Image
                | Role::Progress
        ) || item.flags.focus;
        if !needs || !info.name.trim().is_empty() {
            continue;
        }
        let fix = if info.role == Role::Image {
            "Add a label, or mark it decorative."
        } else {
            "Add a label."
        };
        let message = format!("This {} has no name. {fix}", noun(item, info.role));
        issues.push(issue(item, "missing-name", message));
    }
}

fn contrast(view: &View, issues: &mut Vec<Issue>) {
    for (item, info) in view.items.iter().zip(&view.info) {
        // Text in inactive controls and pure decoration has no contrast requirement.
        let Some((fg, bg)) = item.colors else {
            continue;
        };
        // An empty input can show a hint.
        let text =
            info.role == Role::TextInput || !item.name.trim().is_empty() || !item.value.is_empty();
        if info.hidden || info.inactive || !text {
            continue;
        }
        let large = item.text_size >= 24.0 || (item.text_size >= 56.0 / 3.0 && item.weight >= 700);
        let minimum = if large { 3.0 } else { 4.5 };
        let ratio = contrast_ratio(fg, bg);
        if ratio < minimum {
            // Truncate, so 4.499 never shows as 4.50.
            let shown = (ratio * 100.0).floor() / 100.0;
            let message = format!("Text contrast is {shown:.2}:1. Make it at least {minimum}:1.");
            issues.push(issue(item, "low-contrast", message));
        }
    }
}

/// The WCAG 2.2 contrast ratio of text over its background. A translucent
/// background is checked over white and black, and the better result counts,
/// so an unknown backdrop never causes a report.
pub(super) fn contrast_ratio(fg: Rgba, bg: Rgba) -> f64 {
    [[1.0; 3], [0.0; 3]]
        .into_iter()
        .map(|backdrop| {
            let base = over(bg, backdrop);
            ratio(luminance(over(fg, base)), luminance(base))
        })
        .fold(0.0, f64::max)
}

/// Straight-alpha source-over in sRGB space, as the renderer blends.
fn over(top: Rgba, under: [f64; 3]) -> [f64; 3] {
    let [r, g, b, a] = top.0.map(|c| f64::from(c).clamp(0.0, 1.0));
    let mix = |c: f64, u: f64| c * a + u * (1.0 - a);
    [mix(r, under[0]), mix(g, under[1]), mix(b, under[2])]
}

fn luminance([r, g, b]: [f64; 3]) -> f64 {
    let linear = |c: f64| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

fn ratio(a: f64, b: f64) -> f64 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn is_target(item: &Accessible, info: &Info) -> bool {
    let b = item.bounds;
    !info.inactive
        && (item.flags.focus || item.flags.click || item.flags.drag)
        && b.w > 0.0
        && b.h > 0.0
}

fn small_targets(view: &View, issues: &mut Vec<Issue>) {
    let targets: Vec<usize> = view
        .kept
        .iter()
        .copied()
        .filter(|&i| is_target(&view.items[i], &view.info[i]))
        .collect();
    let small = |i: usize| {
        let b = view.items[i].bounds;
        b.w < TARGET || b.h < TARGET
    };
    for &i in targets.iter().filter(|&&i| small(i)) {
        let crowded = targets.iter().any(|&j| {
            j != i
                && !related(view, i, j)
                && crowds(view.items[i].bounds, view.items[j].bounds, small(j))
        });
        if crowded {
            let (item, b) = (&view.items[i], view.items[i].bounds);
            let message = format!(
                "This {} is {}x{} px. Make it at least 24x24 px, or leave more space around it.",
                noun(item, view.info[i].role),
                b.w,
                b.h
            );
            issues.push(issue(item, "small-target", message));
        }
    }
}

/// The 2.5.8 spacing test: a 24 px circle on the small target must not touch
/// another target, or the circle of another small target.
fn crowds(small: Rect, other: Rect, other_small: bool) -> bool {
    let (cx, cy) = center(small);
    let radius = TARGET / 2.0;
    if other_small {
        let (ox, oy) = center(other);
        if (cx - ox).hypot(cy - oy) < TARGET {
            return true;
        }
    }
    let nx = cx.clamp(other.x, other.x + other.w);
    let ny = cy.clamp(other.y, other.y + other.h);
    (cx - nx).hypot(cy - ny) < radius
}

fn center(r: Rect) -> (f32, f32) {
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

/// A target inside another target, such as a button in a clickable row, is not its neighbor.
fn related(view: &View, a: usize, b: usize) -> bool {
    let inside = |child: usize, parent: usize| {
        let mut at = view.info[child].anchor;
        while let Some(p) = at {
            if p == parent {
                return true;
            }
            at = view.info[p].anchor;
        }
        false
    };
    inside(a, b) || inside(b, a)
}

/// Parent, role, name and description.
type Key<'a> = (Option<usize>, &'static str, &'a str, &'a str);

fn duplicate_names(view: &View, issues: &mut Vec<Issue>) {
    // The first item of each group and its size.
    let mut groups: HashMap<Key, (usize, usize)> = HashMap::new();
    let mut order = Vec::new();
    for &i in &view.kept {
        let (item, info) = (&view.items[i], &view.info[i]);
        let name = info.name.trim();
        if info.inactive || name.is_empty() || !(item.flags.focus || item.flags.click) {
            continue;
        }
        let key = (
            info.anchor,
            role_name(info.role),
            name,
            item.description.trim(),
        );
        let group = groups.entry(key).or_insert((i, 0));
        if group.1 == 0 {
            order.push(key);
        }
        group.1 += 1;
    }
    for key in order {
        let (first, count) = groups[&key];
        if count > 1 {
            let message = format!(
                "{count} controls here have the name {:?}. Give each one a different name or description.",
                key.2
            );
            issues.push(issue(&view.items[first], "duplicate-name", message));
        }
    }
}

fn headings(view: &View, issues: &mut Vec<Issue>) {
    let mut previous: Option<u32> = None;
    for (item, info) in view.kept_items() {
        if info.role != Role::Heading {
            continue;
        }
        let level = item.level.max(1);
        if info.name.trim().is_empty() {
            let message = "This heading has no text. Add text, or remove the heading.".into();
            issues.push(issue(item, "empty-heading", message));
        }
        if let Some(p) = previous
            && level > p + 1
        {
            let message = format!(
                "This heading is level {level} after level {p}. Use level {}, or add the missing level.",
                p + 1
            );
            issues.push(issue(item, "heading-skip", message));
        }
        previous = Some(level);
    }
}

fn focusable_hidden(view: &View, issues: &mut Vec<Issue>) {
    for (item, info) in view.items.iter().zip(&view.info) {
        if !item.flags.focus || info.inactive {
            continue;
        }
        let b = item.bounds;
        let fix = if info.hidden {
            "screen readers cannot find it. Remove it from focus, or do not mark it decorative."
        } else if b.w <= 0.0 || b.h <= 0.0 {
            "it has no size on screen. Remove it from focus, or show it."
        } else {
            continue;
        };
        let message = format!(
            "This {} can get keyboard focus, but {fix}",
            noun(item, info.role)
        );
        issues.push(issue(item, "focusable-hidden", message));
    }
}
