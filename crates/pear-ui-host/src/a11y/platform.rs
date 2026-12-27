//! The accesskit tree and the requests that assistive technology sends back.
use super::runs;
use super::view::{Info, View, view};
use crate::model::{Accessible, Input, Role, Scrolled};
use accesskit::{
    Action, ActionData, ActionRequest, Affine, Live, Node, NodeId, Rect, Role as Platform,
    ScrollUnit, Toggled, TreeId, TreeInfo, TreeUpdate,
};
use std::collections::HashSet;

pub(super) const ROOT: NodeId = NodeId(0);
const LINE: f64 = 40.0;

pub(super) fn update(items: &[Accessible], title: &str, scale: f32) -> TreeUpdate {
    let view = view(items);
    let mut nodes = Vec::with_capacity(view.kept.len() + 1);
    nodes.push((ROOT, window(&view, title, scale)));
    let mut taken: HashSet<u64> = items.iter().map(|item| item.id).collect();
    taken.insert(ROOT.0);
    for &i in &view.kept {
        let mut node = node(&view, i);
        let runs = (view.info[i].role == Role::TextInput)
            .then(|| runs::build(&items[i], &mut taken))
            .flatten();
        let Some(runs) = runs else {
            nodes.push((NodeId(items[i].id), node));
            continue;
        };
        for (id, _) in &runs.nodes {
            node.push_child(*id);
        }
        if let Some(selection) = runs.selection {
            node.set_text_selection(selection);
        }
        if !view.info[i].inactive {
            node.add_action(Action::SetTextSelection);
        }
        nodes.push((NodeId(items[i].id), node));
        nodes.extend(runs.nodes);
    }
    let focus = view
        .kept_items()
        .find(|(item, _)| item.focused)
        .map_or(ROOT, |(item, _)| NodeId(item.id));
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo {
            toolkit_name: Some("Pear".into()),
            ..TreeInfo::new(ROOT)
        }),
        tree_id: TreeId::ROOT,
        focus,
    }
}

fn window(view: &View, title: &str, scale: f32) -> Node {
    let mut root = Node::new(Platform::Window);
    if !title.is_empty() {
        root.set_label(title);
    }
    root.set_children(ids(view, &view.top));
    // Bounds are logical pixels. The transform maps them, and every child, to physical pixels.
    if scale.is_finite() && scale > 0.0 && scale != 1.0 {
        root.set_transform(Affine::scale(f64::from(scale)));
    }
    root
}

fn ids(view: &View, indices: &[usize]) -> Vec<NodeId> {
    indices.iter().map(|&i| NodeId(view.items[i].id)).collect()
}

fn node(view: &View, i: usize) -> Node {
    let (item, info) = (&view.items[i], &view.info[i]);
    let mut node = Node::new(platform_role(info.role, item));
    describe(&mut node, item, info);
    state(&mut node, item, info);
    actions(&mut node, item, info);
    let b = item.bounds;
    if [b.x, b.y, b.w, b.h].iter().all(|v| v.is_finite()) {
        let (x, y) = (f64::from(b.x), f64::from(b.y));
        node.set_bounds(Rect::new(x, y, x + f64::from(b.w), y + f64::from(b.h)));
    }
    if !info.children.is_empty() {
        node.set_children(ids(view, &info.children));
    }
    node
}

fn platform_role(role: Role, item: &Accessible) -> Platform {
    let flags = item.flags;
    match role {
        // The macOS adapter gives a scroll view an unknown role.
        Role::Group if item.scroll.is_some() && !cfg!(target_os = "macos") => Platform::ScrollView,
        Role::None => Platform::GenericContainer,
        Role::Group => Platform::Group,
        Role::Text => Platform::Label,
        Role::Heading => Platform::Heading,
        Role::Button => Platform::Button,
        Role::Checkbox => Platform::CheckBox,
        Role::Switch => Platform::Switch,
        Role::TextInput if flags.password => Platform::PasswordInput,
        Role::TextInput if flags.multiline => Platform::MultilineTextInput,
        Role::TextInput => Platform::TextInput,
        Role::Slider => Platform::Slider,
        Role::List => Platform::List,
        Role::ListItem => Platform::ListItem,
        Role::Image => Platform::Image,
        Role::Link => Platform::Link,
        Role::Progress => Platform::ProgressIndicator,
        Role::Status => Platform::Status,
        Role::Alert => Platform::Alert,
    }
}

/// The value that assistive technology may read. A password is bullets only.
pub(super) fn shown_value(item: &Accessible, role: Role) -> String {
    if role == Role::TextInput && item.flags.password {
        "•".repeat(item.value.chars().count())
    } else {
        item.value.clone()
    }
}

fn describe(node: &mut Node, item: &Accessible, info: &Info) {
    match info.role {
        // A label's text is its value in accesskit.
        Role::Text => node.set_value(info.name.as_str()),
        _ if !info.name.is_empty() => node.set_label(info.name.as_str()),
        _ => {}
    }
    if !item.description.is_empty() {
        node.set_description(item.description.as_str());
    }
    let value = shown_value(item, info.role);
    if info.role == Role::TextInput || (info.role != Role::Text && !value.is_empty()) {
        node.set_value(value);
    }
    if let Some(Scrolled { offset, max }) = item.scroll {
        node.set_scroll_x(offset[0]);
        node.set_scroll_x_min(0.0);
        node.set_scroll_x_max(max[0]);
        node.set_scroll_y(offset[1]);
        node.set_scroll_y_min(0.0);
        node.set_scroll_y_max(max[1]);
    }
    if matches!(info.role, Role::Slider | Role::Progress) {
        let r = item.range;
        let finite = |v: f64| v.is_finite().then_some(v);
        if let Some(v) = finite(r.value) {
            node.set_numeric_value(v);
        }
        if let Some(v) = finite(r.minimum) {
            node.set_min_numeric_value(v);
        }
        if let Some(v) = finite(r.maximum) {
            node.set_max_numeric_value(v);
        }
        if let Some(v) = finite(r.step).filter(|&v| v > 0.0) {
            node.set_numeric_value_step(v);
        }
    }
}

