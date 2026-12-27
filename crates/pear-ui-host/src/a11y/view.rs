//! The shared reading of the `Accessible` list: parents, hidden and inactive
//! subtrees, absorbed labels and list positions. The platform tree, the audit and
//! the text form all use it, so they agree on what assistive technology gets.
use crate::model::{Accessible, Id, Role};
use std::collections::HashSet;

pub(super) struct View<'a> {
    pub items: &'a [Accessible],
    pub info: Vec<Info>,
    /// Indices of kept items, in reading order.
    pub kept: Vec<usize>,
    /// Kept items without a kept ancestor. They are children of the window.
    pub top: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Info {
    /// The nearest kept ancestor.
    pub anchor: Option<usize>,
    /// Inside a decorative subtree.
    pub hidden: bool,
    /// Disabled, or inside a disabled subtree.
    pub inactive: bool,
    /// In the platform tree.
    pub kept: bool,
    /// Text that names its enclosing control instead of being a node.
    pub absorbed: bool,
    pub role: Role,
    /// The name, or the absorbed text for a control without a name.
    pub name: String,
    /// Kept children.
    pub children: Vec<usize>,
    /// Depth among kept items.
    pub depth: usize,
    /// The nearest control (this item included) that takes its name from text inside it.
    control: Option<usize>,
    /// Number of rows, for a list.
    pub size: Option<usize>,
    /// Zero-based row, for a list item.
    pub position: Option<usize>,
}

impl View<'_> {
    pub fn kept_items(&self) -> impl Iterator<Item = (&Accessible, &Info)> {
        self.kept.iter().map(|&i| (&self.items[i], &self.info[i]))
    }

    pub fn index_of(&self, id: Id) -> Option<usize> {
        self.kept.iter().copied().find(|&i| self.items[i].id == id)
    }
}

pub(super) fn view(items: &[Accessible]) -> View<'_> {
    let mut view = View {
        items,
        info: Vec::with_capacity(items.len()),
        kept: Vec::new(),
        top: Vec::new(),
    };
    let mut stack: Vec<usize> = Vec::new();
    let mut seen = HashSet::new();
    for (i, item) in items.iter().enumerate() {
        while stack.last().is_some_and(|&t| items[t].depth >= item.depth) {
            stack.pop();
        }
        let info = read(&view, i, stack.last().copied(), &mut seen);
        add(&mut view, i, info);
        stack.push(i);
    }
    count_rows(&mut view);
    view
}

fn read(view: &View, i: usize, parent: Option<usize>, seen: &mut HashSet<Id>) -> Info {
    let item = &view.items[i];
    let up = parent.map(|p| &view.info[p]);
    let hidden = item.flags.decorative || up.is_some_and(|p| p.hidden);
    let outer = up.and_then(|p| p.control);
    let absorbed = item.role == Role::Text && outer.is_some();
    let role = match item.role {
        Role::None if parent.is_some_and(|p| view.items[p].role == Role::List) => Role::ListItem,
        role => role,
    };
    // Id 0 is the window root, and the platform tree needs unique ids.
    let kept = !hidden && !absorbed && role != Role::None && item.id != 0 && seen.insert(item.id);
    let anchor = parent.and_then(|p| {
        if view.info[p].kept {
            Some(p)
        } else {
            view.info[p].anchor
        }
    });
    let labelled = matches!(
        item.role,
        Role::Button | Role::Link | Role::Checkbox | Role::Switch
    );
    Info {
        anchor,
        hidden,
        inactive: item.flags.disabled || up.is_some_and(|p| p.inactive),
        kept,
        absorbed,
        role,
        name: item.name.clone(),
        children: Vec::new(),
        depth: anchor.map_or(0, |a| view.info[a].depth + 1),
        control: if labelled { Some(i) } else { outer },
        size: None,
        position: None,
    }
}

fn add(view: &mut View, i: usize, info: Info) {
    if info.absorbed
        && let Some(c) = info.control
        && view.items[c].name.trim().is_empty()
    {
        let label = &mut view.info[c].name;
        let text = view.items[i].name.trim();
        if !label.is_empty() && !text.is_empty() {
            label.push(' ');
        }
        label.push_str(text);
    }
    if info.kept {
        match info.anchor {
            Some(a) => view.info[a].children.push(i),
            None => view.top.push(i),
        }
        view.kept.push(i);
    }
    view.info.push(info);
}

/// Lazy lists keep only the visible rows. Their range holds the row count and
/// the first visible row, so positions and sizes describe the full list.
fn count_rows(view: &mut View) {
    for k in 0..view.kept.len() {
        let i = view.kept[k];
        if view.info[i].role != Role::List {
            continue;
        }
        let range = view.items[i].range;
        let first = whole(range.minimum);
        let rows: Vec<usize> = view.info[i]
            .children
            .iter()
            .copied()
            .filter(|&c| view.info[c].role == Role::ListItem)
            .collect();
        for (n, &row) in rows.iter().enumerate() {
            view.info[row].position = Some(first.saturating_add(n));
        }
        view.info[i].size = Some(whole(range.value).max(first.saturating_add(rows.len())));
    }
}

/// A count from a float. `as` saturates, so huge values cannot wrap.
fn whole(x: f64) -> usize {
    if x.is_finite() && x > 0.0 {
        x as usize
    } else {
        0
    }
}
