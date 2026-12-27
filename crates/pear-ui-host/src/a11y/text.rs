//! A stable text form of the platform tree, for tests and tools. One line per
//! node, two spaces of indent per level, for example `button "Add" focused`.
use super::platform::shown_value;
use super::view::{Info, view};
use crate::model::{Accessible, Role};
use std::fmt::Write;

/// The role name that `std.ui` uses, for example in `find`.
pub fn role_name(role: Role) -> &'static str {
    match role {
        Role::None => "none",
        Role::Group => "group",
        Role::Text => "text",
        Role::Heading => "heading",
        Role::Button => "button",
        Role::Checkbox => "checkbox",
        Role::Switch => "switch",
        Role::TextInput => "text_input",
        Role::Slider => "slider",
        Role::List => "list",
        Role::ListItem => "list_item",
        Role::Image => "image",
        Role::Link => "link",
        Role::Progress => "progress",
        Role::Status => "status",
        Role::Alert => "alert",
    }
}

pub(super) fn text(items: &[Accessible]) -> String {
    let view = view(items);
    let mut out = String::new();
    for (item, info) in view.kept_items() {
        line(&mut out, item, info);
    }
    out
}

fn line(out: &mut String, item: &Accessible, info: &Info) {
    // Writing to a String cannot fail.
    let _ = write!(
        out,
        "{:width$}{}",
        "",
        role_name(info.role),
        width = info.depth * 2
    );
    if !info.name.is_empty() {
        let _ = write!(out, " {:?}", info.name);
    }
    let value = shown_value(item, info.role);
    if info.role == Role::TextInput || (info.role != Role::Text && !value.is_empty()) {
        let _ = write!(out, " value={value:?}");
    }
    if matches!(info.role, Role::Slider | Role::Progress) {
        let r = item.range;
        let _ = write!(out, " now={} min={} max={}", r.value, r.minimum, r.maximum);
        if r.step > 0.0 {
            let _ = write!(out, " step={}", r.step);
        }
    }
    match info.role {
        Role::Heading => {
            let _ = write!(out, " level={}", item.level.max(1));
        }
        Role::Checkbox | Role::Switch => {
            out.push_str(if item.flags.checked {
                " checked"
            } else {
                " unchecked"
            });
        }
        _ => {}
    }
    if let Some(size) = info.size {
        let _ = write!(out, " size={size}");
    }
    if let Some(position) = info.position {
        let _ = write!(out, " pos={}", position + 1);
    }
    if !item.description.is_empty() {
        let _ = write!(out, " description={:?}", item.description);
    }
    if info.inactive {
        out.push_str(" disabled");
    }
    if item.focused {
        out.push_str(" focused");
    }
    out.push('\n');
}