fn state(node: &mut Node, item: &Accessible, info: &Info) {
    match info.role {
        // accesskit levels are zero-based; Pear levels start at 1.
        Role::Heading => node.set_level(item.level.max(1) as usize - 1),
        Role::Checkbox | Role::Switch => node.set_toggled(if item.flags.checked {
            Toggled::True
        } else {
            Toggled::False
        }),
        Role::Status => node.set_live(Live::Polite),
        Role::Alert => node.set_live(Live::Assertive),
        _ => {}
    }
    if let Some(size) = info.size {
        node.set_size_of_set(size);
    }
    if let Some(position) = info.position {
        node.set_position_in_set(position);
    }
    if info.inactive {
        node.set_disabled();
    }
}

fn actions(node: &mut Node, item: &Accessible, info: &Info) {
    node.add_action(Action::ScrollIntoView);
    if info.inactive {
        return;
    }
    if item.flags.focus {
        node.add_action(Action::Focus);
    }
    if item.flags.click {
        node.add_action(Action::Click);
    }
    let scrolls = [
        Action::ScrollUp,
        Action::ScrollDown,
        Action::ScrollLeft,
        Action::ScrollRight,
    ];
    for action in scrolls {
        if scroll(item, action, None).is_some() {
            node.add_action(action);
        }
    }
    match info.role {
        Role::TextInput => node.add_action(Action::SetValue),
        Role::Slider => {
            node.add_action(Action::SetValue);
            node.add_action(Action::Increment);
            node.add_action(Action::Decrement);
        }
        _ => {}
    }
}

pub(super) fn request(request: &ActionRequest, items: &[Accessible]) -> Option<Input> {
    if request.target_tree != TreeId::ROOT || request.target_node == ROOT {
        return None;
    }
    let view = view(items);
    let i = view.index_of(request.target_node.0)?;
    let (item, info) = (&items[i], &view.info[i]);
    let id = item.id;
    match request.action {
        Action::ScrollIntoView => Some(Input::Reveal(id)),
        _ if info.inactive => None,
        Action::Click if item.flags.click => Some(Input::Click(id)),
        Action::Focus if item.flags.focus => Some(Input::Focus(id)),
        Action::SetValue => set_value(item, info.role, request.data.as_ref()),
        Action::SetTextSelection if info.role == Role::TextInput => {
            runs::select(item, request.data.as_ref())
        }
        action @ (Action::ScrollUp
        | Action::ScrollDown
        | Action::ScrollLeft
        | Action::ScrollRight) => scroll(item, action, request.data.as_ref()),
        Action::Increment if info.role == Role::Slider => step(item, 1.0),
        Action::Decrement if info.role == Role::Slider => step(item, -1.0),
        _ => None,
    }
}

fn set_value(item: &Accessible, role: Role, data: Option<&ActionData>) -> Option<Input> {
    let number = match (role, data?) {
        (Role::TextInput, ActionData::Value(text)) => {
            return Some(Input::SetText(item.id, text.to_string()));
        }
        (Role::Slider, ActionData::NumericValue(v)) => *v,
        (Role::Slider, ActionData::Value(text)) => text.trim().parse().ok()?,
        _ => return None,
    };
    number
        .is_finite()
        .then_some(Input::SetValue(item.id, number))
}

/// One page, or one line for the unit `Item`, as the keyboard does. `None` at the end.
fn scroll(item: &Accessible, action: Action, data: Option<&ActionData>) -> Option<Input> {
    let Scrolled { offset, max } = item.scroll?;
    let (axis, direction, size) = match action {
        Action::ScrollUp => (1, -1.0, item.bounds.h),
        Action::ScrollDown => (1, 1.0, item.bounds.h),
        Action::ScrollLeft => (0, -1.0, item.bounds.w),
        Action::ScrollRight => (0, 1.0, item.bounds.w),
        _ => return None,
    };
    let left = if direction < 0.0 {
        offset[axis]
    } else {
        max[axis] - offset[axis]
    };
    let distance = match data {
        Some(ActionData::ScrollUnit(ScrollUnit::Item)) => LINE,
        _ => (f64::from(size) - LINE).max(LINE),
    };
    let mut by = [0.0; 2];
    by[axis] = direction * distance;
    (left > 0.0).then_some(Input::Scroll { id: item.id, by })
}

/// One step up or down, inside the range. Without a step, a hundredth of the range.
fn step(item: &Accessible, direction: f64) -> Option<Input> {
    let r = item.range;
    let finite = [r.value, r.minimum, r.maximum]
        .iter()
        .all(|v| v.is_finite());
    if !finite || r.minimum > r.maximum {
        return None;
    }
    let size = if r.step > 0.0 && r.step.is_finite() {
        r.step
    } else {
        (r.maximum - r.minimum) / 100.0
    };
    let value = (r.value + direction * size).clamp(r.minimum, r.maximum);
    value.is_finite().then_some(Input::SetValue(item.id, value))
}
