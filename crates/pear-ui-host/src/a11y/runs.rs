//! The characters, lines and selection of an input, as accesskit text runs. With
//! them a screen reader can read by character, word and line, and follow the caret.
use crate::model::{Accessible, EditText, Id, Input, TextRun};
use accesskit::{ActionData, Node, NodeId, Rect, Role, TextDirection, TextPosition, TextSelection};
use std::collections::HashSet;

/// Run nodes for an input, and the selection that points into them.
pub(super) struct Runs {
    pub nodes: Vec<(NodeId, Node)>,
    pub selection: Option<TextSelection>,
}

/// A run id from the input id and the run number. Ids stay the same from frame to
/// frame, so accesskit updates runs in place.
fn run_id(input: Id, run: usize) -> NodeId {
    // splitmix64
    let mut z = input ^ (run as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    NodeId(z ^ (z >> 31))
}

/// The runs of a text input. `None` if the tree gave none, if they do not match the
/// value, or if an id is taken. Then the input still has its value, without runs.
pub(super) fn build(item: &Accessible, taken: &mut HashSet<u64>) -> Option<Runs> {
    let edit = item.edit.as_ref()?;
    if edit.runs.is_empty() || !consistent(item, edit) {
        return None;
    }
    let ids: Vec<NodeId> = (0..edit.runs.len()).map(|k| run_id(item.id, k)).collect();
    if ids.iter().any(|id| taken.contains(&id.0)) || ids.len() != unique(&ids) {
        return None;
    }
    taken.extend(ids.iter().map(|id| id.0));
    let nodes = edit
        .runs
        .iter()
        .enumerate()
        .map(|(k, run)| (ids[k], node(item, edit, &ids, k, run)))
        .collect();
    let at = |offset| position(edit, &ids, offset);
    let selection = at(edit.anchor)
        .zip(at(edit.focus))
        .map(|(anchor, focus)| TextSelection { anchor, focus });
    Some(Runs { nodes, selection })
}

fn unique(ids: &[NodeId]) -> usize {
    ids.iter().collect::<HashSet<_>>().len()
}

/// Each run is a whole slice of the value, split into its characters. A password
/// value must be bullets only, so no run can hold a real character.
fn consistent(item: &Accessible, edit: &EditText) -> bool {
    let value = item.value.as_str();
    if item.flags.password && value.chars().any(|c| c != '•') {
        return false;
    }
    edit.runs.iter().all(|run| {
        let total: usize = run.lengths.iter().map(|&n| usize::from(n)).sum();
        run.start <= run.end
            && value.get(run.start..run.end).is_some()
            && total == run.end - run.start
            && run.lengths.iter().all(|&n| n > 0)
    })
}

fn node(item: &Accessible, edit: &EditText, ids: &[NodeId], k: usize, run: &TextRun) -> Node {
    let mut node = Node::new(Role::TextRun);
    node.set_value(&item.value[run.start..run.end]);
    node.set_character_lengths(run.lengths.as_slice());
    let count = run.lengths.len();
    if run.positions.len() == count && run.widths.len() == count {
        node.set_character_positions(run.positions.as_slice());
        node.set_character_widths(run.widths.as_slice());
    }
    if run.words.is_sorted() && run.words.iter().all(|&w| usize::from(w) < count) {
        node.set_word_starts(run.words.as_slice());
    }
    if run.rtl {
        node.set_text_direction(TextDirection::RightToLeft);
    }
    let b = run.bounds;
    if [b.x, b.y, b.w, b.h].iter().all(|v| v.is_finite()) {
        let (x, y) = (f64::from(b.x), f64::from(b.y));
        node.set_bounds(Rect::new(x, y, x + f64::from(b.w), y + f64::from(b.h)));
    }
    let same_line = |j: usize| edit.runs[j].line == run.line;
    if k > 0 && same_line(k - 1) {
        node.set_previous_on_line(ids[k - 1]);
    }
    if k + 1 < ids.len() && same_line(k + 1) {
        node.set_next_on_line(ids[k + 1]);
    }
    node
}

/// A byte offset as a run and a character in it. An offset at a soft line wrap
/// is the start of the next line; the end of the value is the end of its run.
fn position(edit: &EditText, ids: &[NodeId], offset: usize) -> Option<TextPosition> {
    let k = edit
        .runs
        .iter()
        .position(|r| r.start <= offset && offset < r.end)
        .or_else(|| edit.runs.iter().rposition(|r| r.end == offset))?;
    let run = &edit.runs[k];
    let mut at = run.start;
    for (index, &n) in run.lengths.iter().enumerate() {
        if at == offset {
            return Some(TextPosition {
                node: ids[k],
                character_index: index,
            });
        }
        at += usize::from(n);
    }
    (at == offset).then_some(TextPosition {
        node: ids[k],
        character_index: run.lengths.len(),
    })
}

/// A selection from assistive technology as byte offsets in the input's value.
pub(super) fn select(item: &Accessible, data: Option<&ActionData>) -> Option<Input> {
    let Some(ActionData::SetTextSelection(selection)) = data else {
        return None;
    };
    let edit = item.edit.as_ref()?;
    let offset = |p: &TextPosition| {
        let k = (0..edit.runs.len()).find(|&k| run_id(item.id, k) == p.node)?;
        let run = &edit.runs[k];
        let before = run.lengths.get(..p.character_index)?;
        Some(run.start + before.iter().map(|&n| usize::from(n)).sum::<usize>())
    };
    Some(Input::Select {
        id: item.id,
        anchor: offset(&selection.anchor)?,
        focus: offset(&selection.focus)?,
    })
}
