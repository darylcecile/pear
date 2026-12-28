//! The tree as assistive technology and tests see it, after the last settled commit.
use super::node::{Control, Node};
use super::theme::fade;
use super::{Tree, reading};
use crate::model::{Accessible, Kind, Role, Scrolled, Token};
use crate::scene::Rgba;

/// What a node gives to its children.
#[derive(Clone, Copy)]
struct Context {
    /// The depth of the next included node.
    depth: u32,
    color: Rgba,
    /// A control reads the text inside it as its own name.
    absorbs: bool,
    /// The number of children so far.
    children: usize,
}

impl Tree {
    pub fn accessible(&self) -> Vec<Accessible> {
        let mut contexts = vec![Context {
            depth: 0,
            color: self.theme.token(Token::Text),
            absorbs: false,
            children: 0,
        }];
        contexts.resize(self.nodes.len(), contexts[0]);
        let mut items = Vec::new();
        let mut index = 1;
        while index < self.nodes.len() {
            let node = &self.nodes[index];
            let place = contexts[node.parent].children;
            contexts[node.parent].children += 1;
            if node.spec.flags.decorative {
                index = node.end;
                continue;
            }
            let parent = contexts[node.parent];
            let mut context = Context {
                color: node.shown.target.color.unwrap_or(parent.color),
                children: 0,
                ..parent
            };
            let role = self.role(index);
            if role != Role::None && !(role == Role::Text && context.absorbs) {
                let list = self.nodes[node.parent].spec.role == Role::List;
                items.push(Accessible {
                    row: list.then_some(place),
                    ..self.describe(index, role, context)
                });
                context.depth += 1;
            }
            context.absorbs |= absorbs(node);
            contexts[index] = context;
            index += 1;
        }
        items
    }

    /// `None` for a node that only arranges others.
    fn role(&self, index: usize) -> Role {
        let node = &self.nodes[index];
        let row = self.nodes[node.parent].spec.kind == Kind::Lazy;
        match node.spec.role {
            Role::None if row => Role::ListItem,
            Role::None if node.spec.kind == Kind::Text => text_role(node),
            Role::Text => text_role(node),
            Role::None if node.is_field() => Role::TextInput,
            Role::None if !node.spec.label.is_empty() || self.can_focus(index) => Role::Group,
            role => role,
        }
    }

    fn describe(&self, index: usize, role: Role, context: Context) -> Accessible {
        let node = &self.nodes[index];
        let spec = &node.spec;
        let description = match spec.description.is_empty() {
            true => &spec.hint,
            false => &spec.description,
        };
        let has_text = node.has_text() || absorbs(node);
        let color = self.hint_color(index).unwrap_or(context.color);
        let scroll = node.scroll.as_ref().filter(|_| node.scrolls());
        let mut flags = spec.flags;
        flags.focus |= self.can_focus(index);
        Accessible {
            id: spec.id,
            depth: context.depth,
            role,
            flags,
            level: spec.level,
            focused: self.focus.id == Some(spec.id) && self.focused_index() == Some(index),
            name: self.name(index),
            description: description.to_string(),
            value: node
                .editor
                .as_ref()
                .map_or_else(String::new, |editor| editor.spoken()),
            range: spec.range,
            row: None,
            scroll: scroll.map(|scroll| Scrolled {
                offset: scroll.offset,
                max: scroll.max,
            }),
            bounds: node.rect,
            colors: has_text.then(|| {
                let backdrop = node.backdrop;
                (fade(color, backdrop.opacity), backdrop.color)
            }),
            text_size: node.metrics.font.size,
            weight: node.metrics.font.weight as u32,
            edit: reading::characters(node, self.scale),
        }
    }

    /// The label, else the text, else the text inside a control.
    fn name(&self, index: usize) -> String {
        let node = &self.nodes[index];
        if !node.spec.label.is_empty() || node.is_field() {
            return node.spec.label.to_string();
        }
        if !node.spec.text.is_empty() || !absorbs(node) {
            return node.spec.text.to_string();
        }
        let inside = self.nodes[index + 1..node.end].iter();
        let texts: Vec<&str> = inside
            .filter(|node| node.spec.kind == Kind::Text && !node.spec.flags.decorative)
            .map(|node| &*node.spec.text)
            .filter(|text| !text.is_empty())
            .collect();
        texts.join(" ")
    }
}

fn text_role(node: &Node) -> Role {
    match node.spec.text.is_empty() && node.spec.label.is_empty() {
        true => Role::None,
        false => Role::Text,
    }
}

fn absorbs(node: &Node) -> bool {
    matches!(
        node.control,
        Control::Button | Control::Link | Control::Check | Control::Switch
    )
}
